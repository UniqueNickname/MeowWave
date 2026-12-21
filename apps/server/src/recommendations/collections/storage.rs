use crate::auth::AuthFailure;
use crate::recommendations::generation::{self, diagnostics};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::pipeline::{self, ScoringSource};
use crate::recommendations::{Candidate, CONFIG_VERSION};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

const MAX_RUNS: usize = pipeline::TEMPLATE_LIMIT + 2 + 5;
const MAX_ITEMS_PER_RUN: usize = 1_000;

#[derive(serde::Serialize)]
pub(in crate::recommendations) struct RunItem {
    pub(in crate::recommendations) recording_id: String,
    pub(in crate::recommendations) release_id: Option<String>,
    pub(in crate::recommendations) home_position: Option<i64>,
    pub(in crate::recommendations) scoring_source: ScoringSource,
}

impl From<&Candidate> for RunItem {
    fn from(candidate: &Candidate) -> Self {
        Self {
            recording_id: candidate.id.clone(),
            release_id: candidate.release_id.clone(),
            home_position: None,
            scoring_source: candidate.scoring_source.clone(),
        }
    }
}

pub(in crate::recommendations) struct PreparedRun {
    pub(in crate::recommendations) kind: &'static str,
    pub(in crate::recommendations) slot: String,
    pub(in crate::recommendations) series_id: Option<String>,
    pub(in crate::recommendations) template_id: Option<String>,
    pub(in crate::recommendations) title_vars: Option<Value>,
    pub(in crate::recommendations) state: &'static str,
    pub(in crate::recommendations) profile_version: Option<i64>,
    pub(in crate::recommendations) items: Vec<RunItem>,
    pub(in crate::recommendations) policy: Option<Value>,
}

pub(crate) async fn has_run(
    transaction: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slot: &str,
    template_id: Option<&str>,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id = ? AND kind = ? AND slot = ? AND template_id IS ?)",
    )
    .bind(user)
    .bind(kind)
    .bind(slot)
    .bind(template_id)
    .fetch_one(transaction)
    .await?)
}

pub(super) async fn has_healthy_run(
    db: &mut SqliteConnection,
    owner: &str,
    kind: &str,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_current_runs
                        WHERE user_id=? AND kind=? AND state IN ('ready','partial'))",
    )
    .bind(owner)
    .bind(kind)
    .fetch_one(db)
    .await?)
}

pub(super) async fn daily_due(
    db: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slot: &str,
    now: i64,
    scheduled: bool,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM recommendation_current_runs
         WHERE user_id=?1 AND kind=?2
           AND (slot>=?3 OR (NOT ?4 AND published_at>=?5)))
         AND NOT EXISTS(SELECT 1 FROM jobs
         WHERE scope=?1 AND kind=?2 AND slot=?3 AND status='succeeded')",
    )
    .bind(user)
    .bind(kind)
    .bind(slot)
    .bind(scheduled)
    .bind(now - pipeline::DAY_MS)
    .fetch_one(db)
    .await?)
}

/// All ranking and optional I/O must complete before calling publish.
pub(in crate::recommendations) async fn publication_inputs(
    db: &mut SqliteConnection,
    runs: &[PreparedRun],
) -> Result<(i64, Value), AuthFailure> {
    if runs.len() > MAX_RUNS || runs.iter().any(|run| run.items.len() > MAX_ITEMS_PER_RUN) {
        return Err(AuthFailure::Unavailable);
    }
    let revision = generation::release_revision(db).await?;
    let catalog = generation::catalog_evidence(
        db,
        runs.iter()
            .flat_map(|run| run.items.iter().map(|item| item.recording_id.clone()))
            .take(1_000)
            .collect(),
    )
    .await;
    Ok((revision, catalog))
}

