use super::*;

impl Deezer {
    /// Import scans artist search pages independently of the interactive
    /// search cursor, which is a track-only cursor.
    pub(crate) async fn import_artist_candidates(
        &self,
        query: &str,
        offset: u32,
    ) -> Result<DiscoveryResult, MetadataError> {
        if offset > MAX_OFFSET || crate::metadata::phrase(query).is_err() {
            return Err(MetadataError::Invalid);
        }
        let data = self.get("/search/artist", Some(query), offset, 12).await?;
        let more = data.get("next").and_then(Value::as_str).is_some();
        let next = offset + 12;
        Ok(DiscoveryResult {
            artists: unique(rows(&data)?.iter().filter_map(artist), |a| &a.id),
            next_offset: (more && next <= MAX_OFFSET).then_some(next),
            partial: more && next > MAX_OFFSET,
            ..Default::default()
        })
    }
}
