//! Opt-in per-track diagnostics on the node that actually performs acquisition.
use meowwave_native_music::{
    provider_registry::{
        central::SourceOperation,
        policy::{ProviderPolicy, SkipReason},
        Capability, Platform, REGISTRY,
    },
    search_trace::{self, SearchTrace},
};
use serde_json::{json, Value};

use super::{Storage, Target};

#[derive(Clone, Default)]
pub(super) struct Trace(Option<SearchTrace>);

impl Trace {
    pub(super) fn new(storage: &Storage, target: &Target) -> Self {
        let artist = target
            .search_artist
            .as_deref()
            .filter(|artist| !artist.trim().is_empty())
            .or(target.placement.artist.as_deref())
            .unwrap_or_default();
        let trace = SearchTrace::new(
            &storage.root.join("storage.sqlite"),
            target.title.as_deref().unwrap_or_default(),
            artist,
            target.duration_ms.and_then(|ms| u64::try_from(ms).ok()),
        );
        Self(
            trace.filter(|_| {
                crate::ensure_directory(&storage.root.join("audio-search-logs")).is_ok()
            }),
        )
    }

    pub(super) fn record(&self, stage: &str, fields: impl FnOnce() -> Value) {
        if let Some(trace) = &self.0 {
            trace.record(stage, fields());
        }
    }

    // The native adapters use thread-local context; never span an async await.
    pub(super) fn scoped<T>(&self, work: impl FnOnce() -> T) -> T {
        search_trace::scoped(self.0.as_ref(), work)
    }

    pub(super) fn policy(&self, effective: &ProviderPolicy) {
        if self.0.is_none() {
            return;
        }
        for provider in REGISTRY.iter().filter_map(|definition| definition.source) {
            let definition = provider.definition();
            let reason = effective.disabled_reason(provider).or_else(|| {
                if !definition.supports(Platform::Storage, Capability::Search)
                    || !definition.supports(Platform::Storage, Capability::Download)
                {
                    Some(SkipReason::UnsupportedOperation)
                } else if !definition.default_automatic {
                    Some(SkipReason::ManualOnly)
                } else {
                    None
                }
            });
            if let Some(reason) = reason {
                self.record("provider_search_skipped", || json!({
                    "provider": provider, "operation": SourceOperation::Download, "reason": reason,
                }));
            } else {
                self.record("provider_search_allowed", || {
                    json!({
                        "provider": provider, "priority": effective.priority(provider),
                    })
                });
            }
        }
    }
}
