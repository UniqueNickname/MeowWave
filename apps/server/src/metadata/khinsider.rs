//! KHInsider's published album catalog only; the central server never requests audio.
use crate::metadata::{
    deezer::{
        DiscoveryAlbum, DiscoveryArtist, DiscoveryQuery, DiscoveryResult, DiscoveryTrack, Scope,
    },
    source::{KHINSIDER, KHINSIDER_ARTWORK},
    MetadataError,
};
use meowwave_native_music::{
    discovery_id::Entity,
    khinsider::{
        self as native,
        catalog::{parse_album, parse_search, Album, AlbumHit, Track},
        BrowserlessCatalog, SongPage,
    },
    MusicError,
};
use reqwest::Url;
use sqlx::SqlitePool;

#[cfg(test)]
type PageFixture = fn(&Url) -> Result<String, MetadataError>;

pub(crate) struct Khinsider {
    db: SqlitePool,
    catalog: BrowserlessCatalog,
    #[cfg(test)]
    fixture: Option<PageFixture>,
}

impl Khinsider {
    pub(crate) fn new(db: SqlitePool) -> Result<Self, MetadataError> {
        let catalog = BrowserlessCatalog::new(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .map_err(failure)?;
        Ok(Self {
            db,
            catalog,
            #[cfg(test)]
            fixture: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_fixture(db: SqlitePool, fixture: PageFixture) -> Self {
        let mut provider = Self::new(db).unwrap();
        provider.fixture = Some(fixture);
        provider
    }

    async fn page(&self, url: Url) -> Result<String, MetadataError> {
        if !KHINSIDER.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        #[cfg(test)]
        if let Some(fixture) = self.fixture {
            return fixture(&url);
        }
        self.catalog.get_page(url).await.map_err(failure)
    }

    async fn album(&self, slug: &str) -> Result<Album, MetadataError> {
        let url = native::album_page(slug).ok_or(MetadataError::Invalid)?;
        let html = self.page(url.clone()).await?;
        parse_album(&html, &url).map_err(|_| MetadataError::InvalidResponse)
    }

    pub(crate) async fn discover(
        &self,
        query: &DiscoveryQuery,
    ) -> Result<DiscoveryResult, MetadataError> {
        if matches!(query.scope, Scope::Artist) || query.offset != 0 {
            return Ok(DiscoveryResult::default());
        }
        if !KHINSIDER.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        let pictures = KHINSIDER_ARTWORK.permitted(&self.db).await;
        if let Some(id) = &query.id {
            if query.q.is_some() {
                return Err(MetadataError::Invalid);
            }
            return match query.scope {
                Scope::Release => {
                    let slug = Entity::Album
                        .khinsider_key(id)
                        .ok_or(MetadataError::Invalid)?;
                    Ok(project(self.album(slug).await?, pictures, None))
                }
                Scope::Recording | Scope::RecordingAliases => {
                    let key = Entity::Track
                        .khinsider_key(id)
                        .ok_or(MetadataError::Invalid)?;
                    let song = SongPage::from_key(key).ok_or(MetadataError::Invalid)?;
                    Ok(project(
                        self.album(song.album()).await?,
                        pictures,
                        Some(&song),
                    ))
                }
                _ => Err(MetadataError::Invalid),
            };
        }
        let text = query.q.as_deref().ok_or(MetadataError::Invalid)?;
        let search = native::search_page(text).ok_or(MetadataError::Invalid)?;
        let html = self.page(search.clone()).await?;
        let hits = parse_search(&html, &search).map_err(|_| MetadataError::InvalidResponse)?;
        let mut result = DiscoveryResult::default();
        if matches!(query.scope, Scope::All | Scope::Release) {
            result.albums = hits
                .iter()
                .cloned()
                .map(|hit| release(hit, pictures))
                .collect();
        }
        if matches!(query.scope, Scope::All | Scope::Recording) {
            for hit in hits.into_iter().take(2) {
                match self.album(&hit.slug).await {
                    Ok(album) => {
                        let found = project(album, pictures, None);
                        result.partial |= found.partial;
                        result.tracks.extend(found.tracks.into_iter().take(12));
                    }
                    Err(_) => result.partial = true,
                }
            }
        }
        Ok(result)
    }
}

fn failure(error: MusicError) -> MetadataError {
    match error {
        MusicError::DiscoveryBusy => MetadataError::Busy,
        MusicError::InvalidQuery => MetadataError::Invalid,
        _ => MetadataError::Unavailable,
    }
}

fn release(hit: AlbumHit, pictures: bool) -> DiscoveryAlbum {
    DiscoveryAlbum {
        import_track_count: None,
        id: format!("kh-a-{}", hit.slug),
        title: hit.title,
        artist: None,
        artwork: if pictures {
            hit.artwork.map(Into::into)
        } else {
            None
        },
        // Year-only data must not be presented as a precise release date.
        release_date: None,
        release_type: Some("album".into()),
    }
}

fn track(track: Track, album: &DiscoveryAlbum) -> Option<DiscoveryTrack> {
    Some(DiscoveryTrack {
        id: format!("kh-t-{}", track.page.key()),
        title: track.title,
        artist: DiscoveryArtist {
            // KHInsider provides no stable artist identity. Do not mint or merge one.
            id: String::new(),
            name: track.artist.unwrap_or_default(),
            artwork: None,
            release_count: None,
        },
        contributors: None,
        album: Some(album.clone()),
        duration_ms: u64::from(track.duration_ms?),
        explicit: None,
        search_aliases: None,
    })
}

fn project(album: Album, pictures: bool, exact: Option<&SongPage>) -> DiscoveryResult {
    let release = release(album.summary, pictures);
    let tracks = album
        .tracks
        .into_iter()
        .filter(|track| exact.is_none_or(|page| *page == track.page))
        .filter_map(|item| track(item, &release))
        .collect();
    DiscoveryResult {
        albums: vec![release],
        tracks,
        partial: album.partial,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avoids_fabricated_artist_identity_and_respects_separate_artwork_policy() {
        let base = native::album_page("two-editions").unwrap();
        let html = r#"<div id="pageContent"><h2>Score</h2><p>Year: 2016 Published by: Not the artist</p>
        <div class="albumImage"><img src="https://art.vgmsite.com/soundtracks/score/art.jpg"></div>
        <table id="songlist"><tr><td><a href="/game-soundtracks/album/two-editions/01.mp3">Intro</a></td><td>1:37</td></tr></table></div>"#;
        let album = parse_album(html, &base).unwrap();
        let hidden = project(album.clone(), false, None);
        let visible = project(album, true, None);
        assert!(hidden.artists.is_empty());
        assert!(hidden.tracks[0].artist.id.is_empty());
        assert!(hidden.tracks[0].artist.name.is_empty());
        assert_eq!(hidden.tracks[0].duration_ms, 97_000);
        assert!(hidden.albums[0].artwork.is_none());
        assert!(visible.albums[0].artwork.is_some());
        assert!(Entity::Track.valid(&visible.tracks[0].id));
    }

    #[tokio::test]
    async fn exact_album_identity_migrates_without_fabricated_credits() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::open_database(&temp.path().join("khinsider.sqlite"))
            .await
            .unwrap();
        let release = "01234567-0010-4100-8000-000000000001";
        let recording = "01234567-0010-4100-8000-000000000002";
        sqlx::query(
            "INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision)
            VALUES (?,'Fixture','fixture',1000,'unknown',1,1)",
        )
        .bind(recording)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recording_sources(id,recording_id,provider,external_key)
            VALUES (?,?, 'khinsider','release/track.mp3')",
        )
        .bind(release)
        .bind(recording)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(r#"INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at)
            VALUES ('kh-proof','recording',?,'metadata','{"discovery_id":"kh-t-release/track.mp3"}', 'khinsider',1,1)"#)
            .bind(recording).execute(&db).await.unwrap();
        let id: String = sqlx::query_scalar("SELECT json_extract(metadata,'$.discovery_id') FROM catalog_track_metadata WHERE recording_id=?")
            .bind(recording).fetch_one(&db).await.unwrap();
        assert_eq!(id, "kh-t-release/track.mp3");
    }
}
