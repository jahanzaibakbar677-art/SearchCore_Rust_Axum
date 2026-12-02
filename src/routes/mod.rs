pub mod analytics;
pub mod docs;
pub mod documents;
pub mod index_admin;
pub mod search;
pub mod users;

use axum::http::StatusCode;
use axum::middleware;
use axum::routing::{get, post};
use axum::{Json, Router};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::auth::middleware::{require_admin, require_api_key};
use crate::state::AppState;

pub fn build_router(state: AppState) -> Router {
    let admin_routes = Router::new()
        .route("/users", post(users::create_user))
        .route("/index/stats", get(index_admin::index_stats))
        .route("/index/reindex/:id", post(index_admin::reindex_document))
        .route("/index/reindex-failed", post(index_admin::reindex_failed))
        .route_layer(middleware::from_fn(require_admin));

    let authenticated_routes = Router::new()
        .route(
            "/documents",
            post(documents::create_document).get(documents::list_documents),
        )
        .route("/documents/bulk", post(documents::bulk_import))
        .route(
            "/documents/:id",
            get(documents::get_document)
                .put(documents::update_document)
                .delete(documents::delete_document),
        )
        .route("/search", get(search::search))
        .route("/analytics/search", get(analytics::search_analytics))
        .route("/analytics/indexing", get(analytics::indexing_analytics))
        .merge(admin_routes)
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_key,
        ));

    Router::new()
        .route("/healthz", get(healthz))
        .route("/openapi.yaml", get(docs::openapi_spec))
        .route("/docs", get(docs::swagger_ui))
        .nest("/api", authenticated_routes)
        .fallback(not_found)
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn healthz() -> &'static str {
    "ok"
}

async fn not_found() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": "not_found", "message": "no such route" })),
    )
}
