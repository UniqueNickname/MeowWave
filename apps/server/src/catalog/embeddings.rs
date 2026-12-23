use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};

use super::{proposals::valid_label, Catalog};

/// Тело `PUT /v1/catalog/recordings/{recording_id}/embedding` (docs/EMBEDDINGS.md).
/// Вектор канонический: публикуется под id записи, дошедшей через `merged_to`,
/// и перезаписывается только контрибутором того же или большего доверия.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EmbeddingInput {
    model_id: String,
    model_version: String,
    artifact_digest: String,
    vector: Vec<f64>,
    provenance: String,
}

impl EmbeddingInput {
    fn is_valid(&self) -> bool {
        valid_label(&self.model_id, 128)
            && valid_label(&self.model_version, 64)
            && valid_digest(&self.artifact_digest)
            && (1..=2048).contains(&self.vector.len())
            && self.vector.iter().all(|value| value.is_finite())
            && !self.provenance.is_empty()
            && self.provenance.len() <= 512
            && !self.provenance.chars().any(char::is_control)
    }
}

pub(super) fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// L2-нормализация в float32 little-endian. Масштаб выносится до суммирования
/// квадратов, чтобы не было ни переполнения, ни обнуления на векторах с очень
/// малыми или очень большими компонентами; нулевая норма отклоняется.
pub(super) fn normalized_vector(values: &[f64]) -> Option<Vec<u8>> {
    let scale = values
        .iter()
        .fold(0.0_f64, |acc, value| acc.max(value.abs()));
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    let squares: f64 = values.iter().map(|value| (value / scale).powi(2)).sum();
    if !squares.is_finite() || squares == 0.0 {
        return None;
    }
    let norm = squares.sqrt();
    let mut vector = Vec::with_capacity(values.len() * 4);
    for value in values {
        let unit = ((value / scale) / norm) as f32;
        vector.extend_from_slice(&unit.to_le_bytes());
    }
    Some(vector)
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        })
}

pub(super) async fn put_embedding(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<EmbeddingInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(recording_id) = path.map_err(|_| AuthFailure::Validation)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !input.is_valid() {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);

    let mut transaction = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    if !account.desktop_authorized {
        return Err(AuthFailure::Forbidden);
    }
    let canonical: Option<(String, i64)> = sqlx::query_as(
        "WITH RECURSIVE chain(id) AS (
             SELECT ?
             UNION SELECT r.merged_to FROM recordings r
               JOIN chain ON chain.id = r.id WHERE r.merged_to IS NOT NULL
         )
         SELECT r.id, r.revision FROM recordings r
         JOIN chain ON chain.id = r.id WHERE r.merged_to IS NULL",
    )
    .bind(recording_id.to_string())
    .fetch_optional(&mut *transaction)
    .await?;
    let (canonical_id, revision) = canonical.ok_or(AuthFailure::TrackNotFound)?;

    let receipt: Option<(Vec<u8>, String, String)> = sqlx::query_as(
        "SELECT digest, response, recording_id FROM embedding_receipts WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved_digest, response, saved_recording)) = receipt {
        if saved_digest != digest.as_slice() || saved_recording != canonical_id {
            return Err(AuthFailure::Conflict);
        }
        let body = serde_json::from_str(&response).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(applied(body));
    }
    catalog.charge_embedding(&account.user_id)?;

    let model = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT dim, status, artifact_digest FROM embedding_models WHERE id = ? AND version = ?",
    )
    .bind(&input.model_id)
    .bind(&input.model_version)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AuthFailure::EmbeddingModelNotFound)?;
    if model.1 != "allowed" || model.2 != input.artifact_digest {
        return Err(AuthFailure::EmbeddingModelNotAdmitted);
    }
    let dim = i64::try_from(input.vector.len()).map_err(|_| AuthFailure::Validation)?;
    if model.0 != dim {
        return Err(AuthFailure::Validation);
    }

    let vector = normalized_vector(&input.vector).ok_or(AuthFailure::Validation)?;
    // Доверие: verified (роль admin / воркер анализа) не понижается вкладом обычного
    // аккаунта; при равном доверии публикация идемпотентна (последний автор побеждает).
    let trust = i64::from(account.role == "admin");
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if !write_embedding(
        &mut transaction,
        EmbeddingWrite {
            recording_id: &canonical_id,
            input: &input,
            dim,
            vector: &vector,
            trust,
            author: &account.user_id,
            now,
        },
    )
    .await?
    {
        return Err(AuthFailure::EmbeddingTrustConflict);
    }

    let body = json!({ "version": revision });
    let payload = body.to_string();
    sqlx::query(
        "INSERT INTO embedding_receipts (user_id, device_id, request_id, recording_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(account.user_id)
    .bind(account.device_id)
    .bind(request_id)
    .bind(canonical_id)
    .bind(digest.as_slice())
    .bind(&payload)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(applied(body))
}

