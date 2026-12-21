//! Presentation only: expose validated data for the exact managed asset.
use meowwave_native_music::{
    audio_provenance::{
        validate_declared_origin, AudioOrigin, AudioProvenance, Confidence, Delivery,
        MeasuredAudio, Method,
    },
    provider_registry::ProviderId,
};
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct FileDetails {
    delivery: Option<Delivery>,
    #[serde(skip_serializing_if = "Option::is_none")]
    legacy_provider: Option<String>,
    origin: Option<OriginDetails>,
    audio: Option<MeasuredAudio>,
    #[serde(skip_serializing_if = "Option::is_none")]
    declared_import_origin: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    local_file: bool,
}

#[derive(Serialize)]
struct OriginDetails {
    provider: ProviderId,
    method: Method,
    confidence: Confidence,
    source_url: Option<String>,
}

impl FileDetails {
    pub(super) fn with_declared_origin(mut self, raw: Option<String>) -> Self {
        if self.local_file {
            self.declared_import_origin = raw
                .as_deref()
                .and_then(validate_declared_origin)
                .map(str::to_owned)
                .or(self.declared_import_origin);
        }
        self
    }

    #[cfg(test)]
    pub(super) fn from_stored_json(value: Option<&str>) -> Option<Self> {
        Self::with_legacy_provider(value, None, None)
    }

    pub(super) fn with_legacy_provider(
        value: Option<&str>,
        legacy: Option<String>,
        local_quality: Option<&str>,
    ) -> Option<Self> {
        let stored = value.and_then(|value| serde_json::from_str::<AudioProvenance>(value).ok());
        let legacy =
            legacy.filter(|value| matches!(value.as_str(), "youtube" | "soundcloud" | "hitmos_fm"));
        let audio = local_quality
            .and_then(|value| serde_json::from_str::<MeasuredAudio>(value).ok())
            .and_then(MeasuredAudio::validated)
            .or_else(|| stored.as_ref()?.measured_audio.clone()?.validated());
        if stored.is_none() && legacy.is_none() && audio.is_none() {
            return None;
        }
        let delivery = stored.as_ref().map(|stored| stored.downloaded_via);
        let origin = stored
            .as_ref()
            .and_then(|stored| stored.origin.clone())
            .and_then(AudioOrigin::validated)
            .map(|origin| OriginDetails {
                provider: origin.provider,
                method: origin.method,
                confidence: origin.confidence,
                source_url: if origin.confidence == Confidence::VerifiedDescriptor {
                    origin.canonical_url
                } else {
                    None
                },
            });
        let local_file = origin.is_none()
            && stored.as_ref().is_some_and(|stored| {
                stored.local_file || stored.downloaded_via == Delivery::LocalImport
            });
        let declared_import_origin = if local_file {
            stored
                .as_ref()
                .and_then(|value| value.declared_import_origin.as_deref())
                .and_then(validate_declared_origin)
                .map(str::to_owned)
        } else {
            None
        };
        Some(Self {
            delivery,
            legacy_provider: if origin.is_none()
                && !local_file
                && !matches!(delivery, Some(Delivery::LocalImport | Delivery::Manual))
            {
                legacy
            } else {
                None
            },
            origin,
            audio,
            declared_import_origin,
            local_file,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::MusicProvider;
    use serde_json::{json, Value};

    fn display(value: &Value) -> Value {
        serde_json::to_value(FileDetails::from_stored_json(Some(&value.to_string()))).unwrap()
    }

    #[test]
    fn local_measurement_does_not_invent_provenance() {
        let data = r#"{"container":"mp3","codec":"mp3","bitrate":320000,"sample_rate":44100}"#;
        let details = FileDetails::with_legacy_provider(None, None, Some(data)).unwrap();
        let value = serde_json::to_value(details).unwrap();
        assert_eq!(value["audio"]["bitrate"], 320_000);
        assert!(value["delivery"].is_null());
        assert!(value["origin"].is_null());
    }

    #[test]
    fn legacy_provider_never_creates_a_copyable_link_or_known_delivery() {
        let details =
            FileDetails::with_legacy_provider(None, Some("youtube".into()), None).unwrap();
        let value = json!(details);
        assert_eq!(value["legacy_provider"], "youtube");
        assert!(value["delivery"].is_null());
        assert!(value["origin"].is_null());
        assert!(
            FileDetails::with_legacy_provider(None, Some("unknown-provider".into()), None)
                .is_none()
        );
    }

    #[test]
    fn projects_exact_validated_origin_and_independent_delivery() {
        let origin = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "dQw4w9WgXcQ",
            Method::ProviderDownload,
            None,
        )
        .unwrap();
        let stored = AudioProvenance::new(Delivery::Storage, Some(origin.clone()))
            .with_measured_audio(Some(MeasuredAudio {
                container: "flac".into(),
                codec: "flac".into(),
                bitrate: Some(710000),
                sample_rate: Some(44100),
                bit_depth: Some(16),
            }));
        let details = display(&json!(stored));
        assert_eq!(details["delivery"], "storage");
        assert_eq!(details["origin"]["provider"], "youtube");
        assert_eq!(
            details["origin"]["source_url"],
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        assert_eq!(details["audio"]["bitrate"], 710000);
        assert_eq!(details["audio"]["bit_depth"], 16);
        assert!(details["origin"].get("external_key").is_none());
        assert_eq!(
            display(&json!(AudioProvenance::new(Delivery::Direct, Some(origin))))["delivery"],
            "direct"
        );
        let manual = display(&json!(AudioProvenance::new(
            Delivery::Manual,
            AudioOrigin::manual_vk(-1, 7)
        )));
        assert_eq!(manual["origin"]["method"], "manual_selection");
        assert!(manual["origin"]["source_url"].is_null());
        let local = display(&json!(AudioProvenance::unknown()));
        assert_eq!(local["delivery"], "local_import");
        assert!(local["origin"].is_null());
        assert!(FileDetails::from_stored_json(None).is_none());
    }

    #[test]
    fn drops_signed_links_invalid_measurements_and_client_reported_links() {
        let mut origin = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "dQw4w9WgXcQ",
            Method::ProviderDownload,
            None,
        )
        .unwrap()
        .as_client_report(1);
        let report = display(&json!(AudioProvenance::new(
            Delivery::Storage,
            Some(origin.clone())
        )));
        assert_eq!(report["origin"]["confidence"], "client_reported");
        assert!(report["origin"]["source_url"].is_null());
        origin.canonical_url =
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ&sig=private".into());
        let invalid = display(&json!({
            "downloaded_via": "direct", "origin": origin,
            "measured_audio": { "container": "mp3", "codec": "mp3", "bitrate": -1, "sample_rate": 44100 },
        }));
        assert_eq!(
            invalid,
            json!({ "delivery": "direct", "origin": null, "audio": null })
        );
    }
}
