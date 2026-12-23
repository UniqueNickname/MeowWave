use super::*;
use crate::auth::{
    login::{store_device_session, Device, IssuedSession},
    sealed_response::{open, seal},
    User,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Claim {
    challenge: String,
    installation_id: Uuid,
    claim_secret: String,
    device_name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Redeem {
    challenge: String,
    installation_id: Uuid,
    claim_secret: String,
    request_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct Pairing {
    pairing_id: String,
    state: String,
    expires_at: i64,
    claimant_installation: Option<String>,
    claimant_secret_hash: Option<Vec<u8>>,
    device_name: Option<String>,
    code: Option<String>,
    redeem_request_id: Option<String>,
    issued_session_id: Option<String>,
    receipt: Option<Vec<u8>>,
    receipt_until: Option<i64>,
    #[sqlx(flatten)]
    user: User,
}

async fn load(
    connection: &mut SqliteConnection,
    hash: &[u8],
    now: i64,
) -> Result<Pairing, AuthFailure> {
    sqlx::query_as(
        "SELECT p.id AS pairing_id, p.state, p.expires_at, p.claimant_installation,
           p.claimant_secret_hash, p.device_name,p.code,p.redeem_request_id,p.issued_session_id,
           p.receipt,p.receipt_until,u.id,u.username,u.role,u.status,u.version
         FROM account_pairings p JOIN sessions s ON s.id=p.issuer_session_id
         JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
         JOIN users u ON u.id=s.user_id
         WHERE p.challenge_hash=?1 AND s.revoked_at IS NULL AND s.expires_at>?2
           AND d.revoked_at IS NULL AND d.platform='windows' AND s.desktop_authorized=1 AND u.status='active'
           AND u.version=p.user_version",
    )
    .bind(hash)
    .bind(now)
    .fetch_optional(connection)
    .await?
    .ok_or(AuthFailure::PairingUnavailable)
}

fn rate_limit(state: &AuthState, source: IpAddr, installation: Uuid) -> Result<(), AuthFailure> {
    let mut limits = state
        .pairing_limits
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?;
    limits
        .sources
        .consume(source, 120, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    limits
        .claimants
        .consume(installation, 80, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)
}

fn credentials(challenge: &str, secret: &str) -> Result<(Vec<u8>, Vec<u8>), AuthFailure> {
    if !valid_token(challenge) || !valid_token(secret) || challenge == secret {
        return Err(AuthFailure::Validation);
    }
    Ok((token_hash(challenge), token_hash(secret)))
}

impl Pairing {
    fn matches_claimant(&self, installation: Uuid, secret_hash: &[u8]) -> bool {
        self.claimant_installation.as_deref() == Some(&installation.to_string())
            && self.claimant_secret_hash.as_deref() == Some(secret_hash)
    }

    fn device_id(&self, installation: Uuid) -> Uuid {
        // Same installation/account pair is stable across restart and rename;
        // the credential, not this public UUID, authorizes the operation.
        Uuid::new_v5(
            &installation,
            format!("meowwave/android\0{}", self.user.id).as_bytes(),
        )
    }
}

pub(super) async fn claim(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    input: Result<Json<Claim>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let challenge = Zeroizing::new(input.challenge);
    let secret = Zeroizing::new(input.claim_secret);
    rate_limit(&state, source, input.installation_id)?;
    let (challenge_hash, secret_hash) = credentials(&challenge, &secret)?;
    if input.installation_id.is_nil()
        || !Device::paired_android(input.installation_id, input.device_name.clone()).is_valid()
    {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut row = load(&mut tx, &challenge_hash, now).await?;
    if row.expires_at <= now || !matches!(row.state.as_str(), "pending" | "claimed" | "approved") {
        return Err(AuthFailure::PairingUnavailable);
    }
    if row.state == "pending" {
        // A pairing is for a new device. Never rotate or resurrect an existing
        // device's credentials through a QR created for a second installation.
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devices WHERE id=?)")
            .bind(row.device_id(input.installation_id).to_string())
            .fetch_one(&mut *tx)
            .await?;
        if exists {
            return Err(AuthFailure::PairingUnavailable);
        }
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes).map_err(|_| AuthFailure::Unavailable)?;
        let code = format!("{:06}", u32::from_be_bytes(bytes) % 1_000_000);
        sqlx::query("UPDATE account_pairings SET state='claimed', claimant_installation=?, claimant_secret_hash=?, device_name=?, code=? WHERE id=? AND state='pending'")
            .bind(input.installation_id.to_string()).bind(secret_hash).bind(&input.device_name).bind(&code).bind(&row.pairing_id)
            .execute(&mut *tx).await?;
        row.state = "claimed".into();
        row.code = Some(code);
    } else if !row.matches_claimant(input.installation_id, &secret_hash)
        || row.device_name.as_deref() != Some(&input.device_name)
    {
        return Err(AuthFailure::PairingUnavailable);
    }
    tx.commit().await?;
    Ok(response(
        StatusCode::OK,
        json!({"state":row.state,"code":row.code,"expires_at":iso_time(row.expires_at)?}),
    ))
}

pub(super) async fn redeem(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    input: Result<Json<Redeem>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let challenge = Zeroizing::new(input.challenge);
    let secret = Zeroizing::new(input.claim_secret);
    rate_limit(&state, source, input.installation_id)?;
    let (challenge_hash, secret_hash) = credentials(&challenge, &secret)?;
    if input.installation_id.is_nil() || input.request_id.is_nil() {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let row = load(&mut tx, &challenge_hash, now).await?;
    if !row.matches_claimant(input.installation_id, &secret_hash) {
        return Err(AuthFailure::PairingUnavailable);
    }
    let device_id = row.device_id(input.installation_id);
    let request_id = input.request_id.to_string();
    let context = format!(
        "{}\0{}\0{}",
        row.pairing_id, input.installation_id, request_id
    );
    if row.state == "consumed" {
        let body =
            retry_receipt(&state, &mut tx, &row, &request_id, context.as_bytes(), now).await?;
        tx.commit().await?;
        return Ok(response(StatusCode::OK, body));
    }
    if row.expires_at <= now {
        return Err(AuthFailure::PairingUnavailable);
    }
    if row.state == "claimed" {
        return Err(AuthFailure::PairingPending);
    }
    if row.state != "approved" {
        return Err(AuthFailure::PairingUnavailable);
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devices WHERE id=?)")
        .bind(device_id.to_string())
        .fetch_one(&mut *tx)
        .await?;
    if exists {
        return Err(AuthFailure::PairingUnavailable);
    }
    let device =
        Device::paired_android(device_id, row.device_name.ok_or(AuthFailure::Unavailable)?);
    let issued = IssuedSession::initial(&state, &row.user, device_id, now)?;
    store_device_session(&mut tx, &row.user, device, now, &issued).await?;
    let issued_session_id: String =
        sqlx::query_scalar("SELECT id FROM sessions WHERE access_hash=?")
            .bind(&issued.access_hash)
            .fetch_one(&mut *tx)
            .await?;
    let sealed = seal(&state.pairing_cipher, &issued.body, context.as_bytes())?;
    sqlx::query("UPDATE account_pairings SET state='consumed', redeem_request_id=?, issued_session_id=?, receipt=?, receipt_until=? WHERE id=? AND state='approved'")
        .bind(&request_id).bind(issued_session_id).bind(sealed).bind(now + RECEIPT_MS).bind(&row.pairing_id)
        .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO audit_log (id,actor_id,action,target_kind,target_id,request_id,outcome,created_at) VALUES (?,?,'pair_android','device',?,?,'success',?)")
        .bind(Uuid::new_v4().to_string()).bind(&row.user.id).bind(device_id.to_string()).bind(&request_id).bind(now)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(issued.into_response())
}

async fn retry_receipt(
    state: &AuthState,
    connection: &mut SqliteConnection,
    row: &Pairing,
    request_id: &str,
    context: &[u8],
    now: i64,
) -> Result<Value, AuthFailure> {
    if row.redeem_request_id.as_deref() != Some(request_id)
        || row.receipt_until.is_none_or(|until| until <= now)
    {
        return Err(AuthFailure::PairingUnavailable);
    }
    let body = open(
        &state.pairing_cipher,
        row.receipt
            .as_deref()
            .ok_or(AuthFailure::PairingUnavailable)?,
        context,
    )?;
    let access = body["access_token"]
        .as_str()
        .ok_or(AuthFailure::Unavailable)?;
    // Never replay credentials after refresh, revocation or account change.
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
            WHERE s.id=? AND s.access_hash=? AND s.revoked_at IS NULL AND d.revoked_at IS NULL AND s.access_expires_at>?)",
    ).bind(&row.issued_session_id).bind(token_hash(access)).bind(now).fetch_one(connection).await?;
    if !valid {
        return Err(AuthFailure::PairingUnavailable);
    }
    Ok(body)
}
