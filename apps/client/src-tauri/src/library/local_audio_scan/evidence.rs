use serde::Serialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::Error;

#[derive(Serialize)]
pub(crate) struct AssetEvidence {
    pub index: usize,
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub credit_aliases: Vec<Value>,
    pub duration: i64,
    pub version: Option<String>,
    pub album: Option<String>,
}

pub(super) async fn assets(
    db: &mut SqliteConnection,
    offset: usize,
    items: &[Value],
) -> Result<Vec<AssetEvidence>, Error> {
    let fingerprints = items
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let file = &row["file"];
            let sha = file["sha256"].as_str()?;
            let bytes = file["bytes"].as_u64()?;
            (sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()) && bytes != 0)
                .then(|| json!({"index":offset+index,"sha":sha.to_ascii_uppercase(),"bytes":bytes}))
        })
        .collect::<Vec<_>>();
    if fingerprints.is_empty() {
        return Ok(Vec::new());
    }
    let matches: Vec<(i64, String, String, i64, Option<String>)> = sqlx::query_as(
        "WITH matches AS (
           SELECT json_extract(f.value,'$.index') AS position,a.recording_id,a.title,
                  a.duration_ms,a.catalog_payload,
                  row_number() OVER (PARTITION BY json_extract(f.value,'$.index') ORDER BY a.recording_id) AS rank
           FROM json_each(?) f JOIN managed_audio a ON hex(a.sha256)=json_extract(f.value,'$.sha')
             AND a.size_bytes=json_extract(f.value,'$.bytes')
         ) SELECT position,recording_id,title,duration_ms,catalog_payload
           FROM matches WHERE rank <= 2 ORDER BY position,rank",
    )
    .bind(json!(fingerprints).to_string())
    .fetch_all(db)
    .await
    .map_err(|_| Error::Unavailable)?;
    Ok(matches
        .into_iter()
        .filter_map(|(index, id, title, duration, payload)| {
            // Only previously recorded local canonical associations are returned.
            uuid::Uuid::parse_str(&id).ok()?;
            let raw: Value = payload
                .as_deref()
                .and_then(|value| serde_json::from_str(value).ok())
                .unwrap_or_default();
            let artists = raw["artists"]
                .as_array()
                .into_iter()
                .flatten()
                .take(16)
                .filter_map(|artist| artist["name"].as_str().map(str::to_owned))
                .collect();
            let credit_aliases = raw["artists"]
                .as_array()
                .into_iter()
                .flatten()
                .take(16)
                .filter_map(|artist| {
                    let name = artist["name"].as_str()?;
                    let aliases: Vec<&str> = artist["alias_names"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .take(32)
                        .collect();
                    let mut credit = json!({"name":name,"aliases":aliases});
                    if let Some(id) = artist["id"].as_str() {
                        credit["canonical_id"] = json!(id);
                    }
                    Some(credit)
                })
                .collect();
            Some(AssetEvidence {
                index: usize::try_from(index).ok()?,
                id,
                title,
                artists,
                credit_aliases,
                duration,
                version: raw["version_kind"].as_str().map(str::to_owned),
                album: raw["metadata"]["album_title"].as_str().map(str::to_owned),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn digest_evidence_requires_size_and_returns_only_bounded_profile_metadata() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE managed_audio (recording_id TEXT, title TEXT, sha256 BLOB,
               size_bytes INTEGER, duration_ms INTEGER, catalog_payload TEXT, relative_path TEXT)",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../migrations/0075_managed_audio_digest_lookup.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        for id in [
            "00000000-0000-4000-8000-000000000001",
            "00000000-0000-4000-8000-000000000002",
            "00000000-0000-4000-8000-000000000003",
        ] {
            let raw = json!({"artists":[{"name":"東京"}],"version_kind":"live","metadata":{"album_title":"Live"}}).to_string();
            sqlx::query("INSERT INTO managed_audio VALUES (?,'Tokyo',?,99,135000,?,'private/location.flac')")
                .bind(id).bind(vec![0xAB_u8;32]).bind(raw).execute(&mut db).await.unwrap();
        }
        let query = [
            json!({"name":"first.flac","file":{"bytes":99,"sha256":"ab".repeat(32)}}),
            json!({"name":"different-size.flac","file":{"bytes":15,"sha256":"ab".repeat(32)}}),
            json!({"name":"different-hash.flac","file":{"bytes":99,"sha256":"ba".repeat(32)}}),
        ];
        let result = assets(&mut db, 50, &query).await.unwrap();
        assert_eq!(
            result.len(),
            2,
            "two matches are sufficient to prove ambiguity"
        );
        assert!(result
            .iter()
            .all(|row| row.index == 50 && row.artists == ["東京"]));
        let emitted = serde_json::to_string(&result).unwrap();
        assert!(!emitted.contains("private/location"));
        assert!(!emitted.contains(&"ab".repeat(32)));
    }
}