/// Параметры записи вектора: собираются в структуру, чтобы вызов не превращался
/// в список из десяти позиционных аргументов.
struct EmbeddingWrite<'a> {
    recording_id: &'a str,
    input: &'a EmbeddingInput,
    dim: i64,
    vector: &'a [u8],
    trust: i64,
    author: &'a str,
    now: i64,
}

async fn write_embedding(
    database: &mut SqliteConnection,
    write: EmbeddingWrite<'_>,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust, updated_by)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (recording_id, model_id, version) DO UPDATE SET
             dim = excluded.dim, vector = excluded.vector, checksum = excluded.checksum,
             provenance = excluded.provenance, trust = excluded.trust, updated_by = excluded.updated_by
         WHERE embeddings.trust <= excluded.trust",
    )
    .bind(write.recording_id)
    .bind(&write.input.model_id)
    .bind(&write.input.model_version)
    .bind(write.dim)
    .bind(write.vector)
    .bind(sha256_hex(write.vector))
    .bind(&write.input.provenance)
    .bind(write.now)
    .bind(write.trust)
    .bind(write.author)
    .execute(&mut *database)
    .await?;
    Ok(result.rows_affected() == 1)
}

fn applied(body: Value) -> Response {
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(body),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit_norm(vector: &[u8]) -> f64 {
        vector
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| {
                let value = f64::from(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
                value * value
            })
            .sum::<f64>()
            .sqrt()
    }

    #[test]
    fn normalizes_to_unit_float32_little_endian() {
        let vector = normalized_vector(&[3.0, -4.0, 0.0]).expect("non-zero vector");
        assert_eq!(vector.len(), 3 * 4);
        assert!((unit_norm(&vector) - 1.0).abs() < 1e-6);
        let first = f32::from_le_bytes([vector[0], vector[1], vector[2], vector[3]]);
        assert!((first - 0.6).abs() < 1e-6);
    }

    #[test]
    fn scaling_avoids_overflow_and_underflow() {
        // Наивное суммирование квадратов дало бы inf и 0 соответственно.
        let huge = normalized_vector(&[1e300, -1e300, 0.0]).expect("huge components");
        assert!((unit_norm(&huge) - 1.0).abs() < 1e-6);
        let tiny = normalized_vector(&[1e-300, 2e-300, 0.0]).expect("tiny components");
        assert!((unit_norm(&tiny) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn rejects_zero_norm_and_non_finite() {
        assert!(normalized_vector(&[0.0, -0.0, 0.0]).is_none());
        assert!(normalized_vector(&[f64::NAN, 1.0]).is_none());
        assert!(normalized_vector(&[f64::INFINITY, 1.0]).is_none());
        assert!(normalized_vector(&[-f64::INFINITY, 1.0]).is_none());
    }

    #[test]
    fn digest_matches_sha256_hex() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn accepts_only_lowercase_hex_digests() {
        assert!(valid_digest(&"a".repeat(64)));
        assert!(!valid_digest(&"A".repeat(64)));
        assert!(!valid_digest(&"a".repeat(63)));
        assert!(!valid_digest(&"g".repeat(64)));
    }

    fn input() -> EmbeddingInput {
        EmbeddingInput {
            model_id: "laion/clap-htsat-unfused".to_owned(),
            model_version: "1".to_owned(),
            artifact_digest: "f".repeat(64),
            vector: vec![1.0, 2.0],
            provenance: "worker/audio-analysis".to_owned(),
        }
    }

    #[test]
    fn input_validation_covers_vector_bounds_and_provenance() {
        assert!(input().is_valid());
        assert!(!{
            let mut value = input();
            value.vector.clear();
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.vector = vec![0.5; 2049];
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.vector = vec![1.0, f64::NAN];
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.vector = vec![1.0, f64::INFINITY];
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.artifact_digest = "f".repeat(63);
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.provenance = String::new();
            value.is_valid()
        });
        assert!(!{
            let mut value = input();
            value.provenance = "worker\ntampered".to_owned();
            value.is_valid()
        });
    }
}
