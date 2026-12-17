use super::preview::{applied_snapshot, expire, preview_row};
use super::*;

pub(super) async fn confirm(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<ConfirmInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    input.playlist.validate()?;
    if input.resolutions.len() > MAX_ITEMS || input.skip.len() > MAX_ITEMS {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let preview_id = id.to_string();

    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM import_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let result: Value = serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, result));
    }

    let row = preview_row(&mut transaction, &account.user_id, &preview_id)
        .await?
        .ok_or(AuthFailure::ImportPreviewNotFound)?;
    if row.state == "applied" {
        return Err(AuthFailure::ImportAlreadyApplied);
    }
    if row.state == "expired" || row.expires_at <= now_ms().ok_or(AuthFailure::Unavailable)? {
        expire(&mut transaction, &preview_id).await?;
        return Err(AuthFailure::ImportPreviewExpired);
    }
    if applied_snapshot(
        &mut transaction,
        &account.user_id,
        &row.source,
        &row.checksum,
        &preview_id,
    )
    .await?
    .is_some()
    {
        return Err(AuthFailure::ImportAlreadyApplied);
    }

    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT position, line_id, state, payload, recording_id, provider_ref, already_imported,
                duplicate_of, candidates
         FROM import_preview_items WHERE preview_id = ? ORDER BY position",
    )
    .bind(&preview_id)
    .fetch_all(&mut *transaction)
    .await?;
    let skip: BTreeSet<&str> = input.skip.iter().map(String::as_str).collect();
    if !input.skip.iter().all(|line_id| {
        items
            .iter()
            .any(|item| &item.line_id == line_id && item.state != "duplicate")
    }) {
        return Err(AuthFailure::Validation);
    }
    let mut chosen: BTreeMap<&str, Uuid> = BTreeMap::new();
    for resolution in &input.resolutions {
        let known = items
            .iter()
            .any(|item| item.line_id == resolution.line_id && item.state != "duplicate");
        if !known
            || chosen
                .insert(resolution.line_id.as_str(), resolution.recording_id)
                .is_some()
        {
            return Err(AuthFailure::Validation);
        }
    }
    let counts: Counts = serde_json::from_str(&row.counts).map_err(|_| AuthFailure::Unavailable)?;
    let mut planned: Vec<(String, String, Option<String>)> = Vec::new();
    let mut skipped = Vec::new();
    let mut unresolved = Vec::new();
    for item in items {
        if item.state == "duplicate" {
            continue;
        }
        if skip.contains(item.line_id.as_str()) {
            skipped.push(item.line_id);
            continue;
        }
        let selected = match chosen.get(item.line_id.as_str()).copied() {
            Some(recording_id) => recording_id.to_string(),
            None => match item.recording_id {
                Some(recording_id) => recording_id,
                None => {
                    unresolved.push(item.line_id);
                    continue;
                }
            },
        };
        let Some(track) = resolve_track(&mut transaction, &selected).await? else {
            return Err(AuthFailure::TrackNotFound);
        };
        planned.push((item.line_id, track.id.to_string(), item.provider_ref));
    }

    let (mut playlist, _) = apply_create(&mut transaction, &account, &request_id, input.playlist)
        .await
        .map_err(|error| match error {
            AuthFailure::SyncConflict => AuthFailure::Conflict,
            error => error,
        })?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut imported = Vec::with_capacity(planned.len());
    for (index, (line_id, recording_id, provider_ref)) in planned.iter().enumerate() {
        let position = i64::try_from(index).map_err(|_| AuthFailure::Unavailable)?;
        let order_key = ORDER_GAP
            .checked_mul(position.checked_add(1).ok_or(AuthFailure::Unavailable)?)
            .ok_or(AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO playlist_items (id, user_id, playlist_id, recording_id, order_key)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&account.user_id)
        .bind(&playlist.id)
        .bind(recording_id)
        .bind(order_key)
        .execute(&mut *transaction)
        .await?;
        if let Some(reference) = provider_ref.as_deref() {
            link(
                &mut transaction,
                &account.user_id,
                &row.source,
                reference,
                recording_id,
                &preview_id,
                now,
            )
            .await?;
        }
        imported.push(ImportedLine {
            line_id: line_id.clone(),
            recording_id: recording_id.clone(),
            position,
        });
    }

    if !planned.is_empty() {
        sqlx::query("UPDATE playlists SET revision = revision + 1 WHERE user_id = ? AND id = ?")
            .bind(&account.user_id)
            .bind(&playlist.id)
            .execute(&mut *transaction)
            .await?;
        playlist = get_playlist(&mut transaction, &account.user_id, &playlist.id)
            .await?
            .ok_or(AuthFailure::Unavailable)?;
        publish(&mut transaction, &account.user_id, &playlist).await?;
    }

    let result = ConfirmResult {
        preview_id: preview_id.clone(),
        playlist,
        counts,
        imported,
        skipped,
        unresolved,
    };
    let body = serde_json::to_string(&result).map_err(|_| AuthFailure::Unavailable)?;
    let updated = sqlx::query(
        "UPDATE import_previews SET state = 'applied', applied_at = ?, playlist_id = ?, result = ?
         WHERE id = ? AND state = 'open'",
    )
    .bind(now)
    .bind(&result.playlist.id)
    .bind(&body)
    .bind(&preview_id)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AuthFailure::ImportPreviewExpired);
    }
    sqlx::query(
        "INSERT INTO import_receipts (user_id, device_id, request_id, preview_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .bind(&preview_id)
    .bind(digest.as_slice())
    .bind(&body)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, result))
}

async fn link(
    database: &mut SqliteConnection,
    user_id: &str,
    source: &str,
    provider_ref: &str,
    recording_id: &str,
    preview_id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let normalized = crate::catalog::external_ids::canonical_spotify(provider_ref);
    let (source, provider_ref) = normalized
        .as_deref()
        .map_or((source, provider_ref), |id| ("spotify", id));
    sqlx::query(
        "INSERT INTO import_links
         (user_id, source, provider_ref, recording_id, first_preview_id, last_preview_id,
          first_seen_at, last_seen_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, source, provider_ref) DO UPDATE SET
             recording_id = excluded.recording_id,
             last_preview_id = excluded.last_preview_id,
             last_seen_at = excluded.last_seen_at",
    )
    .bind(user_id)
    .bind(source)
    .bind(provider_ref)
    .bind(recording_id)
    .bind(preview_id)
    .bind(preview_id)
    .bind(now)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

async fn publish(
    database: &mut SqliteConnection,
    owner: &str,
    playlist: &Playlist,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_string(playlist).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?, 'personal', 'playlist', ?, ?, ?, 'upsert', ?)",
    )
    .bind(owner)
    .bind(&playlist.id)
    .bind(playlist.revision)
    .bind(body)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}
