//! Best-effort live progress; only the current authenticated lease can update it.
use super::{post, sources::SearchContext};
use meowwave_native_music::{source_statistics::StorageProgressStage, MusicProvider};
use serde_json::{json, Value};
use std::time::Duration;

pub(super) async fn report(
    context: Option<SearchContext<'_, '_>>,
    provider: MusicProvider,
    stage: StorageProgressStage,
    bytes: Option<u64>,
) {
    let Some((client, credentials, lease)) = context else {
        return;
    };
    let payload = json!({"lease": lease,"provider":provider,"stage":stage,"bytes":bytes});
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        post::<Value>(client, credentials, "progress", &payload),
    )
    .await;
}
