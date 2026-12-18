-- Change the natural key without changing any historical collection/item ID.
-- Build the parent and its only FK child side by side inside SQLx's transaction.
DROP VIEW recommendation_readiness;

CREATE TABLE recommendation_runs_next (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('daily_mix','weekly_releases','thematic','radio_seeds')),
    slot TEXT NOT NULL,
    template_id TEXT REFERENCES recommendation_templates(id),
    config_version TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('ready','partial','stale')),
    profile_version INTEGER,
    title_vars TEXT CHECK (title_vars IS NULL OR (json_valid(title_vars) AND json_type(title_vars) = 'object')),
    published_at INTEGER NOT NULL,
    release_catalog_revision INTEGER,
    generation_revision INTEGER NOT NULL DEFAULT 1 CHECK (generation_revision >= 1),
    generation_evidence TEXT CHECK (generation_evidence IS NULL OR (json_valid(generation_evidence) AND json_type(generation_evidence) = 'object')),
    UNIQUE (user_id, kind, slot, template_id, generation_revision)
) STRICT;

INSERT INTO recommendation_runs_next
    (id,user_id,kind,slot,template_id,config_version,state,profile_version,title_vars,published_at,release_catalog_revision)
SELECT id,user_id,kind,slot,template_id,config_version,state,profile_version,title_vars,published_at,release_catalog_revision
FROM recommendation_runs;

CREATE TABLE recommendation_run_items_next (
    run_id TEXT NOT NULL REFERENCES recommendation_runs_next(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    recording_id TEXT NOT NULL,
    release_id TEXT REFERENCES releases(id),
    home_position INTEGER CHECK (home_position >= 0),
    scoring_source TEXT CHECK (scoring_source IS NULL OR (json_valid(scoring_source) AND json_type(scoring_source) = 'object')),
    PRIMARY KEY (run_id,position)
) STRICT;

INSERT INTO recommendation_run_items_next
    (run_id,position,recording_id,release_id,home_position,scoring_source)
SELECT run_id,position,recording_id,release_id,home_position,scoring_source FROM recommendation_run_items;

DROP TABLE recommendation_run_items;
DROP TABLE recommendation_runs;
ALTER TABLE recommendation_runs_next RENAME TO recommendation_runs;
ALTER TABLE recommendation_run_items_next RENAME TO recommendation_run_items;

CREATE UNIQUE INDEX recommendation_runs_plain ON recommendation_runs (user_id,kind,slot,generation_revision)
    WHERE template_id IS NULL;
CREATE INDEX recommendation_runs_owner_idx ON recommendation_runs (user_id,published_at DESC,id DESC);
CREATE INDEX recommendation_run_items_recording_idx ON recommendation_run_items (recording_id);

CREATE VIEW recommendation_current_runs AS
SELECT r.* FROM recommendation_runs r
WHERE NOT EXISTS (
    SELECT 1 FROM recommendation_runs n
    WHERE n.user_id=r.user_id AND n.kind=r.kind AND n.slot=r.slot AND n.template_id IS r.template_id
      AND n.generation_revision>r.generation_revision
      AND (n.state IN ('ready','partial') OR r.state='stale')
);

CREATE VIEW recommendation_readiness AS
SELECT u.id, u.created_at,
    ((SELECT count(*) FROM likes l WHERE l.user_id=u.id AND l.active=1) >= 3
     OR (SELECT count(DISTINCT p.recording_id) FROM playback_attempts p
         WHERE p.user_id=u.id AND p.qualified=1 AND p.terminal IS NOT 'skip') >= 3
     OR (SELECT count(DISTINCT a.recording_id) FROM device_availability a
         WHERE a.user_id=u.id AND a.state='available') >= 3
     OR EXISTS(SELECT 1 FROM followed_artists f WHERE f.user_id=u.id AND f.active=1)
     OR EXISTS(SELECT 1 FROM recommendation_runs r WHERE r.user_id=u.id
         AND r.kind IN ('daily_mix','weekly_releases') AND r.state IN ('ready','partial'))) AS has_signals
FROM users u;

ALTER TABLE jobs ADD COLUMN generation_revision INTEGER NOT NULL DEFAULT 1 CHECK (generation_revision >= 1);
ALTER TABLE radio_stations ADD COLUMN daily_visible INTEGER NOT NULL DEFAULT 1 CHECK (daily_visible IN (0,1));
ALTER TABLE recommendation_stream_batches ADD COLUMN generation_evidence TEXT
    CHECK (generation_evidence IS NULL OR (json_valid(generation_evidence) AND json_type(generation_evidence)='object'));
