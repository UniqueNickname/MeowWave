use super::*;

const SCOPE_KINDS: &str = "('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_snapshots')";

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Target {
    DailyMix,
    WeeklyReleases,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
    RadioStation,
    AllRadio,
    AllPeriodic,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManualInput {
    target: Target,
    station_id: Option<Uuid>,
    #[serde(default)]
    confirm_bulk: bool,
}

pub(crate) async fn create_recommendation_jobs(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<ManualInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if (input.target == Target::RadioStation) != input.station_id.is_some()
        || (matches!(input.target, Target::AllRadio | Target::AllPeriodic) && !input.confirm_bulk)
    {
        return Err(AuthFailure::Validation);
    }
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let action = "recommendation_job_create";
    let digest = digest_of(action, &actor, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &actor,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let slots = current_slots(&mut tx, now).await?;
    let entries = match input.target {
        Target::DailyMix => vec![(JobKind::DailyMix, slots.daily)],
        Target::WeeklyReleases => vec![(JobKind::WeeklyReleases, slots.weekly)],
        Target::Thematic => vec![(JobKind::Thematic, slots.thematic)],
        Target::Acoustic => vec![(JobKind::Acoustic, slots.acoustic)],
        Target::Discovery => vec![(JobKind::Discovery, slots.discovery)],
        Target::Forgotten => vec![(JobKind::Forgotten, slots.forgotten)],
        Target::RadioStation => {
            let station = input.station_id.ok_or(AuthFailure::Validation)?.to_string();
            let owned: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM radio_stations WHERE id=? AND user_id=?)",
            )
            .bind(&station)
            .bind(&actor)
            .fetch_one(&mut *tx)
            .await?;
            if !owned {
                return Err(AuthFailure::RecommendationNotFound);
            }
            vec![(JobKind::RadioSnapshots, format!("single/{station}"))]
        }
        Target::AllRadio => vec![(JobKind::RadioSnapshots, "force/all".into())],
        Target::AllPeriodic => vec![
            (JobKind::DailyMix, slots.daily),
            (JobKind::WeeklyReleases, slots.weekly),
            (JobKind::Thematic, slots.thematic),
            (JobKind::Acoustic, slots.acoustic),
            (JobKind::Discovery, slots.discovery),
            (JobKind::Forgotten, slots.forgotten),
        ],
    };
    let mut items = Vec::with_capacity(entries.len());
    for (kind, slot) in entries {
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT id FROM jobs WHERE kind=? AND scope=? AND slot=?
               AND ((manual_priority=1 AND status IN ('queued','running','retry')) OR pending_rerun=1)",
        ).bind(kind.as_str()).bind(&actor).bind(&slot).fetch_optional(&mut *tx).await?;
        let id = match existing {
            Some(id) => id,
            None => enqueue_manual(&mut tx, kind, &actor, &slot, now).await?.id,
        };
        items.push(manual_view(&mut tx, &id).await?);
    }
    audit(
        &mut tx,
        &actor,
        action,
        "recommendations",
        &actor,
        &key,
        now,
    )
    .await?;
    let result = json!({"items":items});
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &actor,
        &digest,
        &result,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(result)))
}

pub(crate) async fn list_recommendation_jobs(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM jobs WHERE scope=? AND kind IN {SCOPE_KINDS}
           AND (manual_priority=1 OR pending_rerun=1)
         ORDER BY status IN ('queued','running','retry') DESC, enqueued_at DESC, id LIMIT 40"
    )))
    .bind(&actor)
    .fetch_all(&mut *tx)
    .await?;
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        items.push(manual_view(&mut tx, &id).await?);
    }
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"items":items}))))
}

