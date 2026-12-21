//! Name a published mix from its selected recordings, never from its vector alone.
use std::collections::{HashMap, HashSet};

use meowwave_native_music::catalog_snapshot::signals::AudioFeatures;
use serde_json::{json, Value};
use sqlx::SqliteConnection;

use crate::recommendations::{generation, pipeline, Candidate};

type Mix = (String, Option<i64>, Vec<Candidate>);

#[derive(Default)]
pub(super) struct Evidence {
    templates: Vec<pipeline::Template>,
    measurements: HashMap<String, AudioFeatures>,
    names: HashMap<String, String>,
    used: HashSet<String>,
}

impl Evidence {
    pub(super) async fn read(db: &mut SqliteConnection, mixes: &[Mix]) -> Self {
        if mixes.is_empty() {
            return Self::default();
        }
        // Interleave slots so the shared measurement budget is not spent on
        // the first mix alone. Metadata only, no source lookup or new weighting.
        let count = mixes
            .iter()
            .map(|(_, _, tracks)| tracks.len())
            .max()
            .unwrap_or(0);
        let tracks: Vec<_> = (0..count)
            .flat_map(|i| mixes.iter().filter_map(move |(_, _, items)| items.get(i)))
            .collect();
        let measurements =
            generation::thematic_measurements(db, tracks.iter().map(|c| c.id.as_str())).await;
        let artist_ids: HashSet<_> = tracks
            .iter()
            .filter_map(|track| track.lead_artist.as_deref())
            .collect();
        let names = if artist_ids.is_empty() {
            HashMap::new()
        } else {
            let keys = json!(artist_ids);
            sqlx::query_as("SELECT a.id,a.name FROM artists a JOIN json_each(?) j ON j.value=a.id")
                .bind(keys.to_string())
                .fetch_all(&mut *db)
                .await
                .unwrap_or_default()
                .into_iter()
                .collect()
        };
        Self {
            templates: pipeline::templates(db).await.unwrap_or_default(),
            measurements,
            names,
            used: HashSet::new(),
        }
    }

    pub(super) fn describe(&mut self, tracks: &[Candidate], number: i64) -> Value {
        let known = tracks.iter().filter(|track| track.familiar).count();
        let mut result = json!({"mix_number": number, "familiar_count": known, "new_count": tracks.len() - known});
        let matched = self
            .templates
            .iter()
            .filter(|template| !self.used.contains(&template.title_key))
            .filter_map(|template| {
                let predicate = &template.predicate;
                let mut artists = HashSet::new();
                let mut matches = 0;
                for track in tracks {
                    if matches!(
                        pipeline::assess(predicate, track, self.measurements.get(&track.id)),
                        pipeline::ThemeMatch::Tagged | pipeline::ThemeMatch::Measured
                    ) {
                        matches += 1;
                        if let Some(artist) = track.lead_artist.as_deref() {
                            artists.insert(artist);
                        }
                    }
                }
                // Unknowns count against coverage. Multiple recordings by one
                // artist do not independently establish a mix-wide label.
                strong_support(matches, tracks.len(), artists.len()).then(|| {
                    let combined = predicate.decade.is_some() && !predicate.tags_any.is_empty();
                    (
                        combined,
                        matches,
                        artists.len(),
                        template.title_key.as_str(),
                    )
                })
            })
            .max_by(|a, b| {
                (a.0, a.1, a.2)
                    .cmp(&(b.0, b.1, b.2))
                    .then_with(|| b.3.cmp(a.3))
            });
        if let Some((_, _, _, name)) = matched {
            self.used.insert(name.into());
            result["title_key"] = json!(name);
        }
        let mut seen = HashSet::new();
        let artists: Vec<_> = tracks
            .iter()
            .filter_map(|track| {
                self.names
                    .get(track.lead_artist.as_ref()?)
                    .map(String::as_str)
            })
            .map(str::trim)
            .filter(|name| !name.is_empty() && name.chars().count() <= 120)
            .filter(|name| seen.insert(name.to_lowercase()))
            .take(4)
            .collect();
        if !artists.is_empty() {
            result["preview_artists"] = json!(artists.iter().take(3).collect::<Vec<_>>());
            result["more_artists"] = json!(artists.len() > 3);
        }
        result
    }
}

fn strong_support(matches: usize, total: usize, distinct_artists: usize) -> bool {
    matches >= 3 && 3 * matches >= 2 * total && distinct_artists >= 2
}

#[cfg(test)]
mod tests {
    use super::strong_support;

    #[test]
    fn a_label_needs_two_thirds_of_all_tracks_and_independent_artists() {
        assert!(strong_support(8, 12, 4));
        assert!(!strong_support(7, 12, 4));
        assert!(!strong_support(8, 12, 1));
        assert!(!strong_support(2, 3, 2));
    }
}
