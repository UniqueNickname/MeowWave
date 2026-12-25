-- Correlate a desktop's durable request with its queued or shared improvement
-- job. Only the authenticated device that submitted the operation can read it.
CREATE TABLE storage_improvement_requests (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    op_id TEXT NOT NULL,
    job_id TEXT NOT NULL REFERENCES storage_jobs(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, device_id, op_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id, id) ON DELETE CASCADE
) STRICT;
CREATE INDEX storage_improvement_requests_job ON storage_improvement_requests(job_id);
