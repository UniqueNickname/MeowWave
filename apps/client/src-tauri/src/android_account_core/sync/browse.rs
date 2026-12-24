//! Narrow metadata reads for Android. Never imports discovery records or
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
            Self::Artist { id } | Self::Release { id } | Self::Artwork { id, .. } => {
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
        if matches!(browse, Browse::Artwork { .. }) {
            let local: Value = self.local("browse", args.clone())?;
            if !local["artwork"].is_null() {
                return Ok(local);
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
        match self.fetch::<Value>(&mut file, &path, "GET", None, None) {
            Ok(value) => Ok(value),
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