pub(crate) async fn cancel_recommendation_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let target = id.to_string();
    let action = "recommendation_job_cancel";
    let body = Value::Null;
    let digest = digest_of(action, &target, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    // Keep a running lease charged against the worker budget until it exits.
    // A queued attempt can close immediately without modifying any snapshot.
    let row: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE jobs SET
            cancellation_requested_at=CASE WHEN status='running' AND manual_priority=0 THEN NULL ELSE ?3 END,
            pending_rerun=0,
            finished_at=CASE WHEN status IN ('queued','retry') THEN ?3 ELSE finished_at END,
            lease_until=CASE WHEN status='running' THEN lease_until ELSE NULL END,
            error_code=CASE WHEN status IN ('queued','retry') THEN 'JOB_CANCELLED' ELSE error_code END,
            status=CASE WHEN status IN ('queued','retry') THEN 'superseded' ELSE status END
         WHERE (id=?1 OR id=?4) AND scope=?2 AND kind IN {SCOPE_KINDS}
           AND (manual_priority=1 OR pending_rerun=1) AND status IN ('queued','running','retry')
         RETURNING id"
    ))).bind(&target).bind(&actor).bind(now).bind(id.simple().to_string()).fetch_optional(&mut *tx).await?;
    let id = row.ok_or(AuthFailure::JobNotFound)?;
    sqlx::query(
        "UPDATE jobs SET cancellation_requested_at=?2,pending_rerun=0,
           finished_at=CASE WHEN status='running' THEN finished_at ELSE ?2 END,
           error_code=CASE WHEN status='running' THEN error_code ELSE 'JOB_CANCELLED' END,
           status=CASE WHEN status='running' THEN status ELSE 'superseded' END
         WHERE status IN ('queued','running','retry') AND EXISTS(
           SELECT 1 FROM recommendation_job_children c JOIN jobs p ON p.id=c.parent_id
           WHERE p.id=?1 AND c.parent_revision=p.generation_revision
             AND c.child_id=jobs.id AND c.child_revision=jobs.generation_revision AND c.owned=1
             AND NOT EXISTS(SELECT 1 FROM recommendation_job_children shared JOIN jobs batch ON batch.id=shared.parent_id
               WHERE shared.child_id=c.child_id AND shared.child_revision=c.child_revision AND shared.parent_id<>c.parent_id
                 AND shared.parent_revision=batch.generation_revision AND batch.status IN ('queued','running','retry')
                 AND batch.cancellation_requested_at IS NULL))",
    ).bind(&id).bind(now).execute(&mut *tx).await?;
    audit(&mut tx, &actor, action, "job", &target, &key, now).await?;
    let result = manual_view(&mut tx, &id).await?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &target,
        &digest,
        &result,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

pub(crate) async fn retry_recommendation_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let target = format!("recommendation:{}", id);
    // Use the existing retry receipt namespace, but bind the scoped target so
    // a generic retry and this one cannot replay each other's responses.
    let action = "job_retry";
    let body = Value::Null;
    let digest = digest_of(action, &target, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let sql = format!(
        "UPDATE jobs SET {update}
         WHERE id IN (?1,?4) AND scope=?3 AND manual_priority=1 AND kind IN {SCOPE_KINDS}
           AND (status='failed' OR (status='superseded' AND error_code='JOB_CANCELLED'))
         RETURNING id",
        update = manual_retry_set("?2")
    );
    let id: String = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(id.to_string())
        .bind(now)
        .bind(&actor)
        .bind(id.simple().to_string())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthFailure::JobNotFound)?;
    audit(
        &mut tx,
        &actor,
        "recommendation_job_retry",
        "job",
        &id,
        &key,
        now,
    )
    .await?;
    let result = manual_view(&mut tx, &id).await?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        &target,
        &digest,
        &result,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(result)))
}

#[derive(FromRow)]
struct Timing {
    enqueued_at: Option<i64>,
    finished_at: Option<i64>,
    generation_revision: i64,
    cancellation_requested_at: Option<i64>,
    pending_rerun: bool,
}

