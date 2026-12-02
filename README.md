# SearchCore

A high-performance document indexing and full-text search REST API, built
with Rust, Axum and Tantivy. Document metadata, ownership and indexing
state live in SQLite; the full-text search index itself is a separate
Tantivy index on disk, kept in sync by a small background worker.

> **Verification status:** this project was written in an environment with
> no network access to crates.io, so it has never actually been compiled,
> tested or benchmarked. Everything in this README describes the intended
> design and usage; see [`PROJECT_REPORT.md`](./PROJECT_REPORT.md) for the
> honest, detailed account of what has and has not been verified.

## Architecture

```
HTTP request
   │
   ▼
Axum router (src/routes) ── X-API-Key middleware (src/auth) ── per-user rate limit
   │
   ├─ documents.rs   CRUD + bulk import, writes to SQLite, enqueues an indexing job
   ├─ search.rs       reads from the Tantivy index only, logs the query for analytics
   ├─ index_admin.rs  admin-only index health + manual reindex
   ├─ analytics.rs    search + indexing analytics, read from SQLite
   └─ users.rs        admin-only API key provisioning

Background workers (src/indexing/worker.rs)
   │  wake on a Tokio Notify (new job) or a 500ms poll interval
   ▼
claim queued jobs (src/db) ── apply to Tantivy (src/search) ── commit ── update status
```

Document metadata (title, description, category, ownership, indexing
status) is the system of record in SQLite. The document's searchable
*content* is also indexed into Tantivy, which is purpose-built for ranked
full-text queries — splitting these two concerns is why the two stores
exist side by side rather than trying to do both in one.

Every document write (create, update, delete) inserts a row into
`indexing_jobs` rather than touching Tantivy synchronously inside the
request. This keeps write latency independent of indexing latency and
gives transient indexing failures an automatic retry path.

## Technology stack

- **Rust** (2021 edition)
- **Axum** + **Tokio** — async HTTP server and runtime
- **SQLite** via **SQLx** — document metadata, users, jobs, analytics
- **Tantivy** — full-text search engine (title/description/content fields,
  field boosting, phrase queries, range filtering on category/date,
  snippet highlighting)
- **Serde** — request/response (de)serialization
- Hand-written OpenAPI 3.0 spec (`openapi.yaml`) served at `/openapi.yaml`
  with an interactive Swagger UI at `/docs`
- **Docker** / Docker Compose for containerized runs

## Core features

- **Auth**: per-user API keys (SHA-256 hashed at rest, shown once at
  creation), `admin` / `user` roles, ownership-based access control on
  every document endpoint.
- **Documents**: create / read / update / soft-delete, bulk import (up to
  500 per request, per-item success/duplicate/failure reporting),
  duplicate detection via a content hash scoped per owner.
- **Search**: keyword, phrase (`"exact phrase"`), and field-specific
  (`title:foo`) queries; category and created-date filtering; pagination;
  relevance ranking with title/description/content field boosts; matched
  term highlighting via Tantivy snippets.
- **Indexing**: an at-least-once background job queue, automatic retry of
  failed jobs (bounded attempts), admin endpoints to force a reindex or
  requeue every failed document, and an index-health endpoint comparing
  the live Tantivy document count against SQLite's status breakdown.
- **Analytics**: search volume, average latency, most popular query terms;
  cumulative indexing throughput/failure counts.
- **Reliability**: request body size limits, a per-user fixed-window rate
  limiter, centralized error handling with one JSON error shape, structured
  `tracing` logs, and graceful shutdown on `SIGTERM`/Ctrl+C.

## Project layout

```
src/
  main.rs              binary entry point: config, DB, index, router, workers
  lib.rs               re-exports every module as the `searchcore` library
  config.rs            environment-variable configuration
  error.rs             AppError -> HTTP status/JSON mapping
  state.rs             AppState (DB pool, search index, rate limiter)
  auth/                API key generation/hashing, auth + admin middleware
  db/                  SQLite queries and row/response models
  search/              Tantivy schema, index wrapper, query building
  indexing/            background job-queue worker
  routes/              Axum handlers, grouped by resource
migrations/            SQLite schema (sqlx migrate)
tests/                 integration tests against the real Axum router
benches/               dependency-free search-latency benchmark
seed_data/             20 realistic sample documents + `cargo run --bin seed`
```

