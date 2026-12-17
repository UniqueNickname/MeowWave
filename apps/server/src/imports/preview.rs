use super::*;

pub(super) async fn create_preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    input: Result<Json<PreviewInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(mut input) = input.map_err(|_| AuthFailure::Validation)?;
    let source = ImportSource::parse(&input.source).ok_or(AuthFailure::Validation)?;
    if input.items.is_empty()
        || input.items.len() > MAX_ITEMS
        || !input.items.iter().all(ImportItem::is_valid)
    {
        return Err(AuthFailure::Validation);
    }
    let mut line_ids = BTreeSet::new();
    if !input
        .items
        .iter()
        .all(|item| line_ids.insert(&item.line_id))
    {
        return Err(AuthFailure::Validation);
    }
    for item in &mut input.items {
        external_ids::normalize(item);
    }
    let checksum = hex_digest(
        &serde_json::to_vec(&StoredSnapshot {
            source: source.as_str(),
            items: &input.items,
        })
        .map_err(|_| AuthFailure::Unavailable)?,
    );

    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let preview_id = Uuid::new_v4().to_string();
    let expires_at = now
        .checked_add(PREVIEW_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;

    let mut planned_rows = Vec::with_capacity(input.items.len());
    let mut counts = Counts::default();
    let mut first_position: BTreeMap<String, i64> = BTreeMap::new();
    for (position, item) in (0_i64..).zip(&input.items) {
        let outcome = analyze(
            &mut transaction,
            &account.user_id,
            source,
            position,
            item,
            &mut first_position,
        )
        .await?;
        counts.add(&outcome);
        planned_rows.push((position, item, outcome));
    }

    let counts_json = serde_json::to_string(&counts).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO import_previews
         (id, user_id, source, checksum, state, counts, created_at, expires_at)
         VALUES (?, ?, ?, ?, 'open', ?, ?, ?)",
    )
    .bind(&preview_id)
    .bind(&account.user_id)
    .bind(source.as_str())
    .bind(&checksum)
    .bind(&counts_json)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *transaction)
    .await?;
    for (position, item, outcome) in planned_rows {
        let payload = serde_json::to_value(item).map_err(|_| AuthFailure::Unavailable)?;
        let candidates =
            serde_json::to_value(&outcome.candidates).map_err(|_| AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO import_preview_items
             (preview_id, position, line_id, payload, state, recording_id, provider_ref,
              already_imported, duplicate_of, candidates)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&preview_id)
        .bind(position)
        .bind(&item.line_id)
        .bind(payload.to_string())
        .bind(outcome.state.as_str())
        .bind(&outcome.recording_id)
        .bind(&item.provider_ref)
        .bind(i64::from(outcome.already_imported))
        .bind(outcome.duplicate_of)
        .bind(candidates.to_string())
        .execute(&mut *transaction)
        .await?;
    }
    let previously_applied = applied_snapshot(
        &mut transaction,
        &account.user_id,
        source.as_str(),
        &checksum,
        &preview_id,
    )
    .await?;
    let preview = render_preview(&mut transaction, &preview_id).await?;
    transaction.commit().await?;
    Ok(response(
        StatusCode::CREATED,
        json!({ "preview": preview, "previously_applied": previously_applied }),
    ))
}

/// Нормализованное содержимое снимка для контрольной суммы повторного импорта.
#[derive(Serialize)]
struct StoredSnapshot<'a> {
    source: &'static str,
    items: &'a [ImportItem],
}

async fn analyze(
    database: &mut SqliteConnection,
    user_id: &str,
    source: ImportSource,
    position: i64,
    item: &ImportItem,
    first_position: &mut BTreeMap<String, i64>,
) -> Result<MatchOutcome, AuthFailure> {
    let key = fingerprint(source.as_str(), item);
    if let Some(previous) = key
        .as_ref()
        .and_then(|key| first_position.get(key).copied())
    {
        return Ok(MatchOutcome {
            state: ItemState::Duplicate,
            duplicate_of: Some(previous),
            ..MatchOutcome::default()
        });
    }
    let outcome = linked_or_matched(database, user_id, source, item).await?;
    if let Some(key) = key {
        first_position.insert(key, position);
    }
    Ok(outcome)
}

