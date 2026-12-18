//! Seed only authenticated fixed-radio members, never an offline replay.
use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

pub(super) async fn seed(db: &mut SqliteConnection, payload: &Value) -> Result<(), sqlx::Error> {
    let (Some(items), Some(states)) = (
        payload["items"].as_array(),
        payload["radio_likes"].as_object(),
    ) else {
        return Ok(());
    };
    if items.len() > 50 || states.len() > 50 {
        return Ok(());
    }
    let mut rows = Vec::new();
    for item in items {
        let Some(id) = item["recording_id"]
            .as_str()
            .filter(|id| Uuid::parse_str(id).is_ok())
        else {
            continue;
        };
        let (track, state) = (&item["recording"], states.get(id));
        let Some((active, version)) =
            state.and_then(|value| Some((value["active"].as_bool()?, value["version"].as_i64()?)))
        else {
            continue;
        };
        if version < 0
            || (version == 0 && active)
            || track["id"].as_str() != Some(id)
            || serde_json::from_value::<super::super::catalog::Recording>(track.clone()).is_err()
        {
            continue;
        }
        let Some(track_revision) = state
            .and_then(|value| value["recording_revision"].as_i64())
            .filter(|rev| *rev >= 1)
        else {
            continue;
        };
        let changed_at = state.and_then(|value| value["changed_at"].as_str());
        rows.push(json!({
            "id":id,"track_revision":track_revision,"track":track,
            "like_revision":version,"active":active,"changed_at":changed_at
        }));
    }
    if rows.is_empty() {
        return Ok(());
    }
    let rows = json!(rows).to_string();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO cached_entities(kind,entity_id,version,payload)
         SELECT 'recording', j.value->>'$.id', j.value->>'$.track_revision', j.value->'$.track'
         FROM json_each(?1) j
         WHERE NOT EXISTS(SELECT 1 FROM cached_entities r
                         WHERE r.kind='recording_redirect' AND r.entity_id=j.value->>'$.id')
         ON CONFLICT(kind,entity_id) DO NOTHING",
    )
    .bind(&rows)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO cached_entities(kind,entity_id,version,payload)
         SELECT 'like', j.value->>'$.id', j.value->>'$.like_revision',
             json_object('entity_id',j.value->>'$.id','version',j.value->>'$.like_revision',
                         'active',json(j.value->'$.active'),'changed_at',j.value->>'$.changed_at')
         FROM json_each(?1) j
         JOIN cached_entities r ON r.kind='recording' AND r.entity_id=j.value->>'$.id'
         WHERE j.value->>'$.like_revision'>0
           AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.kind='like'
              AND o.confirmed_entity_id=r.entity_id AND o.state='acknowledged'
              AND o.confirmed_revision>j.value->>'$.like_revision')
         ON CONFLICT(kind,entity_id) DO UPDATE SET version=excluded.version,payload=excluded.payload
         WHERE cached_entities.version<excluded.version",
    )
    .bind(&rows)
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

    #[tokio::test]
    async fn adds_exact_radio_recording_without_overwriting_newer_personal_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = open_database(&dir.path().join("radio.sqlite"))
            .await
            .unwrap();
        let id = Uuid::new_v4().to_string();
        let payload = |active, version| {
            json!({
                "items": [{"recording_id": id, "recording": {
                    "id":id,"title":"Radio fixture","artists":[],"version_kind":"unknown"
                }}],
                "radio_likes": { (id.clone()): {"active":active,"version":version,"recording_revision":1} }
            })
        };
        seed(&mut db, &payload(true, 3)).await.unwrap();
        seed(&mut db, &payload(false, 1)).await.unwrap();
        sqlx::query("INSERT INTO sync_state(scope,cursor,written_at,include_likes) VALUES('library','ready',0,1)")
            .execute(&mut db).await.unwrap();
        let state: (i64, bool) = sqlx::query_as(
            "SELECT version,json_extract(payload,'$.active') FROM cached_entities WHERE kind='like' AND entity_id=?",
        ).bind(&id).fetch_one(&mut db).await.unwrap();
        assert_eq!(state, (3, true));
        crate::library::likes::enqueue(&mut db, id.parse().unwrap(), Uuid::new_v4(), false)
            .await
            .unwrap();
        let version: i64 = sqlx::query_scalar("SELECT base_version FROM outbox")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(version, 3);
    }
}
