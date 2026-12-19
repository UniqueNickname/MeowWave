-- Append-only series identity; each publication owns its immutable set of items.
-- Rebuild only affected CHECK constraints, retaining snapshot keys and provenance.
CREATE TABLE recommendation_acoustic_series (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    label_number INTEGER NOT NULL CHECK (label_number > 0),
    active_slot TEXT,
    active_revision INTEGER,
    PRIMARY KEY(user_id,id),
    UNIQUE(user_id,label_number)
) STRICT;

DROP VIEW recommendation_readiness;
DROP VIEW recommendation_current_runs;

CREATE TABLE recommendation_runs_next (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('daily_mix','weekly_releases','thematic','radio_seeds','acoustic')),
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
    series_id TEXT,
    CHECK ((kind = 'acoustic') = (series_id IS NOT NULL)),
    UNIQUE (user_id, kind, slot, template_id, generation_revision),
    FOREIGN KEY (user_id, series_id) REFERENCES recommendation_acoustic_series(user_id, id)
) STRICT;

INSERT INTO recommendation_runs_next
    (id,user_id,kind,slot,template_id,config_version,state,profile_version,title_vars,published_at,release_catalog_revision,generation_revision,generation_evidence)
SELECT id,user_id,kind,slot,template_id,config_version,state,profile_version,title_vars,published_at,release_catalog_revision,generation_revision,generation_evidence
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
    WHERE template_id IS NULL AND series_id IS NULL;
CREATE UNIQUE INDEX recommendation_runs_acoustic ON recommendation_runs(user_id,series_id,slot,generation_revision)
    WHERE series_id IS NOT NULL;
CREATE INDEX recommendation_runs_owner_idx ON recommendation_runs (user_id,published_at DESC,id DESC);
CREATE INDEX recommendation_run_items_recording_idx ON recommendation_run_items (recording_id);

CREATE VIEW recommendation_current_runs AS
SELECT r.* FROM recommendation_runs r
WHERE NOT EXISTS (
    SELECT 1 FROM recommendation_runs n
    WHERE n.user_id=r.user_id AND n.kind=r.kind AND n.slot=r.slot AND n.template_id IS r.template_id
      AND n.series_id IS r.series_id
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

CREATE TABLE recommendation_schedules_next (
    kind TEXT PRIMARY KEY NOT NULL CHECK(kind IN (
        'prepare','daily_mix','weekly_releases','thematic','acoustic','radio_recording','radio_artist'
    )),
    enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1)),
    interval_days INTEGER NOT NULL CHECK(interval_days BETWEEN 1 AND 90),
    anchor TEXT NOT NULL DEFAULT '1970-01-01'
        CHECK(length(anchor)=10 AND date(anchor,'+0 days') IS NOT NULL AND date(anchor,'+0 days')=anchor),
    timezone TEXT CHECK(length(timezone) BETWEEN 1 AND 64),
    local_time TEXT CHECK(
        (local_time IS NULL AND kind IN ('daily_mix','weekly_releases'))
        OR (length(local_time)=5 AND local_time GLOB '[0-2][0-9]:[0-5][0-9]'
            AND substr(local_time,1,2)<='23' AND local_time IS NOT NULL)
    )
) STRICT;

INSERT INTO recommendation_schedules_next SELECT * FROM recommendation_schedules;
DROP TABLE recommendation_schedules;
ALTER TABLE recommendation_schedules_next RENAME TO recommendation_schedules;
INSERT INTO recommendation_schedules(kind,interval_days,local_time) VALUES ('acoustic',3,'05:15');

CREATE TABLE recommendation_issuances_next (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    mechanism TEXT NOT NULL CHECK (mechanism IN ('daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'wave', 'radio')),
    day TEXT NOT NULL CHECK (length(day) = 10),
    recording_id TEXT NOT NULL,
    issued_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, mechanism, day, recording_id)
) STRICT;
INSERT INTO recommendation_issuances_next SELECT * FROM recommendation_issuances;
DROP TABLE recommendation_issuances;
ALTER TABLE recommendation_issuances_next RENAME TO recommendation_issuances;
CREATE INDEX recommendation_issuances_owner_idx ON recommendation_issuances(user_id,day DESC);
