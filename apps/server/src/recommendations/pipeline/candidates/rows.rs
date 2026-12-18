//! Assemble playable entries from already bounded candidate IDs.
use super::{AuthFailure, Candidate, HashMap, HashSet, ScoringSource, SqliteConnection};

const CHUNK: usize = 400;

// Строка загрузки записи: id, work_id, список исполнителей, релиз, дата.
type RecordingRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    bool,
    bool,
    bool,
    bool,
    bool,
);

pub(super) async fn load_candidates(
    database: &mut SqliteConnection,
    user: &str,
    unique: &[String],
    allow_coarse_date: bool,
    disliked: &HashSet<String>,
    available: &HashSet<String>,
    familiar: &HashSet<String>,
) -> Result<Vec<Candidate>, AuthFailure> {
    let mut candidates = Vec::new();
    for chunk in unique.chunks(CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let mut query = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT r.id, r.work_id,
                    (SELECT group_concat(c.artist_id ORDER BY c.position) FROM recommendation_credits c
                      WHERE c.recording_id = r.id AND c.role = 'credited') AS artists,
                    (SELECT t.release_id FROM release_tracks t
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_id,
                    (SELECT rel.group_id FROM release_tracks t JOIN releases rel ON rel.id = t.release_id
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_group_id,
                    (SELECT g.first_date FROM release_tracks t2
                      JOIN releases rel2 ON rel2.id = t2.release_id
                      JOIN release_groups g ON g.id = rel2.group_id
                      WHERE t2.recording_id = r.id AND g.first_date IS NOT NULL
                        AND (g.date_precision = 'day' OR (? AND g.date_precision IN ('year','month')))
                      ORDER BY g.first_date LIMIT 1) AS first_date,
                    EXISTS(SELECT 1 FROM recording_sources s WHERE s.recording_id = r.id),
                    EXISTS(SELECT 1 FROM audio_assets a
                      JOIN storage_audio_objects ao ON ao.asset_id = a.id
                      JOIN storage_objects o ON o.node_id = ao.node_id AND o.object_key = ao.object_key
                      WHERE a.recording_id = r.id AND a.verification_state = 'verified' AND o.status = 'ready'),
                    EXISTS(SELECT 1 FROM likes l WHERE l.user_id = ? AND l.entity_id = r.id AND l.active = 1),
                    EXISTS(SELECT 1 FROM playback_attempts p
                        WHERE p.user_id = ? AND p.recording_id = r.id AND p.qualified = 1 AND p.terminal IS NOT 'skip'),
                    (coalesce(r.duration_ms, 0) BETWEEN 1 AND 1205000 AND r.version_kind IN ('master', 'unknown'))
             FROM recordings r
             WHERE r.merged_to IS NULL AND r.id IN ({placeholders})"
        )));
        query = query.bind(allow_coarse_date).bind(user).bind(user);
        for id in chunk {
            query = query.bind(id);
        }
        let rows: Vec<RecordingRow> = query.fetch_all(&mut *database).await?;

        for (
            id,
            work_id,
            artists,
            release_id,
            release_group_id,
            first_date,
            known_source,
            shared_copy,
            liked,
            listened,
            searchable,
        ) in rows
        {
            let artists: Vec<String> = artists
                .map(|list| list.split(',').map(str::to_owned).collect())
                .unwrap_or_default();
            if artists.iter().any(|artist| disliked.contains(artist)) {
                continue;
            }
            // Credited metadata supports a lazy lookup by title and artist at playback.
            if !available.contains(&id)
                && !known_source
                && !shared_copy
                && (!searchable || artists.is_empty())
            {
                continue;
            }
            candidates.push(Candidate {
                familiar: familiar.contains(&id) || liked || listened,
                liked,
                downloaded: available.contains(&id),
                work_id: work_id.unwrap_or_else(|| id.clone()),
                lead_artist: artists.first().cloned(),
                artists,
                id,
                release_id,
                release_group_id,
                first_date,
                source_quality: if shared_copy {
                    1.0
                } else if known_source {
                    0.9
                } else {
                    0.5
                },
                tags: HashMap::new(),
                recording_tags: HashSet::new(),
                embedding_cosine: None,
                embedding_version: None,
                scoring_source: ScoringSource::Metadata,
                embedding_vector: None,
            });
        }
    }

    Ok(candidates)
}
