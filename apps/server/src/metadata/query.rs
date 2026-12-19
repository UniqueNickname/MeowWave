//! Escaping and validation for the existing MusicBrainz search expressions.
use super::{DiscoveryScope, MetadataError};

pub(super) fn phrase(value: &str) -> Result<String, MetadataError> {
    if value.trim().is_empty() || value.chars().count() > 200 || value.chars().any(char::is_control)
    {
        return Err(MetadataError::Invalid);
    }
    Ok(format!(
        "\"{}\"",
        value.trim().replace('\\', "\\\\").replace('"', "\\\"")
    ))
}
pub(super) fn discovery_query(
    query: &str,
    scope: DiscoveryScope,
    offset: u16,
) -> Result<String, MetadataError> {
    if offset > 500 || !offset.is_multiple_of(25) {
        return Err(MetadataError::Invalid);
    }
    let words = query
        .split_whitespace()
        .map(phrase)
        .collect::<Result<Vec<_>, _>>()?;
    let query = phrase(query)?;
    let combined = words
        .iter()
        .map(|word| format!("(recording:{word} OR artist:{word} OR release:{word})"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(match scope {
        DiscoveryScope::All => combined,
        DiscoveryScope::Recording => format!("recording:{query}"),
        DiscoveryScope::Artist => format!("artist:{query}"),
        DiscoveryScope::Release => format!("release:{query}"),
    })
}

pub(super) fn recording_query(
    title: &str,
    artist: Option<&str>,
    offset: u16,
) -> Result<String, MetadataError> {
    if offset > 500 || !offset.is_multiple_of(25) {
        return Err(MetadataError::Invalid);
    }
    let mut query = format!("recording:{}", phrase(title)?);
    if let Some(artist) = artist {
        query.push_str(&format!(" AND artist:{}", phrase(artist)?));
    }
    Ok(query)
}
