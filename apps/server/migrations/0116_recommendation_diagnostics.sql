-- Retain only diagnostic metadata. Never copy job details or radio seed identifiers.
CREATE TABLE recommendation_job_history (
    seq INTEGER PRIMARY KEY,
    job_id TEXT NOT NULL,
    fence INTEGER NOT NULL,
    owner TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    revision INTEGER NOT NULL,
    attempt INTEGER NOT NULL,
    outcome TEXT NOT NULL,
    scheduled_ms INTEGER NOT NULL,
    queued_ms INTEGER,
    start_ms INTEGER,
    finish_ms INTEGER,
    theme_summary TEXT CHECK(json_valid(theme_summary)),
    process_cpu_ms INTEGER CHECK(process_cpu_ms >= 0),
    process_peak_rss_bytes INTEGER CHECK(process_peak_rss_bytes >= 0),
    UNIQUE(job_id,fence)
) STRICT;

CREATE INDEX recommendation_job_history_owner ON recommendation_job_history(owner,seq DESC);

CREATE TRIGGER recommendation_history_claim AFTER UPDATE OF fence ON jobs
WHEN NEW.status='running' AND NEW.fence>OLD.fence AND NEW.scope IN (SELECT id FROM users)
 AND NEW.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten',
                  'radio_snapshots','radio_seeds','radio_recording','radio_artist')
BEGIN
    UPDATE recommendation_job_history SET outcome='lease_lost'
        WHERE job_id=OLD.id AND fence=OLD.fence AND outcome='running';
    INSERT INTO recommendation_job_history
        (job_id,fence,owner,kind,revision,attempt,outcome,scheduled_ms,queued_ms,start_ms)
    VALUES (NEW.id,NEW.fence,NEW.scope,NEW.kind,NEW.generation_revision,NEW.attempt,
            'running',NEW.scheduled_at,NEW.enqueued_at,NEW.last_started_at);
    DELETE FROM recommendation_job_history
        WHERE owner=NEW.scope AND seq <= (
            SELECT seq FROM recommendation_job_history
            WHERE owner=NEW.scope ORDER BY seq DESC LIMIT 1 OFFSET 200
        );
END;

CREATE TRIGGER recommendation_history_finish AFTER UPDATE OF status ON jobs
WHEN NEW.fence=OLD.fence AND NEW.finished_at IS NOT NULL
 AND (OLD.status='running' OR (OLD.status='succeeded' AND NEW.status='failed'))
 AND NEW.status!='running'
BEGIN
    UPDATE recommendation_job_history
    SET outcome=CASE
          WHEN NEW.error_code='JOB_CANCELLED' THEN 'cancelled'
          WHEN NEW.status='queued' AND NEW.generation_revision=OLD.generation_revision THEN 'continued'
          WHEN NEW.status='queued' THEN 'succeeded'
          ELSE NEW.status END,
        finish_ms=NEW.finished_at
    WHERE job_id=OLD.id AND fence=OLD.fence;
END;

CREATE TABLE recommendation_ranking_tuning (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    version INTEGER NOT NULL CHECK(version>=0),
    config TEXT CHECK(json_valid(config))
) STRICT;
INSERT INTO recommendation_ranking_tuning VALUES(1,0,NULL);
