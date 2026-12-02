use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserRow {
    pub id: String,
    pub username: String,
    pub api_key_hash: String,
    pub role: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
        }
    }
}

impl From<&str> for Role {
    fn from(s: &str) -> Self {
        match s {
            "admin" => Role::Admin,
            _ => Role::User,
        }
    }
}

/// An authenticated caller, resolved once per request by the auth
/// middleware and then threaded through extensions.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub username: String,
    pub role: Role,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        matches!(self.role, Role::Admin)
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DocumentRow {
    pub id: String,
    pub owner_id: String,
    pub title: String,
    pub description: String,
    pub content: String,
    pub category: String,
    pub content_hash: String,
    pub index_status: String,
    pub index_error: Option<String>,
    pub index_attempts: i64,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentResponse {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub title: String,
    pub description: String,
    pub category: String,
    pub index_status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Content is included only when a single document is fetched, never in
    /// list/search responses, to keep payloads small.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

impl DocumentRow {
    pub fn into_response(self, include_content: bool) -> DocumentResponse {
        DocumentResponse {
            id: Uuid::parse_str(&self.id).unwrap_or_default(),
            owner_id: Uuid::parse_str(&self.owner_id).unwrap_or_default(),
            title: self.title,
            description: self.description,
            category: self.category,
            index_status: self.index_status,
            created_at: parse_ts(&self.created_at),
            updated_at: parse_ts(&self.updated_at),
            content: if include_content {
                Some(self.content)
            } else {
                None
            },
        }
    }
}

pub fn parse_ts(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
pub struct IndexingJobRow {
    pub id: i64,
    pub document_id: String,
    pub job_type: String,
    pub status: String,
    pub attempts: i64,
    pub last_error: Option<String>,
}
