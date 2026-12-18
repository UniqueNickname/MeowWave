-- No rewrite of the previous schedule, jobs, leases, collections or radio.
-- NULL timezone inherits the server zone; NULL time for either legacy
-- daily mechanism inherits its existing server-local time.
CREATE TABLE recommendation_schedules (
    kind TEXT PRIMARY KEY NOT NULL CHECK(kind IN (
        'prepare','daily_mix','weekly_releases','thematic','radio_recording','radio_artist'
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

INSERT INTO recommendation_schedules(kind,interval_days,local_time) VALUES
    ('prepare',1,'04:50'),
    ('daily_mix',1,NULL),
    ('weekly_releases',1,NULL),
    ('thematic',3,'05:10'),
    ('radio_recording',3,'05:30'),
    ('radio_artist',3,'05:30');

CREATE TABLE recommendation_dispatch (
    id INTEGER PRIMARY KEY NOT NULL CHECK(id=1),
    max_concurrent INTEGER NOT NULL DEFAULT 1 CHECK(max_concurrent BETWEEN 1 AND 2),
    pause_ms INTEGER NOT NULL DEFAULT 0 CHECK(pause_ms BETWEEN 0 AND 30000),
    available_at INTEGER NOT NULL DEFAULT 0,
    manual_streak INTEGER NOT NULL DEFAULT 0 CHECK(manual_streak BETWEEN 0 AND 3)
) STRICT;
INSERT INTO recommendation_dispatch(id) VALUES (1);

ALTER TABLE jobs ADD COLUMN manual_priority INTEGER NOT NULL DEFAULT 0
    CHECK(manual_priority IN (0,1));
ALTER TABLE jobs ADD COLUMN enqueued_at INTEGER;
ALTER TABLE jobs ADD COLUMN finished_at INTEGER;
ALTER TABLE jobs ADD COLUMN pending_rerun INTEGER NOT NULL DEFAULT 0
    CHECK(pending_rerun IN (0,1));

CREATE INDEX recommendation_job_dispatch ON jobs(status,next_attempt_at,kind,manual_priority);
