//! SQLite journal for private lyric overrides, scoped to an authoritative source.
//! The source text and provider cache are never written by this module.

use std::fmt::Write as _;

use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{Connection, Row, SqliteConnection};
use uuid::Uuid;

const HISTORY: u64 = 16;
const MAX_SCOPES: i64 = 2048;
const MAX_LINE_COUNT: usize = 5000;
const MAX_TEXT_BYTES: usize = 32 * 1024;
const MAX_JSON_BYTES: usize = 65536;
const MAX_OFFSET_MS: i32 = 5000;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Source {
    Lrclib,
    LocalAlignment,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Self::Lrclib => "lrclib",
            Self::LocalAlignment => "local_alignment",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Scope {
    pub key: String,
    pub recording_id: Uuid,
    pub audio_hash: String,
    pub variant_hash: String,
    pub source: Source,
    pub line_count: usize,
}

impl Scope {
    fn validate(&self) -> Result<(), EditError> {
        if self.recording_id.is_nil()
            || !valid_digest(&self.key)
            || !valid_digest(&self.audio_hash)
            || !valid_digest(&self.variant_hash)
            || !(1..=MAX_LINE_COUNT).contains(&self.line_count)
        {
            return Err(EditError::InvalidInput);
        }
        Ok(())
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|value| value.is_ascii_digit() || (b'a'..=b'f').contains(&value))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct EditState {
    pub revision: u64,
    pub offset_ms: i32,
    pub locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<String>>,
}

#[derive(Debug)]
pub(super) enum Action {
    Shift(i32),
    Reset,
    Save(Vec<String>),
    Rollback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(super) enum EditError {
    InvalidInput,
    Conflict,
    Corrupt,
    StorageUnavailable,
}

impl From<sqlx::Error> for EditError {
    fn from(_: sqlx::Error) -> Self {
        Self::StorageUnavailable
    }
}

#[derive(Serialize)]
struct Seal<'a> {
    scope: &'a Scope,
    state: &'a EditState,
    parent_digest: Option<&'a str>,
}

fn digest(
    scope: &Scope,
    state: &EditState,
    parent_digest: Option<&str>,
) -> Result<String, EditError> {
    let bytes = serde_json::to_vec(&Seal {
        scope,
        state,
        parent_digest,
    })
    .map_err(|_| EditError::InvalidInput)?;
    let mut hasher = Sha256::new();
    hasher.update(b"meowwave.lyrics.edit.v1\0");
    hasher.update(bytes);
    let mut hex = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(hex, "{byte:02x}").map_err(|_| EditError::InvalidInput)?;
    }
    Ok(hex)
}

fn valid_lines(lines: &[String], count: usize) -> bool {
    lines.len() == count
        && lines.iter().any(|line| !line.trim().is_empty())
        && lines
            .iter()
            .map(String::len)
            .try_fold(0usize, usize::checked_add)
            .is_some_and(|bytes| bytes <= MAX_TEXT_BYTES)
        && lines.iter().all(|line| {
            line.len() <= 4096
                && !line
                    .chars()
                    .any(|character| character.is_control() && character != '\t')
        })
}

async fn head(
    db: &mut SqliteConnection,
    scope: &Scope,
) -> Result<(EditState, Option<String>), EditError> {
    // Check latest + predecessor in one snapshot. Older bounded history does
    // not affect the active edit, and an absent predecessor is never accepted
    // for a noninitial head (pruning retains at least one predecessor).
    let rows = sqlx::query(
        "SELECT revision, recording_id, audio_hash, variant_hash, source,
                line_count, offset_ms, lines_json, parent_digest, digest
         FROM local_lyrics_edit_revisions
         WHERE scope_key = ? ORDER BY revision DESC LIMIT 2",
    )
    .bind(&scope.key)
    .fetch_all(db)
    .await?;
    let Some(row) = rows.first() else {
        return Ok((EditState::default(), None));
    };
    let get_string = |key| {
        row.try_get::<String, _>(key)
            .map_err(|_| EditError::Corrupt)
    };
    let get_int = |key| row.try_get::<i64, _>(key).map_err(|_| EditError::Corrupt);
    if get_string("recording_id")? != scope.recording_id.to_string()
        || get_string("audio_hash")? != scope.audio_hash
        || get_string("variant_hash")? != scope.variant_hash
        || get_string("source")? != scope.source.as_str()
        || get_int("line_count")? != scope.line_count as i64
    {
        return Err(EditError::Corrupt);
    }
    let revision = u64::try_from(get_int("revision")?).map_err(|_| EditError::Corrupt)?;
    let offset_ms = i32::try_from(get_int("offset_ms")?).map_err(|_| EditError::Corrupt)?;
    if revision == 0
        || !(-MAX_OFFSET_MS..=MAX_OFFSET_MS).contains(&offset_ms)
        || offset_ms % 100 != 0
    {
        return Err(EditError::Corrupt);
    }
    let lines = row
        .try_get::<Option<String>, _>("lines_json")
        .map_err(|_| EditError::Corrupt)?
        .map(|json| {
            if json.len() > MAX_JSON_BYTES {
                return Err(EditError::Corrupt);
            }
            let lines: Vec<String> = serde_json::from_str(&json).map_err(|_| EditError::Corrupt)?;
            if !valid_lines(&lines, scope.line_count) {
                return Err(EditError::Corrupt);
            }
            Ok(lines)
        })
        .transpose()?;
    let state = EditState {
        revision,
        offset_ms,
        locked: lines.is_some(),
        lines,
    };
    let parent = row
        .try_get::<Option<String>, _>("parent_digest")
        .map_err(|_| EditError::Corrupt)?;
    match (revision, parent.as_deref(), rows.get(1)) {
        (1, None, None) => {}
        (2.., Some(parent), Some(previous))
            if valid_digest(parent)
                && previous.try_get::<i64, _>("revision").ok()
                    == Some(i64::try_from(revision - 1).map_err(|_| EditError::Corrupt)?)
                && previous.try_get::<&str, _>("digest").ok() == Some(parent) => {}
        _ => return Err(EditError::Corrupt),
    }
    let actual = get_string("digest")?;
    if !valid_digest(&actual) || digest(scope, &state, parent.as_deref())? != actual {
        return Err(EditError::Corrupt);
    }
    Ok((state, Some(actual)))
}

pub(super) async fn read(db: &mut SqliteConnection, scope: &Scope) -> Result<EditState, EditError> {
    scope.validate()?;
    head(db, scope).await.map(|(state, _)| state)
}

pub(super) async fn commit(
    db: &mut SqliteConnection,
    scope: &Scope,
    expected_revision: u64,
    action: Action,
) -> Result<EditState, EditError> {
    scope.validate()?;
    let mut transaction = db.begin_with("BEGIN IMMEDIATE").await?;
    let (current, parent) = head(&mut transaction, scope).await?;
    if expected_revision != current.revision {
        return Err(EditError::Conflict);
    }
    let mut next = current.clone();
    match action {
        Action::Shift(delta @ (-100 | 100)) => {
            next.offset_ms += delta;
            if !(-MAX_OFFSET_MS..=MAX_OFFSET_MS).contains(&next.offset_ms) {
                return Err(EditError::InvalidInput);
            }
        }
        Action::Shift(_) => return Err(EditError::InvalidInput),
        Action::Reset => next.offset_ms = 0,
        Action::Save(lines) if valid_lines(&lines, scope.line_count) => next.lines = Some(lines),
        Action::Save(_) => return Err(EditError::InvalidInput),
        Action::Rollback => {
            next.offset_ms = 0;
            next.lines = None;
        }
    }
    next.locked = next.lines.is_some();
    if current == next {
        transaction.commit().await?;
        return Ok(current);
    }
    if current.revision == 0
        && sqlx::query_scalar::<_, i64>(
            "SELECT count(DISTINCT scope_key) FROM local_lyrics_edit_revisions",
        )
        .fetch_one(&mut *transaction)
        .await?
            >= MAX_SCOPES
    {
        // Never evict another track's current manual edit to make room.
        return Err(EditError::StorageUnavailable);
    }
    next.revision = current.revision + 1;
    let revision = i64::try_from(next.revision).map_err(|_| EditError::StorageUnavailable)?;
    let json = next
        .lines
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| EditError::InvalidInput)?;
    if json
        .as_ref()
        .is_some_and(|value| value.len() > MAX_JSON_BYTES)
    {
        return Err(EditError::InvalidInput);
    }
    let digest = digest(scope, &next, parent.as_deref())?;
    sqlx::query(
        "INSERT INTO local_lyrics_edit_revisions
            (scope_key, revision, recording_id, audio_hash, variant_hash,
             source, line_count, offset_ms, lines_json, parent_digest, digest)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&scope.key)
    .bind(revision)
    .bind(scope.recording_id.to_string())
    .bind(&scope.audio_hash)
    .bind(&scope.variant_hash)
    .bind(scope.source.as_str())
    .bind(scope.line_count as i64)
    .bind(next.offset_ms)
    .bind(json)
    .bind(parent)
    .bind(digest)
    .execute(&mut *transaction)
    .await?;
    if next.revision > HISTORY {
        sqlx::query(
            "DELETE FROM local_lyrics_edit_revisions WHERE scope_key = ? AND revision <= ?",
        )
        .bind(&scope.key)
        .bind(revision - HISTORY as i64)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(next)
}

#[cfg(test)]
mod tests;
