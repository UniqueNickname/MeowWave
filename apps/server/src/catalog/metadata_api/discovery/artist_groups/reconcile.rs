use std::collections::BTreeSet;

use super::*;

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
            if !sources.insert(source) {
                break;
            }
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

// A chain is not enough: every provider in an automatically linked component
// needs direct evidence against every other provider. Competing same-source
// profiles cannot be separated on the basis of result order.
fn confirmed_components(nodes: &[Node], graph: &Graph) -> Vec<Vec<usize>> {
    let mut seen = HashSet::new();
    let mut confirmed = Vec::new();
    for i in 0..nodes.len() {
        if !seen.insert(i) {
            continue;
        }
        let mut component = vec![i];
        let mut pos = 0;
        while let Some(&current) = component.get(pos) {
            for candidate in 0..nodes.len() {
                if graph.contains_key(&ordered(current, candidate)) && seen.insert(candidate) {
                    component.push(candidate);
                }
            }
            pos += 1;
        }
        let namespaces: BTreeSet<_> = component
            .iter()
            .flat_map(|&index| &nodes[index].sources)
            .collect();
        let profiles: usize = component
            .iter()
            .map(|&index| nodes[index].profiles.len())
            .sum();
        if component.len() >= 2
            && namespaces.len() == profiles
            && component
                .iter()
                .filter(|&&index| nodes[index].established())
                .count()
                <= 1
            && component.iter().enumerate().all(|(index, &one)| {
                component[index + 1..]
                    .iter()
                    .all(|&other| graph.contains_key(&ordered(one, other)))
            })
        {
            confirmed.push(component);
        }
    }
    confirmed
}

pub(super) async fn compare_cohort(
    catalog: &Catalog,
    cohort: Cohort<'_>,
    listed: &HashSet<&str>,
    enabled: &[SourceId],
) -> Result<(), AuthFailure> {
    let _flight = catalog
        .artist_evidence_flight
        .enter(&format!("artist-name/{}", cohort.key))
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let nodes = nodes(catalog, &cohort, listed).await?;
    let pairs: Vec<_> = nodes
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
        return Ok(());
    }
    let mut cache = proof::RequestCache::default();
    let mut graph = Graph::new();
    for (i, j) in pairs {
        match prove_edge(catalog, &nodes[i], &nodes[j], &mut cache).await? {
            Assessment::Proven(evidence) => {
                graph.insert((i, j), evidence);
            }
            Assessment::Unavailable => return Ok(()), // An unavailable alternative is not a negative comparison.
            Assessment::Separate => {}
        }
    }
    for part in confirmed_components(&nodes, &graph) {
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
    cache: &mut proof::RequestCache,
) -> Result<Assessment, AuthFailure> {
    let mut evidence = Vec::new();
    for left in &a.profiles {
        for right in &b.profiles {
            {
                let mut db = catalog.database.acquire().await?;
                if groups::rejected_pair(&mut db, &left.id, &right.id).await? {
                    return Ok(Assessment::Separate);
                }
            }
            match cache.compare(catalog, left, right).await {
                Ok(Some(vote)) => evidence.push((left.id.clone(), right.id.clone(), vote)),
                Ok(None) => return Ok(Assessment::Separate),
                Err(_) => return Ok(Assessment::Unavailable),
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
