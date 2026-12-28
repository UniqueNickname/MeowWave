//! Narrow metadata reads for Android. Imports album metadata only on demand. Never
//! requests audio acquisition; the authenticated native transport owns the URL.
use super::*;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ArtworkKind {
    Artist,
    Release,
    Recording,
}

impl ArtworkKind {
    pub(super) fn path(self) -> &'static str {
        match self {
            Self::Artist => "artists",
            Self::Release => "releases",
            Self::Recording => "recordings",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Browse {
    Search {
        query: String,
        cursor: Option<String>,
        limit: u16,
    },
    Artist {
        id: Uuid,
    },
    Discography {
        id: Uuid,
    },
    ImportAlbum {
        id: String,
    },
    AlbumPage {
        id: String,
        offset: u32,
    },
    ImportAlbumRecordings {
        id: String,
    },
    ImportTrack {
        id: String,
    },
    ArtistReleases {
        id: Uuid,
        cursor: Option<String>,
        limit: u16,
    },
    ArtistTracks {
        id: Uuid,
        cursor: Option<String>,
        limit: u16,
    },
    Release {
        id: Uuid,
    },
    ReleaseTracks {
        id: Uuid,
        cursor: Option<String>,
        limit: u16,
    },
    AlbumArtwork {
        artist_id: Uuid,
        id: String,
    },
    Artwork {
        kind: ArtworkKind,
        id: Uuid,
        local_only: bool,
    },
}

impl Browse {
    fn validate(&self) -> Result<()> {
        let invalid = AccountError("VALIDATION_FAILED");
        match self {
            Self::Search {
                query,
                cursor,
                limit,
            } => {
                if query.trim().is_empty() || query.chars().count() > 200 {
                    return Err(invalid);
                }
                Self::validate_page(cursor, *limit)
            }
            Self::ArtistReleases { id, cursor, limit }
            | Self::ArtistTracks { id, cursor, limit }
            | Self::ReleaseTracks { id, cursor, limit } => {
                if id.is_nil() {
                    return Err(invalid);
                }
                Self::validate_page(cursor, *limit)
            }
            Self::AlbumArtwork { artist_id, .. } if artist_id.is_nil() => Err(invalid),
            Self::AlbumArtwork { id, .. }
            | Self::ImportAlbumRecordings { id }
            | Self::ImportAlbum { id }
            | Self::AlbumPage { id, .. }
            | Self::ImportTrack { id } => {
                if id.is_empty()
                    || id.len() > 512
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                {
                    return Err(invalid);
                }
                Ok(())
            }
            Self::Discography { id }
            | Self::Artist { id }
            | Self::Release { id }
            | Self::Artwork { id, .. } => {
                if id.is_nil() {
                    return Err(invalid);
                }
                Ok(())
            }
        }
    }

    fn validate_page(cursor: &Option<String>, limit: u16) -> Result<()> {
        if !(1..=100).contains(&limit)
            || cursor.as_ref().is_some_and(|c| {
                c.is_empty()
                    || c.len() > 4096
                    || (c.starts_with("local:")
                        && !c[6..].parse::<u32>().is_ok_and(|v| v <= MAX_ROWS as u32))
            })
        {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        Ok(())
    }

    fn path(&self) -> Option<String> {
        fn page(
            path: String,
            cursor: &Option<String>,
            limit: u16,
            query: Option<&str>,
        ) -> Option<String> {
            if cursor.as_ref().is_some_and(|c| c.starts_with("local:")) {
                return None;
            }
            let mut params = url::form_urlencoded::Serializer::new(String::new());
            params.append_pair("limit", &limit.to_string());
            if let Some(q) = query {
                params
                    .append_pair("q", q.trim())
                    .append_pair("external", "false");
            }
            if let Some(cursor) = cursor {
                params.append_pair("cursor", cursor);
            }
            Some(format!("{path}?{}", params.finish()))
        }
        match self {
            Self::Search {
                query,
                cursor,
                limit,
            } => page("v1/catalog/search".into(), cursor, *limit, Some(query)),
            Self::AlbumPage { id, offset } => Some(format!(
                "v1/catalog/discovery?scope=release&id={id}&offset={offset}"
            )),
            Self::ImportTrack { id } => {
                Some(format!("v1/catalog/discovery/recordings/{id}/import"))
            }
            Self::Discography { id } => Some(format!("v1/catalog/discovery?scope=artist&id={id}")),
            Self::ImportAlbumRecordings { id } => Some(format!(
                "v1/catalog/discovery/albums/{id}/import-recordings"
            )),
            Self::ImportAlbum { id } => Some(format!("v1/catalog/discovery/albums/{id}/import")),
            Self::Artist { id } => Some(format!("v1/catalog/artists/{id}")),
            Self::ArtistReleases { id, cursor, limit } => page(
                format!("v1/catalog/artists/{id}/releases"),
                cursor,
                *limit,
                None,
            ),
            Self::ArtistTracks { .. } => None,
            Self::Release { id } => Some(format!("v1/catalog/releases/{id}")),
            Self::ReleaseTracks { id, cursor, limit } => page(
                format!("v1/catalog/releases/{id}/recordings"),
                cursor,
                *limit,
                None,
            ),
            Self::AlbumArtwork { artist_id, id } => Some(format!(
                "v1/catalog/artists/{artist_id}/albums/{id}/artwork"
            )),
            Self::Artwork {
                kind,
                id,
                local_only,
            } => (!local_only).then(|| format!("v1/catalog/{}/{id}/artwork", kind.path())),
        }
    }

    fn has_remote_cursor(&self) -> bool {
        match self {
            Self::Search { cursor, .. }
            | Self::ReleaseTracks { cursor, .. }
            | Self::ArtistReleases { cursor, .. } => {
                cursor.as_ref().is_some_and(|c| !c.starts_with("local:"))
            }
            _ => false,
        }
    }
}

impl<I: SyncIo> AccountCore<'_, I> {
    pub(crate) fn browse(&self, browse: Browse) -> Result<Value> {
        browse.validate()?;
        let args =
            json!({"browse":serde_json::to_value(&browse).map_err(|_| AccountError::UNEXPECTED)?});
        // A verified, previously downloaded thumbnail wins over a network read.
        if let Browse::Artwork { local_only, .. } = browse {
            match self.local::<Value>("browse", args.clone()) {
                Ok(local) if local_only || local["artwork"].is_string() => return Ok(local),
                Ok(_) | Err(AccountError("SYNC_STORAGE_UNAVAILABLE")) if !local_only => {}
                result => return result,
            }
        }
        let Some(path) = browse.path() else {
            return self.local("browse", args);
        };
        let (mut file, _) = self.load()?;
        let s = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if s.user.status != "active" {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        if let Browse::AlbumArtwork { id, .. } = &browse {
            if id.bytes().all(|b| b.is_ascii_digit()) {
                let target = format!("v1/catalog/artwork-target/release/{id}");
                let linked = self.fetch::<Value>(&mut file, &target, "GET", None, None)?;
                if let Some(uuid) = linked["id"].as_str() {
                    return self.browse(Browse::Artwork {
                        kind: ArtworkKind::Release,
                        id: Uuid::parse_str(uuid).map_err(|_| AccountError::UNEXPECTED)?,
                        local_only: false,
                    });
                }
            }
            return self.fetch(&mut file, &path, "GET", None, None);
        }
        if let Browse::ImportAlbumRecordings { id } = &browse {
            let tracks: Vec<Value> = self.fetch(&mut file, &path, "POST", None, None)?;
            if tracks.is_empty() || tracks.len() > 1000 {
                return Err(AccountError::UNEXPECTED);
            }
            let mut items = Vec::with_capacity(tracks.len());
            for track in &tracks {
                let recording = track["id"].as_str().ok_or(AccountError::UNEXPECTED)?;
                Uuid::parse_str(recording).map_err(|_| AccountError::UNEXPECTED)?;
                items.push(json!({"recording_id":recording,"recording":track}));
            }
            // One snapshot per album. Individual inserts evict the beginning of long queues.
            self.local::<Value>(
                "personal_cache_write",
                json!({
                    "key":format!("discovery/album/{id}"),"value":{"items":items}
                }),
            )?;
            return Ok(Value::Array(tracks));
        }
        if matches!(browse, Browse::ImportTrack { .. }) {
            let track: Value = self.fetch(&mut file, &path, "POST", None, None)?;
            let id = track["id"].as_str().ok_or(AccountError::UNEXPECTED)?;
            Uuid::parse_str(id).map_err(|_| AccountError::UNEXPECTED)?;
            let key = format!("discovery/recording/{id}");
            let value = json!({"items":[{"recording_id":id,"recording":track}]});
            self.local::<Value>("personal_cache_write", json!({"key":key,"value":value}))?;
            return Ok(track);
        }
        if matches!(browse, Browse::ImportAlbum { .. }) {
            return self.fetch(&mut file, &path, "POST", None, None);
        }
        if matches!(
            browse,
            Browse::Discography { .. } | Browse::AlbumPage { .. }
        ) {
            return self.fetch(&mut file, &path, "GET", None, None);
        }
        match self.fetch::<Value>(&mut file, &path, "GET", None, None) {
            Ok(value) => {
                if let Browse::Artwork { id, .. } = browse {
                    if let Some(image) = value["artwork"].as_str() {
                        // Cache failure must not discard a valid authenticated response.
                        let _ = self
                            .local::<Value>("remember_artwork", json!({"id":id,"artwork":image}));
                    }
                }
                Ok(value)
            }
            Err(error) if !browse.has_remote_cursor() && error.permits_offline() => {
                self.local("browse", args)
            }
            // Missing artwork is a valid fallback; do not retry an image on every render.
            Err(AccountError("UNEXPECTED_RESPONSE"))
                if matches!(browse, Browse::Artwork { .. }) =>
            {
                Ok(json!({"artwork":null}))
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discography_uses_the_artist_uuid_and_import_is_scoped_to_one_album() {
        let id = Uuid::new_v4();
        let browse = Browse::Discography { id };
        assert_eq!(
            browse.path().unwrap(),
            format!("v1/catalog/discovery?scope=artist&id={id}")
        );
        let page = Browse::AlbumPage {
            id: "12".into(),
            offset: 30,
        };
        assert_eq!(
            page.path().unwrap(),
            "v1/catalog/discovery?scope=release&id=12&offset=30"
        );
        let batch = Browse::ImportAlbumRecordings { id: "123".into() };
        batch.validate().unwrap();
        assert_eq!(
            batch.path().unwrap(),
            "v1/catalog/discovery/albums/123/import-recordings"
        );
        assert!(Browse::ImportAlbumRecordings {
            id: "../recordings".into()
        }
        .validate()
        .is_err());
        let album = Browse::ImportAlbum {
            id: "ne-a-42".into(),
        };
        album.validate().unwrap();
        assert_eq!(
            album.path().unwrap(),
            "v1/catalog/discovery/albums/ne-a-42/import"
        );
        assert!(Browse::ImportAlbum {
            id: "../artists".into()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn search_path_is_fixed_and_encoded_and_cursors_do_not_cross_origins() {
        let browse = Browse::Search {
            query: "音楽 &? /".into(),
            cursor: None,
            limit: 30,
        };
        browse.validate().unwrap();
        let path = browse.path().unwrap();
        let url = Url::parse(&format!("https://example.test/{path}")).unwrap();
        assert_eq!(url.path(), "/v1/catalog/search");
        let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(params["q"], "音楽 &? /");
        assert_eq!(params["external"], "false");
        assert_eq!(params["limit"], "30");
        let local = Browse::Search {
            query: "rock".into(),
            cursor: Some("local:20".into()),
            limit: 20,
        };
        assert!(local.path().is_none());
        assert!(!local.has_remote_cursor());
    }
}
