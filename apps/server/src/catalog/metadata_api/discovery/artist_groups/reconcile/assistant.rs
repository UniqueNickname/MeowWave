use super::*;
use crate::metadata::deezer::DiscoveryTrack;
use serde_json::json;

struct Facts {
    albums: Vec<DiscoveryAlbum>,
    tracks: Vec<DiscoveryTrack>,
}

impl Facts {
    fn count(&self) -> usize {
        self.albums
            .iter()
            .map(|a| search_key(&a.title))
            .chain(self.tracks.iter().map(|t| search_key(&t.title)))
            .filter(|title| !title.is_empty())
            .collect::<HashSet<_>>()
            .len()
    }
}

fn facts(node: &Node, result: &DiscoveryResult) -> Facts {
    let belongs =
        |artist: &DiscoveryArtist| node.profiles.iter().any(|profile| profile.id == artist.id);
    Facts {
        albums: result
            .albums
            .iter()
            .filter(|a| a.artist.as_ref().is_some_and(belongs))
            .take(16)
            .cloned()
            .collect(),
        tracks: result
            .tracks
            .iter()
            .filter(|t| belongs(&t.artist))
            .take(16)
            .cloned()
            .collect(),
    }
}

pub(super) async fn select(
    catalog: &Catalog,
    nodes: &[Node],
    enabled: &[SourceId],
    result: &DiscoveryResult,
    cache: &proof::RequestCache,
    deadline: Instant,
) -> Option<Vec<Vec<usize>>> {
    let settings = catalog.ai_settings().await?;
    let mut metadata: Vec<_> = nodes.iter().map(|node| facts(node, result)).collect();
    // Hydrate otherwise sparse profiles once through the existing source gate.
    // A failed profile remains visible to the model as unavailable, not as a veto.
    let missing: Vec<_> = nodes
        .iter()
        .enumerate()
        .filter(|(i, node)| {
            metadata[*i].count() < 2 && node.sources.iter().all(|s| enabled.contains(s))
        })
        .take(6)
        .map(|(i, node)| (i, &node.profiles[0]))
        .collect();
    let hydrate_deadline = deadline.min(Instant::now() + Duration::from_secs(4));
    for (i, albums) in proof::collect(missing.into_iter().map(|(i, artist)| async move {
        let albums = timeout_at(hydrate_deadline, cache.ai_discography(catalog, artist))
            .await
            .unwrap_or_default();
        (i, albums)
    }))
    .await
    {
        metadata[i].albums.extend(albums);
    }
    let eligible: Vec<_> = nodes
        .iter()
        .zip(&metadata)
        .map(|(node, meta)| meta.count() >= 2 && node.sources.iter().all(|s| enabled.contains(s)))
        .collect();
    let compatible: Vec<Vec<_>> = nodes
        .iter()
        .map(|a| nodes.iter().map(|b| a.compatible(b, enabled)).collect())
        .collect();
    if !eligible.iter().enumerate().any(|(i, &allowed)| {
        allowed
            && eligible
                .iter()
                .enumerate()
                .any(|(j, &other)| other && compatible[i][j])
    }) {
        if crate::metadata::debug_enabled() {
            eprintln!(
                "ai artist-cohort: insufficient metadata nodes={}",
                nodes.len()
            );
        }
        return None;
    }
    let request = json!({"nodes":nodes.iter().zip(&metadata).enumerate().map(|(index,(node,meta))|json!({
        "index":index,"eligible":eligible[index],
        "profiles":node.profiles.iter().map(|a|json!({"id":a.id,"name":a.name,"release_count":a.release_count,"provider":groups::artist_source(&a.id)})).collect::<Vec<_>>(),
        "albums":meta.albums.iter().map(|a|json!({"title":a.title,"date":a.release_date,"type":a.release_type,"artist":a.artist.as_ref().map(|p|p.name.as_str())})).collect::<Vec<_>>(),
        "tracks":meta.tracks.iter().map(|t|json!({"title":t.title,"duration_ms":t.duration_ms,"album":t.album.as_ref().map(|a|a.title.as_str()),"artist":t.artist.name,"contributors":t.contributors.as_ref().map(|a|a.iter().map(|p|p.name.as_str()).collect::<Vec<_>>())})).collect::<Vec<_>>()
    })).collect::<Vec<_>>()});
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai artist-cohort: nodes={} eligible={}",
            nodes.len(),
            eligible.iter().filter(|v| **v).count()
        );
    }
    let decision = timeout_at(
        deadline,
        crate::ai::decisions::artist_cohort(
            &catalog.database,
            &settings,
            request,
            &eligible,
            &compatible,
        ),
    )
    .await
    .ok()
    .flatten();
    if crate::metadata::debug_enabled() {
        eprintln!("ai artist-cohort: groups={:?}", decision);
    }
    decision
}

pub(super) fn graph(nodes: &[Node], groups: &[Vec<usize>]) -> Graph {
    let mut graph = Graph::new();
    for group in groups {
        for (position, &i) in group.iter().enumerate() {
            for &j in &group[position + 1..] {
                let (i, j) = ordered(i, j);
                let votes = nodes[i]
                    .profiles
                    .iter()
                    .flat_map(|left| {
                        nodes[j].profiles.iter().map(move |right| {
                            (
                                left.id.clone(),
                                right.id.clone(),
                                proof::Proof {
                                    method: artist_evidence::Evidence::AiJudged,
                                    support: proof::Support::AiSelected,
                                    editions: vec![],
                                },
                            )
                        })
                    })
                    .collect();
                graph.insert((i, j), votes);
            }
        }
    }
    graph
}
