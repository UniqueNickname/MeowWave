use serde::Serialize;
use tauri::State;
use zeroize::Zeroizing;

use super::{endpoint, send_json, vault, AuthClient, AuthError, ProfileView, Status, User};

#[derive(Serialize)]
struct Request<'a> {
    username: &'a str,
    current_password: &'a str,
}

#[tauri::command]
pub(crate) async fn auth_change_username(
    state: State<'_, AuthClient>,
    username: String,
    current_password: String,
) -> Result<ProfileView, AuthError> {
    let password = Zeroizing::new(current_password);
    if !(1..=128).contains(&username.chars().count())
        || username.trim() != username
        || username.chars().any(char::is_control)
        || !(12..=128).contains(&password.chars().count())
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if !matches!(session.user.status, Status::Active) {
        return Err(AuthError::AuthForbidden);
    }
    let url = endpoint(&session.origin, "v1/me/username")?;
    let body = Request {
        username: &username,
        current_password: &password,
    };
    let request = |access: &str| state.http.post(url.clone()).bearer_auth(access).json(&body);
    let result = match send_json(request(&session.access)).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => send_json(request(&session.access)).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    #[cfg(windows)]
    state.note_transport(&result);
    let user: User = session.handle_auth_result(&state.data_root, result)?;
    if session.user.id != user.id || !matches!(user.status, Status::Active) {
        return Err(AuthError::UnexpectedResponse);
    }
    session.user = user;
    vault::save(&state.data_root, session)?;
    let user = session.user.clone();
    drop(current);
    Ok(state.profile_view(user).await)
}
