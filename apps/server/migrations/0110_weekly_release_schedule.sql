-- Only move the previous factory-default slot. Explicit per-mechanism
-- settings and inherited custom server hours are preserved. Existing
-- publications, jobs, dates, leases and revisions are not rewritten.
UPDATE recommendation_schedules
SET local_time = '05:05'
WHERE kind = 'weekly_releases' AND local_time IS NULL AND timezone IS NULL
  AND (SELECT daily_local_time FROM schedule_config WHERE id = 1) = '05:00';
