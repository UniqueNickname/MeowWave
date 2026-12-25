use super::*;

pub(super) async fn read_items(
    state: &AuthClient,
    profile: &mut crate::auth::api::ReadProfile,
    playlist_id: Uuid,
    version: Option<i64>,
    cursor: Option<&str>,
    ticket: &crate::auth::collection_reads::ReadTicket<'_>,
) -> Result<PlaylistContents, AuthError> {
    let path = format!("{PATH}/{playlist_id}");
    let playlist: Playlist = profile
        .request_collection(
            state,
            &path,
            RESPONSE_LIMIT,
            |url| state.http.get(url),
            ticket,
        )
        .await?;
    let version = version.unwrap_or(playlist.revision);
    let page = profile
        .request_collection(
            state,
            &format!("{PATH}/{playlist_id}/items"),
            RESPONSE_LIMIT,
            |mut url| {
                url.query_pairs_mut()
                    .append_pair("version", &version.to_string())
                    .append_pair("limit", &ITEM_PAGE_SIZE.to_string());
                if let Some(cursor) = cursor {
                    url.query_pairs_mut().append_pair("cursor", cursor);
                }
                state.http.get(url)
            },
            ticket,
        )
        .await?;
    Ok(PlaylistContents {
        playlist,
        page,
        cached: false,
        pending_moves: false,
    })
}
