-- SearchCore initial schema
-- Document metadata and index-sync state live in SQLite; full-text content
-- itself is indexed separately by Tantivy (see src/search). This table is
-- the single source of truth for ownership, categories and indexing status.

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS users (
    id          TEXT PRIMARY KEY,          -- UUID
    username    TEXT NOT NULL UNIQUE,
    api_key_hash TEXT NOT NULL UNIQUE,      -- SHA-256 hex of the raw API key
    role        TEXT NOT NULL CHECK (role IN ('admin', 'user')) DEFAULT 'user',
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_users_api_key_hash ON users(api_key_hash);

CREATE TABLE IF NOT EXISTS documents (
    id              TEXT PRIMARY KEY,      -- UUID, also used as the Tantivy doc id field
    owner_id        TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    title           TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    content         TEXT NOT NULL,
    category        TEXT NOT NULL DEFAULT 'uncategorized',
    content_hash    TEXT NOT NULL,          -- SHA-256 of title+description+content, for duplicate detection
    index_status    TEXT NOT NULL CHECK (index_status IN ('pending', 'indexing', 'indexed', 'failed')) DEFAULT 'pending',
    index_error     TEXT,
    index_attempts  INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    deleted_at      TEXT
);

CREATE INDEX IF NOT EXISTS idx_documents_owner ON documents(owner_id);
CREATE INDEX IF NOT EXISTS idx_documents_category ON documents(category);
CREATE INDEX IF NOT EXISTS idx_documents_status ON documents(index_status);
CREATE UNIQUE INDEX IF NOT EXISTS idx_documents_owner_hash ON documents(owner_id, content_hash) WHERE deleted_at IS NULL;

-- Queue of indexing jobs processed by the background workers. A row is
-- inserted whenever a document is created, updated, or deleted, and removed
-- once the corresponding Tantivy write has been committed.
CREATE TABLE IF NOT EXISTS indexing_jobs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    document_id TEXT NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    job_type    TEXT NOT NULL CHECK (job_type IN ('upsert', 'delete')),
    status      TEXT NOT NULL CHECK (status IN ('queued', 'processing', 'done', 'failed')) DEFAULT 'queued',
    attempts    INTEGER NOT NULL DEFAULT 0,
    last_error  TEXT,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_indexing_jobs_status ON indexing_jobs(status);
CREATE INDEX IF NOT EXISTS idx_indexing_jobs_document ON indexing_jobs(document_id);

-- One row per search request, used for analytics (popular terms, volume).
CREATE TABLE IF NOT EXISTS search_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id     TEXT REFERENCES users(id) ON DELETE SET NULL,
    query_text  TEXT NOT NULL,
    result_count INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_search_log_created ON search_log(created_at);
CREATE INDEX IF NOT EXISTS idx_search_log_query ON search_log(query_text);

-- Point-in-time snapshots of indexing throughput/failure counts, written by
-- the background worker so /analytics/indexing can report trends cheaply.
CREATE TABLE IF NOT EXISTS indexing_stats (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    documents_indexed INTEGER NOT NULL DEFAULT 0,
    documents_failed  INTEGER NOT NULL DEFAULT 0,
    duration_ms       INTEGER NOT NULL DEFAULT 0,
    recorded_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
