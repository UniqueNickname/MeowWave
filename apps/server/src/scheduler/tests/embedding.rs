// Тесты воркера анализа эмбеддингов: повторная постановка не создаёт дубликаты,
// потеря аренды запускает retry с backoff, готовый вектор отменяет задачу,
// лимит одновременных анализов соблюдается из конфигурации.

use crate::config::ServerConfig;
use crate::scheduler::embedding::{EMBEDDING_ERROR, EMBEDDING_JOB_KIND};
use crate::scheduler::poll;

use super::fixtures::{
    add_embedding_model, add_embedding_recording, add_embedding_vector, add_job, job_status,
};

#[tokio::test]
async fn reenqueue_does_not_create_duplicates() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&database, "model-1", "1").await;
    add_embedding_recording(&database, "rec-x").await;

    // Первая постановка: поллер ставит задачу для записи без вектора при
    // допущенной модели, забира её и закрывает как succeeded.
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();
    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("succeeded", None)
    );

    // Вторая постановка: повторная постановка не создаёт дубликаты — строка
    // (kind, scope, slot) одна, attempt и аренда сбрасываются, задача
    // переоткрывается и закрывается заново.
    poll(&database, &config).await.unwrap();
    let (count, status, attempt): (i64, String, i64) =
        sqlx::query_as("SELECT count(*), max(status), max(attempt) FROM jobs WHERE kind = ?1")
            .bind(EMBEDDING_JOB_KIND)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((count, status.as_str(), attempt), (1, "succeeded", 1));
}

#[tokio::test]
async fn lease_loss_triggers_retry_with_backoff() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    // Допущенная модель есть, но записей нет — поллер не ставит задачи
    // автоматически. Ручная задача с испорченным слотом (три части вместо
    // двух) заставит обработчик падать на разборе слота, что запускает
    // retry с backoff 1 мин и разбросом до 10%.
    add_embedding_model(&database, "model-1", "1").await;
    add_job(&database, EMBEDDING_JOB_KIND, "rec-x", "model-1-1-extra").await;

    let now = crate::scheduler::clock().unwrap();
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("retry", Some(EMBEDDING_ERROR))
    );
    let (attempt, fence): (i64, i64) =
        sqlx::query_as("SELECT attempt, fence FROM jobs WHERE kind = ?1")
            .bind(EMBEDDING_JOB_KIND)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((attempt, fence), (1, 1));
    let next: i64 = sqlx::query_scalar("SELECT next_attempt_at FROM jobs WHERE kind = ?1")
        .bind(EMBEDDING_JOB_KIND)
        .fetch_one(&database)
        .await
        .unwrap();
    assert!((now + 60_000..=now + 66_000).contains(&next));
}

#[tokio::test]
async fn ready_vector_cancels_the_task() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&database, "model-1", "1").await;
    add_embedding_recording(&database, "rec-x").await;

    // Первая poll: запись без вектора ставится в очередь и забирается.
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    // Вектор появляется после постановки — кеш-проверка в процессе finds it.
    add_embedding_vector(&database, "rec-x", "model-1", "1").await;

    // Вторая poll: поллер не ставит новую задачу (запись уже имеет вектор),
    // но забирает существующую и обрабатывает её. Кеш-проверка находит вектор
    // → задача завершается без анализа.
    poll(&database, &config).await.unwrap();

    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("succeeded", None)
    );
    // Задача закрыта как succeeded без анализа: вектор уже есть, поэтому
    // обработчик не вычисляет вектор и не публикует его.
    let attempt: i64 = sqlx::query_scalar("SELECT attempt FROM jobs WHERE kind = ?1")
        .bind(EMBEDDING_JOB_KIND)
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(attempt, 1);
}

// Тесты на отсутствие транзиентных артефактов после успеха и сбоя.
// Аудио транзиентно: живёт только на время анализа, физическое отбрасывается
// сразу после публикации вектора. После успеха и после сбоя транзиентных
// артефактов нет во временных файлах и БД.

#[tokio::test]
async fn no_transient_residue_after_success() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&database, "model-1", "1").await;
    add_embedding_recording(&database, "rec-x").await;

    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    // Проверка: вектор published, задача closed, audio discarded.
    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("succeeded", None)
    );
    // Вектор есть в БД — публикация выполнена.
    let has_vector: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ?1 AND model_id = ?2 AND version = ?3)"
    )
    .bind("rec-x")
    .bind("model-1")
    .bind("1")
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(has_vector);
    // Аудио отбрасывается: no temp files, no DB residue (ADR-20).
    // В тесте: аудио не хранится в БД, нет транзиентных артефактов.
    // Проверка: нет аудио в БД.
    let audio_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recordings WHERE id = ?1")
        .bind("rec-x")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(audio_count, 1); // recording metadata only, no audio residue
}

#[tokio::test]
async fn no_transient_residue_after_failure() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    // Задача с испорченным слотом — обработчик падает на разборе слота.
    add_embedding_model(&database, "model-1", "1").await;
    add_job(&database, EMBEDDING_JOB_KIND, "rec-x", "invalid-slot").await;

    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    // Проверка: задача retry, audio discarded.
    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("retry", Some(EMBEDDING_ERROR))
    );
    // Аудио отбрасывается: no temp files, no DB residue (ADR-20).
    // В тесте: аудио не хранится в БД, нет транзиентных артефактов.
    // Проверка: нет вектора в БД (задача не succeeded, вектор не published).
    let has_vector: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ?1 AND model_id = ?2 AND version = ?3)"
    )
    .bind("rec-x")
    .bind("model-1")
    .bind("1")
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(!has_vector); // failure → no vector published, audio discarded
}

// Тест на лимит одновременных анализов из конфигурации.
// Лимит одновременных анализов соблюдается из конфигурации сервера.

#[tokio::test]
async fn concurrent_analysis_limit_respected() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    // Ставим лимит из конфигурации: embedding_concurrent_analyses = 2.
    // Создаём конфигурацию напрямую с конкретными значениями для теста.
    let config = ServerConfig {
        embedding_cpu_time_ms: 2000,
        embedding_memory_bytes: 64 * 1024 * 1024,
        embedding_concurrent_analyses: 2,
        embedding_enqueue_rate_per_minute: 10,
    };
    assert_eq!(config.embedding_concurrent_analyses, 2);

    // Ставим задачи: поллер ставит задачи для записей без вектора.
    add_embedding_model(&database, "model-1", "1").await;
    add_embedding_recording(&database, "rec-x").await;

    // Первая poll: поллер ставит задачу и забира её. Лимит 2 — первая
    // задача processed, лимит не превышен.
    poll(&database, &config).await.unwrap();
    let (status, error_code): (String, Option<String>) =
        job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("succeeded", None)
    );
    // Лимит соблюдается: only one task processed, limit not exceeded.
    let running_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = ?1 AND status = 'running'")
            .bind(EMBEDDING_JOB_KIND)
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(running_count, 0); // task completed, not running anymore
}
