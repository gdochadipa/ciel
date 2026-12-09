CREATE TABLE agentic_schema_versions (
    version INTEGER PRIMARY KEY CHECK(version > 0),
    applied_at INTEGER NOT NULL,
    schema_digest TEXT NOT NULL
);
CREATE TABLE permission_runtime_binding (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    owner TEXT NOT NULL,
    agent TEXT NOT NULL,
    deployment TEXT NOT NULL,
    last_observed_at INTEGER NOT NULL CHECK(last_observed_at >= 0)
);
CREATE TABLE permission_resources (
    resource_id TEXT PRIMARY KEY,
    physical_id TEXT NOT NULL UNIQUE,
    principal TEXT NOT NULL,
    alias TEXT NOT NULL UNIQUE,
    epoch INTEGER NOT NULL CHECK(epoch >= 0),
    binding_digest TEXT NOT NULL,
    definition TEXT NOT NULL CHECK(json_valid(definition))
);
CREATE TABLE permission_proposals (
    proposal_id TEXT PRIMARY KEY,
    resource_id TEXT NOT NULL REFERENCES permission_resources(resource_id),
    conversation_key TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK(sequence > 0),
    request_digest TEXT NOT NULL,
    proposal_digest TEXT NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body)),
    state TEXT NOT NULL CHECK(state IN ('pending','accepted','denied','expired','cancelled')),
    resolved_at INTEGER,
    CHECK((state = 'pending' AND resolved_at IS NULL)
       OR (state <> 'pending' AND resolved_at IS NOT NULL)),
    UNIQUE(conversation_key,sequence)
);
CREATE UNIQUE INDEX permission_one_pending ON permission_proposals(conversation_key)
    WHERE state = 'pending';
CREATE TABLE permission_deliveries (
    delivery_id TEXT PRIMARY KEY,
    proposal_id TEXT NOT NULL REFERENCES permission_proposals(proposal_id),
    conversation_key TEXT NOT NULL,
    message_id TEXT,
    state TEXT NOT NULL CHECK(state IN ('sent','unknown','failed')),
    body TEXT NOT NULL CHECK(json_valid(body)),
    CHECK(state <> 'sent' OR message_id IS NOT NULL),
    UNIQUE(conversation_key,message_id)
);
CREATE TABLE permission_decision_receipts (
    receipt_id TEXT PRIMARY KEY,
    proposal_id TEXT NOT NULL REFERENCES permission_proposals(proposal_id),
    inbound_key TEXT NOT NULL UNIQUE,
    request_digest TEXT NOT NULL,
    body_digest TEXT NOT NULL CHECK(length(body_digest) = 64),
    grant_id TEXT REFERENCES permission_grants(grant_id) DEFERRABLE INITIALLY DEFERRED,
    body TEXT NOT NULL CHECK(json_valid(body))
);
CREATE TABLE permission_grants (
    grant_id TEXT PRIMARY KEY,
    resource_id TEXT NOT NULL REFERENCES permission_resources(resource_id),
    source_receipt_id TEXT NOT NULL UNIQUE
        REFERENCES permission_decision_receipts(receipt_id) DEFERRABLE INITIALLY DEFERRED,
    body_digest TEXT NOT NULL CHECK(length(body_digest) = 64),
    starts_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL CHECK(expires_at > starts_at AND expires_at <= starts_at + 93*86400),
    body TEXT NOT NULL CHECK(json_valid(body)),
    UNIQUE(grant_id,resource_id)
);
CREATE TABLE permission_heads (
    resource_id TEXT PRIMARY KEY REFERENCES permission_resources(resource_id),
    grant_id TEXT NOT NULL,
    FOREIGN KEY(grant_id,resource_id) REFERENCES permission_grants(grant_id,resource_id)
);
CREATE TABLE agentic_audit_links (
    audit_sequence INTEGER PRIMARY KEY REFERENCES audit(sequence),
    subject_id TEXT NOT NULL
);
