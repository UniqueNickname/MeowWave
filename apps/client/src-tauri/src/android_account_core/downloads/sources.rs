//! Typed source requests are only executed by the Android native worker against
//! the paired Server. The WebView never selects an endpoint, URL, or credentials.
use super::{AccountCore, AccountError, AccountIo, PlaybackProfile, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AudioSource {
    Monochrome,
    Flacora,
    Bandcamp,
    Netease,
    HitmosFm,
    Soundcloud,
    Youtube,
}
impl AudioSource {
    pub(crate) fn validate(items: &[Self]) -> Result<()> {
        if items.len() > 7 || items.iter().collect::<BTreeSet<_>>().len() != items.len() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct SourceRequestReply {
    pub accepted: bool,
    pub source_preferences: Option<Vec<AudioSource>>,
    pub status: Option<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct SourceJob {
    pub status: String,
    pub error_code: Option<String>,
    pub provider: Option<AudioSource>,
    pub stage: Option<String>,
    pub bytes: Option<u64>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct SourceStatusReply {
    pub job: Option<SourceJob>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct SourceRule {
    pub source: AudioSource,
    pub operation: String,
    pub enabled: bool,
    pub priority: u8,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct SourcePolicyReply {
    pub version: i64,
    pub rules: Vec<SourceRule>,
}
fn safe_code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
impl SourceRequestReply {
    fn validate(self) -> Result<Self> {
        if !self.accepted || self.status.as_deref().is_some_and(|s| !safe_code(s)) {
            return Err(AccountError::UNEXPECTED);
        }
        if let Some(items) = &self.source_preferences {
            AudioSource::validate(items)?;
        }
        Ok(self)
    }
}
impl SourceStatusReply {
    fn validate(self) -> Result<Self> {
        if let Some(job) = &self.job {
            if !safe_code(&job.status)
                || job.error_code.as_deref().is_some_and(|s| !safe_code(s))
                || job.stage.as_deref().is_some_and(|s| !safe_code(s))
            {
                return Err(AccountError::UNEXPECTED);
            }
        }
        Ok(self)
    }
}

impl<I: AccountIo> AccountCore<'_, I> {
    fn source_request<T: DeserializeOwned>(
        &self,
        profile: PlaybackProfile,
        path: &str,
        method: &str,
        body: Option<&Value>,
    ) -> Result<T> {
        let (mut file, _) = self.load()?;
        if self.playback_profile()? != profile {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let result = (|| {
            self.check_profile(&mut file)?;
            let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
            if session.user.status != "active" {
                return Err(AccountError("AUTH_FORBIDDEN"));
            }
            let mut reply =
                self.request(&session.origin, path, method, Some(&session.access), body);
            if matches!(reply, Err(AccountError::SIGNED_OUT)) {
                self.rotate(&mut file)?;
                let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
                if session.user.status != "active" {
                    return Err(AccountError("AUTH_FORBIDDEN"));
                }
                reply = self.request(&session.origin, path, method, Some(&session.access), body);
            }
            reply
        })();
        if let Err(error) = &result {
            if error.terminal() {
                self.end_session(&mut file, *error)?;
            }
        }
        result
    }

    pub(crate) fn request_download_sources(
        &self,
        profile: PlaybackProfile,
        recording_id: Uuid,
        operation_id: Uuid,
        preferences: Option<Vec<AudioSource>>,
    ) -> Result<SourceRequestReply> {
        if recording_id.is_nil() || operation_id.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let mut body = json!({"operation_id": operation_id});
        if let Some(items) = preferences {
            AudioSource::validate(&items)?;
            body["source_preferences"] = json!(items);
        }
        let response: SourceRequestReply = self.source_request(
            profile,
            &format!("v1/storage/download-requests/{recording_id}"),
            "POST",
            Some(&body),
        )?;
        response.validate()
    }

    pub(crate) fn download_source_policy(
        &self,
        profile: PlaybackProfile,
    ) -> Result<SourcePolicyReply> {
        let response: SourcePolicyReply =
            self.source_request(profile, "v1/storage/download-source-policy", "GET", None)?;
        let sources: Vec<_> = response.rules.iter().map(|rule| rule.source).collect();
        AudioSource::validate(&sources)?;
        if response.version <= 0
            || response
                .rules
                .iter()
                .any(|rule| rule.operation != "download" || rule.priority > 100)
        {
            return Err(AccountError::UNEXPECTED);
        }
        Ok(response)
    }

    pub(crate) fn download_source_status(
        &self,
        profile: PlaybackProfile,
        operation_id: Uuid,
    ) -> Result<SourceStatusReply> {
        if operation_id.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let response: SourceStatusReply = self.source_request(
            profile,
            &format!("v1/storage/downloads/{operation_id}"),
            "GET",
            None,
        )?;
        response.validate()
    }
}

#[cfg(test)]
mod tests;
