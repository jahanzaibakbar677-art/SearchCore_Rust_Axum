use axum::extract::{Path, State};
use axum::Json;
use serde::Serialize;
use uuid::Uuid;

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct IndexStatsResponse {
    pub tantivy_document_count: u64,
    pub status_counts: Vec<StatusCount>,
}

#[derive(Debug, Serialize)]
pub struct StatusCount {
    pub status: String,
    pub count: i64,
}

/// Admin-only: index-wide health. Compares the live Tantivy segment count
/// against the SQLite `index_status` breakdown so drift between the two
/// stores is visible at a glance.
pub async fn index_stats(State(state): State<AppState>) -> AppResult<Json<IndexStatsResponse>> {
    let tantivy_document_count = state.search.document_count()?;
    let status_counts = db::index_status_counts(&state.db)
        .await?
        .into_iter()
        .map(|(status, count)| StatusCount { status, count })
        .collect();

    Ok(Json(IndexStatsResponse {
        tantivy_document_count,
        status_counts,
    }))
}

/// Admin-only: force a specific document back into the indexing queue, e.g.
/// after fixing a transient failure by hand.
pub async fn reindex_document(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let doc = db::get_document(&state.db, &id.to_string())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("document {id} not found")))?;

    db::set_index_status(&state.db, &doc.id, "pending", None).await?;
    db::enqueue_job(&state.db, &doc.id, "upsert").await?;
    state.indexing_notify.notify_one();

    Ok(Json(serde_json::json!({ "queued": true, "id": id })))
}

/// Admin-only: requeue every document currently marked `failed`.
pub async fn reindex_failed(State(state): State<AppState>) -> AppResult<Json<serde_json::Value>> {
    let requeued = db::requeue_retryable_jobs(&state.db, i64::MAX).await?;
    state.indexing_notify.notify_one();
    Ok(Json(serde_json::json!({ "requeued_jobs": requeued })))
}
