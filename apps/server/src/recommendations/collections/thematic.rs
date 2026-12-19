use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{PreparedRun, RunItem};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, THEMATIC_FAMILIAR_PCT, THEMATIC_MAX_OVERLAP, THEMATIC_OVERLAP_FACTOR,
    THEMATIC_PENALTY_DAYS, THEMATIC_PENALTY_FACTOR,
};
use crate::recommendations::pipeline;
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::Candidate;
use meowwave_native_music::catalog_snapshot::signals::AudioFeatures;
use serde_json::json;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

pub(super) struct ThemeInput {
    pub(super) template: pipeline::Template,
    pub(super) matching: Vec<Candidate>,
    pub(super) tagged: usize,
    pub(super) unknown: usize,
}

impl ThemeInput {
    pub(super) fn collect(
        template: pipeline::Template,
        pool: &pipeline::Pool,
        measured: &HashMap<String, AudioFeatures>,
    ) -> Self {
        let mut matching = Vec::new();
        let mut tagged = 0;
        let mut unknown = 0;
        for candidate in &pool.candidates {
            match pipeline::assess(&template.predicate, candidate, measured.get(&candidate.id)) {
                pipeline::ThemeMatch::Tagged => {
                    tagged += 1;
                    matching.push(candidate.clone());
                }
                pipeline::ThemeMatch::Measured => matching.push(candidate.clone()),
                pipeline::ThemeMatch::Missing => unknown += 1,
                pipeline::ThemeMatch::Rejected => {}
            }
        }
        Self {
            template,
            matching,
            tagged,
            unknown,
        }
    }

    pub(super) fn report(&self, selected: usize, reason: &'static str) {
        if std::env::var("MEOWWAVE_THEMATIC_DIAGNOSTICS").as_deref() == Ok("1") {
            eprintln!(
                "MeowWave thematic: template={} matched={} measured={} eligible={} unknown={} selected={} reason={}",
                self.template.id, self.tagged, self.matching.len() - self.tagged,
                self.matching.len(), self.unknown, selected, reason
            );
        }
    }
}

pub(super) enum ThemeOutcome {
    Published(Box<PreparedRun>),
    InsufficientAfterDiversity,
    Overlap,
}

pub(crate) async fn prepare_thematic(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
    input: &ThemeInput,
    published: &HashMap<String, HashSet<String>>,
) -> Result<ThemeOutcome, AuthFailure> {
    let template = &input.template;
    let matching = &input.matching;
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
    let (tuning_revision, tuning) = crate::recommendations::tuning::read(transaction).await?;
    let reused: HashSet<&str> = published.values().flatten().map(String::as_str).collect();
    let mut scores = score_map(
        pool,
        matching,
        &account.user_id,
        slot,
        now,
        pipeline::PersonalPolicy::Theme(tuning.thematic),
    );
    let mut references: Vec<_> = matching
        .iter()
        .filter(|c| {
            c.familiar
                && c.embedding_vector.is_some()
                && matches!(
                    pipeline::assess(&template.predicate, c, None),
                    pipeline::ThemeMatch::Tagged
                )
        })
        .collect();
    references.sort_by(|a, b| {
        pipeline::score_cmp(&scores[&a.id], &scores[&b.id]).then_with(|| a.id.cmp(&b.id))
    });
    let mut artists = HashSet::new();
    references.retain(|c| {
        c.lead_artist
            .as_deref()
            .is_some_and(|artist| artists.insert(artist))
    });
    references.truncate(4);
    for candidate in matching {
        if let Some(score) = scores.get_mut(&candidate.id) {
            *score =
                0.75 * *score + 0.25 * pipeline::template_match(&template.predicate, candidate);
            // Acoustic continuity only ranks candidates already eligible
            // by independent evidence, using distinct, familiar theme anchors.
            let support = references
                .iter()
                .filter(|anchor| {
                    candidate.id != anchor.id
                        && candidate.lead_artist != anchor.lead_artist
                        && candidate.embedding_vector.is_some()
                        && candidate.embedding_version == anchor.embedding_version
                        && candidate.embedding_version.is_some()
                        && pipeline::Pool::similarity(candidate, anchor) >= 0.72
                })
                .count();
            if support >= 2 {
                *score += 0.06;
            }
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
        .iter()
        .cloned()
        .partition(|candidate| candidate.familiar);
    let (_, overrides) = crate::recommendations::settings::read(transaction).await?;
    let familiar_pct = overrides.map_or(THEMATIC_FAMILIAR_PCT, |p| {
        usize::from(p.thematic_familiar_pct)
    });
    let known_quota = familiar_quota(template.size, familiar_pct);
    let mut known_picked = pipeline::diversify_after(
        known.clone(),
        &scores,
        known_quota,
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: 1,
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
            work: 1,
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
                work: 1,
            },
            &previous,
        ));
    }
    let selected = interleave(known_picked, fresh_picked, 100 - familiar_pct);
    let selected_ids: HashSet<&str> = selected
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect();
    if selected.len() < template.min_candidates {
        input.report(selected.len(), "insufficient_after_diversity");
        return Ok(ThemeOutcome::InsufficientAfterDiversity);
    }
    if too_similar(&selected_ids, published) {
        input.report(selected.len(), "overlap");
        return Ok(ThemeOutcome::Overlap);
    }
    input.report(selected.len(), "published");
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
    Ok(ThemeOutcome::Published(Box::new(PreparedRun {
        series_id: None,
        kind: "thematic",
        slot: slot.into(),
        template_id: Some(template.id.clone()),
        title_vars: Some(title_vars),
        state,
        profile_version: pool.profile_version,
        policy: Some(json!({
            "candidate_counts": crate::recommendations::generation::diagnostics::CandidateCounts::ranked(
                pool.candidates.len(), matching.len(), selected.len()),
            "tuning_revision": tuning_revision,
            "embedding_coverage": crate::recommendations::generation::diagnostics::embedding_coverage(&pool.candidates),
            "template_evidence": {"tags":input.tagged,"measured":matching.len()-input.tagged,
                                  "missing":input.unknown}
        })),
        items: selected.iter().map(RunItem::from).collect(),
    })))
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
