//! Canonical playback metadata. Bind the recording before each credit branch:
//! joining the unbounded display view may materialize the entire credit table.
//! The indexed branches preserve the catalog_display_credits view's policy.

macro_rules! track_select {
    ($prefix:literal) => {
        concat!(
            "SELECT ",
            $prefix,
            "r.id, r.title, r.duration_ms, r.version_kind, r.explicit, r.added_at, r.revision,
           (SELECT metadata FROM catalog_track_metadata WHERE recording_id=r.id) AS metadata,
           (
               SELECT json_group_array(json_object(
                   'id', a.id,
                   'name', (SELECT name FROM canonical_artist_display_names WHERE id=a.id),
                   'country', a.country,
                   'discovery_id', (SELECT d.discovery_id FROM discovery_artist_identities d WHERE d.artist_id=a.id),
                   'artwork', (SELECT d.artwork FROM discovery_artist_identities d WHERE d.artist_id=a.id),
                   'alias_names', json((
                       SELECT json_group_array(value ORDER BY sort_key, value)
                       FROM (
                           SELECT value, min(search_key) AS sort_key
                           FROM (
                               SELECT n.value, n.search_key FROM names n WHERE n.kind='artist' AND (
                                   n.entity_id=a.id OR n.entity_id IN (
                                       SELECT member_id FROM artist_identity_members WHERE canonical_id=a.id
                                   )
                               )
                               UNION
                               SELECT member.name, member.sort_key FROM artist_identity_members identity
                               JOIN artists member ON member.id=identity.member_id
                               WHERE identity.canonical_id=a.id
                           ) GROUP BY value
                       )
                   ))
               ) ORDER BY c.position)
               FROM (
                   SELECT position, artist_id FROM recording_credits WHERE recording_id = r.id
                   UNION ALL
                   SELECT 1, h.artist_id FROM recommendation_recording_hints h
                   WHERE h.recording_id = r.id AND NOT EXISTS (
                       SELECT 1 FROM recording_credits rc
                       WHERE rc.recording_id = h.recording_id AND rc.role = 'credited'
                   )
               ) c
               LEFT JOIN artist_identity_members identity ON identity.member_id=c.artist_id
               JOIN artists a ON a.id=coalesce(identity.canonical_id,c.artist_id)
           ) AS artists
    FROM recordings r"
        )
    };
}

pub(crate) const SELECT_TRACK: &str = track_select!("");
pub(super) const SELECT_REQUESTED_TRACK: &str = track_select!("chain.requested, ");
pub(crate) const SELECT_PLACED_TRACK: &str = track_select!(
    "rt.disc, rt.position, (SELECT m.number FROM release_track_metadata m
      WHERE (m.release_id,m.disc,m.position)=(rt.release_id,rt.disc,rt.position)) AS track_number, "
);

#[cfg(test)]
mod tests {
    use serde_json::Value;

    #[tokio::test]
    async fn keyed_projection_preserves_credit_order_provider_fallback_and_redirect() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open_database(&dir.path().join("metadata.sqlite"))
            .await
            .unwrap();
        let mut connection = db.acquire().await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO artists(id,name,sort_key,created_at) VALUES
                 ('00000001-0000-4000-8000-000000000001','One','one',0),
                 ('00000001-0000-4000-8000-000000000002','Two','two',0),
                 ('00000001-0000-4000-8000-000000000003','Hint','hint',0),
                 ('00000001-0000-4000-8000-000000000004','一','一',0),
                 ('00000001-0000-4000-8000-000000000005','Unrelated','one',0);
             INSERT INTO artist_identity_members VALUES
                 ('00000001-0000-4000-8000-000000000004','00000001-0000-4000-8000-000000000001',1,'{}',0);
             INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES
                 ('00000000-0000-4000-8000-000000000001','One','one','master',0,1),
                 ('00000000-0000-4000-8000-000000000002','Two','two','master',0,1),
                 ('00000000-0000-4000-8000-000000000003','Old','old','master',0,1),
                 ('00000000-0000-4000-8000-000000000004','Provisional','provisional','master',0,1);
             UPDATE recordings SET merged_to='00000000-0000-4000-8000-000000000001'
                 WHERE id='00000000-0000-4000-8000-000000000003';
             INSERT INTO recording_credits(recording_id,position,artist_id,role) VALUES
                 ('00000000-0000-4000-8000-000000000001',3,'00000001-0000-4000-8000-000000000001','credited'),
                 ('00000000-0000-4000-8000-000000000001',1,'00000001-0000-4000-8000-000000000002','credited'),
                 ('00000000-0000-4000-8000-000000000002',0,'00000001-0000-4000-8000-000000000001','guest');
             INSERT INTO recommendation_recording_hints(recording_id,discovery_id,artist_id,observed_at) VALUES
                 ('00000000-0000-4000-8000-000000000001','100','00000001-0000-4000-8000-000000000003',0),
                 ('00000000-0000-4000-8000-000000000002','200','00000001-0000-4000-8000-000000000003',0);
             INSERT INTO recommendation_seed_artist_hints(recording_id,artist_id) VALUES
                 ('00000000-0000-4000-8000-000000000004','00000001-0000-4000-8000-000000000003');",
        )
        .execute(&mut *connection)
        .await
        .unwrap();

        for (input, canonical) in [(1, 1), (2, 2), (3, 1), (4, 4)] {
            let source = format!("00000000-0000-4000-8000-{input:012}");
            let id = format!("00000000-0000-4000-8000-{canonical:012}");
            let expected: Vec<String> = sqlx::query_scalar(
                "SELECT artist_id FROM catalog_display_credits WHERE recording_id=? ORDER BY position",
            )
            .bind(&id)
            .fetch_all(&mut *connection)
            .await
            .unwrap();
            let track = crate::catalog::resolve_track(&mut connection, &source)
                .await
                .unwrap()
                .unwrap();
            let value = serde_json::to_value(track).unwrap();
            let actual: Vec<_> = value["artists"]
                .as_array()
                .unwrap()
                .iter()
                .map(|artist| artist["id"].as_str().unwrap().to_owned())
                .collect();
            assert_eq!(value["id"], Value::String(id));
            assert_eq!(actual, expected);
            for artist in value["artists"].as_array().unwrap() {
                if artist["name"] == "One" {
                    assert_eq!(artist["alias_names"], serde_json::json!(["一"]));
                }
            }
        }
    }
}
