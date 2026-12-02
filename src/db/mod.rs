pub mod models;

use crate::error::{AppError, AppResult};
use models::{DocumentRow, IndexingJobRow, UserRow};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;
use uuid::Uuid;

pub async fn connect(database_url: &str) -> anyhow::Result<SqlitePool> {
    // Strip the sqlite:// prefix (if present) so we can ensure the parent
    // directory exists before SQLite tries to create the file.
    let path = database_url.trim_start_matches("sqlite://");
    if let Some(parent) = std::path::Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;

    Ok(pool)
}

pub async fn run_migrations(pool: &SqlitePool) -> anyhow::Result<()> {
    sqlx::migrate!("./migrations").run(pool).await?;
    Ok(())
}

// ---------------------------------------------------------------- users ---

pub async fn find_user_by_api_key_hash(
    pool: &SqlitePool,
    hash: &str,
) -> AppResult<Option<UserRow>> {
    let row = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, api_key_hash, role, created_at FROM users WHERE api_key_hash = ?1",
    )
    .bind(hash)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub async fn create_user(
    pool: &SqlitePool,
    username: &str,
    api_key_hash: &str,
    role: &str,
) -> AppResult<UserRow> {
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO users (id, username, api_key_hash, role) VALUES (?1, ?2, ?3, ?4)")
        .bind(&id)
        .bind(username)
        .bind(api_key_hash)
        .bind(role)
        .execute(pool)
        .await
        .map_err(|e| match e {
            sqlx::Error::Database(ref db_err) if db_err.is_unique_violation() => {
                AppError::Conflict(format!("username '{username}' already exists"))
            }
            other => AppError::Database(other),
        })?;

    find_user_by_api_key_hash(pool, api_key_hash)
        .await?
        .ok_or_else(|| AppError::Internal("user vanished immediately after insert".into()))
}

// ------------------------------------------------------------ documents ---

#[allow(clippy::too_many_arguments)]
pub async fn insert_document(
    pool: &SqlitePool,
    owner_id: &str,
    title: &str,
    description: &str,
    content: &str,
    category: &str,
    content_hash: &str,
) -> AppResult<DocumentRow> {
    let id = Uuid::new_v4().to_string();

    let existing = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM documents WHERE owner_id = ?1 AND content_hash = ?2 AND deleted_at IS NULL",
    )
    .bind(owner_id)
    .bind(content_hash)
    .fetch_one(pool)
    .await?;

    if existing > 0 {
        return Err(AppError::Conflict(
            "an identical document already exists for this owner".into(),
        ));
    }

    sqlx::query(
        "INSERT INTO documents (id, owner_id, title, description, content, category, content_hash)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )
    .bind(&id)
    .bind(owner_id)
    .bind(title)
    .bind(description)
    .bind(content)
    .bind(category)
    .bind(content_hash)
    .execute(pool)
    .await?;

    enqueue_job(pool, &id, "upsert").await?;

    get_document(pool, &id)
        .await?
        .ok_or_else(|| AppError::Internal("document vanished immediately after insert".into()))
}

pub async fn get_document(pool: &SqlitePool, id: &str) -> AppResult<Option<DocumentRow>> {
    let row = sqlx::query_as::<_, DocumentRow>(
        "SELECT * FROM documents WHERE id = ?1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

pub struct DocumentUpdate<'a> {
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub content: Option<&'a str>,
    pub category: Option<&'a str>,
    pub content_hash: Option<&'a str>,
}

pub async fn update_document(
    pool: &SqlitePool,
    id: &str,
    update: DocumentUpdate<'_>,
) -> AppResult<DocumentRow> {
    let current = get_document(pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("document {id} not found")))?;

    let title = update.title.unwrap_or(&current.title);
    let description = update.description.unwrap_or(&current.description);
    let content = update.content.unwrap_or(&current.content);
    let category = update.category.unwrap_or(&current.category);
    let content_hash = update.content_hash.unwrap_or(&current.content_hash);

    sqlx::query(
        "UPDATE documents
         SET title = ?1, description = ?2, content = ?3, category = ?4, content_hash = ?5,
             index_status = 'pending', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?6",
    )
    .bind(title)
    .bind(description)
    .bind(content)
    .bind(category)
    .bind(content_hash)
    .bind(id)
    .execute(pool)
    .await?;

    enqueue_job(pool, id, "upsert").await?;

    get_document(pool, id)
        .await?
        .ok_or_else(|| AppError::Internal("document vanished immediately after update".into()))
}

pub async fn soft_delete_document(pool: &SqlitePool, id: &str) -> AppResult<()> {
    let result = sqlx::query(
        "UPDATE documents SET deleted_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1 AND deleted_at IS NULL",
    )
    .bind(id)
    .execute(pool)
    .await?;

    if result.rows_affected() == 0 {
        return Err(AppError::NotFound(format!("document {id} not found")));
    }

    enqueue_job(pool, id, "delete").await?;
    Ok(())
}

pub async fn set_index_status(
    pool: &SqlitePool,
    id: &str,
    status: &str,
    error: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE documents
         SET index_status = ?1, index_error = ?2, index_attempts = index_attempts + 1
         WHERE id = ?3",
    )
    .bind(status)
    .bind(error)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Paginated listing used by `GET /api/documents`. `owner_id = None` means
