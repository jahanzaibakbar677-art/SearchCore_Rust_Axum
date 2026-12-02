use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::db;
use crate::error::AppResult;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct PopularTermsQuery {
    #[serde(default = "default_top_n")]
    pub limit: i64,
}

fn default_top_n() -> i64 {
    10
}

#[derive(Debug, Serialize)]
pub struct PopularTerm {
    pub query: String,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct SearchAnalyticsResponse {
    pub total_searches: i64,
    pub average_duration_ms: f64,
    pub popular_terms: Vec<PopularTerm>,
}

pub async fn search_analytics(
    State(state): State<AppState>,
    Query(params): Query<PopularTermsQuery>,
) -> AppResult<Json<SearchAnalyticsResponse>> {
    let (total_searches, average_duration_ms) = db::search_stats_summary(&state.db).await?;
    let popular_terms = db::popular_search_terms(&state.db, params.limit.clamp(1, 50))
        .await?
        .into_iter()
        .map(|(query, count)| PopularTerm { query, count })
        .collect();

    Ok(Json(SearchAnalyticsResponse {
        total_searches,
        average_duration_ms,
        popular_terms,
    }))
}

#[derive(Debug, Serialize)]
pub struct IndexingAnalyticsResponse {
    pub documents_indexed_total: i64,
    pub documents_failed_total: i64,
    pub average_batch_duration_ms: f64,
    pub tantivy_document_count: u64,
}

pub async fn indexing_analytics(
    State(state): State<AppState>,
) -> AppResult<Json<IndexingAnalyticsResponse>> {
    let (indexed, failed, avg_ms) = db::indexing_stats_summary(&state.db).await?;
    let tantivy_document_count = state.search.document_count()?;

    Ok(Json(IndexingAnalyticsResponse {
        documents_indexed_total: indexed,
        documents_failed_total: failed,
        average_batch_duration_ms: avg_ms,
        tantivy_document_count,
    }))
}
