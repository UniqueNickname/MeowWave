//! Private, bounded directions in the existing versioned taste profile.
use std::collections::{BTreeMap, HashSet};

use sha2::{Digest, Sha256};

use super::{Deserialize, Horizon, Serialize};
use crate::vector_math::{cosine, normalize};

mod storage;
pub(super) use storage::refresh;
pub(crate) use storage::{collection_models, current_models};
#[cfg(test)]
mod tests;

const INPUT_LIMIT: usize = 96;
const CLUSTER_LIMIT: usize = 5;
const MIN_MASS: f64 = 0.55;
const MIN_MEMBER: f64 = 0.025;
const JOIN_COSINE: f64 = 0.74;
const KEEP_COSINE: f64 = 0.86;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Space {
    pub(crate) model: String,
    pub(crate) version: String,
    pub(crate) dim: usize,
    digest: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ClusterModel {
    pub(crate) model: String,
    pub(crate) version: String,
    pub(crate) dim: usize,
    #[serde(flatten)]
    private: PrivateModel,
}

#[derive(Debug, Serialize, Deserialize)]
struct PrivateModel {
    digest: String,
    directions: Vec<Direction>,
}

impl ClusterModel {
    pub(crate) fn centroids(self) -> Vec<Vec<f32>> {
        self.private
            .directions
            .into_iter()
            .map(|d| d.centroid)
            .collect()
    }

    pub(crate) fn collection_directions(&self) -> impl Iterator<Item = (&str, &[f32], f64)> {
        self.private
            .directions
            .iter()
            .map(|d| (d.id.as_str(), d.centroid.as_slice(), d.mass))
    }

    fn space(&self) -> Space {
        Space {
            model: self.model.clone(),
            version: self.version.clone(),
            dim: self.dim,
            digest: self.private.digest.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Direction {
    id: String,
    centroid: Vec<f32>,
    mass: f64,
    members: Vec<Member>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Member {
    recording: String,
    checksum: String,
}

#[derive(Clone)]
struct Observation {
    member: Member,
    work: String,
    direction: Vec<f32>,
    mass: f64,
}

fn shortlist(short: &Horizon, long: &Horizon) -> Vec<(String, f64)> {
    let mut ratings = BTreeMap::<String, f64>::new();
    for (horizon, factor) in [(short, 0.65), (long, 0.35)] {
        for row in &horizon.recordings {
            let effective = row.mass.ln_1p().min(2.0) * (1.0 - row.negative).powi(2);
            *ratings.entry(row.id.clone()).or_default() += factor * effective;
        }
    }
    let mut ratings: Vec<_> = ratings
        .into_iter()
        .filter(|(_, mass)| *mass >= MIN_MEMBER)
        .collect();
    ratings.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.cmp(b)));
    ratings.truncate(INPUT_LIMIT);
    ratings
}

struct Group<'a> {
    anchor: &'a Observation,
    points: Vec<&'a Observation>,
    sum: Vec<f32>,
}

impl<'a> Group<'a> {
    fn new(anchor: &'a Observation) -> Self {
        Self {
            anchor,
            points: vec![anchor],
            sum: anchor
                .direction
                .iter()
                .map(|x| x * anchor.mass as f32)
                .collect(),
        }
    }

    fn add(&mut self, track: &'a Observation) {
        self.points.push(track);
        for (sum, x) in self.sum.iter_mut().zip(&track.direction) {
            *sum += x * track.mass as f32;
        }
    }
}

fn fit(observations: &[Observation], previous: &[Direction], namespace: &str) -> Vec<Direction> {
    let mut ordered: Vec<_> = observations
        .iter()
        .filter(|o| o.mass >= MIN_MEMBER)
        .collect();
    ordered.sort_by(|a, b| {
        b.mass
            .total_cmp(&a.mass)
            .then(a.member.recording.cmp(&b.member.recording))
    });
    let mut independent = HashSet::new();
    ordered.retain(|o| independent.insert(&o.work));

    let mut groups = Vec::<Group>::new();
    for point in ordered {
        // Fixed anchor prevents a chain of borderline examples bridging different tastes.
        let match_group = groups
            .iter()
            .enumerate()
            .filter_map(|(index, group)| {
                let score = cosine(&point.direction, &group.anchor.direction)?;
                (score >= JOIN_COSINE).then_some((index, score))
            })
            .max_by(|(a, x), (b, y)| x.total_cmp(y).then(b.cmp(a)));
        if let Some((index, _)) = match_group {
            groups[index].add(point);
        } else {
            groups.push(Group::new(point));
        }
    }

    let mut directions: Vec<_> = groups
        .into_iter()
        .filter_map(|group| {
            let mass = group.points.iter().map(|o| o.mass).sum::<f64>();
            if group.points.len() < 2 || mass < MIN_MASS {
                return None;
            }
            let centroid = normalize(group.sum)?;
            let mut members: Vec<_> = group.points.into_iter().map(|o| o.member.clone()).collect();
            members.sort_by(|a, b| a.recording.cmp(&b.recording));
            let id =
                hash_id(&[namespace.as_bytes(), b"\0", members[0].recording.as_bytes()].concat());
            Some(Direction {
                id,
                centroid,
                mass,
                members,
            })
        })
        .collect();
    directions.sort_by(|a, b| b.mass.total_cmp(&a.mass).then(a.id.cmp(&b.id)));
    directions.truncate(CLUSTER_LIMIT);
    retain_identities(&mut directions, previous);
    directions
}

fn retain_identities(current: &mut [Direction], previous: &[Direction]) {
    let mut matches = Vec::new();
    for (index, new) in current.iter().enumerate() {
        for (old_index, old) in previous.iter().enumerate() {
            let Some(similarity) = cosine(&new.centroid, &old.centroid) else {
                continue;
            };
            let overlap = old
                .members
                .iter()
                .filter(|member| {
                    new.members
                        .binary_search_by(|candidate| candidate.recording.cmp(&member.recording))
                        .is_ok()
                })
                .count();
            if overlap > 0 && similarity >= KEEP_COSINE {
                matches.push((overlap, similarity, index, old_index));
            }
        }
    }
    // A split keeps the prior ID on the largest overlap only; during a merge
    // one predecessor survives. Stable ties favor the stronger new direction.
    matches.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.total_cmp(&a.1))
            .then(a.2.cmp(&b.2))
            .then(previous[a.3].id.cmp(&previous[b.3].id))
    });
    let (mut used_new, mut used_old) = (HashSet::new(), HashSet::new());
    for (_, _, index, old) in matches {
        if !used_new.contains(&index) && !used_old.contains(&old) {
            current[index].id.clone_from(&previous[old].id);
            used_new.insert(index);
            used_old.insert(old);
        }
    }
    // A new anchor may have named a different direction in the previous fit.
    // A rejected or retired predecessor cannot be recovered just because
    // the same recording happened to seed an acoustically different cluster.
    let mut ids: HashSet<_> = previous.iter().map(|d| d.id.clone()).collect();
    ids.extend(used_new.iter().map(|&i| current[i].id.clone()));
    for (index, cluster) in current.iter_mut().enumerate() {
        if used_new.contains(&index) {
            continue;
        }
        while !ids.insert(cluster.id.clone()) {
            cluster.id = hash_id(cluster.id.as_bytes());
        }
    }
}

fn hash_id(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
