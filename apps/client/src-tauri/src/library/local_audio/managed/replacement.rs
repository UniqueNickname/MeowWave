use super::*;
use meowwave_native_music::audio_provenance::MeasuredAudio;

#[derive(Clone)]
pub(crate) struct QualityUpgrade {
    pub(crate) recording: Uuid,
    pub(crate) asset_id: String,
    pub(crate) quality: Option<MeasuredAudio>,
}

impl QualityUpgrade {
    pub(crate) fn imported_flac(recording: Uuid, asset_id: String) -> Self {
        Self {
            recording,
            asset_id,
            quality: None,
        }
    }

    pub(crate) fn accepts(&self, measured: &MeasuredAudio) -> bool {
        match &self.quality {
            Some(old) => meowwave_native_music::audio_quality::strictly_better(old, measured),
            None => measured.container == "flac" && measured.codec == "flac",
        }
    }

    pub(super) fn validate(
        &self,
        previous: Option<&ManagedAudio>,
        asset: &ManagedAudio,
    ) -> Result<(), AudioError> {
        let old = previous
            .filter(|old| old.asset_id == self.asset_id)
            .ok_or(AudioError::DownloadCanceled)?;
        if self.quality.is_none()
            && (old.extension.eq_ignore_ascii_case("flac")
                || !asset.extension.eq_ignore_ascii_case("flac"))
        {
            return Err(AudioError::DownloadIdentityMismatch);
        }
        let measured = asset
            .audio_quality
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok());
        if measured.as_ref().is_some_and(|new| self.accepts(new)) {
            Ok(())
        } else {
            Err(AudioError::DownloadNoBetterQuality)
        }
    }
}
