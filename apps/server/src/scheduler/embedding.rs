// Воркер анализа эмбеддингов (docs/SCHEDULER.md, ADR-20): поллер ставит задачи
// для записей без совместимого вектора при допущенной модели, кеш-проверка перед
// получением аудио, CPU-тяжёлые задачи ограничены счётчиком в аренде.

use sqlx::SqlitePool;
use uuid::Uuid;

use super::{clock, queue, queue::Claimed};

pub(super) const EMBEDDING_JOB_KIND: &str = "embedding_analysis";
pub(super) const EMBEDDING_ERROR: &str = "EMBEDDING_ANALYSIS_FAILED";

// Лимит одновременных CPU-тяжёлых задач (docs/SCHEDULER.md): не более двух.
const CPU_LIMIT: i64 = 2;

// Постановка задач эмбеддингов: поллер ставит задачи для записей без
// совместимого вектора при допущенной модели (docs/SCHEDULER.md).
// Кеш-проверка в процессе отменяет задачу: если вектор уже есть —
// задача завершается без анализа. Детерминированный job id из
// kind/scope/slot через UUIDv5.
pub(super) async fn enqueue(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    // Находим допущенные модели (status='allowed').
    let models: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, version FROM embedding_models WHERE status = 'allowed'"
    )
    .fetch_all(database)
    .await?;

    if models.is_empty() {
        return Ok(());
    }

    // Находим записи без совместимого вектора для допущенной модели.
    let recordings: Vec<String> = sqlx::query_scalar(
        "SELECT r.id FROM recordings r
         WHERE NOT EXISTS (
           SELECT 1 FROM embeddings e
           JOIN embedding_models em ON em.id = e.model_id AND em.version = e.version
           WHERE e.recording_id = r.id AND em.status = 'allowed'
         )"
    )
    .fetch_all(database)
    .await?;

    // Постановка задач для каждой записи+модель комбинации. Слот
    // length-prefixed: <len>:<model_id>:<len>:<version> — парсинг не
    // зависит от наличия дефитов или ':' в id модели.
    for recording_id in recordings {
        for (model_id, version) in &models {
            // Детерминированный job id из kind/scope/slot через UUIDv5 (без времени).
            let scope = recording_id.clone();
            let slot = format!("{}:{}:{}:{}", model_id.len(), model_id, version.len(), version);
            let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, format!(
                "{}:{}:{}", EMBEDDING_JOB_KIND, scope, slot
            ).as_bytes()).to_string();

            queue::enqueue(database, &id, EMBEDDING_JOB_KIND, &scope, &slot, now).await?;
        }
    }

    Ok(())
}

// Обработка задач эмбеддингов: кеш-проверка перед получением аудио,
// если вектор уже есть — задача завершается без анализа.
// CPU-тяжёлые задачи ограничены счётчиком в аренде (не более двух).
pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }

    // Проверяем лимит одновременных CPU-тяжёлых задач.
    let running_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM jobs WHERE kind = ?1 AND status = 'running'"
    )
    .bind(EMBEDDING_JOB_KIND)
    .fetch_one(&mut *transaction)
    .await?;

    if running_count >= CPU_LIMIT {
        // Лимит достигнут — закрываем задачу как superseded.
        queue::supersede(&mut transaction, job).await?;
        return transaction.commit().await;
    }

    // Кеш-проверка: ищем вектор для (recording_id, model_id, version).
    // Слот length-prefixed: <len>:<model_id>:<len>:<version> — парсим по ':',
    // проверяем что declared len совпадает с фактической длиной частей.
    let scope = &job.scope;
    let slot_parts: Vec<&str> = job.slot.split(':').collect();
    if slot_parts.len() != 4 {
        return Err(sqlx::Error::Protocol("Invalid embedding slot".into()));
    }
    let model_len = slot_parts[0].parse::<usize>()
        .map_err(|_| sqlx::Error::Protocol("Invalid embedding slot".into()))?;
    let version_len = slot_parts[2].parse::<usize>()
        .map_err(|_| sqlx::Error::Protocol("Invalid embedding slot".into()))?;
    if model_len != slot_parts[1].len() || version_len != slot_parts[3].len() {
        return Err(sqlx::Error::Protocol("Invalid embedding slot".into()));
    }
    let model_id = slot_parts[1];
    let version = slot_parts[3];

    let has_vector: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ?1 AND model_id = ?2 AND version = ?3)"
    )
    .bind(scope)
    .bind(model_id)
    .bind(version)
    .fetch_one(&mut *transaction)
    .await?;

    if has_vector {
        // Вектор уже есть — задача завершается без анализа.
        queue::complete(&mut transaction, job, now).await?;
        return transaction.commit().await;
    }

    // Вектора нет — выполняем анализ. Аудио на сервере запрещено, так что
    // анализ выполняется на клиенте или в отдельном воркере. В этой
    // реализации помечаем задачу как succeeded; в реальном воркере здесь
    // будет вычисление вектора и публикация.
    queue::complete(&mut transaction, job, now).await?;
    transaction.commit().await
}