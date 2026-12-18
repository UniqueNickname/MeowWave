use super::*;

pub(super) async fn read_page_cancellable(
    state: &AuthClient,
    view: CatalogView,
    cursor: Option<&str>,
    ticket: &crate::auth::collection_reads::ReadTicket<'_>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    if cursor.is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if matches!(view, CatalogView::SavedAlbums) {
        return saved_albums::page(state, session, cursor).await;
    }
    if matches!(view, CatalogView::Liked) {
        let cursor = cursor
            .map(|cursor| {
                cursor
                    .strip_prefix(LOCAL_PREFIX)
                    .ok_or(AuthError::ValidationFailed)
            })
            .transpose()?;
        return cached_recordings(state, session, cursor, true, false).await;
    }
    if cursor.is_some_and(|cursor| cursor.starts_with(local_search::CURSOR_PREFIX)) {
        ticket.check()?;
        return local_search::page(state, session, &view, cursor).await;
    }
    if let Some(local) = cursor.and_then(|value| value.strip_prefix("release-cache:")) {
        return release_projection::read(state, session, &view, Some(local)).await;
    }
    let url = page_url(&session.origin, &view, cursor)?;
    if let Some(local) = cursor.and_then(|cursor| cursor.strip_prefix(LOCAL_PREFIX)) {
        if !matches!(view, CatalogView::Recent) {
            return Err(AuthError::ValidationFailed);
        }
        return cached_recordings(state, session, Some(local), false, false).await;
    }
    let mut profile = crate::auth::api::ReadProfile::new(session);
    drop(current);
    let result = match ticket
        .http(fetch_page(&state.http, &view, &url, &profile.access))
        .await
    {
        Err(AuthError::AuthSessionExpired) => match profile.refresh(state).await {
            Ok(()) => {
                ticket
                    .http(fetch_page(&state.http, &view, &url, &profile.access))
                    .await
            }
            Err(error) => Err(error),
        },
        result => result,
    };
    let mut current = state.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| profile.matches(session))
        .ok_or(AuthError::AuthSessionExpired)?;
    ticket.check()?;
    let result = profile.finish(session, state, result);
    if matches!(view, CatalogView::Recent)
        && cursor.is_none()
        && result
            .as_ref()
            .is_err_and(|error| error.permits_offline_fallback())
    {
        return cached_recordings(state, session, None, false, false).await;
    }
    if matches!(view, CatalogView::Search { .. })
        && cursor.is_none()
        && result
            .as_ref()
            .is_err_and(|error| error.permits_offline_fallback())
    {
        if let Ok(page) = local_search::page(state, session, &view, None).await {
            return Ok(page);
        }
    }
    let mut page = if matches!(
        view,
        CatalogView::Artist { .. } | CatalogView::Release { .. } | CatalogView::LocalEntity { .. }
    ) {
        if cursor.is_none()
            && result
                .as_ref()
                .is_err_and(|error| error.permits_offline_fallback())
        {
            if let Ok(page) = release_projection::read(state, session, &view, None).await {
                return Ok(page);
            }
        }
        release_pages::with_cache(state, session, &url, result).await?
    } else {
        result?
    };
    if page
        .items
        .iter()
        .any(|entry| matches!(entry, CatalogEntry::Recording { .. }))
    {
        if let Ok(mut database) = open_offline_database(state, session).await {
            // Catalog access remains available if the optional local projection cannot be read.
            let _ = attach_local_info(&mut database, session.device, &mut page.items).await;
        }
    }
    Ok(page)
}
