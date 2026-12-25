use super::*;
use std::cell::Cell;

#[tokio::test(start_paused = true)]
async fn renews_while_slow_then_stops_before_expired_work_can_publish() {
    let attempts = Cell::new(0);
    let published = Cell::new(false);
    let result = renew_during(
        async {
            tokio::time::sleep(Duration::from_secs(50)).await;
            published.set(true);
        },
        || {
            let next = attempts.get() + 1;
            attempts.set(next);
            std::future::ready(if next == 2 {
                Err(Failure::Cancelled.into())
            } else {
                Ok(Value::Null)
            })
        },
    )
    .await;
    assert_eq!(attempts.get(), 2);
    assert_eq!(
        Failure::classify(result.unwrap_err().as_ref()),
        Failure::Cancelled
    );
    assert!(!published.get());
}
