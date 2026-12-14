use reqwest::{Method, RequestBuilder, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    api::send_json_bounded, endpoint, send_empty, sync_snapshot, AuthClient, AuthError, Session,
};

mod seed_hint;

const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const BASE: &str = "v1/me/recommendations";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CollectionKind {
    DailyMix,
    WeeklyReleases,
    Thematic,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ListeningView {
    Collections,
    Frequent,
}

#[derive(Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeedKind {
    Artist,
    Recording,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Collections {
        kind: CollectionKind,
    },
    Items {
        collection_id: Uuid,
        home: bool,
        cursor: Option<String>,
    },
    SaveCollection {
        collection_id: Uuid,
        title: String,
        operation_id: Uuid,
    },
    Radios {
        cursor: Option<String>,
    },
    ListeningCollections {
        view: ListeningView,
        cursor: Option<String>,
    },
    PrepareDiscoveryArtist {
        provider_id: String,
    },
    ImportDiscoveryArtist {
        provider_id: String,
    },
    ArtistFeedback {
        artist_id: String,
        active: Option<bool>,
    },
    Start {
        seed_kind: SeedKind,
        seed_id: Uuid,
        operation_id: Uuid,
    },
    Next {
        stream_id: Uuid,
        revision: i64,
        operation_id: Uuid,
    },
    Feedback {
        recording_id: Uuid,
        active: bool,
    },
}

struct Request {
    url: Url,
    method: Method,
    body: Option<Value>,
    operation_id: Option<Uuid>,
}

impl Request {
    fn new(origin: &Url, action: Action) -> Result<Self, AuthError> {
        let mut method = Method::GET;
        let mut body = None;
        let mut operation_id = None;
        let mut query = Vec::new();
        let prepare_radio = matches!(&action, Action::PrepareDiscoveryArtist { .. });
        let path = match action {
            Action::Collections { kind } => {
                let (kind, limit) = match kind {
                    CollectionKind::DailyMix => ("daily_mix", "3"),
                    CollectionKind::WeeklyReleases => ("weekly_releases", "3"),
                    CollectionKind::Thematic => ("thematic", "6"),
                };
                query.push(("kind", kind.to_owned()));
                query.push(("limit", limit.to_owned()));
                format!("{BASE}/collections")
            }
            Action::Items {
                collection_id,
                home,
                cursor,
            } => {
                if home {
                    query.push(("view", "home".to_owned()));
                }
                set_cursor(&mut query, cursor)?;
                format!("{BASE}/collections/{collection_id}/items")
            }
            Action::SaveCollection {
                collection_id,
                title,
                operation_id: id,
            } => {
                method = Method::POST;
                operation_id = Some(id);
                body = Some(json!({ "title": title }));
                format!("{BASE}/collections/{collection_id}/playlist")
            }
            Action::ListeningCollections { view, cursor } => {
                let view = match view {
                    ListeningView::Collections => "collections",
                    ListeningView::Frequent => "frequent",
                };
                query.push(("view", view.to_owned()));
                query.push(("limit", "10".to_owned()));
                set_cursor(&mut query, cursor)?;
                "v1/me/listening/recent".to_owned()
            }
            Action::Radios { cursor } => {
                set_cursor(&mut query, cursor)?;
                format!("{BASE}/radios")
            }
            Action::PrepareDiscoveryArtist { provider_id }
            | Action::ImportDiscoveryArtist { provider_id } => {
                if !(1..=20).contains(&provider_id.len())
                    || provider_id.starts_with('0')
                    || !provider_id.bytes().all(|byte| byte.is_ascii_digit())
                {
                    return Err(AuthError::ValidationFailed);
                }
                method = Method::POST;
                if prepare_radio {
                    query.push(("radio", "true".to_owned()));
                }
                format!("v1/catalog/discovery/artists/{provider_id}/import")
            }
            Action::Start {
                seed_kind,
                seed_id,
                operation_id: id,
            } => {
                method = Method::POST;
                operation_id = Some(id);
                body = Some(json!({ "kind": "radio", "seed_kind": seed_kind, "seed_id": seed_id }));
                format!("{BASE}/streams")
            }
            Action::Next {
                stream_id,
                revision,
                operation_id: id,
            } => {
                if revision < 1 {
                    return Err(AuthError::ValidationFailed);
                }
                method = Method::POST;
                operation_id = Some(id);
                body = Some(json!({ "expected_revision": revision, "count": 5 }));
                format!("{BASE}/streams/{stream_id}/next")
            }
            Action::ArtistFeedback { artist_id, active } => {
                if Uuid::parse_str(&artist_id).is_err()
                    && (!(1..=20).contains(&artist_id.len())
                        || artist_id.starts_with('0')
                        || !artist_id.bytes().all(|byte| byte.is_ascii_digit()))
                {
                    return Err(AuthError::ValidationFailed);
                }
                method = match active {
                    Some(true) => Method::PUT,
                    Some(false) => Method::DELETE,
                    None => Method::GET,
                };
                format!("v1/me/taste/disliked-artists/{artist_id}")
            }
            Action::Feedback {
                recording_id,
                active,
            } => {
                method = if active { Method::PUT } else { Method::DELETE };
                format!("v1/me/taste/less-like-this/{recording_id}")
            }
        };
        let mut url = endpoint(origin, &path)?;
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(Self {
            url,
            method,
            body,
            operation_id,
        })
    }

