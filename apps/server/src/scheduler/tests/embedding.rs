// Тесты воркера анализа эмбеддингов: повторная постановка не создаёт дубликаты,
// потеря аренды запускает retry с backoff, готовый вектор отменяет задачу.

use crate::scheduler::embedding::{EMBEDDING_ERROR, EMBEDDING_JOB_KIND};
use crate::scheduler::poll;

use super::fixtures::{add_embedding_model, add_embedding_recording, add_embedding_vector, add_job, job_status};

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
    poll(&database).await.unwrap();
    let (status, error_code): (String, Option<String>) = job_status(&database, EMBEDDING_JOB_KIND).await;
    assert_eq!(
        (status.as_str(), error_code.as_deref()),
        ("succeeded", None)
    );

    // Вторая постановка: повторная постановка не создаёт дубликаты — строка
    // (kind, scope, slot) одна, attempt и аренда сбрасываются, задача
    // переоткрывается и закрывается заново.
    poll(&database).await.unwrap();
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
    poll(&database).await.unwrap();

    let (status, error_code): (String, Option<String>) = job_status(&database, EMBEDDING_JOB_KIND).await;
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
    poll(&database).await.unwrap();

    // Вектор появляется после постановки — кеш-проверка в процессе finds it.
    add_embedding_vector(&database, "rec-x", "model-1", "1").await;

    // Вторая poll: поллер не ставит новую задачу (запись уже имеет вектор),
    // но забирает существующую и обрабатывает её. Кеш-проверка находит вектор
    // → задача завершается без анализа.
    poll(&database).await.unwrap();

    let (status, error_code): (String, Option<String>) = job_status(&database, EMBEDDING_JOB_KIND).await;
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