/// Concurrent metadata and exclusions must not invalidate selected items.
pub(super) async fn still_eligible(
    db: &mut SqliteConnection,
    owner: &str,
    runs: &[PreparedRun],
) -> Result<bool, AuthFailure> {
    let tracks: Vec<&str> = runs
        .iter()
        .flat_map(|run| run.items.iter().map(|item| item.recording_id.as_str()))
        .collect();
    let weekly_releases: Vec<&str> = runs
        .iter()
        .filter(|run| run.kind == "weekly_releases")
        .flat_map(|run| {
            run.items
                .iter()
                .filter_map(|item| item.release_id.as_deref())
        })
        .collect();
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(
            SELECT 1 FROM json_each(?1) s LEFT JOIN recordings rec ON rec.id=s.value
            WHERE rec.id IS NULL OR rec.merged_to IS NOT NULL
          ) AND NOT EXISTS(
            SELECT 1 FROM recommendation_disliked_recordings d
            WHERE d.user_id=?2 AND d.recording_id IN (SELECT value FROM json_each(?1))
          ) AND NOT EXISTS(
            SELECT 1 FROM recommendation_disliked_releases d
            WHERE d.user_id=?2 AND d.release_id IN (SELECT value FROM json_each(?3))
          )",
    )
    .bind(json!(tracks).to_string())
    .bind(owner)
    .bind(json!(weekly_releases).to_string())
    .fetch_one(db)
    .await?)
}

pub(in crate::recommendations) async fn publish(
    db: &mut SqliteConnection,
    owner: &str,
    revision: i64,
    now: i64,
    runs: Vec<PreparedRun>,
    input: (i64, Value),
) -> Result<(), AuthFailure> {
    let (catalog_revision, catalog) = input;
    let (settings_revision, _) = crate::recommendations::settings::read(db).await?;
    for run in runs {
        if revision > 1 && run.state == "stale" {
            // A manual rerun must not replace a successful generation with
            // an empty one, even after a restart or provider degradation.
            continue;
        }
        let natural = format!(
            "meowwave/collection/{}/{}/{}/{}",
            owner,
            run.kind,
            run.slot,
            run.series_id
                .as_deref()
                .or(run.template_id.as_deref())
                .unwrap_or("")
        );
        let key = if revision == 1 {
            natural
        } else {
            format!("{natural}/revision/{revision}")
        };
        let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string();
        let config_version = match run.kind {
            "daily_mix" | "weekly_releases" => "recommendations-daily-v6",
            "acoustic" => "recommendations-acoustic-v1",
            "discovery" | "forgotten" => "recommendations-specialized-v1",
            _ => CONFIG_VERSION,
        };
        let mut evidence = json!({
            "model_spaces": generation::model_spaces(run.items.iter().map(|i| &i.scoring_source)),
            "catalog": &catalog,
            "selected_scoring": diagnostics::scoring_mix(run.items.iter().map(|i| &i.scoring_source)),
            "candidate_counts": diagnostics::CandidateCounts::publication(run.items.len()),
            "settings_revision": settings_revision,
        });
        if let Some(policy) = run.policy {
            if let Some(counts) = policy.get("candidate_counts") {
                evidence["candidate_counts"] = counts.clone();
            }
            evidence["policy"] = policy;
        }
        let inserted = sqlx::query(
            "INSERT INTO recommendation_runs
             (id,user_id,kind,slot,template_id,config_version,state,profile_version,title_vars,published_at,
              release_catalog_revision,generation_revision,generation_evidence,series_id)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
        )
        .bind(&id).bind(owner).bind(run.kind).bind(&run.slot).bind(&run.template_id)
        .bind(config_version).bind(run.state).bind(run.profile_version)
        .bind(run.title_vars.as_ref().map(Value::to_string)).bind(now)
        .bind(catalog_revision).bind(revision).bind(evidence.to_string()).bind(&run.series_id)
        .execute(&mut *db).await?;
        if inserted.rows_affected() == 0 {
            continue;
        }
        if !run.items.is_empty() {
            // MAX_ITEMS_PER_RUN bounds the payload. One statement preserves
            // exact positions, nulls, foreign keys and transaction rollback.
            let items = serde_json::to_string(&run.items).map_err(|_| AuthFailure::Unavailable)?;
            sqlx::query(
                "INSERT INTO recommendation_run_items
                    (run_id,position,recording_id,release_id,home_position,scoring_source)
                 SELECT ?,CAST(key AS INTEGER),json_extract(value,'$.recording_id'),
                        json_extract(value,'$.release_id'),json_extract(value,'$.home_position'),
                        json_extract(value,'$.scoring_source')
                 FROM json_each(?) ORDER BY CAST(key AS INTEGER)",
            )
            .bind(&id)
            .bind(items)
            .execute(&mut *db)
            .await?;
        }
        let ids: Vec<_> = run
            .items
            .iter()
            .map(|item| item.recording_id.as_str())
            .collect();
        let mechanism = if run.kind == "radio_seeds" {
            "radio"
        } else {
            run.kind
        };
        record_issuances(db, owner, mechanism, &ids, now).await?;
    }
    Ok(())
}
