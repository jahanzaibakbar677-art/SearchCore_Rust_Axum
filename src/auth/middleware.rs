use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::Response,
};

use crate::auth::apikey::hash_api_key;
use crate::db::models::{AuthUser, Role};
use crate::error::AppError;
use crate::state::AppState;

const API_KEY_HEADER: &str = "x-api-key";

/// Resolves the `X-API-Key` header into an `AuthUser` and inserts it into
/// the request extensions. Runs before every route under `/api` except
/// `/healthz`; handlers that need the caller pull it out with
/// `Extension<AuthUser>`.
pub async fn require_api_key(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, AppError> {
    let raw_key = request
        .headers()
        .get(API_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or(AppError::Unauthorized)?
        .to_string();

    let hash = hash_api_key(&raw_key);

    let user_row = crate::db::find_user_by_api_key_hash(&state.db, &hash)
        .await?
        .ok_or(AppError::Unauthorized)?;

    let auth_user = AuthUser {
        id: uuid::Uuid::parse_str(&user_row.id).map_err(|e| AppError::Internal(e.to_string()))?,
        username: user_row.username,
        role: Role::from(user_row.role.as_str()),
    };

    // A very small fixed-window rate limiter keyed by user id. Kept in
    // `AppState` as a `DashMap<Uuid, (window_start, count)>` so it costs no
    // extra DB round-trip per request.
    if !state
        .rate_limiter
        .allow(auth_user.id, state.config.rate_limit_per_minute)
    {
        return Err(AppError::RateLimited);
    }

    request.extensions_mut().insert(auth_user);
    Ok(next.run(request).await)
}

/// Rejects the request unless the authenticated caller is an admin. Must run
/// after `require_api_key` so the `AuthUser` extension is already present.
pub async fn require_admin(request: Request, next: Next) -> Result<Response, AppError> {
    let user = request
        .extensions()
        .get::<AuthUser>()
        .cloned()
        .ok_or(AppError::Unauthorized)?;

    if !user.is_admin() {
        return Err(AppError::Forbidden("admin role required".into()));
    }

    Ok(next.run(request).await)
}

#[allow(dead_code)]
pub const UNAUTHORIZED_STATUS: StatusCode = StatusCode::UNAUTHORIZED;
