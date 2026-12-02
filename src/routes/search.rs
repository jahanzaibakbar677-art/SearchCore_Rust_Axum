use std::time::Instant;

use axum::extract::{Query, State};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};

use crate::db;
use crate::db::models::AuthUser;
use crate::error::AppResult;
use crate::search::{SearchHit, SearchQuery};
use crate::state::AppState;

fn default_limit() -> usize {
    20
}

#[derive(Debug, Deserialize)]
pub struct SearchParams {
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub offset: usize,
    /// RFC3339 timestamps; both ends are optional and inclusive.
    #[serde(default)]
    pub created_after: Option<String>,
    #[serde(default)]
    pub created_before: Option<String>,
    /// Admins may search across all owners by omitting this filter
    /// entirely; regular users are always scoped to their own documents
    /// regardless of what they pass here.
    #[serde(default)]
    pub all_owners: bool,
}

#[derive(Debug, Serialize)]
pub struct SearchResponse {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub took_ms: u128,
}

pub async fn search(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(params): Query<SearchParams>,
) -> AppResult<Json<SearchResponse>> {
    let started = Instant::now();
    let limit = params.limit.clamp(1, 100);

    let owner_id = if user.is_admin() && params.all_owners {
        None
    } else {
        Some(user.id.to_string())
    };

    let query = SearchQuery {
        text: params.q.clone(),
        owner_id,
        category: params.category.clone(),
        created_after_ts: params.created_after.as_deref().and_then(parse_rfc3339_ts),
        created_before_ts: params.created_before.as_deref().and_then(parse_rfc3339_ts),
        limit,
        offset: params.offset,
    };

    let (hits, total) = state.search.search(&query)?;
    let took_ms = started.elapsed().as_millis();

    db::log_search(
        &state.db,
        Some(&user.id.to_string()),
        &params.q,
        total as i64,
        took_ms as i64,
    )
    .await?;

    Ok(Json(SearchResponse {
        query: params.q,
        hits,
        total,
        limit,
        offset: params.offset,
        took_ms,
    }))
}

fn parse_rfc3339_ts(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp())
}
