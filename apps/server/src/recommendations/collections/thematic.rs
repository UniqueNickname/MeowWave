use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{insert_run, RunItem};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, THEMATIC_FAMILIAR_PCT, THEMATIC_PENALTY_DAYS,
    THEMATIC_PENALTY_FACTOR,
};
use crate::recommendations::pipeline;
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::Candidate;
use serde_json::json;
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(crate) async fn publish_thematic(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
    template: &pipeline::Template,
) -> Result<bool, AuthFailure> {
    let matching: Vec<Candidate> = pool
        .candidates
        .iter()
        .filter(|candidate| pipeline::matches(&template.predicate, candidate))
        .cloned()
        .collect();
    if matching.len() < template.min_candidates {
        return Ok(false);
    }
    // Мягкий штраф прошлой недели (THEMATIC_PLAYLISTS.md): записи, выданные темой
    // за последние семь суток, получают долю базового score. Штраф не исключает
    // кандидатов и не зависит от размера пула — публикацию по-прежнему ограничивает
    // только min_candidates.
    let penalized = pipeline::recent_issuances(
        transaction,
        &account.user_id,
        "thematic",
        THEMATIC_PENALTY_DAYS,
        now,
    )
    .await?;
    let mut scores = score_map(pool, &matching, &account.user_id, slot, now);
    for candidate in &matching {
        if let Some(score) = scores.get_mut(&candidate.id) {
            *score =
                0.75 * *score + 0.25 * pipeline::template_match(&template.predicate, candidate);
        }
    }
    if !penalized.is_empty() {
        for (id, score) in &mut scores {
            if penalized.contains(id) {
                *score *= THEMATIC_PENALTY_FACTOR;
            }
        }
    }
    // Стартовая доля знакомых 10/90 (ADR-15): квота знакомых округляется, остаток
    // добирается новыми; пустой сегмент заполняется другим.
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) = matching
        .into_iter()
        .partition(|candidate| candidate.familiar);
    let known_quota = familiar_quota(template.size, THEMATIC_FAMILIAR_PCT);
    let known_picked = pipeline::diversify_after(
        known,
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
    let selected = interleave(known_picked, fresh_picked, 100 - THEMATIC_FAMILIAR_PCT);
    if selected.len() < template.min_candidates {
        return Ok(false);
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
    insert_run(
        transaction,
        account,
        pool,
        "thematic",
        slot,
        Some(&template.id),
        Some(title_vars),
        state,
        &selected.iter().map(RunItem::from).collect::<Vec<_>>(),
        now,
    )
    .await?;
    Ok(true)
}
