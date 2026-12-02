use std::time::{Duration, Instant};

use crate::db::models::parse_ts;
use crate::state::AppState;

const CLAIM_BATCH_SIZE: i64 = 25;
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const MAX_JOB_ATTEMPTS: i64 = 5;

/// Spawns `worker_count` background tasks that drain the `indexing_jobs`
/// queue. Each worker claims a batch, applies it to the Tantivy index, and
/// writes the resulting status back to `documents`/`indexing_jobs`. Workers
/// wake either when `indexing_notify` fires (a document was just
/// created/updated/deleted) or after `POLL_INTERVAL`, whichever comes
/// first — this avoids both busy-polling and unbounded latency.
pub fn spawn_workers(state: AppState) {
    for worker_id in 0..state.config.indexing_worker_count.max(1) {
        let state = state.clone();
        tokio::spawn(async move {
            tracing::info!(worker_id, "indexing worker started");
            loop {
                let processed = run_batch(&state).await;

                if processed == 0 {
                    tokio::select! {
                        _ = state.indexing_notify.notified() => {}
                        _ = tokio::time::sleep(POLL_INTERVAL) => {}
                    }
                }
            }
        });
    }

    // A low-frequency housekeeping task: requeues jobs that failed fewer
    // than MAX_JOB_ATTEMPTS times, so transient errors (e.g. a momentary
    // lock contention on the Tantivy writer) eventually recover on their
    // own without operator intervention.
    let retry_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            match crate::db::requeue_retryable_jobs(&retry_state.db, MAX_JOB_ATTEMPTS).await {
                Ok(n) if n > 0 => tracing::info!(count = n, "requeued retryable indexing jobs"),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "failed to requeue indexing jobs"),
            }
        }
    });
}

/// Claims and processes one batch of jobs. Returns the number of jobs
/// processed so the caller knows whether to wait before polling again.
async fn run_batch(state: &AppState) -> usize {
    let jobs = match crate::db::claim_pending_jobs(&state.db, CLAIM_BATCH_SIZE).await {
        Ok(jobs) => jobs,
        Err(e) => {
            tracing::warn!(error = %e, "failed to claim indexing jobs");
            return 0;
        }
    };

    if jobs.is_empty() {
        return 0;
    }

    let started = Instant::now();
    let mut indexed = 0i64;
    let mut failed = 0i64;

    for job in &jobs {
        let result = process_job(state, &job.document_id, &job.job_type).await;
        match result {
            Ok(()) => {
                if let Err(e) = crate::db::complete_job(&state.db, job.id).await {
                    tracing::warn!(error = %e, job_id = job.id, "failed to mark job complete");
                }
                indexed += 1;
            }
            Err(e) => {
                tracing::warn!(error = %e, job_id = job.id, document_id = %job.document_id, "indexing job failed");
                if let Err(e) = crate::db::fail_job(&state.db, job.id, &e.to_string()).await {
                    tracing::warn!(error = %e, job_id = job.id, "failed to mark job failed");
                }
                let _ = crate::db::set_index_status(
                    &state.db,
                    &job.document_id,
                    "failed",
                    Some(&e.to_string()),
                )
                .await;
                failed += 1;
            }
        }
    }

    // A single commit per batch (rather than per document) keeps Tantivy
    // segment churn low while still giving sub-second search visibility.
    if let Err(e) = state.search.commit() {
        tracing::error!(error = %e, "failed to commit search index after batch");
    }

    let duration_ms = started.elapsed().as_millis() as i64;
    let _ = crate::db::record_indexing_stats(&state.db, indexed, failed, duration_ms).await;

    jobs.len()
}

async fn process_job(
    state: &AppState,
    document_id: &str,
    job_type: &str,
) -> Result<(), crate::error::AppError> {
    match job_type {
        "delete" => {
            state.search.delete_document(document_id)?;
            Ok(())
        }
        "upsert" => {
            let Some(doc) = crate::db::get_document(&state.db, document_id).await? else {
                // The document was deleted after the job was enqueued but
                // before this worker got to it; treat as a successful no-op
                // rather than an error.
                return Ok(());
            };

            crate::db::set_index_status(&state.db, document_id, "indexing", None).await?;

            let created_ts = parse_ts(&doc.created_at).timestamp();
            state.search.upsert_document(
                &doc.id,
                &doc.owner_id,
                &doc.title,
                &doc.description,
                &doc.content,
                &doc.category,
                created_ts,
            )?;

            crate::db::set_index_status(&state.db, document_id, "indexed", None).await?;
            Ok(())
        }
        other => Err(crate::error::AppError::Internal(format!(
            "unknown indexing job type: {other}"
        ))),
    }
}
