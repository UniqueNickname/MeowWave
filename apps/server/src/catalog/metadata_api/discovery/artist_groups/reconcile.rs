use std::collections::BTreeSet;

use super::*;
mod assistant;
mod debug;

struct Node {
    root: Option<String>,
    profiles: Vec<DiscoveryArtist>,
    sources: BTreeSet<SourceId>,
    listed: bool,
}

impl Node {
    fn established(&self) -> bool {
        self.profiles.len() > 1
    }

    fn compatible(&self, other: &Self, enabled: &[SourceId]) -> bool {
        (self.listed || other.listed)
            && !(self.established() && other.established())
            && self.sources.is_disjoint(&other.sources)
            && self
                .sources
                .iter()
                .chain(&other.sources)
                .all(|source| enabled.contains(source))
    }
}

type EdgeProofs = Vec<(String, String, proof::Proof)>;
type Graph = BTreeMap<(usize, usize), EdgeProofs>;

enum Assessment {
    Proven(EdgeProofs),
    Separate,
    Unavailable,
}

async fn nodes(
    catalog: &Catalog,
    cohort: &Cohort<'_>,
    listed: &HashSet<&str>,
) -> Result<Vec<Node>, AuthFailure> {
    let mut db = catalog.database.acquire().await?;
    let roots = groups::resolve_keys(
        &mut db,
        &cohort
            .profiles
            .iter()
            .map(|artist| artist.id.as_str())
            .collect::<Vec<_>>(),
    )
    .await?;
    let mut result = Vec::<Node>::new();
    for candidate in &cohort.profiles {
        let root = roots.get(&candidate.id);
        if let Some(node) = root.and_then(|root| {
            result
                .iter_mut()
                .find(|node| node.root.as_ref() == Some(root))
        }) {
            node.listed |= listed.contains(candidate.id.as_str());
            continue;
        }
        let keys = if let Some(id) = root {
            groups::keys_for(&mut db, id).await?
        } else {
            vec![candidate.id.clone()]
        };
        let mut profiles = Vec::new();
        let mut sources = BTreeSet::new();
        for key in &keys {
            let Some(source) = groups::artist_source(key) else {
                break;
            };
            // Additional keys following a verified provider rename are
            // stored in the same root. New candidates still compete for
            // provider slots as usual.
            sources.insert(source);
            let profile = match cohort.profiles.iter().find(|artist| artist.id == *key) {
                Some(artist) => (*artist).clone(),
                None => {
                    let name: Option<String> = sqlx::query_scalar(
                        "SELECT a.name FROM discovery_artist_identities d
                         JOIN artists a ON a.id=d.artist_id WHERE d.discovery_id=?",
                    )
                    .bind(key)
                    .fetch_optional(&mut *db)
                    .await?;
                    let Some(name) = name else {
                        break;
                    };
                    DiscoveryArtist {
                        id: key.clone(),
                        name,
                        artwork: None,
                        release_count: None,
                    }
                }
            };
            profiles.push(profile);
        }
        if !profiles.is_empty() && profiles.len() == keys.len() {
            result.push(Node {
                root: root.cloned(),
                profiles,
                sources,
                listed: keys.iter().any(|key| listed.contains(key.as_str())),
            });
        }
    }
    Ok(result)
}

