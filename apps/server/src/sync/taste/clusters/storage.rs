use std::collections::{HashMap, HashSet};
use std::time::Duration;

use sqlx::SqliteConnection;
use tokio::sync::Semaphore;
use tokio::time::{timeout, timeout_at, Instant};

use super::{fit, shortlist, ClusterModel, Member, Observation, PrivateModel, Space};
use crate::sync::taste::{fresh_snapshot, read_sources, Horizons, CONFIG_VERSION};
use crate::vector_math::decode;

const MODEL_LIMIT: usize = 4;
const READ_BUDGET: Duration = Duration::from_millis(400);
const BUILD_BUDGET: Duration = Duration::from_secs(1);
static BUILD_SLOT: Semaphore = Semaphore::const_new(1);

fn busy() -> sqlx::Error {
    sqlx::Error::Protocol("Taste cluster build budget exceeded".into())
}

async fn allowed(db: &mut SqliteConnection) -> Result<Vec<Space>, sqlx::Error> {
    let rows: Vec<(String, String, i64, String)> = sqlx::query_as(
        "SELECT id, version, dim, artifact_digest FROM embedding_models WHERE status='allowed'
         AND dim BETWEEN 1 AND 2048 ORDER BY updated_at DESC, id, version LIMIT ?",
    )
    .bind(MODEL_LIMIT as i64)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(model, version, dim, digest)| Space {
            model,
            version,
            dim: dim as usize,
            digest,
        })
        .collect())
}

pub(in crate::sync::taste) async fn refresh(
    db: &mut SqliteConnection,
    user: &str,
    profile: &mut Horizons,
) -> Result<(), sqlx::Error> {
    let selected = shortlist(&profile.short, &profile.long);
    if selected.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + BUILD_BUDGET;
    let _permit = timeout_at(deadline, BUILD_SLOT.acquire())
        .await
        .map_err(|_| busy())?
        .map_err(|_| busy())?;
    let old: Vec<ClusterModel> = timeout_at(deadline, read_previous(db, user))
        .await
        .map_err(|_| busy())??;
    let weights: HashMap<_, _> = selected.into_iter().collect();
    let ids = encode(weights.keys().collect::<Vec<_>>())?;
    for space in timeout_at(deadline, allowed(db))
        .await
        .map_err(|_| busy())??
    {
        let rows = timeout_at(deadline, evidence(db, user, &ids, &space, true))
            .await
            .map_err(|_| busy())??;
        let observations = rows
            .into_iter()
            .filter_map(|(recording, work, checksum, vector)| {
                Some(Observation {
                    mass: *weights.get(&recording)?,
                    member: Member {
                        recording,
                        checksum,
                    },
                    work,
                    direction: decode(&vector?, space.dim)?,
                })
            })
            .collect::<Vec<_>>();
        let previous = old
            .iter()
            .find(|m| m.space() == space)
            .map_or(&[][..], |m| m.private.directions.as_slice());
        let namespace = encode((&space.model, &space.version, space.dim, &space.digest))?;
        let directions = fit(&observations, previous, &namespace);
        if Instant::now() >= deadline {
            return Err(busy());
        }
        if !directions.is_empty() {
            profile.models.push(ClusterModel {
                model: space.model,
                version: space.version,
                dim: space.dim,
                private: PrivateModel {
                    directions,
                    digest: space.digest,
                },
            });
        }
    }
    Ok(())
}

fn encode(value: impl serde::Serialize) -> Result<String, sqlx::Error> {
    serde_json::to_string(&value).map_err(|e| sqlx::Error::Encode(Box::new(e)))
}

async fn read_previous(
    db: &mut SqliteConnection,
    user: &str,
) -> Result<Vec<ClusterModel>, sqlx::Error> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT json_extract(profile,'$.models') FROM taste_profiles
         WHERE user_id=? AND config_version=? AND json_type(profile,'$.models')='array'",
    )
    .bind(user)
    .bind(CONFIG_VERSION)
    .fetch_optional(db)
    .await?;
    Ok(raw
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

pub(crate) async fn current_models(
    db: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Vec<ClusterModel>, sqlx::Error> {
    // A concurrent update or slow read may temporarily remove vector scoring;
    // do not resurrect stale directions or block the metadata fallback.
    match timeout(READ_BUDGET, validated(db, user, now)).await {
        Ok(value) => value.map(Option::unwrap_or_default),
        Err(_) => Ok(Vec::new()),
    }
}

pub(crate) async fn collection_models(
    db: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Option<Vec<ClusterModel>>, sqlx::Error> {
    timeout(READ_BUDGET, validated(db, user, now))
        .await
        .map_err(|_| busy())?
}

async fn validated(
    db: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Option<Vec<ClusterModel>>, sqlx::Error> {
    let sources = read_sources(db, user).await?;
    let Some(snapshot) = fresh_snapshot(db, user, now, &sources).await? else {
        return Ok(None);
    };
    let mut models = serde_json::from_str::<Horizons>(&snapshot.profile)
        .map_err(|e| sqlx::Error::Decode(Box::new(e)))?
        .models;
    if models.is_empty() {
        return Ok(Some(models));
    }
    let allowed = allowed(db).await?;
    models.retain(|m| allowed.contains(&m.space()));
    for model in &mut models {
        let ids = encode(
            model
                .private
                .directions
                .iter()
                .flat_map(|d| &d.members)
                .map(|m| &m.recording)
                .collect::<Vec<_>>(),
        )?;
        let rows = evidence(db, user, &ids, &model.space(), false).await?;
        let live: HashSet<_> = rows
            .iter()
            .map(|(id, _, checksum, _)| (id.as_str(), checksum.as_str()))
            .collect();
        model.private.directions.retain(|d| {
            d.members
                .iter()
                .all(|m| live.contains(&(m.recording.as_str(), m.checksum.as_str())))
        });
    }
    models.retain(|m| !m.private.directions.is_empty());
    Ok(Some(models))
}

type Evidence = (String, String, String, Option<Vec<u8>>);

async fn evidence(
    db: &mut SqliteConnection,
    user: &str,
    ids: &str,
    space: &Space,
    include_vectors: bool,
) -> Result<Vec<Evidence>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.id, coalesce(r.work_id,r.id), e.checksum, CASE WHEN ?6 THEN e.vector END
         FROM json_each(?1) j
         JOIN recordings r ON r.id = j.value AND r.merged_to IS NULL
         JOIN embeddings e ON e.recording_id = r.id AND e.model_id = ?2
             AND e.version = ?3 AND e.dim = ?4 AND e.trust = 1
         WHERE NOT EXISTS (
           SELECT 1 FROM recommendation_credits c
           JOIN disliked_artists d ON d.artist_id = c.artist_id AND d.user_id = ?5
           WHERE c.recording_id = r.id AND c.role = 'credited'
         )",
    )
    .bind(ids)
    .bind(&space.model)
    .bind(&space.version)
    .bind(space.dim as i64)
    .bind(user)
    .bind(include_vectors)
    .fetch_all(db)
    .await
}
