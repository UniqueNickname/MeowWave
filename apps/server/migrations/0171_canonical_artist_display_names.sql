-- Presentation only: an established identity group can choose an existing
-- provider's Latin-script spelling without changing its canonical ID or raw
-- source names. The choice is reversible when a member is detached.
CREATE VIEW canonical_artist_display_names AS
SELECT requested.id, coalesce(
    (SELECT display_name FROM admin_artist_profiles WHERE artist_id=a.id),
    (SELECT p.display_name FROM artist_identity_members m
       JOIN admin_artist_profiles p ON p.artist_id=m.member_id
       WHERE m.canonical_id=a.id AND p.display_name IS NOT NULL
       ORDER BY m.confirmed_at, m.member_id LIMIT 1),
    CASE WHEN EXISTS (SELECT 1 FROM artist_identity_members WHERE canonical_id=a.id)
      AND NOT (a.name GLOB '*[A-Za-zÀ-ÖØ-öø-ÿĀ-ɏḀ-ỿ]*'
        AND a.name NOT GLOB '*[^ -~À-ÖØ-öø-ÿĀ-ɏḀ-ỿ̀-ͯ‘’“”‐‑–—·]*')
    THEN (SELECT member.name
          FROM artist_identity_members m JOIN artists member ON member.id=m.member_id
          WHERE m.canonical_id=a.id
            AND member.name GLOB '*[A-Za-zÀ-ÖØ-öø-ÿĀ-ɏḀ-ỿ]*'
            AND member.name NOT GLOB '*[^ -~À-ÖØ-öø-ÿĀ-ɏḀ-ỿ̀-ͯ‘’“”‐‑–—·]*'
          ORDER BY member.created_at, member.id LIMIT 1)
    END,
    a.name
) AS name
FROM artists requested
LEFT JOIN artist_identity_members identity ON identity.member_id=requested.id
JOIN artists a ON a.id=coalesce(identity.canonical_id,requested.id);