fn ordered(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

type Edge = (usize, usize);

// Enumerate subsets of at most twelve profiles. A verified core needs direct
// evidence inside the core; a loosely attached new source is not required
// to join, and must not prevent stronger independent matches.
// Several short releases can be misfiled on a namesake page. Such evidence
// still works if unambiguous (e.g. singles-only artists), but doesn't veto a
// stronger directly verified relationship to the very same source slot.
fn rival_blocks(
    part: &[usize],
    rival: usize,
    nodes: &[Node],
    graph: &Graph,
    unknown: &HashSet<Edge>,
) -> bool {
    let outside = &nodes[rival];
    if part
        .iter()
        .all(|&i| nodes[i].sources.is_disjoint(&outside.sources))
    {
        return false;
    }
    let edges: Vec<_> = part
        .iter()
        .filter(|&&i| nodes[i].sources.is_disjoint(&outside.sources))
        .map(|&i| ordered(i, rival))
        .collect();
    if !edges.is_empty() && edges.iter().all(|edge| unknown.contains(edge)) {
        return true;
    }
    edges
        .iter()
        .filter_map(|edge| graph.get(edge))
        .any(|votes| {
            votes.is_empty()
                || votes.iter().any(|(left, right, vote)| {
                    let (other, alternative) =
                        if outside.profiles.iter().any(|profile| profile.id == *left) {
                            (right.as_str(), left.as_str())
                        } else {
                            (left.as_str(), right.as_str())
                        };
                    let slot = groups::artist_source(alternative);
                    !part
                        .iter()
                        .flat_map(|&i| &nodes[i].profiles)
                        .filter(|profile| groups::artist_source(&profile.id) == slot)
                        .any(|confirmed| {
                            between(graph, other, &confirmed.id).is_some_and(|preferred| {
                                preferred.support.provider_slot_priority()
                                    > vote.support.provider_slot_priority()
                            })
                        })
                })
        })
}

fn weakest_proof(graph: &Graph, part: &[usize]) -> Option<proof::Support> {
    part.iter()
        .enumerate()
        .flat_map(|(position, &i)| part[position + 1..].iter().map(move |&j| ordered(i, j)))
        .filter_map(|key| graph.get(&key))
        .flatten()
        .map(|(_, _, proof)| proof.support)
        .min()
}

fn corroborated_core_beats_alternative(
    part: &[usize],
    other: &[usize],
    nodes: &[Node],
    graph: &Graph,
) -> bool {
    // Only choose between equally sized subsets of distinct providers.
    // Two same-source candidates still require the existing ambiguity check.
    let separate_providers = part.iter().filter(|i| !other.contains(i)).all(|&i| {
        other
            .iter()
            .filter(|j| !part.contains(j))
            .all(|&j| nodes[i].sources.is_disjoint(&nodes[j].sources))
    });
    separate_providers
        && weakest_proof(graph, part)
            .zip(weakest_proof(graph, other))
            .is_some_and(|(verified, weaker)| {
                verified >= proof::Support::IndependentFullAlbums
                    && weaker < proof::Support::IndependentFullAlbums
            })
}

fn confirmed_components(nodes: &[Node], graph: &Graph, unknown: &HashSet<Edge>) -> Vec<Vec<usize>> {
    let candidates: Vec<Vec<usize>> = (1usize..(1 << nodes.len()))
        .filter(|mask| mask.count_ones() >= 2)
        .map(|mask| {
            (0..nodes.len())
                .filter(|i| mask & (1 << i) != 0)
                .collect::<Vec<_>>()
        })
        .filter(|part| {
            let mut sources = BTreeSet::new();
            part.iter().filter(|&&i| nodes[i].established()).count() <= 1
                && part
                    .iter()
                    .flat_map(|&i| &nodes[i].sources)
                    .all(|source| sources.insert(source))
                && part.iter().enumerate().all(|(pos, &i)| {
                    part[pos + 1..]
                        .iter()
                        .all(|&j| graph.contains_key(&ordered(i, j)))
                })
        })
        .collect();
    let blocked: Vec<_> = candidates
        .iter()
        .map(|part| {
            (0..nodes.len())
                .filter(|i| !part.contains(i))
                .find(|&rival| rival_blocks(part, rival, nodes, graph, unknown))
        })
        .collect();
    let size = |part: &[usize]| part.iter().map(|&i| nodes[i].profiles.len()).sum::<usize>();
    let mut reported = 0;
    candidates
        .iter()
        .enumerate()
        .filter(|&(index, part)| {
            if let Some(rival) = blocked[index] {
                debug::selection(&mut reported, nodes, part, &[rival], "provider_slot_rival");
                return false;
            }
            let size_here = size(part);
            let independent = weakest_proof(graph, part)
                .is_some_and(|proof| proof >= proof::Support::IndependentFullAlbums);
            let competitor = candidates.iter().enumerate().find(|&(other_index, other)| {
                if index == other_index || !part.iter().any(|i| other.contains(i)) {
                    return false;
                }
                let size_other = size(other);
                if size_other > size_here {
                    // A superset that cannot be selected must not suppress
                    // its own independently verified core. Do not ignore
                    // competing affiliations, or accept an ambiguous source.
                    return !(blocked[other_index].is_some()
                        && independent
                        && part.iter().all(|i| other.contains(i)));
                }
                size_other == size_here
                    && !corroborated_core_beats_alternative(part, other, nodes, graph)
            });
            if let Some((_, other)) = competitor {
                debug::selection(&mut reported, nodes, part, other, "competing_component");
                return false;
            }
            debug::selection(&mut reported, nodes, part, &[], "selected");
            true
        })
        .map(|(_, part)| part.clone())
        .collect()
}

fn planned_pairs(nodes: &[Node], enabled: &[SourceId]) -> Option<Vec<Edge>> {
    let mut pairs: Vec<_> = nodes
        .iter()
        .enumerate()
        .flat_map(|(i, a)| {
            nodes
                .iter()
                .enumerate()
                .skip(i + 1)
                .filter_map(move |(j, b)| a.compatible(b, enabled).then_some((i, j)))
        })
        .collect();
    if pairs
        .iter()
        .map(|&(i, j)| nodes[i].profiles.len() * nodes[j].profiles.len())
        .sum::<usize>()
        > PAIRS_PER_COHORT
    {
        return None;
    }
    // Check links to already known catalog artists before unrelated pairs.
    // All contenders remain in the graph: a later conflicting or unresolved
    // profile still participates in the same ambiguity checks before writing.
    pairs.sort_by_key(|&(i, j)| !(nodes[i].root.is_some() || nodes[j].root.is_some()));
    Some(pairs)
}

pub(super) async fn compare_cohort(
    catalog: &Catalog,
    cohort: Cohort<'_>,
    listed: &HashSet<&str>,
    enabled: &[SourceId],
    deadline: Instant,
    aliases: &Aliases,
    result: &DiscoveryResult,
) -> Result<(), AuthFailure> {
    let key = format!("artist-name/{}", cohort.key);
    let Ok(Ok(_flight)) = timeout_at(deadline, catalog.artist_evidence_flight.enter(&key)).await
    else {
        debug::skipped("flight_unavailable_or_deadline");
        return Ok(());
    };
    let nodes = nodes(catalog, &cohort, listed).await?;
    let Some(pairs) = planned_pairs(&nodes, enabled) else {
        debug::skipped("pair_budget");
        return Ok(());
    };
    let cache = proof::RequestCache::for_cohort(&cohort, aliases, &result.tracks);
    // A validated model decision owns the ambiguous cohort. Missing/unavailable
    // namesakes do not veto the model, but explicit admin decisions and source
    // permissions are still checked transactionally by the existing writer.
    if let Some(selected) = Box::pin(assistant::select(
        catalog, &nodes, enabled, result, &cache, deadline,
    ))
    .await
    {
        let graph = assistant::graph(&nodes, &selected);
        for part in selected {
            let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
            let policy = crate::source_policy::in_transaction(&mut tx).await?;
            if part
                .iter()
                .flat_map(|&i| &nodes[i].sources)
                .all(|&source| policy.allows(SourceOperation::Metadata, source))
                && persist(&mut tx, &nodes, &graph, part).await?
            {
                tx.commit().await?;
            } else {
                tx.rollback().await?;
            }
        }
        return Ok(());
    }
    let matches = proof::collect(pairs.iter().map(|&(i, j)| {
        let (a, b, cache) = (&nodes[i], &nodes[j], &cache);
        async move {
            let started = Instant::now();
            let result = timeout_at(deadline, prove_edge(catalog, a, b, cache)).await;
            debug::edge(a, b, &result, started.elapsed());
            result.unwrap_or(Ok(Assessment::Unavailable))
        }
    }))
    .await;
    let mut graph = Graph::new();
    let mut unknown = HashSet::new();
    for (edge, answer) in pairs.into_iter().zip(matches) {
        match answer? {
            Assessment::Proven(evidence) => {
                graph.insert(edge, evidence);
            }
            Assessment::Unavailable => {
                unknown.insert(edge);
            }
            Assessment::Separate => {}
        }
    }
    if !unknown.is_empty() && crate::metadata::debug_enabled() {
        eprintln!("Artist identity: {} comparisons unavailable", unknown.len());
    }
    for part in confirmed_components(&nodes, &graph, &unknown) {
        let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
        let policy = crate::source_policy::in_transaction(&mut tx).await?;
        if part
            .iter()
            .flat_map(|&index| &nodes[index].sources)
            .all(|&source| policy.allows(SourceOperation::Metadata, source))
            && persist(&mut tx, &nodes, &graph, part).await?
        {
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
    }
    Ok(())
}

async fn prove_edge(
    catalog: &Catalog,
    a: &Node,
    b: &Node,
    cache: &proof::RequestCache,
) -> Result<Assessment, AuthFailure> {
    let mut evidence = Vec::new();
    for left in &a.profiles {
        for right in &b.profiles {
            {
                let mut db = catalog.database.acquire().await?;
                if groups::rejected_pair(&mut db, &left.id, &right.id).await? {
                    debug::profile(left, right, "explicitly_rejected");
                    return Ok(Assessment::Separate);
                }
            }
            match cache.compare(catalog, left, right).await {
                Ok(Some(vote)) => evidence.push((left.id.clone(), right.id.clone(), vote)),
                Ok(None) => return Ok(Assessment::Separate),
                Err(error) => {
                    debug::profile(left, right, debug::error_code(&error));
                    return Ok(Assessment::Unavailable);
                }
            }
        }
    }
    Ok(Assessment::Proven(evidence))
}

fn between<'a>(graph: &'a Graph, a: &str, b: &str) -> Option<&'a proof::Proof> {
    graph.values().flatten().find_map(|(left, right, proof)| {
        ((left == a && right == b) || (left == b && right == a)).then_some(proof)
    })
}

