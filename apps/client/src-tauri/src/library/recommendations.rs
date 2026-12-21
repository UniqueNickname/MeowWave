use reqwest::{Method, RequestBuilder, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{api::send_json_bounded, endpoint, send_empty, AuthClient, AuthError, Session};

mod cache;
mod radio_likes;
mod seed_hint;

use cache::{read_cache, write_cache};

const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const BASE: &str = "v1/me/recommendations";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CollectionKind {
    DailyMix,
    WeeklyReleases,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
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
    SaveRadio {
        station_id: Uuid,
        revision: i64,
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
        refresh_radio: Option<bool>,
    },
    StartWave {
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
    RecordingFeedback {
        id: String,
        discovery: bool,
        active: Option<bool>,
    },
}

struct Request {
    url: Url,
    method: Method,
    body: Option<Value>,
    operation_id: Option<Uuid>,
    private_feedback: bool,
}

impl Request {
    fn new(origin: &Url, action: Action) -> Result<Self, AuthError> {
        let mut method = Method::GET;
        let mut body = None;
        let mut operation_id = None;
        let mut query = Vec::new();
        let prepare_radio = matches!(&action, Action::PrepareDiscoveryArtist { .. });
        let private_feedback = matches!(&action, Action::RecordingFeedback { .. });
        let path = match action {
            Action::Collections { kind } => {
                let (kind, limit) = match kind {
                    CollectionKind::DailyMix => ("daily_mix", "3"),
                    CollectionKind::WeeklyReleases => ("weekly_releases", "3"),
                    CollectionKind::Thematic => ("thematic", "6"),
                    CollectionKind::Acoustic => ("acoustic", "5"),
                    CollectionKind::Discovery => ("discovery", "3"),
                    CollectionKind::Forgotten => ("forgotten", "3"),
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
            Action::SaveRadio {
                station_id,
                revision,
                title,
                operation_id: id,
            } => {
                method = Method::POST;
                operation_id = Some(id);
                body = Some(json!({ "title": title }));
                format!("{BASE}/radios/{station_id}/snapshots/{revision}/playlist")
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
                if !meowwave_native_music::discovery_id::Entity::Artist.valid(&provider_id) {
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
                refresh_radio,
            } => {
                method = Method::POST;
                operation_id = Some(id);
                let mut data =
                    json!({ "kind": "radio", "seed_kind": seed_kind, "seed_id": seed_id });
                if refresh_radio == Some(true) {
                    data["refresh_radio"] = json!(true);
                }
                body = Some(data);
                format!("{BASE}/streams")
            }
            Action::StartWave { operation_id: id } => {
                method = Method::POST;
                operation_id = Some(id);
                body = Some(json!({"kind": "wave"}));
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
                    && !meowwave_native_music::discovery_id::Entity::Artist.valid(&artist_id)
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
            Action::RecordingFeedback {
                id,
                discovery,
                active,
            } => {
                method = match active {
                    Some(true) => Method::PUT,
                    Some(false) => Method::DELETE,
                    None => Method::GET,
                };
                if discovery {
                    if !meowwave_native_music::discovery_id::Entity::Track.valid(&id) {
                        return Err(AuthError::ValidationFailed);
                    }
                    let segment: String =
                        url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
                    format!("v1/me/taste/less-like-this/discovery/{segment}")
                } else {
                    let id = Uuid::parse_str(&id).map_err(|_| AuthError::ValidationFailed)?;
                    format!("v1/me/taste/less-like-this/{id}")
                }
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
            private_feedback,
        })
    }

    fn fixed_radio_cache_key(&self) -> Option<String> {
        let body = self.body.as_ref()?;
        if self.method != Method::POST || body["kind"] != "radio" {
            return None;
        }
        let kind = body["seed_kind"].as_str()?;
        let id = body["seed_id"].as_str()?;
        Some(format!("{}/fixed-radio/{kind}/{id}", self.url))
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
        let mut request = self.builder(state, access);
        if self.fixed_radio_cache_key().is_some() {
            // First open may spend 8s on discovery and then use a bounded
            // catalog scan. Do not cut it off at the generic 10s deadline.
            request = request.timeout(std::time::Duration::from_secs(24));
        }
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
        let guard = state.lock_session().await;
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
            let mut guard = state.lock_session().await;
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
    let mut guard = state.lock_session().await;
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
    if request.private_feedback {
        return result;
    }
    let radio = request.fixed_radio_cache_key();
    let key = match radio.as_deref() {
        Some(key) => key,
        None if request.method == Method::GET => request.url.as_str(),
        None => return result,
    };
    match result {
        Ok(payload) => {
            if radio.is_none() || payload["snapshot_revision"].as_i64().is_some_and(|r| r > 0) {
                let _ = write_cache(&state, session, key, &payload).await;
                if radio.is_some() {
                    if let Ok(mut db) =
                        crate::library::profile_db::open_offline_database(&state, session).await
                    {
                        let _ = radio_likes::seed(&mut db, &payload).await;
                    }
                }
            }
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
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let request = Request::new(&session.origin, action)?;
    if request.method != Method::GET {
        return Err(AuthError::ValidationFailed);
    }
    read_cache(&state, session, request.url.as_str()).await
}

#[cfg(test)]
mod tests;
