//! Request admission and independent outage handling for Deezer.
use std::time::Duration;

use reqwest::{StatusCode, Url};
use serde_json::Value;
use tokio::time::{sleep_until, Instant};

use super::{Deezer, MetadataError};
use crate::metadata::{debug_enabled, read_json, transport_reason};

impl Deezer {
    pub(crate) fn ready_for_background(&self) -> bool {
        self.deezer_gate
            .try_lock()
            .is_ok_and(|gate| !gate.blocked())
    }

    async fn deezer_failure(&self, reason: &str, retry_after: Option<u64>) {
        let mut gate = self.deezer_gate.lock().await;
        // A parallel request may already have opened the circuit.
        if !gate.blocked() {
            gate.failure(reason, retry_after);
        }
    }

    pub(super) async fn get(
        &self,
        path: &str,
        query: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> Result<Value, MetadataError> {
        if self.deezer_gate.lock().await.blocked() {
            if debug_enabled() {
                eprintln!("Deezer: admission rejected (provider circuit open)");
            }
            return Err(MetadataError::RateLimited);
        }
        let _permit = self.admission.try_acquire().map_err(|_| {
            if debug_enabled() {
                eprintln!("Deezer: admission rejected (concurrency limit)");
            }
            MetadataError::Busy
        })?;
        {
            let mut next = self.next_request.lock().await;
            if *next > Instant::now() + Duration::from_secs(2) {
                if debug_enabled() {
                    eprintln!("Deezer: admission rejected (request spacing)");
                }
                return Err(MetadataError::RateLimited);
            }
            sleep_until(*next).await;
            *next = Instant::now() + Duration::from_millis(300);
        }
        if self.deezer_gate.lock().await.blocked() {
            return Err(MetadataError::RateLimited);
        }
        let url =
            Url::parse(&format!("{}{path}", self.base)).map_err(|_| MetadataError::Invalid)?;
        let mut request = self
            .http
            .get(url)
            .query(&[("index", offset), ("limit", limit)]);
        if let Some(query) = query {
            request = request.query(&[("q", query)]);
        }
        self.admit_network(meowwave_native_music::provider_registry::central::SourceId::Deezer)
            .await?;
        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                self.deezer_failure(transport_reason(&error), None).await;
                return Err(MetadataError::Unavailable);
            }
        };
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
            let retry = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .map(|seconds| seconds.clamp(1, 86_400));
            self.deezer_failure(&format!("upstream HTTP {status}"), retry)
                .await;
            return Err(if status == StatusCode::TOO_MANY_REQUESTS {
                MetadataError::RateLimited
            } else {
                MetadataError::Unavailable
            });
        }
        if !status.is_success() {
            if debug_enabled() {
                eprintln!("Deezer: upstream HTTP {status}");
            }
            return Err(MetadataError::Unavailable);
        }
        let data: Value = match read_json(response).await {
            Ok(data) => data,
            Err(error) => {
                self.deezer_failure(&error.to_string(), None).await;
                return Err(error);
            }
        };
        if let Some(error) = data.get("error") {
            let code = error.get("code").and_then(Value::as_u64);
            if matches!(code, Some(4 | 700)) {
                self.deezer_failure(&format!("upstream API error {code:?}"), None)
                    .await;
                return Err(MetadataError::RateLimited);
            }
            // An endpoint-specific API error (including 800) must not disable
            // healthy search, artist or album endpoints.
            if debug_enabled() {
                eprintln!("Deezer: upstream API error code {code:?}");
            }
            return Err(MetadataError::Unavailable);
        }
        let mut gate = self.deezer_gate.lock().await;
        if !gate.blocked() {
            gate.success();
        }
        Ok(data)
    }
}