async fn persist(
    db: &mut sqlx::SqliteConnection,
    nodes: &[Node],
    graph: &Graph,
    mut part: Vec<usize>,
) -> Result<bool, AuthFailure> {
    part.sort_by_key(|&index| !nodes[index].established());
    let initial = &nodes[part[0]];
    let mut rest = part.into_iter().skip(1);
    let root = if let Some(root) = initial.root.as_ref().filter(|_| initial.established()) {
        if groups::keys_for(db, root).await?
            != initial
                .profiles
                .iter()
                .map(|artist| &artist.id)
                .cloned()
                .collect::<Vec<_>>()
        {
            return Ok(false);
        }
        root.clone()
    } else {
        let a = &initial.profiles[0];
        let Some(right) = rest.next() else {
            return Ok(false);
        };
        let b = &nodes[right].profiles[0];
        let Some(proof) = between(graph, &a.id, &b.id) else {
            return Ok(false);
        };
        groups::confirm(db, a.clone(), b.clone(), proof.method, &proof.editions).await?;
        let resolved = groups::resolve_keys(db, &[&a.id, &b.id]).await?;
        let Some(root) = resolved
            .get(&a.id)
            .filter(|id| Some(*id) == resolved.get(&b.id))
        else {
            return Ok(false);
        };
        root.clone()
    };
    for index in rest {
        let new = &nodes[index].profiles[0];
        let members = groups::keys_for(db, &root).await?;
        let proofs: Option<Vec<groups::ProviderProof<'_>>> = members
            .iter()
            .map(|member| {
                let vote = between(graph, &new.id, member)?;
                Some((member.as_str(), vote.method, vote.editions.as_slice()))
            })
            .collect();
        let Some(proofs) = proofs else {
            return Ok(false);
        };
        groups::extend_group(db, &root, &members, new.clone(), &proofs).await?;
        if groups::resolve_keys(db, &[&new.id]).await?.get(&new.id) != Some(&root) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests;
