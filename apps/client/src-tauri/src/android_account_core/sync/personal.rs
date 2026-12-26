//! Fixed personal requests for Android. No Wave, discovery imports, admin
//! settings, audio acquisition, arbitrary endpoint or provider parameters.
use super::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CollectionKind {
    DailyMix,
    WeeklyReleases,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
}
impl CollectionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::DailyMix => "daily_mix",
            Self::WeeklyReleases => "weekly_releases",
            Self::Thematic => "thematic",
            Self::Acoustic => "acoustic",
            Self::Discovery => "discovery",
            Self::Forgotten => "forgotten",
        }
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeedKind {
    Recording,
    Artist,
}
impl SeedKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Artist => "artist",
        }
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Dimension {
    Recording,
    Artist,
    Context,
}
impl Dimension {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Artist => "artist",
            Self::Context => "context",
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MediaWorkKind {
    Lyrics,
    Embeddings,
    Artwork,
}
impl MediaWorkKind {
    fn path(self) -> &'static str {
        match self {
            Self::Lyrics => "v1/me/media-work/lyrics",
            Self::Embeddings => "v1/me/media-work/embeddings",
            Self::Artwork => "v1/storage/background-artwork/queue",
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Personal {
    MediaWork {
        kind: MediaWorkKind,
    },
    Collections {
        kind: CollectionKind,
        cursor: Option<String>,
        cache_only: bool,
    },
    Items {
        id: Uuid,
        cursor: Option<String>,
        cache_only: bool,
    },
    Stations {
        cursor: Option<String>,
        cache_only: bool,
    },
    Radio {
        seed_kind: SeedKind,
        seed_id: Uuid,
        operation_id: Uuid,
        cache_only: bool,
    },
    History {
        cursor: Option<String>,
        cache_only: bool,
    },
    Stats {
        dimension: Dimension,
        days: Option<u16>,
        cursor: Option<String>,
        cache_only: bool,
    },
    SaveCollection {
        id: Uuid,
        title: String,
        operation_id: Uuid,
    },
    SaveRadio {
        id: Uuid,
        revision: u64,
        title: String,
        operation_id: Uuid,
    },
}
struct Plan {
    path: String,
    cache: Option<String>,
    cache_only: bool,
    operation: Option<Uuid>,
    body: Option<Value>,
}
impl Personal {
    fn plan(self) -> Result<Plan> {
        let invalid = AccountError("VALIDATION_FAILED");
        fn page(path: &str, cursor: Option<String>, params: &[(&str, &str)]) -> Result<String> {
            let mut query = url::form_urlencoded::Serializer::new(String::new());
            query.append_pair("limit", "50");
            query.extend_pairs(params.iter().copied());
            if let Some(cursor) = cursor {
                if cursor.is_empty() || cursor.len() > 4096 {
                    return Err(AccountError("VALIDATION_FAILED"));
                }
                query.append_pair("cursor", &cursor);
            }
            Ok(format!("{path}?{}", query.finish()))
        }
        let read = |path: String, cache_only| Plan {
            cache: Some(path.clone()),
            path,
            cache_only,
            operation: None,
            body: None,
        };
        let save = |path: String, id: Uuid, title: String| -> Result<Plan> {
            if id.is_nil() || title.trim().is_empty() || title.chars().count() > 200 {
                return Err(invalid);
            }
            Ok(Plan {
                path,
                cache: None,
                cache_only: false,
                operation: Some(id),
                body: Some(json!({"title":title.trim()})),
            })
        };
        Ok(match self {
            // Diagnostics must be live. Do not write a persistent cache that
            // could make a finished or abandoned background task look active.
            Self::MediaWork { kind } => Plan {
                path: kind.path().into(),
                cache: None,
                cache_only: false,
                operation: None,
                body: None,
            },
            Self::Collections {
                kind,
                cursor,
                cache_only,
            } => read(
                page(
                    "v1/me/recommendations/collections",
                    cursor,
                    &[("kind", kind.as_str())],
                )?,
                cache_only,
            ),
            Self::Items {
                id,
                cursor,
                cache_only,
            } => {
                if id.is_nil() {
                    return Err(invalid);
                }
                read(
                    page(
                        &format!("v1/me/recommendations/collections/{id}/items"),
                        cursor,
                        &[],
                    )?,
                    cache_only,
                )
            }
            Self::Stations { cursor, cache_only } => read(
                page("v1/me/recommendations/radios", cursor, &[])?,
                cache_only,
            ),
            Self::Radio {
                seed_kind,
                seed_id,
                operation_id,
                cache_only,
            } => {
                if seed_id.is_nil() || operation_id.is_nil() {
                    return Err(invalid);
                }
                let kind = seed_kind.as_str();
                Plan {
                    path: "v1/me/recommendations/streams".into(),
                    cache: Some(format!("radio/{kind}/{seed_id}")),
                    cache_only,
                    operation: Some(operation_id),
                    body: Some(json!({"kind":"radio","seed_kind":kind,"seed_id":seed_id})),
                }
            }
            Self::History { cursor, cache_only } => {
                read(page("v1/me/listening/history", cursor, &[])?, cache_only)
            }
            Self::Stats {
                dimension,
                days,
                cursor,
                cache_only,
            } => {
                if days.is_some_and(|days| !matches!(days, 7 | 30 | 90)) {
                    return Err(invalid);
                }
                let days = days.map(|d| d.to_string());
                let mut params = vec![("dimension", dimension.as_str())];
                if let Some(days) = days.as_deref() {
                    params.push(("days", days));
                }
                read(page("v1/me/listening/stats", cursor, &params)?, cache_only)
            }
            Self::SaveCollection {
                id,
                title,
                operation_id,
            } => {
                if id.is_nil() {
                    return Err(invalid);
                }
                save(
                    format!("v1/me/recommendations/collections/{id}/playlist"),
                    operation_id,
                    title,
                )?
            }
            Self::SaveRadio {
                id,
                revision,
                title,
                operation_id,
            } => {
                if id.is_nil() || revision == 0 {
                    return Err(invalid);
                }
                save(
                    format!("v1/me/recommendations/radios/{id}/snapshots/{revision}/playlist"),
                    operation_id,
                    title,
                )?
            }
        })
    }
}

impl<I: SyncIo> AccountCore<'_, I> {
    pub(crate) fn personal(&self, request: Personal) -> Result<Value> {
        let plan = request.plan()?;
        let (mut file, _) = self.load()?;
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if session.user.status != "active" {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let cached = |key: &str| -> Result<Value> {
            let value: Value = self.local("personal_cache_read", json!({"key":key}))?;
            let mut value = value["value"].clone();
            if !value.is_object() {
                return Err(AccountError("SERVICE_UNAVAILABLE"));
            }
            value["cached"] = json!(true);
            Ok(value)
        };
        if plan.cache_only {
            return cached(
                plan.cache
                    .as_deref()
                    .ok_or(AccountError("VALIDATION_FAILED"))?,
            );
        }
        let result = self.fetch::<Value>(
            &mut file,
            &plan.path,
            if plan.body.is_some() { "POST" } else { "GET" },
            plan.operation,
            plan.body.as_ref(),
        );
        match result {
            Ok(mut value) => {
                if !value.is_object() {
                    return Err(AccountError::UNEXPECTED);
                }
                if let Some(key) = plan.cache {
                    // Cache failure cannot mask a valid server result. Cache is
                    // profile private and available only through the signed grant.
                    let _ = self
                        .local::<Value>("personal_cache_write", json!({"key":key,"value":value}));
                    value["cached"] = json!(false);
                }
                Ok(value)
            }
            Err(error) if error.terminal() => {
                self.end_session(&mut file, error)?;
                Err(error)
            }
            Err(error) if error.permits_offline() => match plan.cache {
                Some(key) => cached(&key).or(Err(error)),
                None => Err(error),
            },
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_work_is_authenticated_read_only_and_fixed_to_three_routes() {
        for (kind, path) in [
            ("lyrics", "v1/me/media-work/lyrics"),
            ("embeddings", "v1/me/media-work/embeddings"),
            ("artwork", "v1/storage/background-artwork/queue"),
        ] {
            let plan =
                serde_json::from_value::<Personal>(json!({"action":"media_work","kind":kind}))
                    .unwrap()
                    .plan()
                    .unwrap();
            assert_eq!(plan.path, path);
            assert!(plan.operation.is_none() && plan.body.is_none() && plan.cache.is_none());
        }
        for request in [
            json!({"action":"media_work","kind":"admin"}),
            json!({"action":"media_work","kind":"../jobs"}),
            json!({"action":"media_work","kind":"lyrics","path":"v1/admin/jobs"}),
            json!({"action":"media_work","kind":"embeddings","operation":"claim"}),
            json!({"action":"media_work","kind":"artwork","cache_only":true}),
        ] {
            assert!(serde_json::from_value::<Personal>(request).is_err());
        }
    }

    #[test]
    fn routes_exclude_wave_and_untrusted_parameters() {
        let id = Uuid::new_v4();
        let plan = Personal::Radio {
            seed_kind: SeedKind::Artist,
            seed_id: id,
            operation_id: Uuid::new_v4(),
            cache_only: false,
        }
        .plan()
        .unwrap();
        assert_eq!(
            plan.body.unwrap(),
            json!({"kind":"radio","seed_kind":"artist","seed_id":id})
        );
        assert!(serde_json::from_value::<Personal>(json!({"action":"radio","seed_kind":"wave","seed_id":id,"operation_id":id,"cache_only":false})).is_err());
        assert!(serde_json::from_value::<Personal>(json!({"action":"radio","seed_kind":"artist","seed_id":id,"operation_id":id,"cache_only":false,"refresh_radio":true})).is_err());
        let p = Personal::Items {
            id,
            cursor: Some("&external=true".into()),
            cache_only: false,
        }
        .plan()
        .unwrap();
        let url = Url::parse(&format!("https://example.test/{}", p.path)).unwrap();
        assert_eq!(
            url.query_pairs().filter(|(k, _)| k == "external").count(),
            0
        );
        assert_eq!(
            url.query_pairs().find(|(k, _)| k == "cursor").unwrap().1,
            "&external=true"
        );
        assert!(Personal::Stats {
            dimension: Dimension::Artist,
            days: Some(1),
            cursor: None,
            cache_only: false
        }
        .plan()
        .is_err());
    }
}
