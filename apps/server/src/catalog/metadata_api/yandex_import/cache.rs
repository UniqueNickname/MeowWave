use super::*;
use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist, DiscoveryResult};
mod refresh;

const MAX_ALBUMS: usize = 6000;
const MAX_TRACKS: usize = 60_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const ACCOUNT_BYTES: i64 = 128 * 1024 * 1024;
pub(super) const REFRESH_INTERVAL: i64 = 24 * 60 * 60 * 1000;
const CHECKPOINT_TTL: i64 = 7 * REFRESH_INTERVAL;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct ReleaseRef {
    pub id: String,
    pub root: String,
    pub title: String,
    pub kind: Option<String>,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub track_count: Option<u64>,
    #[serde(default)]
    pub verified: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Baseline {
    albums: Vec<ReleaseRef>,
    release_tracks: BTreeMap<String, Vec<TrackChoice>>,
    // Old checkpoints flattened release tracks with the artist's top tracks.
    legacy_tracks: Vec<TrackChoice>,
    partial: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct Index {
    pub aliases: Vec<String>,
    pub groups: Vec<DiscoveryArtist>,
    pub next_group: usize,
    pub albums: Vec<ReleaseRef>,
    pub next_album: usize,
    pub tracks: Vec<TrackChoice>,
    #[serde(default)]
    pub release_tracks: BTreeMap<String, Vec<TrackChoice>>,
    #[serde(default)]
    baseline: Option<Baseline>,
    pub partial: bool,
}

impl Index {
    pub fn new(key: String, groups: Vec<DiscoveryArtist>, partial: bool) -> Self {
        Self {
            aliases: vec![key],
            groups,
            next_group: 0,
            albums: vec![],
            next_album: 0,
            tracks: vec![],
            release_tracks: BTreeMap::new(),
            baseline: None,
            partial,
        }
    }

    pub fn done(&self) -> bool {
        self.baseline.is_none()
            && self.next_group >= self.groups.len()
            && self.next_album >= self.albums.len()
    }

    pub fn add_page(&mut self, root: &str, page: DiscoveryResult, order: &[SourceId]) {
        self.partial |= page.partial;
        self.aliases
            .extend(page.artists.iter().map(|artist| name_key(&artist.name)));
        self.aliases.extend(
            page.albums
                .iter()
                .filter_map(|album| album.artist.as_ref())
                .filter(|credit| {
                    credit.id == root
                        || page
                            .canonical_artists
                            .get(&credit.id)
                            .is_some_and(|id| id == root)
                })
                .map(|credit| name_key(&credit.name)),
        );
        self.aliases.sort();
        self.aliases.dedup();
        let by_id: BTreeMap<_, _> = page
            .albums
            .iter()
            .map(|album| (album.id.as_str(), album))
            .collect();
        let mut seen: HashSet<_> = self.albums.iter().map(|album| album.id.clone()).collect();
        let mut add = |album: &DiscoveryAlbum, id: &str| {
            if album_source(id).is_some_and(|source| order.contains(&source))
                && seen.insert(id.to_owned())
            {
                if self.albums.len() >= MAX_ALBUMS {
                    self.partial = true;
                    return;
                }
                let raw = page.import_release_cards.get(id).unwrap_or(album);
                self.albums.push(ReleaseRef {
                    id: id.into(),
                    root: root.into(),
                    title: album.title.clone(),
                    kind: album.release_type.clone(),
                    fingerprint: Some(raw.import_fingerprint()),
                    track_count: raw.import_track_count,
                    verified: false,
                });
            }
        };
        for album in &page.albums {
            add(album, &album.id);
        }
        for (alias, preferred) in &page.release_card_aliases {
            if let Some(album) = by_id.get(preferred.as_str()) {
                add(album, alias);
            }
        }
        // Some sources only expose credited singles through their top tracks.
        for track in &page.tracks {
            if let Some(album) = track.album.as_ref() {
                add(album, &album.id);
            }
        }
        self.add_tracks(
            page.tracks
                .into_iter()
                .filter_map(|track| TrackChoice::from_track(track, root, None)),
        );
    }

    pub fn add_tracks(&mut self, choices: impl IntoIterator<Item = TrackChoice>) {
        let mut positions: BTreeMap<_, _> = self
            .tracks
            .iter()
            .enumerate()
            .map(|(i, row)| ((row.id.clone(), row.root.clone()), i))
            .collect();
        for choice in choices {
            let key = (choice.id.clone(), choice.root.clone());
            if let Some(&i) = positions.get(&key) {
                // The complete release supplies the canonical presentation.
                if choice.album.is_some() {
                    self.tracks[i] = choice;
                }
            } else if self.tracks.len() + self.release_tracks.values().map(Vec::len).sum::<usize>()
                < MAX_TRACKS
            {
                positions.insert(key, self.tracks.len());
                self.tracks.push(choice);
            } else {
                self.partial = true;
            }
        }
    }
}

pub(super) async fn load(
    db: &sqlx::SqlitePool,
    user: &str,
    artist: &str,
    policy: &str,
) -> Result<Option<(String, Index, bool)>, AuthFailure> {
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let row: Option<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT artist_key,payload,completed_at FROM yandex_import_artist_cache
         WHERE user_id=?1 AND policy=?2
         AND (artist_key=?3 OR EXISTS(SELECT 1 FROM json_each(aliases) WHERE value=?3))
         ORDER BY (artist_key=?3) DESC,updated_at DESC LIMIT 1",
    )
    .bind(user)
    .bind(policy)
    .bind(artist)
    .fetch_optional(db)
    .await?;
    row.map(|(key, payload, completed)| {
        serde_json::from_str(&payload)
            .map(|index| {
                (
                    key,
                    index,
                    completed.is_some_and(|time| now.saturating_sub(time) >= REFRESH_INTERVAL),
                )
            })
            .map_err(|_| AuthFailure::Unavailable)
    })
    .transpose()
}

pub(super) async fn save(
    db: &sqlx::SqlitePool,
    user: &str,
    key: &str,
    policy: &str,
    index: &Index,
) -> Result<(), AuthFailure> {
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let payload = serde_json::to_string(index).map_err(|_| AuthFailure::Unavailable)?;
    let aliases = serde_json::to_string(&index.aliases).map_err(|_| AuthFailure::Unavailable)?;
    if payload.len() > MAX_BYTES {
        return Err(AuthFailure::Unavailable);
    }
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let mut bytes: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(length(CAST(payload AS BLOB))),0) FROM yandex_import_artist_cache
         WHERE user_id=? AND NOT(policy=? AND artist_key=?)",
    )
    .bind(user)
    .bind(policy)
    .bind(key)
    .fetch_one(&mut *tx)
    .await?;
    // No age-based deletion of completed indexes. Bound storage only when
    // necessary, preferring obsolete policies and the oldest inactive rows.
    if bytes.saturating_add(payload.len() as i64) > ACCOUNT_BYTES {
        let victims: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT policy,artist_key,length(CAST(payload AS BLOB)) FROM yandex_import_artist_cache
             WHERE user_id=?1 AND NOT(policy=?2 AND artist_key=?3)
             AND (completed_at IS NOT NULL OR updated_at<?4)
             ORDER BY (policy=?2),updated_at",
        )
        .bind(user)
        .bind(policy)
        .bind(key)
        .bind(now.saturating_sub(CHECKPOINT_TTL))
        .fetch_all(&mut *tx)
        .await?;
        for (old_policy, old_artist, size) in victims {
            sqlx::query("DELETE FROM yandex_import_artist_cache WHERE user_id=? AND policy=? AND artist_key=?")
                .bind(user).bind(old_policy).bind(old_artist).execute(&mut *tx).await?;
            bytes = bytes.saturating_sub(size);
            if bytes.saturating_add(payload.len() as i64) <= ACCOUNT_BYTES {
                break;
            }
        }
        if bytes.saturating_add(payload.len() as i64) > ACCOUNT_BYTES {
            return Err(AuthFailure::Unavailable);
        }
    }
    sqlx::query(
        "INSERT INTO yandex_import_artist_cache
         (user_id,policy,artist_key,aliases,payload,updated_at,completed_at) VALUES(?,?,?,?,?,?,?)
         ON CONFLICT(user_id,policy,artist_key) DO UPDATE SET
             aliases=excluded.aliases,payload=excluded.payload,updated_at=excluded.updated_at,
             completed_at=excluded.completed_at",
    )
    .bind(user)
    .bind(policy)
    .bind(key)
    .bind(aliases)
    .bind(payload)
    .bind(now)
    .bind(index.done().then_some(now))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
