//! Native-only authorization for Android MediaSessionService. A Storage ticket
//! is never included in an IPC result or entrusted to a WebView controller.
use super::{models::server_url, AccountCore, AccountError, AccountIo, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct PlaybackProfile {
    server: Uuid,
    account: Uuid,
}

#[cfg(any(target_os = "android", test))]
impl PlaybackProfile {
    pub(crate) fn new(server: Uuid, account: Uuid) -> Self {
        Self { server, account }
    }
}

#[derive(Deserialize)]
struct TicketReply {
    grant: Option<RawGrant>,
}

#[derive(Deserialize)]
struct RawGrant {
    #[serde(default)]
    local_file: bool,
    ticket: Zeroizing<String>,
    endpoint: String,
    object_key: String,
    size_bytes: u64,
    mime_type: String,
    duration_ms: Option<i64>,
    expires_at_ms: i64,
    #[serde(default)]
    storage_class: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct StorageGrant {
    local_file: bool,
    ticket: Zeroizing<String>,
    url: Url,
    object_key: String,
    size_bytes: u64,
    mime_type: String,
    duration_ms: Option<i64>,
    expires_at_ms: i64,
}

impl TryFrom<RawGrant> for StorageGrant {
    type Error = AccountError;
    fn try_from(raw: RawGrant) -> Result<Self> {
        Self::from_raw(raw, "audio")
    }
}

impl StorageGrant {
    #[cfg(any(target_os = "android", test))]
    pub(crate) fn from_background(value: serde_json::Value) -> Result<Option<Self>> {
        let reply: TicketReply =
            serde_json::from_value(value).map_err(|_| AccountError::UNEXPECTED)?;
        reply
            .grant
            .map(|raw| Self::from_raw(raw, "artwork"))
            .transpose()
    }
    fn from_raw(raw: RawGrant, kind: &str) -> Result<Self> {
        let kind = match (kind, raw.storage_class.as_deref()) {
            ("playback", Some("cache")) => "cache",
            ("playback", None | Some("permanent")) => "audio",
            (kind, None | Some("permanent")) => kind,
            _ => return Err(AccountError::UNEXPECTED),
        };
        let endpoint = server_url(&raw.endpoint).map_err(|_| AccountError::UNEXPECTED)?;
        let mut ticket_parts = raw.ticket.split('.');
        let ticket_ok = ticket_parts.next() == Some("mw-storage-v1")
            && ticket_parts.next().is_some_and(valid_ticket_segment)
            && ticket_parts
                .next()
                .is_some_and(|s| s.len() == 86 && valid_ticket_segment(s))
            && ticket_parts.next().is_none();
        if endpoint.path() != "/"
            || raw.size_bytes == 0
            || raw.size_bytes > i64::MAX as u64
            || raw.object_key.len() != 64
            || !raw
                .object_key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || raw.ticket.len() > 4096
            || !ticket_ok
            || !match kind {
                "artwork" => {
                    raw.size_bytes <= 8 * 1024 * 1024
                        && matches!(
                            raw.mime_type.as_str(),
                            "image/jpeg" | "image/png" | "image/webp"
                        )
                }
                "lyrics" => {
                    raw.size_bytes <= 2 * 1024 * 1024 && raw.mime_type == "application/json"
                }
                "audio" | "cache" => matches!(
                    raw.mime_type.as_str(),
                    "audio/flac"
                        | "audio/mpeg"
                        | "audio/mp4"
                        | "audio/aac"
                        | "audio/wav"
                        | "audio/ogg"
                ),
                _ => false,
            }
            || raw.duration_ms.is_some_and(|ms| ms <= 0)
            || raw.expires_at_ms <= 0
        {
            return Err(AccountError::UNEXPECTED);
        }
        let url = endpoint
            .join(&format!("v1/objects/{}/{}", kind, raw.object_key))
            .map_err(|_| AccountError::UNEXPECTED)?;
        Ok(Self {
            local_file: raw.local_file,
            ticket: raw.ticket,
            url,
            object_key: raw.object_key,
            size_bytes: raw.size_bytes,
            mime_type: raw.mime_type,
            duration_ms: raw.duration_ms,
            expires_at_ms: raw.expires_at_ms,
        })
    }
}

fn valid_ticket_segment(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl<I: AccountIo> AccountCore<'_, I> {
    /// Local profile access is allowed only with an active session and the
    /// signed offline grant; online authorization still revalidates the server.
    pub(crate) fn playback_profile(&self) -> Result<PlaybackProfile> {
        let (file, _) = self.load()?;
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if !session.can_read_offline() {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        Ok(PlaybackProfile {
            server: session.server,
            account: session.user.id,
        })
    }

    pub(crate) fn storage_grant(
        &self,
        profile: PlaybackProfile,
        recording_id: Uuid,
    ) -> Result<Option<StorageGrant>> {
        self.object_grant(profile, recording_id, "audio")
    }

    #[cfg(any(target_os = "android", test))]
    pub(crate) fn playback_grant(
        &self,
        profile: PlaybackProfile,
        recording_id: Uuid,
    ) -> Result<Option<StorageGrant>> {
        self.object_grant(profile, recording_id, "playback")
    }

    #[cfg(target_os = "android")]
    pub(crate) fn artwork_grant(
        &self,
        profile: PlaybackProfile,
        release_id: Uuid,
    ) -> Result<Option<StorageGrant>> {
        self.object_grant(profile, release_id, "artwork")
    }

    #[cfg(any(target_os = "android", test))]
    pub(crate) fn lyrics_grant(
        &self,
        profile: PlaybackProfile,
        recording_id: Uuid,
    ) -> Result<Option<StorageGrant>> {
        self.object_grant(profile, recording_id, "lyrics")
    }

    fn object_grant(
        &self,
        profile: PlaybackProfile,
        entity_id: Uuid,
        kind: &str,
    ) -> Result<Option<StorageGrant>> {
        let (mut file, _) = self.load()?;
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if profile
            != (PlaybackProfile {
                server: session.server,
                account: session.user.id,
            })
            || session.user.status != "active"
            || entity_id.is_nil()
        {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let result = (|| {
            self.check_profile(&mut file)?;
            let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
            if session.user.status != "active" {
                return Err(AccountError("AUTH_FORBIDDEN"));
            }
            let body = if kind == "artwork" {
                json!({"release_id":entity_id})
            } else {
                json!({"recording_id":entity_id})
            };
            let endpoint = match kind {
                "artwork" => "v1/storage/artwork-ticket",
                "lyrics" => "v1/storage/lyrics-ticket",
                "playback" => "v1/storage/playback-ticket",
                _ => "v1/storage/read-ticket",
            };
            let mut reply: Result<TicketReply> = self.request(
                &session.origin,
                endpoint,
                "POST",
                Some(&session.access),
                Some(&body),
            );
            // An access token may expire in the gap between me and ticket.
            if matches!(reply, Err(AccountError::SIGNED_OUT)) {
                self.rotate(&mut file)?;
                let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
                if session.user.status != "active" {
                    return Err(AccountError("AUTH_FORBIDDEN"));
                }
                reply = self.request(
                    &session.origin,
                    endpoint,
                    "POST",
                    Some(&session.access),
                    Some(&body),
                );
            }
            reply?
                .grant
                .map(|raw| StorageGrant::from_raw(raw, kind))
                .transpose()
        })();
        if let Err(error) = &result {
            if error.terminal() {
                self.end_session(&mut file, *error)?;
            }
        }
        result
    }
}

#[cfg(target_os = "android")]
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PersonalQueueKind {
    Radio,
    Mix,
    Weekly,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
}

#[cfg(test)]
mod tests;
