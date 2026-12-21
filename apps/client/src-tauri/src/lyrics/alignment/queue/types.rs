use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lyrics::alignment) struct JobInput {
    pub recording_id: Uuid,
    pub query: LyricsQuery,
    pub source_hash: String,
    pub audio_hash: String,
}

impl JobInput {
    pub(super) fn validate(&self) -> Result<String, QueueError> {
        let digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        };
        let query = serde_json::to_string(&self.query).map_err(|_| QueueError::InvalidInput)?;
        if self.recording_id.is_nil()
            || self.query.title.trim().is_empty()
            || self.query.artist.trim().is_empty()
            || self.query.title.len() > 512
            || self.query.artist.len() > 512
            || self.query.title.chars().any(char::is_control)
            || self.query.artist.chars().any(char::is_control)
            || query.len() > 4096
            || !digest(&self.source_hash)
            || !digest(&self.audio_hash)
        {
            return Err(QueueError::InvalidInput);
        }
        Ok(query)
    }
}

#[derive(Debug)]
pub(in crate::lyrics::alignment) struct Claim {
    pub id: Uuid,
    pub input: JobInput,
    pub(super) token: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub(in crate::lyrics::alignment) enum State {
    Queued,
    Running,
    Paused,
    Ready,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::lyrics::alignment) enum Action {
    Pause,
    Resume,
    Cancel,
    Retry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[sqlx(rename_all = "SCREAMING_SNAKE_CASE")]
pub(in crate::lyrics::alignment) enum Failure {
    ModelUnavailable,
    InvalidInput,
    UnsupportedAudio,
    UnsupportedText,
    LowConfidence,
    AlignmentFailed,
    AudioChanged,
    SourceChanged,
    Timeout,
    ResourceLimit,
    Interrupted,
    Cancelled,
    DecoderUnavailable,
    AudioUnavailable,
    SourceUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(in crate::lyrics::alignment) enum QueueError {
    InvalidInput,
    Full,
    NotFound,
    InvalidState,
    StorageUnavailable,
}

impl From<sqlx::Error> for QueueError {
    fn from(_: sqlx::Error) -> Self {
        Self::StorageUnavailable
    }
}

#[derive(Debug, Clone, Serialize)]
pub(in crate::lyrics::alignment) struct JobView {
    pub id: Uuid,
    pub recording_id: Uuid,
    pub title: String,
    pub state: State,
    pub error: Option<Failure>,
    pub confidence: Option<f64>,
    pub coverage: Option<f64>,
}

// These types intentionally cannot hold any lyrics text or filesystem paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::lyrics::alignment) struct Aligned {
    pub engine: String,
    pub coverage: f64,
    pub confidence: f64,
    pub lines: Vec<AlignedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::lyrics::alignment) struct AlignedLine {
    pub index: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub words: Vec<AlignedWord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::lyrics::alignment) struct AlignedWord {
    pub from: usize,
    pub to: usize,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl Aligned {
    pub(super) fn checked_json(&self) -> Result<String, Failure> {
        self.validate()?;
        let json = serde_json::to_string(self).map_err(|_| Failure::InvalidInput)?;
        if json.len() > 262_144 {
            return Err(Failure::ResourceLimit);
        }
        Ok(json)
    }

    pub(super) fn validate(&self) -> Result<(), Failure> {
        if !(0.65..=1.0).contains(&self.coverage) || !(0.60..=1.0).contains(&self.confidence) {
            return Err(Failure::LowConfidence);
        }
        if self.engine.is_empty()
            || self.engine.len() > 80
            || !self
                .engine
                .bytes()
                .all(|value| value.is_ascii_alphanumeric() || b"-._".contains(&value))
            || self.lines.is_empty()
            || self.lines.len() > 180
        {
            return Err(Failure::InvalidInput);
        }
        let mut next_index = 0;
        let mut previous_end = 0;
        let mut total_words = 0usize;
        for line in &self.lines {
            if line.index < next_index
                || line.index >= 180
                || line.start_ms < previous_end
                || line.start_ms >= line.end_ms
                || line.end_ms > 480_000
                || line.words.is_empty()
            {
                return Err(Failure::InvalidInput);
            }
            next_index = line.index + 1;
            previous_end = line.end_ms;
            total_words = total_words.saturating_add(line.words.len());
            if total_words > 1500 {
                return Err(Failure::ResourceLimit);
            }
            let mut last_end = line.start_ms;
            let mut to = 0;
            for word in &line.words {
                if word.start_ms < last_end
                    || word.start_ms >= word.end_ms
                    || word.end_ms > line.end_ms
                    || word.from < to
                    || word.from >= word.to
                    || word.to > 8192
                {
                    return Err(Failure::InvalidInput);
                }
                last_end = word.end_ms;
                to = word.to;
            }
        }
        Ok(())
    }
}
