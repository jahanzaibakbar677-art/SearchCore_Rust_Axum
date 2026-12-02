use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::auth::apikey::{generate_api_key, hash_api_key};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    #[serde(default = "default_role")]
    pub role: String,
}

fn default_role() -> String {
    "user".to_string()
}

#[derive(Debug, Serialize)]
pub struct CreateUserResponse {
    pub id: uuid::Uuid,
    pub username: String,
    pub role: String,
    /// Shown exactly once. SearchCore never stores or returns the raw key
    /// again after this response.
    pub api_key: String,
}

/// Admin-only: provisions a new API consumer. There is no open self-service
/// signup endpoint by design — keys are handed out by an administrator.
pub async fn create_user(
    State(state): State<AppState>,
    Json(req): Json<CreateUserRequest>,
) -> AppResult<Json<CreateUserResponse>> {
    if req.username.trim().is_empty() {
        return Err(AppError::Validation("username must not be empty".into()));
    }
    if req.role != "admin" && req.role != "user" {
        return Err(AppError::Validation(
            "role must be 'admin' or 'user'".into(),
        ));
    }

    let raw_key = generate_api_key();
    let hash = hash_api_key(&raw_key);

    let user = db::create_user(&state.db, &req.username, &hash, &req.role).await?;

    Ok(Json(CreateUserResponse {
        id: uuid::Uuid::parse_str(&user.id).map_err(|e| AppError::Internal(e.to_string()))?,
        username: user.username,
        role: user.role,
        api_key: raw_key,
    }))
}
