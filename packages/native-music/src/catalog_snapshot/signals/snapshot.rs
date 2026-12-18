use super::*;

impl<F> SnapshotSignals<'_, F> {
    fn provenance(&self, kind: SignalKind, model: &str, confidence: Confidence) -> Provenance {
        Provenance {
            space: SignalSpace {
                kind,
                provider: "local_catalog".into(),
                model: model.into(),
                version: "1".into(),
            },
            dataset_revision: self.snapshot.id.clone(),
            confidence,
        }
    }
}

impl<'a, F: Fn(&str) -> Option<&'a str> + Send> SignalProvider for SnapshotSignals<'a, F> {
    async fn features(
        &mut self,
        refs: &[RecordingRef<'_>],
    ) -> Result<Vec<Option<Observation<AudioFeatures>>>, SignalError> {
        check_batch(refs)?;
        let mut result = Vec::with_capacity(refs.len());
        for reference in refs {
            let Some((external_id, confidence)) = self.resolve(*reference) else {
                result.push(None);
                continue;
            };
            // CASE guards integral columns before decoding narrow unsigned SQL types.
            let row = sqlx::query_as::<_, AudioFeatures>(
                "SELECT CASE WHEN tempo BETWEEN 1 AND 32767 THEN tempo END AS tempo_bpm,
                    CASE WHEN key BETWEEN 0 AND 11 THEN key END AS key,
                    CASE WHEN mode BETWEEN 0 AND 1 THEN mode END AS mode,
                    CASE WHEN time_signature BETWEEN 1 AND 127 THEN time_signature END AS time_signature,
                    danceability, energy, speechiness, acousticness, instrumentalness,
                    liveness, valence, loudness AS loudness_db
                 FROM track t JOIN audio_features f ON f.track_id=t.id WHERE t.external_id=?",
            )
            .bind(external_id)
            .fetch_optional(&mut self.snapshot.db)
            .await
            .map_err(|_| SignalError::Unavailable)?;
            result.push(
                row.and_then(AudioFeatures::validated)
                    .map(|value| Observation {
                        value,
                        provenance: self.provenance(
                            SignalKind::RawAudioFeatures,
                            "snapshot_audio_features",
                            confidence,
                        ),
                    }),
            );
        }
        Ok(result)
    }

    async fn candidates(
        &mut self,
        seed: RecordingRef<'_>,
        limit: CandidateLimit,
    ) -> Result<Vec<Observation<CatalogCandidate>>, SignalError> {
        let Some((external_id, confidence)) = self.resolve(seed) else {
            return Ok(Vec::new());
        };
        // Reuse track_artist(artist_id,id), preserving index order with no global scan/sort.
        // Limit includes the seed if it would occur in the first index range.
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT external_id FROM track
             WHERE artist_id=(SELECT artist_id FROM track WHERE external_id=?)
             ORDER BY id LIMIT ?",
        )
        .bind(external_id)
        .bind((limit.get() + 1) as i64)
        .fetch_all(&mut self.snapshot.db)
        .await
        .map_err(|_| SignalError::Unavailable)?;
        let provenance =
            self.provenance(SignalKind::ArtistContext, "same_primary_artist", confidence);
        Ok(ids
            .into_iter()
            .filter(|id| id != external_id && valid_external_id(id))
            .take(limit.get())
            .map(|external_id| Observation {
                value: CatalogCandidate {
                    namespace: "spotify".into(),
                    external_id,
                },
                provenance: provenance.clone(),
            })
            .collect())
    }
}

impl AudioFeatures {
    fn validated(mut self) -> Option<Self> {
        for value in [
            &mut self.danceability,
            &mut self.energy,
            &mut self.speechiness,
            &mut self.acousticness,
            &mut self.instrumentalness,
            &mut self.liveness,
            &mut self.valence,
        ] {
            *value = value.filter(|number| (0.0..=1.0).contains(number));
        }
        self.loudness_db = self.loudness_db.filter(|number| number.is_finite());
        (self != Self::default()).then_some(self)
    }
}
