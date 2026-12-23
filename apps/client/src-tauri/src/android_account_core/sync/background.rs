//! Android may look up and read an already-produced background. Only a PC
//! can populate sources; neither the WebView nor phone requests generation.
use super::{browse::ArtworkKind, *};
use crate::android_account_core::playback::{PlaybackProfile, StorageGrant};

impl<I: SyncIo> AccountCore<'_, I> {
    pub(crate) fn background_lookup(
        &self,
        profile: PlaybackProfile,
        digest: String,
        size: u64,
    ) -> Result<Option<StorageGrant>> {
        if self.playback_profile()? != profile
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !(1..=8 * 1024 * 1024).contains(&size)
        {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let (mut file, _) = self.load()?;
        let body = json!({"source_digest":digest,"size_bytes":size,"lookup_only":true});
        let reply = self.fetch::<Value>(
            &mut file,
            "v1/storage/background-artwork/request",
            "POST",
            None,
            Some(&body),
        );
        match reply {
            Ok(value) => StorageGrant::from_background(value),
            Err(error) if error.terminal() => {
                self.end_session(&mut file, error)?;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
    pub(crate) fn background_for(
        &self,
        profile: PlaybackProfile,
        kind: ArtworkKind,
        id: Uuid,
    ) -> Result<Option<StorageGrant>> {
        if self.playback_profile()? != profile || id.is_nil() {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let (mut file, _) = self.load()?;
        // Request the same fixed original bytes used by desktop before image
        // decoding or downsampling. Only their digest and size drive lookup.
        let path = format!("v1/catalog/{}/{id}/artwork", kind.path());
        let original = self.fetch::<Value>(&mut file, &path, "GET", None, None);
        let original = match original {
            Ok(value) => value,
            Err(error) if error.terminal() => {
                self.end_session(&mut file, error)?;
                return Err(error);
            }
            Err(AccountError("UNEXPECTED_RESPONSE")) => return Ok(None),
            Err(error) => return Err(error),
        };
        let (Some(digest), Some(size)) = (
            original["source_digest"].as_str(),
            original["source_size"].as_u64(),
        ) else {
            return Ok(None);
        };
        self.background_lookup(profile, digest.into(), size)
    }
}
