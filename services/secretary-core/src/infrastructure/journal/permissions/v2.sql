CREATE TABLE agentic_jobs (
    queue_ordinal INTEGER PRIMARY KEY,
    job_id TEXT NOT NULL UNIQUE,
    resource_id TEXT NOT NULL REFERENCES permission_resources(resource_id),
    grant_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    state TEXT NOT NULL CHECK(state IN ('queued','running','paused','unknown','cancelled','completed')),
    FOREIGN KEY(grant_id,resource_id) REFERENCES permission_grants(grant_id,resource_id),
    FOREIGN KEY(job_id,revision) REFERENCES agentic_job_checkpoints(job_id,revision)
        DEFERRABLE INITIALLY DEFERRED
);
CREATE UNIQUE INDEX agentic_jobs_one_running ON agentic_jobs(state) WHERE state='running';
CREATE INDEX agentic_jobs_queue ON agentic_jobs(state,queue_ordinal);
CREATE INDEX agentic_jobs_fences ON agentic_jobs(resource_id) WHERE state='unknown';
CREATE TABLE agentic_job_checkpoints (
    job_id TEXT NOT NULL REFERENCES agentic_jobs(job_id),
    revision INTEGER NOT NULL CHECK(revision > 0),
    request_id TEXT UNIQUE,
    request_digest TEXT,
    body_digest TEXT NOT NULL CHECK(length(body_digest)=64),
    body TEXT NOT NULL CHECK(json_valid(body) AND length(CAST(body AS BLOB))<=32768),
    recorded_at INTEGER NOT NULL,
    PRIMARY KEY(job_id,revision),
    CHECK((request_id IS NULL AND request_digest IS NULL)
        OR (request_id IS NOT NULL AND request_digest IS NOT NULL AND length(request_digest)=64))
);
