//! Internal input contract for future recommenders; it does not rank tracks.
use std::future::Future;

use super::{valid_external_id, Snapshot};

mod snapshot;

pub const MAX_FEATURE_BATCH: usize = 32;
pub const MAX_CANDIDATES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordingRef<'a> {
    Canonical(&'a str),
    Catalog {
        namespace: &'a str,
        external_id: &'a str,
    },
}

impl<'a> RecordingRef<'a> {
    pub fn canonical(id: &'a str) -> Self {
        Self::Canonical(id)
    }

    pub fn catalog(namespace: &'a str, external_id: &'a str) -> Self {
        Self::Catalog {
            namespace,
            external_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CandidateLimit(usize);

impl CandidateLimit {
    pub fn new(limit: usize) -> Result<Self, SignalError> {
        (1..=MAX_CANDIDATES)
            .contains(&limit)
            .then_some(Self(limit))
            .ok_or(SignalError::Limit)
    }

    pub fn get(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalError {
    Limit,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalKind {
    RawAudioFeatures,
    ArtistContext,
    AcousticEmbedding,
    CollaborativeEmbedding,
    AudioAnalysisEmbedding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalSpace {
    pub kind: SignalKind,
    pub provider: String,
    pub model: String,
    pub version: String,
}

/// Identity evidence only, not a numeric score or a statement of audio availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    ExactCatalogRef,
    VerifiedCanonicalLink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub space: SignalSpace,
    pub dataset_revision: String,
    pub confidence: Confidence,
}

impl Provenance {
    pub fn is_comparable_to(&self, other: &Self) -> bool {
        self.space == other.space && self.dataset_revision == other.dataset_revision
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Observation<T> {
    pub value: T,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Default, PartialEq, sqlx::FromRow)]
pub struct AudioFeatures {
    pub tempo_bpm: Option<u16>,
    pub key: Option<u8>,
    pub mode: Option<u8>,
    pub time_signature: Option<u8>,
    pub danceability: Option<f64>,
    pub energy: Option<f64>,
    pub speechiness: Option<f64>,
    pub acousticness: Option<f64>,
    pub instrumentalness: Option<f64>,
    pub liveness: Option<f64>,
    pub valence: Option<f64>,
    pub loudness_db: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogCandidate {
    pub namespace: String,
    pub external_id: String,
}

/// Feature results preserve input order (including misses and duplicates).
/// Candidate retrieval is bounded and does not mean playback or persistence is allowed.
pub trait SignalProvider {
    fn features(
        &mut self,
        refs: &[RecordingRef<'_>],
    ) -> impl Future<Output = Result<Vec<Option<Observation<AudioFeatures>>>, SignalError>> + Send;

    fn candidates(
        &mut self,
        seed: RecordingRef<'_>,
        limit: CandidateLimit,
    ) -> impl Future<Output = Result<Vec<Observation<CatalogCandidate>>, SignalError>> + Send;
}

pub struct NoSignals;

impl SignalProvider for NoSignals {
    async fn features(
        &mut self,
        refs: &[RecordingRef<'_>],
    ) -> Result<Vec<Option<Observation<AudioFeatures>>>, SignalError> {
        check_batch(refs)?;
        Ok(vec![None; refs.len()])
    }

    async fn candidates(
        &mut self,
        _seed: RecordingRef<'_>,
        _limit: CandidateLimit,
    ) -> Result<Vec<Observation<CatalogCandidate>>, SignalError> {
        Ok(Vec::new())
    }
}

/// Borrows a single opened generation for all reads. The owner of canonical identity
/// supplies only an unambiguous, verified Spotify link after following redirects.
/// Returning None for unknown/provisional evidence leaves the canonical seed untouched.
pub struct SnapshotSignals<'a, F> {
    snapshot: &'a mut Snapshot,
    verified_spotify_link: F,
}

impl<'a, F: Fn(&str) -> Option<&'a str>> SnapshotSignals<'a, F> {
    pub fn new(snapshot: &'a mut Snapshot, verified_spotify_link: F) -> Self {
        Self {
            snapshot,
            verified_spotify_link,
        }
    }

    fn resolve<'r>(&self, reference: RecordingRef<'r>) -> Option<(&'r str, Confidence)>
    where
        'a: 'r,
    {
        let (key, confidence) = match reference {
            RecordingRef::Catalog {
                namespace: "spotify",
                external_id,
            } => (external_id, Confidence::ExactCatalogRef),
            RecordingRef::Canonical(id) => (
                (self.verified_spotify_link)(id)?,
                Confidence::VerifiedCanonicalLink,
            ),
            _ => return None,
        };
        valid_external_id(key).then_some((key, confidence))
    }
}

fn check_batch(refs: &[RecordingRef<'_>]) -> Result<(), SignalError> {
    if refs.len() > MAX_FEATURE_BATCH {
        return Err(SignalError::Limit);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