async fn linked_or_matched(
    database: &mut SqliteConnection,
    user_id: &str,
    source: ImportSource,
    item: &ImportItem,
) -> Result<MatchOutcome, AuthFailure> {
    if let Some(outcome) = external_ids::match_spotify(database, user_id, item).await? {
        return Ok(outcome);
    }
    if let Some(reference) = item.provider_ref.as_deref() {
        let linked: Option<String> = sqlx::query_scalar(
            "SELECT recording_id FROM import_links
             WHERE user_id = ? AND source = ? AND provider_ref = ?",
        )
        .bind(user_id)
        .bind(source.as_str())
        .bind(reference)
        .fetch_optional(&mut *database)
        .await?;
        if let Some(recording_id) = linked {
            if let Some(track) = resolve_track(database, &recording_id).await? {
                return Ok(MatchOutcome {
                    state: ItemState::Exact,
                    recording_id: Some(track.id.to_string()),
                    already_imported: true,
                    ..MatchOutcome::default()
                });
            }
        }
    }
    match_item(database, item).await
}

pub(super) async fn applied_snapshot(
    database: &mut SqliteConnection,
    user_id: &str,
    source: &str,
    checksum: &str,
    current: &str,
) -> Result<Option<PreviouslyApplied>, AuthFailure> {
    let applied: Option<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, playlist_id, applied_at FROM import_previews
         WHERE user_id = ? AND source = ? AND checksum = ? AND state = 'applied' AND id <> ?
         ORDER BY applied_at DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(source)
    .bind(checksum)
    .bind(current)
    .fetch_optional(database)
    .await?;
    let Some((preview_id, Some(playlist_id), Some(applied_at))) = applied else {
        return Ok(None);
    };
    Ok(Some(PreviouslyApplied {
        preview_id,
        playlist_id,
        applied_at: iso_time(applied_at)?,
    }))
}

pub(super) async fn preview_row(
    database: &mut SqliteConnection,
    user_id: &str,
    preview_id: &str,
) -> Result<Option<PreviewRow>, AuthFailure> {
    Ok(sqlx::query_as::<_, PreviewRow>(
        "SELECT id, source, checksum, state, counts, created_at, expires_at, applied_at, playlist_id
         FROM import_previews WHERE user_id = ? AND id = ?",
    )
    .bind(user_id)
    .bind(preview_id)
    .fetch_optional(database)
    .await?)
}

async fn render_preview(
    database: &mut SqliteConnection,
    preview_id: &str,
) -> Result<Preview, AuthFailure> {
    let row: PreviewRow = sqlx::query_as(
        "SELECT id, source, checksum, state, counts, created_at, expires_at, applied_at, playlist_id
         FROM import_previews WHERE id = ?",
    )
    .bind(preview_id)
    .fetch_one(&mut *database)
    .await?;
    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT position, line_id, state, payload, recording_id, provider_ref, already_imported,
                duplicate_of, candidates
         FROM import_preview_items WHERE preview_id = ? ORDER BY position",
    )
    .bind(preview_id)
    .fetch_all(&mut *database)
    .await?;
    let counts = serde_json::from_str(&row.counts).map_err(|_| AuthFailure::Unavailable)?;
    let mut preview_items = Vec::with_capacity(items.len());
    for item in items {
        let payload = serde_json::from_str(&item.payload).map_err(|_| AuthFailure::Unavailable)?;
        let recording = match &item.recording_id {
            Some(recording_id) => resolve_track(database, recording_id).await?,
            None => None,
        };
        let ids: Vec<String> =
            serde_json::from_str(&item.candidates).map_err(|_| AuthFailure::Unavailable)?;
        let mut candidates = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(track) = resolve_track(database, &id).await? {
                candidates.push(track);
            }
        }
        preview_items.push(PreviewItem {
            position: item.position,
            line_id: item.line_id,
            state: ItemState::parse(&item.state).ok_or(AuthFailure::Unavailable)?,
            payload,
            recording,
            candidates,
            duplicate_of: item.duplicate_of,
            already_imported: item.already_imported,
        });
    }
    Ok(Preview {
        id: row.id,
        source: row.source,
        checksum: row.checksum,
        state: row.state,
        counts,
        created_at: iso_time(row.created_at)?,
        expires_at: iso_time(row.expires_at)?,
        applied_at: row.applied_at.map(iso_time).transpose()?,
        playlist_id: row.playlist_id,
        items: preview_items,
    })
}

pub(super) async fn read_preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let preview_id = id.to_string();
    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let row = preview_row(&mut transaction, &account.user_id, &preview_id)
        .await?
        .ok_or(AuthFailure::ImportPreviewNotFound)?;
    if row.state == "open" && row.expires_at <= now_ms().ok_or(AuthFailure::Unavailable)? {
        expire(&mut transaction, &preview_id).await?;
    }
    let preview = render_preview(&mut transaction, &preview_id).await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, preview))
}

pub(super) async fn expire(
    database: &mut SqliteConnection,
    preview_id: &str,
) -> Result<(), AuthFailure> {
    sqlx::query("UPDATE import_previews SET state = 'expired' WHERE id = ? AND state = 'open'")
        .bind(preview_id)
        .execute(database)
        .await?;
    Ok(())
}
