//! Append analyzed collection lines, or retry missing lines, in the existing playlist.
//! Refuse to overwrite edits made to that playlist after import.
use super::*;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RetryInput {
    resolutions: Vec<Resolution>,
}

pub(super) async fn apply(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<RetryInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.resolutions.is_empty() || input.resolutions.len() > MAX_ITEMS {
        return Err(AuthFailure::Validation);
    }
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let preview_id = id.to_string();
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut tx = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *tx, &headers).await?;
    let receipt: Option<(Vec<u8>, String, String)> = sqlx::query_as(
        "SELECT digest,response,preview_id FROM import_receipts WHERE user_id=? AND device_id=? AND request_id=?",
    ).bind(&account.user_id).bind(&account.device_id).bind(&request_id).fetch_optional(&mut *tx).await?;
    if let Some((saved, body, receipt_preview)) = receipt {
        if saved != digest.as_slice() || receipt_preview != preview_id {
            return Err(AuthFailure::Conflict);
        }
        let reply: Value = serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        tx.commit().await?;
        return Ok(response(StatusCode::OK, reply));
    }
    let (saved, source): (String, String) = sqlx::query_as(
        "SELECT result,source FROM import_previews WHERE id=? AND user_id=? AND source IN ('yandex','csv','json','m3u','m3u8') AND state='applied'",
    ).bind(&preview_id).bind(&account.user_id).fetch_optional(&mut *tx).await?
        .ok_or(AuthFailure::ImportPreviewNotFound)?;
    let mut result: ConfirmResult =
        serde_json::from_str(&saved).map_err(|_| AuthFailure::Unavailable)?;
    let playlist = get_playlist(&mut tx, &account.user_id, &result.playlist.id)
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;
    let existing: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT id,recording_id,order_key FROM playlist_items WHERE user_id=? AND playlist_id=?
         AND deleted_at IS NULL ORDER BY order_key",
    )
    .bind(&account.user_id)
    .bind(&playlist.id)
    .fetch_all(&mut *tx)
    .await?;
    // A newer revision alone is not a content conflict (e.g. the user
    // renamed the playlist). Verify the actual ordered recordings instead;
    // never undo a removal, insertion or reorder by the user.
    if existing.len() != result.imported.len() {
        return Err(AuthFailure::SyncConflict);
    }
    for ((_, recording, order), item) in existing.iter().zip(&result.imported) {
        if *order <= 0 {
            return Err(AuthFailure::SyncConflict);
        }
        if recording != &item.recording_id {
            // Canonical metadata merges can change the visible recording ID
            // without changing the song in the playlist.
            let current = resolve_track(&mut tx, recording).await?;
            let previous = resolve_track(&mut tx, &item.recording_id).await?;
            if !current.zip(previous).is_some_and(|(a, b)| a.id == b.id) {
                return Err(AuthFailure::SyncConflict);
            }
        }
    }
    let rows: Vec<(String,i64,Option<String>)> = sqlx::query_as(
        "SELECT line_id,position,provider_ref FROM import_preview_items WHERE preview_id=? AND state<>'duplicate'",
    ).bind(&preview_id).fetch_all(&mut *tx).await?;
    let positions: BTreeMap<_, _> = rows
        .iter()
        .map(|(line, position, provider)| (line.as_str(), (*position, provider.as_deref())))
        .collect();
    let mut seen = BTreeSet::new();
    let mut added = Vec::new();
    for resolution in input.resolutions {
        if !seen.insert(resolution.line_id.clone()) {
            return Err(AuthFailure::Validation);
        }
        let &(position, reference) = positions
            .get(resolution.line_id.as_str())
            .ok_or(AuthFailure::Validation)?;
        let track = resolve_track(&mut tx, &resolution.recording_id.to_string())
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        // The same already-imported line and canonical recording is a no-op
        // even with a fresh operation ID. Never replace an existing recording.
        if let Some(previous) = result
            .imported
            .iter()
            .find(|line| line.line_id == resolution.line_id)
        {
            let previous = resolve_track(&mut tx, &previous.recording_id).await?;
            if !previous.is_some_and(|item| item.id == track.id) {
                return Err(AuthFailure::SyncConflict);
            }
            continue;
        }
        if !result.skipped.contains(&resolution.line_id)
            && !result.unresolved.contains(&resolution.line_id)
        {
            return Err(AuthFailure::Validation);
        }
        added.push((
            resolution.line_id,
            track.id.to_string(),
            position,
            reference.map(str::to_owned),
        ));
    }
    if added.is_empty() {
        result.playlist = playlist;
        persist_result(
            &mut tx,
            &account.user_id,
            &account.device_id,
            &request_id,
            &preview_id,
            digest.as_slice(),
            &result,
        )
        .await?;
        tx.commit().await?;
        return Ok(response(StatusCode::OK, result));
    }
    // Sequential imports append in O(new rows) writes. Only an out-of-order
    // retry needs to move existing keys out of the positive range first.
    let last_position = result
        .imported
        .last()
        .and_then(|line| positions.get(line.line_id.as_str()))
        .map(|(position, _)| *position);
    let append_only = existing
        .iter()
        .enumerate()
        .all(|(i, (_, _, key))| *key == ORDER_GAP * (i as i64 + 1))
        && added
            .iter()
            .all(|(_, _, position, _)| last_position.is_none_or(|last| *position > last));
    let mut planned = Vec::new();
    for (i, ((id, recording, _), line)) in
        existing.into_iter().zip(result.imported.iter()).enumerate()
    {
        let &(position, _) = positions
            .get(line.line_id.as_str())
            .ok_or(AuthFailure::Unavailable)?;
        if !append_only {
            sqlx::query("UPDATE playlist_items SET order_key=? WHERE id=?")
                .bind(-1 - i64::try_from(i).map_err(|_| AuthFailure::Unavailable)?)
                .bind(&id)
                .execute(&mut *tx)
                .await?;
        }
        planned.push((position, line.line_id.clone(), recording, Some(id), None));
    }
    planned.extend(
        added
            .into_iter()
            .map(|(line, recording, position, reference)| {
                (position, line, recording, None, reference)
            }),
    );
    planned.sort_by_key(|row| row.0);
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    result.imported.clear();
    for (i, (_, line, recording, id, reference)) in planned.into_iter().enumerate() {
        let position = i64::try_from(i).map_err(|_| AuthFailure::Unavailable)?;
        let order_key = ORDER_GAP * (position + 1);
        if let Some(id) = id {
            if !append_only {
                sqlx::query("UPDATE playlist_items SET order_key=? WHERE id=?")
                    .bind(order_key)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
        } else {
            sqlx::query("INSERT INTO playlist_items(id,user_id,playlist_id,recording_id,order_key) VALUES(?,?,?,?,?)")
                .bind(Uuid::new_v4().to_string()).bind(&account.user_id).bind(&playlist.id).bind(&recording).bind(order_key)
                .execute(&mut *tx).await?;
            if let Some(reference) = reference {
                confirm::link(
                    &mut tx,
                    &account.user_id,
                    &source,
                    &reference,
                    &recording,
                    &preview_id,
                    now,
                )
                .await?;
            }
        }
        result.imported.push(ImportedLine {
            line_id: line,
            recording_id: recording,
            position,
        });
    }
    result.skipped.retain(|line| !seen.contains(line));
    result.unresolved.retain(|line| !seen.contains(line));
    sqlx::query("UPDATE playlists SET revision=revision+1 WHERE id=? AND user_id=?")
        .bind(&playlist.id)
        .bind(&account.user_id)
        .execute(&mut *tx)
        .await?;
    result.playlist = get_playlist(&mut tx, &account.user_id, &playlist.id)
        .await?
        .ok_or(AuthFailure::Unavailable)?;
    confirm::publish(&mut tx, &account.user_id, &result.playlist).await?;
    persist_result(
        &mut tx,
        &account.user_id,
        &account.device_id,
        &request_id,
        &preview_id,
        digest.as_slice(),
        &result,
    )
    .await?;
    tx.commit().await?;
    Ok(response(StatusCode::OK, result))
}

async fn persist_result(
    database: &mut SqliteConnection,
    user: &str,
    device: &str,
    request: &str,
    preview: &str,
    digest: &[u8],
    result: &ConfirmResult,
) -> Result<(), AuthFailure> {
    let body = serde_json::to_string(result).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query("UPDATE import_previews SET result=? WHERE id=? AND user_id=?")
        .bind(&body)
        .bind(preview)
        .bind(user)
        .execute(&mut *database)
        .await?;
    sqlx::query("INSERT INTO import_receipts(user_id,device_id,request_id,preview_id,digest,response) VALUES(?,?,?,?,?,?)")
        .bind(user).bind(device).bind(request).bind(preview)
        .bind(digest).bind(body).execute(&mut *database).await?;
    Ok(())
}
