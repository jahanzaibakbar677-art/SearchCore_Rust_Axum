# SearchCore — Project Report

## 1. What was built

A document indexing and full-text search REST API in Rust: Axum for HTTP,
SQLite (via SQLx) for metadata/ownership/jobs/analytics, and Tantivy for
the full-text search index itself. Covers API-key auth with admin/user
roles and ownership checks, document CRUD + bulk import with duplicate
detection, a background indexing job queue with retry, keyword/phrase/
field-specific search with category/date filtering, pagination, relevance
boosting and snippet highlighting, index-health and manual-reindex admin
endpoints, search/indexing analytics, a hand-written OpenAPI 3.0 spec with
Swagger UI, Docker/Compose, and a seed-data loader.

## 2. Technology stack

Rust, Axum, Tokio, SQLite, Tantivy, Serde, SQLx, Docker — exactly the
stack requested; nothing was swapped out.

## 3. Verification status — read this before trusting any other claim in this repo

**This project has not been compiled, run, or tested.** Both attempted
paths to a working Rust toolchain in this environment failed:

- Outbound network access from this session's shell is blocked for
  `crates.io` (`curl -I https://crates.io` returns `403 Forbidden` from the
  environment's own proxy: *"request blocked: no rule allows host
  crates.io"*). `cargo check --offline` confirms there is also no local
  package-registry cache: *"error: no matching package named `anyhow`
  found ... location searched: crates.io index"* — not even dependency
  resolution can proceed, let alone compilation.
- This project was delivered via a device bridge with file staging/commit
  only (no `device_bash`/remote shell this session), so it could not be
  built on your machine instead.

Concretely, **`cargo build`, `cargo test`, and `cargo bench --bench
search_bench` have never been executed.** Any numbers that a benchmark run
would normally report are therefore not present anywhere in this repo —
the benchmark file documents this same limitation in its own doc comment.

### What *was* actually verified

Since real compilation was unavailable, the next-strongest honest check
was run: every `.rs` file (24 files, ~3,060 lines total across `src/`,
`tests/`, and `benches/`) was passed through `rustfmt --check`, which
requires a full, successful parse of the file to produce output at all.
**Every file parsed without a syntax error** — `rustfmt` returned either
no diff or only whitespace/line-wrapping diffs, never a parse error — and
`cargo fmt` was then applied to normalize formatting project-wide.

This confirms the code is syntactically valid Rust. It does **not**
confirm:
- that the dependency APIs are called correctly (field names, method
  signatures, and trait bounds for `axum` 0.7, `tantivy` 0.22, and `sqlx`
  0.7 were written from knowledge of those crates' public APIs, not
  checked against their actual source or docs in this environment),
- that the code type-checks or borrow-checks,
- that the SQL in `migrations/0001_init.sql` is valid against a real
  SQLite engine,
- that the Tantivy schema/query code produces correct search results,
  rankings, or snippets,
- or that the Docker image actually builds (no Docker daemon was
  available either).

If you have a working Rust toolchain (`cargo build`), the single most
useful next step is simply running it — the errors it reports, if any,
will be concrete and fixable, which is strictly better feedback than
anything further static review in this environment could add.

## 4. Features implemented (by section of the original spec)

| Area | Status |
|---|---|
| API key auth, admin/user roles, ownership checks | Implemented (`src/auth`, `require_api_key`/`require_admin` middleware) |
| Document CRUD, metadata/categories, bulk import, duplicate detection | Implemented (`src/routes/documents.rs`, content-hash based) |
| Full-text indexing of title/description/content, re-indexing on update, SQLite+Tantivy split | Implemented (`src/search`, `src/indexing`) |
| Keyword/phrase/field-specific search, relevance ranking, category/date filters, pagination, highlighting | Implemented (`src/search/index.rs`, `src/routes/search.rs`) |
| Index status tracking, bulk indexing, failed-job handling, index stats, consistency | Implemented (`indexing_jobs`/`index_status` columns, `src/routes/index_admin.rs`) |
| Background/async indexing, batching, retry, dedup | Implemented (`src/indexing/worker.rs` — job queue claimed in a transaction so two workers can never double-process a job) |
| Analytics: search stats, popular terms, index size, indexing duration/failures | Implemented (`src/routes/analytics.rs`) |
| Input validation, size limits, rate limiting, safe query parsing, centralized errors, structured logging, graceful shutdown | Implemented (`src/error.rs`, `RequestBodyLimitLayer`, in-process `RateLimiter`, `tracing`, `shutdown_signal()` in `main.rs`) |

## 5. Tests and benchmark (written, not executed)

- `tests/documents_test.rs` — 11 tests: auth required/rejected, create+fetch,
  validation, duplicate detection, ownership enforcement (403 for
  non-owners), admin override, update re-queues indexing, delete then
  404, paginated listing, bulk import (created/duplicate/failed counts).
- `tests/search_test.rs` — 12 tests: keyword search, title-boost ranking
  sanity check, category filter, field-specific (`title:`) search,
  pagination, owner-scoped vs. admin `all_owners` search, deleted
  documents disappearing from search, invalid query syntax → 400,
  index-stats consistency, admin-only index stats, search analytics
  (volume + popular terms).
- `tests/common/mod.rs` — shared harness: spins up the real Axum router
  against a temporary SQLite DB and temporary Tantivy index per test
  (via the `searchcore` library crate), using `tower::ServiceExt::oneshot`
  so no real TCP listener is needed.
- `benches/search_bench.rs` — dependency-free (no `criterion`) benchmark:
  indexes synthetic datasets of 100 / 1,000 / 10,000 documents into a
  temporary index and reports keyword- and phrase-query latency
  (min/avg/max, µs) per dataset size.

All of the above are **written but unexecuted** per the verification
status in section 3.

## 6. Delivery

- Project folder: `Backend_Projects/09_SearchCore_Rust_Axum/`
- ZIP backup: `Backend_Projects/09_SearchCore_Rust_Axum.zip` (source,
  tests, migrations, docs, Docker config; excludes `target/`, `data/`,
  `.env`, and any build artifacts)
- Tracker: one new row added to
  `Software_Engineering_Portfolio_Tracker.xlsx` (Backend category,
  global Project ID per the tracker's own next-available sequence —
  see the tracker for the exact number used, confirmed against the
  existing `08_WebhookForge_Ruby_Rails` entry so no ID collision occurs),
  Status "In Progress" pending real toolchain verification, all prior
  rows/sheets/formatting/formulas preserved.

## 7. Limitations, honestly restated

1. **Never compiled or run.** See section 3 — this is the single biggest
   caveat on everything else in this report.
2. Rate limiting is in-process only (documented in the README's "Known
   limitations" section) — fine for one instance, not for a horizontally
   scaled deployment.
3. The Tantivy schema/query design (field boosting, phrase/field-specific
   query syntax, snippet highlighting) follows the tantivy 0.22 public API
   as documented in its own changelog/release notes from training
   knowledge, but has not been checked against the crate's actual source
   in this environment.
4. Docker build is untested (no Docker daemon available here either).