## Configuration

Copy `.env.example` to `.env` and adjust as needed — every variable is
documented inline there (database path, Tantivy index directory, rate
limit, worker count, request size cap, bootstrap admin API key).

## Running locally

```bash
cp .env.example .env
cargo run --bin searchcore
```

On first run (empty database), SearchCore creates a bootstrap admin user
using `SEED_ADMIN_API_KEY` from the environment and logs it once. Use that
key to provision further users:

```bash
curl -X POST http://localhost:8080/api/users \
  -H "X-API-Key: $SEED_ADMIN_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"username": "alice", "role": "user"}'
# => { "id": "...", "username": "alice", "role": "user", "api_key": "sc_live_..." }
```

### Loading sample data

```bash
cargo run --bin seed
```

Loads `seed_data/sample_documents.json` (20 documents about Rust, web
backends and search) under the bootstrap admin account, then drains the
indexing queue once so the data is immediately searchable — useful for
trying out search locally without writing your own documents first.

### Running with Docker

```bash
docker compose up --build
```

## API overview

Full detail is in `openapi.yaml` / `/docs`; the shape of each resource:

| Method & path                        | Auth        | Description |
|---------------------------------------|-------------|-------------|
| `GET /healthz`                        | none        | liveness check |
| `POST /api/documents`                 | API key     | create a document |
| `GET /api/documents`                  | API key     | list (own documents, or all for admins), filter by category, paginated |
| `POST /api/documents/bulk`            | API key     | bulk import, up to 500 documents |
| `GET/PUT/DELETE /api/documents/{id}`  | API key     | fetch / update / soft-delete (owner or admin only) |
| `GET /api/search`                     | API key     | full-text search: `q`, `category`, `created_after`/`created_before`, `limit`, `offset`, `all_owners` (admin) |
| `GET /api/index/stats`                | admin       | Tantivy vs. SQLite index-status comparison |
| `POST /api/index/reindex/{id}`        | admin       | force one document back into the queue |
| `POST /api/index/reindex-failed`      | admin       | requeue every failed document |
| `GET /api/analytics/search`           | API key     | search volume, latency, popular terms |
| `GET /api/analytics/indexing`         | API key     | indexing throughput/failure totals |
| `POST /api/users`                     | admin       | provision a new API key |

### Example: index and search a document

```bash
curl -X POST http://localhost:8080/api/documents \
  -H "X-API-Key: $API_KEY" -H "Content-Type: application/json" \
  -d '{"title": "Rust Ownership Guide", "content": "Ownership is Rust'\''s most unique feature.", "category": "guides"}'

curl -H "X-API-Key: $API_KEY" "http://localhost:8080/api/search?q=ownership"
```

## Testing

```bash
cargo test
```

Integration tests build the real Axum router against a temporary SQLite
database and a temporary Tantivy index per test (see `tests/common`), and
cover: document CRUD and ownership, auth/permission checks, duplicate
detection, bulk import, keyword/phrase/field-specific search, category and
date filtering, pagination, search scoping (owner vs. admin), index-stats
consistency, invalid-query handling, and search analytics.

## Benchmarking

```bash
cargo bench --bench search_bench
```

A dependency-free benchmark that indexes synthetic datasets of 100 / 1,000
/ 10,000 documents and reports keyword- and phrase-query latency
(min/avg/max, microseconds) for each size — see `PROJECT_REPORT.md` for
whether this has actually been run in this environment.

## Known limitations

- The rate limiter is in-process and per-instance; running multiple
  replicas behind a load balancer would need a shared store (e.g. Redis)
  to enforce one global limit per API key.
- SQLite is a single-writer database; at very high write concurrency a
  Postgres/MySQL backend would scale further, at the cost of the
  zero-ops simplicity SQLite gives this project.
- Search snippets highlight matches with simple `<b>` tags (Tantivy's
  default); there is no query-aware stemming/synonym expansion beyond
  what Tantivy's default tokenizer provides.