    fn builder(&self, state: &AuthClient, access: &str) -> RequestBuilder {
        let mut request = state
            .http
            .request(self.method.clone(), self.url.clone())
            .bearer_auth(access);
        if let Some(id) = self.operation_id {
            request = request.header("idempotency-key", id.to_string());
        }
        if let Some(body) = &self.body {
            request = request.json(body);
        }
        request
    }

    async fn execute(&self, state: &AuthClient, access: &str) -> Result<Value, AuthError> {
        let request = self.builder(state, access);
        if matches!(self.method, Method::PUT | Method::DELETE) {
            return send_empty(request).await.map(|()| Value::Null);
        }
        send_json_bounded(request, RESPONSE_LIMIT).await
    }
}

fn set_cursor(query: &mut Vec<(&str, String)>, cursor: Option<String>) -> Result<(), AuthError> {
    if let Some(cursor) = cursor {
        if cursor.len() > 4096 {
            return Err(AuthError::ValidationFailed);
        }
        query.push(("cursor", cursor));
    }
    Ok(())
}

struct Profile {
    origin: Url,
    account: Uuid,
    device: Uuid,
    access: Zeroizing<String>,
}

impl Profile {
    fn is_current(&self, session: &Session) -> bool {
        self.origin == session.origin
            && self.account == session.user.id
            && self.device == session.device
    }
}

#[tauri::command]
pub(crate) async fn recommendations(
    state: State<'_, AuthClient>,
    action: Action,
) -> Result<Value, AuthError> {
    let mut profile = {
        let guard = state.session.lock().await;
        let session = guard.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        Profile {
            origin: session.origin.clone(),
            account: session.user.id,
            device: session.device,
            access: session.access.clone(),
        }
    };
    let recording = match &action {
        Action::Start {
            seed_kind: SeedKind::Recording,
            seed_id,
            ..
        } => Some(*seed_id),
        _ => None,
    };
    let mut request = Request::new(&profile.origin, action)?;
    if let Some(recording) = recording {
        if let Some(hint) = seed_hint::read(&state, &profile, recording).await {
            if let Some(body) = request.body.as_mut() {
                if let Some(id) = hint.0 {
                    body["seed_discovery_id"] = json!(id);
                }
                if let Some(artist) = hint.1 {
                    body["seed_artist"] = json!(artist);
                }
            }
        }
    }
    let mut result = request.execute(&state, &profile.access).await;
    if result == Err(AuthError::AuthSessionExpired) {
        let current_access = {
            let mut guard = state.session.lock().await;
            let session = guard
                .as_mut()
                .filter(|s| profile.is_current(s))
                .ok_or(AuthError::AuthSessionExpired)?;
            if session.access == profile.access {
                session
                    .rotate(&state.http, &state.data_root)
                    .await
                    .map(|()| session.access.clone())
            } else {
                Ok(session.access.clone())
            }
        };
        result = match current_access {
            Ok(access) => {
                profile.access = access;
                request.execute(&state, &profile.access).await
            }
            Err(error) => Err(error),
        };
    }
    let mut guard = state.session.lock().await;
    let session = guard
        .as_mut()
        .filter(|s| profile.is_current(s))
        .ok_or(AuthError::AuthSessionExpired)?;
    let result = if result == Err(AuthError::AuthSessionExpired)
        && session.access != profile.access
        && !session.access.is_empty()
    {
        Err(AuthError::ServiceUnavailable)
    } else {
        session.handle_auth_result(&state.data_root, result)
    };
    if request.method != Method::GET {
        return result;
    }
    let key = request.url.as_str();
    match result {
        Ok(payload) => {
            let _ = write_cache(&state, session, key, &payload).await;
            Ok(payload)
        }
        Err(error) if error.permits_offline_fallback() => {
            read_cache(&state, session, key).await.or(Err(error))
        }
        Err(error) => Err(error),
    }
}

