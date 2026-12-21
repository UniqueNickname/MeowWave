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
        let resolved = |row: &store::Decision| {
            let &(left, first_key) = visible.get(row.first_release_id.as_str())?;
            let &(right, second_key) = visible.get(row.second_release_id.as_str())?;
            (first_key == row.first_artist_key && second_key == row.second_artist_key)
                .then_some((left, right))
        };
        let mut scoped = Vec::new();
        for row in rows {
            let Some((left, right)) = resolved(&row) else {
                continue;
            };
            if !row.active {
                self.vetoed.insert(ordered(left, right));
                scoped.push(row);
            } else {
                let compatible = compatible_card_editions(&cards[left], &cards[right]);
                if row.revision > 0 || !compatible {
                    self.protected.extend([left, right]);
                }
                if compatible {
                    scoped.push(row);
                }
            }
        }
        let edges = store::projection(Vec::new(), &scoped);
        let mut components: Vec<BTreeSet<usize>> = Vec::new();
        for (a, b) in edges {
            let mut pending = BTreeSet::from([visible[a.as_str()].0, visible[b.as_str()].0]);
            components.retain(|component| {
                if component.is_disjoint(&pending) {
                    true
                } else {
                    pending.extend(component);
                    false
                }
            });
            components.push(pending);
        }
        for component in components {
            // Every currently visible member must still be compatible. Do
            // not use a bridge through an incompatible edition.
            if component.iter().any(|&i| {
                component.range(i + 1..).any(|&j| {
                    self.vetoed.contains(&(i, j)) || !compatible_card_editions(&cards[i], &cards[j])
                })
            }) {
                continue;
            }
            for &i in &component {
                self.pairs.extend(component.range(i + 1..).map(|&j| (i, j)));
            }
            let title = scoped
                .iter()
                .filter(|row| row.active)
                .filter(|row| {
                    resolved(row)
                        .is_some_and(|(i, j)| component.contains(&i) && component.contains(&j))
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
