-- Keep original members, credits and personal rows intact. Only the catalog
-- read identity changes, so a provider link can be corrected without data loss.
CREATE TABLE artist_identity_members (
    member_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id),
    canonical_id TEXT NOT NULL REFERENCES artists(id) CHECK (canonical_id <> member_id),
    decision_version INTEGER NOT NULL CHECK (decision_version >= 1),
    evidence TEXT NOT NULL CHECK (json_valid(evidence)),
    confirmed_at INTEGER NOT NULL
) STRICT;
CREATE INDEX artist_identity_canonical_idx ON artist_identity_members(canonical_id, member_id);

CREATE TRIGGER artist_identity_flat_insert
BEFORE INSERT ON artist_identity_members
WHEN EXISTS (SELECT 1 FROM artist_identity_members WHERE member_id = NEW.canonical_id)
  OR EXISTS (SELECT 1 FROM artist_identity_members WHERE canonical_id = NEW.member_id)
BEGIN
    SELECT RAISE(ABORT, 'artist identity must point directly to a canonical artist');
END;

CREATE TRIGGER artist_identity_no_reparent
BEFORE UPDATE ON artist_identity_members
BEGIN
    SELECT RAISE(ABORT, 'artist identity changes require a new decision');
END;

CREATE VIEW canonical_discovery_artist_identities AS
SELECT d.discovery_id, d.artist_id AS member_id,
       coalesce(m.canonical_id, d.artist_id) AS artist_id, d.artwork
FROM discovery_artist_identities d
LEFT JOIN artist_identity_members m ON m.member_id = d.artist_id;

CREATE TABLE artist_identity_refusals (
    first_discovery_id TEXT NOT NULL REFERENCES discovery_artist_identities(discovery_id),
    second_discovery_id TEXT NOT NULL REFERENCES discovery_artist_identities(discovery_id),
    rejected_at INTEGER NOT NULL,
    CHECK (first_discovery_id < second_discovery_id),
    PRIMARY KEY (first_discovery_id, second_discovery_id)
) STRICT;

CREATE TABLE artist_identity_audit (
    id INTEGER PRIMARY KEY,
    member_id TEXT NOT NULL REFERENCES artists(id),
    canonical_id TEXT NOT NULL REFERENCES artists(id),
    decision_version INTEGER NOT NULL,
    evidence TEXT NOT NULL CHECK (json_valid(evidence)),
    changed_at INTEGER NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('confirm', 'revoke'))
) STRICT;

CREATE TABLE artist_identity_release_equivalences (
    member_id TEXT NOT NULL REFERENCES artist_identity_members(member_id) ON DELETE CASCADE,
    first_provider_id TEXT NOT NULL,
    second_provider_id TEXT NOT NULL,
    PRIMARY KEY(member_id, first_provider_id, second_provider_id)
) STRICT;

-- Select current state per owner. Never copy, remove, or combine two owners'
-- records; the original history is available after correcting a link.
CREATE VIEW canonical_followed_artists AS
SELECT user_id, entity_id, active, version, changed_at FROM (
    SELECT f.user_id, coalesce(m.canonical_id, f.entity_id) AS entity_id,
           f.active, max(f.version) OVER (
              PARTITION BY f.user_id, coalesce(m.canonical_id, f.entity_id)
           ) AS version, f.changed_at,
           row_number() OVER (
              PARTITION BY f.user_id, coalesce(m.canonical_id, f.entity_id)
              ORDER BY f.changed_at DESC, (m.canonical_id IS NULL) DESC, f.entity_id
           ) AS rank
    FROM followed_artists f
    LEFT JOIN artist_identity_members m ON m.member_id=f.entity_id
) WHERE rank=1;

CREATE TABLE artist_identity_page_snapshots (
    discovery_id TEXT PRIMARY KEY NOT NULL REFERENCES discovery_artist_identities(discovery_id),
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(cast(payload AS blob)) <= 262144),
    observed_at INTEGER NOT NULL
) STRICT;
