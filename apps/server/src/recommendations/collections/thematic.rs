use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{PreparedRun, RunItem};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, THEMATIC_FAMILIAR_PCT, THEMATIC_MAX_OVERLAP,
    THEMATIC_OVERLAP_FACTOR, THEMATIC_PENALTY_DAYS, THEMATIC_PENALTY_FACTOR,
};
use crate::recommendations::pipeline;
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::Candidate;
use serde_json::json;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

pub(crate) async fn prepare_thematic(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
    template: &pipeline::Template,
    published: &HashMap<String, HashSet<String>>,
) -> Result<Option<PreparedRun>, AuthFailure> {
    let matching: Vec<Candidate> = pool
        .candidates
        .iter()
        .filter(|candidate| pipeline::matches(&template.predicate, candidate))
        .cloned()
        .collect();
    if matching.len() < template.min_candidates {
        return Ok(None);
    }
    // Only earlier snapshots of this theme receive the weekly penalty.
    // Other themes in the current slot are a separate diversity signal.
    let penalized: HashSet<String> = sqlx::query_scalar(
        "SELECT DISTINCT i.recording_id FROM recommendation_runs r
         JOIN recommendation_run_items i ON i.run_id = r.id
         WHERE r.user_id = ? AND r.kind = 'thematic' AND r.template_id = ?
           AND r.state IN ('ready', 'partial') AND r.published_at BETWEEN ? AND ?
           AND r.slot <> ?",
    )
    .bind(&account.user_id)
    .bind(&template.id)
    .bind(now.saturating_sub(THEMATIC_PENALTY_DAYS * pipeline::DAY_MS))
    .bind(now)
    .bind(slot)
    .fetch_all(&mut *transaction)
    .await?
    .into_iter()
    .collect();
    let reused: HashSet<&str> = published.values().flatten().map(String::as_str).collect();
    let mut scores = score_map(
        pool,
        &matching,
        &account.user_id,
        slot,
        now,
        pipeline::PersonalPolicy::Theme,
    );
    for candidate in &matching {
        if let Some(score) = scores.get_mut(&candidate.id) {
            *score =
                0.75 * *score + 0.25 * pipeline::template_match(&template.predicate, candidate);
            if penalized.contains(&candidate.id) {
                *score *= THEMATIC_PENALTY_FACTOR;
            }
            if reused.contains(candidate.id.as_str()) {
                *score *= THEMATIC_OVERLAP_FACTOR;
            }
        }
    }
    // Стартовая доля знакомых 10/90 (ADR-15): квота знакомых округляется, остаток
    // добирается новыми; пустой сегмент заполняется другим.
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) = matching
        .into_iter()
        .partition(|candidate| candidate.familiar);
    let known_quota = familiar_quota(template.size, THEMATIC_FAMILIAR_PCT);
    let mut known_picked = pipeline::diversify_after(
        known.clone(),
        &scores,
        known_quota,
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: PER_WORK,
        },
        &[],
    );
    let used: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let fresh_picked = pipeline::diversify_after(
        fresh
            .into_iter()
            .filter(|c| !used.contains(c.id.as_str()))
            .collect(),
        &scores,
        template.size - known_picked.len(),
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: PER_WORK,
        },
        &known_picked,
    );
    let missing = template.size - known_picked.len() - fresh_picked.len();
    if missing > 0 {
        let previous: Vec<_> = known_picked.iter().chain(&fresh_picked).cloned().collect();
        known_picked.extend(pipeline::diversify_after(
            known,
            &scores,
            missing,
            pipeline::Limits {
                artist: PER_ARTIST,
                release: PER_RELEASE,
                work: PER_WORK,
            },
            &previous,
        ));
    }
    let selected = interleave(known_picked, fresh_picked, 100 - THEMATIC_FAMILIAR_PCT);
    let selected_ids: HashSet<&str> = selected
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect();
    if selected.len() < template.min_candidates || too_similar(&selected_ids, published) {
        return Ok(None);
    }
    let state = if selected.len() >= template.size {
        "ready"
    } else {
        "partial"
    };
    let title_vars = json!({
        "title_key": template.title_key,
        "template_version": template.version,
        "familiar_count": selected.iter().filter(|candidate| candidate.familiar).count(),
        "new_count": selected.iter().filter(|candidate| !candidate.familiar).count(),
        "decade": template.predicate.decade.map(|decade| decade.to_string()).unwrap_or_default(),
    });
    Ok(Some(PreparedRun {
        kind: "thematic",
        slot: slot.into(),
        template_id: Some(template.id.clone()),
        title_vars: Some(title_vars),
        state,
        profile_version: pool.profile_version,
        policy: None,
        items: selected.iter().map(RunItem::from).collect(),
    }))
}

pub(super) async fn current_themes(
    transaction: &mut SqliteConnection,
    owner: &str,
    slot: &str,
) -> Result<HashMap<String, HashSet<String>>, AuthFailure> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT r.id, i.recording_id FROM recommendation_current_runs r
         JOIN recommendation_run_items i ON i.run_id = r.id
         WHERE r.user_id = ? AND r.kind = 'thematic' AND r.slot = ?
           AND r.state IN ('ready', 'partial')",
    )
    .bind(owner)
    .bind(slot)
    .fetch_all(transaction)
    .await?;
    let mut result: HashMap<String, HashSet<String>> = HashMap::new();
    for (run, id) in rows {
        result.entry(run).or_default().insert(id);
    }
    Ok(result)
}

fn too_similar(selected: &HashSet<&str>, published: &HashMap<String, HashSet<String>>) -> bool {
    published.values().any(|other| {
        let common = selected.iter().filter(|id| other.contains(**id)).count();
        let size = selected.len().max(other.len());
        size > 0 && common as f64 / size as f64 >= THEMATIC_MAX_OVERLAP
    })
}