/// "no owner filter" and is only ever passed for admin callers.
pub async fn list_documents_page(
    pool: &SqlitePool,
    owner_id: Option<&str>,
    category: Option<&str>,
    limit: i64,
    offset: i64,
) -> AppResult<(Vec<DocumentRow>, i64)> {
    let rows = sqlx::query_as::<_, DocumentRow>(
        "SELECT * FROM documents
         WHERE deleted_at IS NULL
           AND (?1 IS NULL OR owner_id = ?1)
           AND (?2 IS NULL OR category = ?2)
         ORDER BY created_at DESC
         LIMIT ?3 OFFSET ?4",
    )
    .bind(owner_id)
    .bind(category)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM documents
         WHERE deleted_at IS NULL
           AND (?1 IS NULL OR owner_id = ?1)
           AND (?2 IS NULL OR category = ?2)",
    )
    .bind(owner_id)
    .bind(category)
    .fetch_one(pool)
    .await?;

    Ok((rows, total))
}

pub async fn count_documents_by_owner(pool: &SqlitePool, owner_id: &str) -> AppResult<i64> {
    let count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM documents WHERE owner_id = ?1 AND deleted_at IS NULL",
    )
    .bind(owner_id)
    .fetch_one(pool)
    .await?;
    Ok(count)
}

pub async fn index_status_counts(pool: &SqlitePool) -> AppResult<Vec<(String, i64)>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT index_status, COUNT(*) FROM documents WHERE deleted_at IS NULL GROUP BY index_status",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

// ------------------------------------------------------------- jobs ------

pub async fn enqueue_job(pool: &SqlitePool, document_id: &str, job_type: &str) -> AppResult<()> {
    sqlx::query("INSERT INTO indexing_jobs (document_id, job_type) VALUES (?1, ?2)")
        .bind(document_id)
        .bind(job_type)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn claim_pending_jobs(pool: &SqlitePool, limit: i64) -> AppResult<Vec<IndexingJobRow>> {
    // SQLite has no SELECT ... FOR UPDATE SKIP LOCKED, so claiming is done
    // inside a single transaction: select candidate ids, then flip them to
    // 'processing' in the same transaction before releasing the lock.
    let mut tx = pool.begin().await?;

    let candidates = sqlx::query_as::<_, IndexingJobRow>(
        "SELECT id, document_id, job_type, status, attempts, last_error
         FROM indexing_jobs WHERE status = 'queued' ORDER BY id ASC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;

    for job in &candidates {
        sqlx::query("UPDATE indexing_jobs SET status = 'processing' WHERE id = ?1")
            .bind(job.id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
    Ok(candidates)
}

pub async fn complete_job(pool: &SqlitePool, job_id: i64) -> AppResult<()> {
    sqlx::query(
        "UPDATE indexing_jobs SET status = 'done', updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
    )
    .bind(job_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn fail_job(pool: &SqlitePool, job_id: i64, error: &str) -> AppResult<()> {
    sqlx::query(
        "UPDATE indexing_jobs
         SET status = 'failed', attempts = attempts + 1, last_error = ?1,
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?2",
    )
    .bind(error)
    .bind(job_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Requeue jobs that failed fewer than `max_attempts` times, so the
/// background worker gives transient failures another chance.
pub async fn requeue_retryable_jobs(pool: &SqlitePool, max_attempts: i64) -> AppResult<u64> {
    let result = sqlx::query(
        "UPDATE indexing_jobs SET status = 'queued' WHERE status = 'failed' AND attempts < ?1",
    )
    .bind(max_attempts)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

// --------------------------------------------------------- analytics -----

pub async fn log_search(
    pool: &SqlitePool,
    user_id: Option<&str>,
    query_text: &str,
    result_count: i64,
    duration_ms: i64,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO search_log (user_id, query_text, result_count, duration_ms) VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(user_id)
    .bind(query_text)
    .bind(result_count)
    .bind(duration_ms)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn popular_search_terms(pool: &SqlitePool, limit: i64) -> AppResult<Vec<(String, i64)>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT query_text, COUNT(*) as c FROM search_log
         GROUP BY query_text ORDER BY c DESC LIMIT ?1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn search_stats_summary(pool: &SqlitePool) -> AppResult<(i64, f64)> {
    let row: (i64, Option<f64>) =
        sqlx::query_as("SELECT COUNT(*), AVG(duration_ms) FROM search_log")
            .fetch_one(pool)
            .await?;
    Ok((row.0, row.1.unwrap_or(0.0)))
}

pub async fn record_indexing_stats(
    pool: &SqlitePool,
    indexed: i64,
    failed: i64,
    duration_ms: i64,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO indexing_stats (documents_indexed, documents_failed, duration_ms) VALUES (?1, ?2, ?3)",
    )
    .bind(indexed)
    .bind(failed)
    .bind(duration_ms)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn indexing_stats_summary(pool: &SqlitePool) -> AppResult<(i64, i64, f64)> {
    let row: (Option<i64>, Option<i64>, Option<f64>) = sqlx::query_as(
        "SELECT SUM(documents_indexed), SUM(documents_failed), AVG(duration_ms) FROM indexing_stats",
    )
    .fetch_one(pool)
    .await?;
    Ok((row.0.unwrap_or(0), row.1.unwrap_or(0), row.2.unwrap_or(0.0)))
}
