//! Apply persisted artist-scoped release choices only to scoped, current search hits.
use super::*;
use crate::catalog::{
    artist_evidence::manual::compatible_card_editions, artist_identity_groups,
    metadata_api::release_decisions as store,
};
use meowwave_native_music::provider_registry::central::SourceOperation;

const MAX_SCOPED_CARDS: usize = 120;

#[derive(Default)]
pub(super) struct SearchDecisions {
    pub(super) pairs: BTreeSet<(usize, usize)>,
    pub(super) titles: BTreeMap<usize, (i64, String)>,
    roots: BTreeMap<usize, String>,
    protected: BTreeSet<usize>,
    vetoed: BTreeSet<(usize, usize)>,
    unavailable: bool,
}

type Visible<'a> = BTreeMap<&'a str, (usize, &'a str)>;

fn ordered(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

impl SearchDecisions {
    pub(super) async fn load(catalog: &Catalog, cards: &[DiscoveryAlbum]) -> Self {
        match Self::try_load(catalog, cards).await {
            Ok(loaded) => loaded,
            Err(_) => Self {
                unavailable: true,
                ..Default::default()
            },
        }
    }

    async fn try_load(
        catalog: &Catalog,
        cards: &[DiscoveryAlbum],
    ) -> Result<Self, crate::auth::AuthFailure> {
        let inputs: Vec<_> = cards
            .iter()
            .enumerate()
            .filter_map(|(index, card)| {
                Some((
                    index,
                    card,
                    source(card)?,
                    card.artist.as_ref()?.id.as_str(),
                ))
            })
            .take(MAX_SCOPED_CARDS)
            .collect();
        if inputs.len() < 2 {
            return Ok(Self::default());
        }
        let mut tx = catalog.database.begin().await?;
        let allowed = crate::source_policy::in_transaction(&mut tx).await?;
        let artist_keys: Vec<_> = inputs.iter().map(|(_, _, _, key)| *key).collect();
        let roots = artist_identity_groups::resolve_keys(&mut tx, &artist_keys).await?;
        let mut groups = BTreeMap::<&str, Visible<'_>>::new();
        let mut output = Self::default();
        for (index, card, source, key) in inputs {
            if !allowed.allows(SourceOperation::Metadata, source) {
                output.protected.insert(index);
                continue;
            }
            if let Some(root) = roots.get(key) {
                output.roots.insert(index, root.clone());
                groups
                    .entry(root)
                    .or_default()
                    .insert(&card.id, (index, key));
            }
        }
        for (root, visible) in groups {
            if visible.len() >= 2 {
                let rows = store::decisions(&mut tx, root).await?;
                output.apply_rows(cards, &visible, rows);
                let rejected: Vec<store::Pair> = sqlx::query_as(
                    "SELECT first_release_id,second_release_id FROM artist_release_auto_rejections WHERE artist_id=?",
                )
                .bind(root)
                .fetch_all(&mut *tx)
                .await?;
                for (a, b) in rejected {
                    if let Some((&(i, _), &(j, _))) =
                        visible.get(a.as_str()).zip(visible.get(b.as_str()))
                    {
                        // Existing explicit decisions still win; do not re-nominate a disproved automatic pair.
                        if !output.pairs.contains(&ordered(i, j)) {
                            output.vetoed.insert(ordered(i, j));
                        }
                    }
                }
            }
        }
        tx.commit().await?;
        Ok(output)
    }

    fn apply_rows(
        &mut self,
        cards: &[DiscoveryAlbum],
        visible: &Visible<'_>,
        rows: Vec<store::Decision>,
    ) {
        let mut scoped = Vec::new();
        for row in rows {
            let left = visible.get(row.first_release_id.as_str());
            let right = visible.get(row.second_release_id.as_str());
            // The store already checked both exact profile keys against the
            // current artist root. A hidden intermediary may carry a saved
            // equivalence, but mismatched visible credit keys cannot.
            if left.is_some_and(|(_, key)| *key != row.first_artist_key)
                || right.is_some_and(|(_, key)| *key != row.second_artist_key)
            {
                continue;
            }
            if !row.active {
                if let Some((&(i, _), &(j, _))) = left.zip(right) {
                    self.vetoed.insert(ordered(i, j));
                }
                scoped.push(row);
                continue;
            }
            let compatible = left
                .zip(right)
                .is_none_or(|(&(i, _), &(j, _))| compatible_card_editions(&cards[i], &cards[j]));
            if row.revision > 0 || !compatible {
                self.protected
                    .extend(left.into_iter().chain(right).map(|(i, _)| *i));
            }
            if compatible {
                scoped.push(row);
            }
        }
        let edges = store::projection(Vec::new(), &scoped);
        let mut components: Vec<BTreeSet<String>> = Vec::new();
        for (a, b) in edges {
            let mut pending = BTreeSet::from([a, b]);
            components.retain(|component| {
                if component.is_disjoint(&pending) {
                    true
                } else {
                    pending.extend(component.iter().cloned());
                    false
                }
            });
            components.push(pending);
        }
        for members in components {
            let component: BTreeSet<_> = members
                .iter()
                .filter_map(|id| visible.get(id.as_str()).map(|(i, _)| *i))
                .collect();
            // Every currently visible member must still be compatible. Do
            // not use an absent provider to bridge an explicit veto or a
            // currently incompatible edition.
            if component.len() < 2
                || component.iter().any(|&i| {
                    component.range(i + 1..).any(|&j| {
                        self.vetoed.contains(&(i, j))
                            || !compatible_card_editions(&cards[i], &cards[j])
                    })
                })
            {
                continue;
            }
            for &i in &component {
                self.pairs.extend(component.range(i + 1..).map(|&j| (i, j)));
            }
            let title = scoped
                .iter()
                .filter(|row| {
                    row.active
                        && members.contains(&row.first_release_id)
                        && members.contains(&row.second_release_id)
                })
                .filter_map(|row| {
                    row.retained_title
                        .as_ref()
                        .map(|title| (row.revision, title))
                })
                .max_by_key(|(revision, _)| *revision);
            if let Some((revision, title)) = title {
                for index in component {
                    self.titles.insert(index, (revision, title.clone()));
                }
            }
        }
    }

    pub(super) fn known_components(&self, cards: &[DiscoveryAlbum]) -> BTreeMap<String, String> {
        let mut first = BTreeMap::<usize, usize>::new();
        // apply_rows materializes every pair in each verified component.
        for &(a, b) in &self.pairs {
            first.entry(a).or_insert(a);
            first.entry(b).and_modify(|i| *i = (*i).min(a)).or_insert(a);
        }
        first
            .into_iter()
            .map(|(i, root)| (cards[i].id.clone(), cards[root].id.clone()))
            .collect()
    }

    pub(super) fn common_root(&self, a: usize, b: usize) -> Option<&str> {
        let root = self.roots.get(&a)?;
        (self.roots.get(&b) == Some(root)).then_some(root.as_str())
    }

    pub(super) fn skip(&self, a: usize, b: usize) -> bool {
        self.unavailable
            || self.vetoed.contains(&ordered(a, b))
            || self.pairs.contains(&ordered(a, b))
            || self.protected.contains(&a)
            || self.protected.contains(&b)
            || self
                .roots
                .get(&a)
                .zip(self.roots.get(&b))
                .is_some_and(|(x, y)| x != y)
    }

    pub(super) async fn persist(
        mut self,
        catalog: &Catalog,
        cards: &[DiscoveryAlbum],
        proven: Vec<(usize, usize)>,
    ) -> Self {
        let mut pending = BTreeMap::<String, Vec<store::Pair>>::new();
        let mut volatile = Vec::new();
        let keys: BTreeMap<_, _> = cards
            .iter()
            .filter_map(|card| Some((card.id.as_str(), card.artist.as_ref()?.id.as_str())))
            .collect();
        for (a, b) in proven {
            if let Some(root) = self.common_root(a, b) {
                pending
                    .entry(root.to_owned())
                    .or_default()
                    .push((cards[a].id.clone(), cards[b].id.clone()));
            } else {
                volatile.push((a, b));
            }
        }
        if !pending.is_empty() {
            for (root, edges) in pending {
                if let Err(error) = store::save_verified(catalog, &root, edges, &keys).await {
                    if crate::metadata::debug_enabled() {
                        eprintln!("Search release identity: save skipped ({error:?})");
                    }
                }
            }
            self = Self::load(catalog, cards).await;
        }
        for (a, b) in volatile {
            if !self.skip(a, b) && self.common_root(a, b).is_none() {
                self.pairs.insert((a, b));
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;

    fn card(id: &str, owner: &str) -> DiscoveryAlbum {
        DiscoveryAlbum {
            import_track_count: None,
            id: id.into(),
            title: "Example".into(),
            artist: Some(DiscoveryArtist {
                id: owner.into(),
                name: "Artist".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: None,
            release_date: Some("2024-02-03".into()),
            release_type: Some("album".into()),
        }
    }

    fn edge(a: &str, b: &str, ak: &str, bk: &str, active: bool) -> store::Decision {
        store::Decision {
            first_release_id: a.into(),
            second_release_id: b.into(),
            first_artist_key: ak.into(),
            second_artist_key: bk.into(),
            active,
            revision: i64::from(!active),
            retained_title_release_id: None,
            retained_title: None,
        }
    }

    #[test]
    fn replays_persisted_group_when_the_intermediate_provider_is_not_in_search() {
        let mut cards = [card("mc-a-1", "mc-b-1"), card("ne-a-3", "ne-b-3")];
        let visible = BTreeMap::from([("mc-a-1", (0, "mc-b-1")), ("ne-a-3", (1, "ne-b-3"))]);
        let rows = || {
            vec![
                edge("2", "mc-a-1", "1", "mc-b-1", true),
                edge("2", "ne-a-3", "1", "ne-b-3", true),
            ]
        };
        let mut known = SearchDecisions::default();
        known.apply_rows(&cards, &visible, rows());
        assert_eq!(known.pairs, BTreeSet::from([(0, 1)]));
        let mut disputed = rows();
        disputed.push(edge("mc-a-1", "ne-a-3", "mc-b-1", "ne-b-3", false));
        let mut known = SearchDecisions::default();
        known.apply_rows(&cards, &visible, disputed);
        assert!(known.pairs.is_empty());
        cards[1].title = "Example (Live)".into();
        let mut known = SearchDecisions::default();
        known.apply_rows(&cards, &visible, rows());
        assert!(known.pairs.is_empty());
    }
}