#[tauri::command]
pub(crate) async fn recommendation_cached(
    state: State<'_, AuthClient>,
    action: Action,
) -> Result<Value, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let request = Request::new(&session.origin, action)?;
    if request.method != Method::GET {
        return Err(AuthError::ValidationFailed);
    }
    read_cache(&state, session, request.url.as_str()).await
}

async fn write_cache(
    state: &AuthClient,
    session: &Session,
    key: &str,
    payload: &Value,
) -> Result<(), AuthError> {
    let mut db = sync_snapshot::open_offline_database(state, session).await?;
    sqlx::query(
        "INSERT INTO recommendation_cache VALUES (?, ?, CAST(unixepoch('subsec') * 1000 AS INTEGER))
         ON CONFLICT(request_key) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at",
    )
    .bind(key).bind(payload.to_string()).execute(&mut db).await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    sqlx::query(
        "DELETE FROM recommendation_cache WHERE request_key IN (
            SELECT request_key FROM recommendation_cache ORDER BY updated_at DESC, request_key LIMIT -1 OFFSET 128
         )",
    ).execute(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(())
}

async fn read_cache(state: &AuthClient, session: &Session, key: &str) -> Result<Value, AuthError> {
    let mut db = sync_snapshot::open_offline_database(state, session).await?;
    let cached: Option<String> =
        sqlx::query_scalar("SELECT payload FROM recommendation_cache WHERE request_key = ?")
            .bind(key)
            .fetch_optional(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut payload: Value = serde_json::from_str(&cached.ok_or(AuthError::ServerUnreachable)?)
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    payload["cached"] = json!(true);
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radio_refill_carries_stream_revision_and_retry_identity() {
        let origin = Url::parse("https://server.example/").unwrap();
        let stream_id = Uuid::new_v4();
        let operation_id = Uuid::new_v4();
        let request = Request::new(
            &origin,
            Action::Next {
                stream_id,
                revision: 3,
                operation_id,
            },
        )
        .unwrap();
        assert_eq!(request.method, Method::POST);
        assert_eq!(
            request.url.path(),
            format!("/v1/me/recommendations/streams/{stream_id}/next")
        );
        assert_eq!(
            request.body,
            Some(json!({"expected_revision": 3, "count": 5}))
        );
        assert_eq!(request.operation_id, Some(operation_id));
        assert!(matches!(
            Request::new(
                &origin,
                Action::Next {
                    stream_id,
                    revision: 0,
                    operation_id
                }
            ),
            Err(AuthError::ValidationFailed)
        ));
    }

    #[test]
    fn thematic_requests_up_to_six_collections() {
        let origin = Url::parse("https://server.example/").unwrap();
        let request = Request::new(
            &origin,
            Action::Collections {
                kind: CollectionKind::Thematic,
            },
        )
        .unwrap();
        let query = request.url.query().unwrap();
        assert_eq!(query, "kind=thematic&limit=6");
    }

    #[test]
    fn collection_cursor_is_opaque_and_scoped_to_the_requested_view() {
        let origin = Url::parse("https://server.example/").unwrap();
        let collection_id = Uuid::new_v4();
        let cursor = "sealed&view=other";
        let request = Request::new(
            &origin,
            Action::Items {
                collection_id,
                home: true,
                cursor: Some(cursor.into()),
            },
        )
        .unwrap();
        assert_eq!(request.method, Method::GET);
        assert_eq!(
            request.url.path(),
            format!("/v1/me/recommendations/collections/{collection_id}/items")
        );
        let parameters: Vec<_> = request.url.query_pairs().collect();
        assert_eq!(parameters.len(), 2);
        assert_eq!((&*parameters[0].0, &*parameters[0].1), ("view", "home"));
        assert_eq!((&*parameters[1].0, &*parameters[1].1), ("cursor", cursor));
    }
}
