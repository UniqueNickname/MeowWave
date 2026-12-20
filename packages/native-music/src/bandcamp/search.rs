//! Rank autocomplete hints before spending the bounded track page budget.
//! The catalog matcher still verifies the page credits, version and duration.
use super::{bounded, parse, request, Client, MusicError, Url, HOME, PAGE_LIMIT};
use crate::matching::normalize;

async fn autocomplete(
    client: &Client,
    query: &str,
    current: &impl Fn() -> bool,
) -> Result<Vec<parse::Hint>, MusicError> {
    let body = serde_json::json!({"search_text":query,"search_filter":"t","full_page":false,"fan_id":null});
    let response = request(
        client,
        Url::parse(HOME).map_err(|_| MusicError::ProviderFailed)?,
        Some(body),
        false,
        current,
    )
    .await?;
    parse::candidates(&bounded(response, PAGE_LIMIT, current).await?)
}

pub(super) async fn choices(
    client: &Client,
    query: &str,
    titles: &[String],
    current: &impl Fn() -> bool,
) -> Result<Vec<(String, u64)>, MusicError> {
    let Some(title) = titles
        .first()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && s.chars().count() <= 200 && !s.chars().any(char::is_control))
    else {
        return Ok(autocomplete(client, query, current)
            .await?
            .into_iter()
            .map(|h| (h.key, h.id))
            .collect());
    };
    let artist = query
        .strip_suffix(title)
        .map(|s| normalize(s, true))
        .unwrap_or_default();
    let target = normalize(title, true);
    let rank = |hint: &parse::Hint| {
        let name = normalize(&hint.name, true);
        let by = normalize(&hint.artist, true);
        (name != target, artist.is_empty() || artist != by)
    };
    let mut hints = autocomplete(client, query, current).await?;
    if query != title && !hints.iter().any(|h| rank(h) == (false, false)) {
        hints.extend(autocomplete(client, title, current).await?);
    }
    hints.sort_by_key(rank);
    let mut seen = std::collections::HashSet::new();
    if hints.first().is_some_and(|h| rank(h) == (false, false)) {
        hints.retain(|h| rank(h) == (false, false));
    }
    Ok(hints
        .into_iter()
        .filter(|h| seen.insert(h.id))
        .map(|h| (h.key, h.id))
        .collect())
}