async fn manual_view(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
) -> Result<Value, AuthFailure> {
    let mut value = job_json_by_id(tx, id)
        .await?
        .ok_or(AuthFailure::JobNotFound)?;
    let timing: Timing = sqlx::query_as(
        "SELECT enqueued_at,finished_at,generation_revision,cancellation_requested_at,pending_rerun
         FROM jobs WHERE id=?",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    if value["error_code"] == "JOB_CANCELLED" {
        value["status"] = json!("cancelled");
    } else if timing.cancellation_requested_at.is_some() {
        value["status"] = json!("cancelling");
    }
    value["revision"] = json!(timing.generation_revision);
    value["pending_rerun"] = json!(timing.pending_rerun);
    if let Some(time) = timing.enqueued_at {
        value["enqueued_at"] = json!(iso_time(time)?);
    }
    if let Some(time) = timing.finished_at {
        value["finished_at"] = json!(iso_time(time)?);
    }
    let (dispatched, finished): (i64, i64) = sqlx::query_as(
        "SELECT count(*),coalesce(sum(j.generation_revision<>c.child_revision
                   OR j.status IN ('succeeded','failed','superseded')),0)
         FROM recommendation_job_children c JOIN jobs j ON j.id=c.child_id
         WHERE c.parent_id=? AND c.parent_revision=?",
    )
    .bind(id)
    .bind(timing.generation_revision)
    .fetch_one(&mut **tx)
    .await?;
    if dispatched > 0 {
        value["progress"] = json!({"finished":finished,"dispatched":dispatched});
    }
    if value["status"] == "succeeded"
        && matches!(
            value["kind"].as_str(),
            Some("daily_mix" | "weekly_releases")
        )
    {
        // Link the actual result of this attempt, never whatever historical
        // mix happens to be the newest one in the client's local cache.
        let collection: Option<String> = sqlx::query_scalar(
            "SELECT r.id FROM jobs j JOIN recommendation_runs r
                ON (r.user_id,r.kind,r.slot,r.generation_revision)=(j.scope,j.kind,j.slot,j.generation_revision)
             WHERE j.id=? AND r.state IN ('ready','partial') AND r.published_at>=j.last_started_at
             ORDER BY r.published_at DESC,r.id DESC LIMIT 1",
        ).bind(id).fetch_optional(&mut **tx).await?;
        if let Some(collection) = collection {
            value["collection_id"] = json!(collection);
        }
    }
    Ok(value)
}

pub(super) async fn enqueue_manual(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    kind: JobKind,
    scope: &str,
    slot: &str,
    now: i64,
) -> Result<JobRow, AuthFailure> {
    let row = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO jobs (id,kind,scope,slot,status,scheduled_at,next_attempt_at,
                           generation_revision,manual_priority,enqueued_at)
         VALUES (?1,?2,?3,?4,'queued',?5,?5,
            1+coalesce((SELECT max(generation_revision) FROM recommendation_runs
                        WHERE user_id=?3 AND kind=?2 AND slot=?4),0),1,?5)
         ON CONFLICT(kind,scope,slot) DO UPDATE SET {update} RETURNING {cols}",
        update = manual_retry_set("excluded.scheduled_at"),
        cols = JOB_COLUMNS
    )))
    .bind(Uuid::new_v4().to_string())
    .bind(kind.as_str())
    .bind(scope)
    .bind(slot)
    .bind(now)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row)
}

// For recommendation jobs, an accepted manual request leaves live work alone.
// A pending rerun becomes the next revision in the same fenced commit.
pub(super) fn manual_retry_set(now: &str) -> String {
    let live = format!(
        "jobs.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_seeds','radio_recording','radio_artist','radio_snapshots')
         AND jobs.status='running' AND jobs.lease_until>{now}"
    );
    let set =
        |name, next: &str| format!("{name}=CASE WHEN {live} THEN jobs.{name} ELSE {next} END");
    let revision = "CASE WHEN jobs.kind='radio_snapshots' THEN jobs.generation_revision+1 ELSE
        max(jobs.generation_revision,1+coalesce((
        SELECT max(r.generation_revision) FROM recommendation_runs r
        WHERE r.user_id=jobs.scope AND r.kind=CASE
           WHEN jobs.kind IN ('radio_recording','radio_artist') THEN 'radio_seeds' ELSE jobs.kind END
        AND r.slot=CASE jobs.kind WHEN 'radio_recording' THEN jobs.slot||'/recording'
          WHEN 'radio_artist' THEN jobs.slot||'/artist' ELSE jobs.slot END),0)) END";
    [
        format!("pending_rerun=CASE WHEN {live} THEN 1 ELSE 0 END"),
        set("status", "'queued'"),
        set("cancellation_requested_at", "NULL"),
        set("fence", "jobs.fence+1"),
        set("attempt", "0"),
        set("generation_revision", revision),
        set("scheduled_at", now),
        set("next_attempt_at", now),
        set("enqueued_at", now),
        set("manual_priority", "1"),
        set("lease_until", "NULL"),
        set("error_code", "NULL"),
        set("finished_at", "NULL"),
        set(
            "details",
            "CASE WHEN jobs.kind='radio_snapshots' THEN NULL ELSE jobs.details END",
        ),
    ]
    .join(", ")
}
