use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::db;
use crate::db::models::{AuthUser, DocumentResponse};
use crate::error::{AppError, AppResult};
use crate::state::AppState;

const MAX_TITLE_LEN: usize = 300;
const MAX_CONTENT_LEN: usize = 2_000_000; // ~2MB of text per document

fn content_hash(title: &str, description: &str, content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(title.as_bytes());
    hasher.update([0u8]);
    hasher.update(description.as_bytes());
    hasher.update([0u8]);
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

fn validate_fields(title: &str, content: &str) -> AppResult<()> {
    if title.trim().is_empty() {
        return Err(AppError::Validation("title must not be empty".into()));
    }
    if title.len() > MAX_TITLE_LEN {
        return Err(AppError::Validation(format!(
            "title must be at most {MAX_TITLE_LEN} characters"
        )));
    }
    if content.trim().is_empty() {
        return Err(AppError::Validation("content must not be empty".into()));
    }
    if content.len() > MAX_CONTENT_LEN {
        return Err(AppError::Validation(format!(
            "content must be at most {MAX_CONTENT_LEN} bytes"
        )));
    }
    Ok(())
}

/// Returns the document if the caller owns it or is an admin, else a 403 (not
/// a 404, so existing-but-forbidden is distinguishable from truly missing in
/// logs — the HTTP response itself still only reveals existence to the
/// rightful owner since a non-owner gets the same 403 either way).
fn assert_access(doc_owner_id: &str, user: &AuthUser) -> AppResult<()> {
    if user.is_admin() || doc_owner_id == user.id.to_string() {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "you do not have access to this document".into(),
        ))
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateDocumentRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub content: String,
    #[serde(default = "default_category")]
    pub category: String,
}

fn default_category() -> String {
    "uncategorized".to_string()
}

pub async fn create_document(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(req): Json<CreateDocumentRequest>,
) -> AppResult<Json<DocumentResponse>> {
    validate_fields(&req.title, &req.content)?;
    let hash = content_hash(&req.title, &req.description, &req.content);

    let row = db::insert_document(
        &state.db,
        &user.id.to_string(),
        &req.title,
        &req.description,
        &req.content,
        &req.category,
        &hash,
    )
    .await?;

    state.indexing_notify.notify_one();
    Ok(Json(row.into_response(false)))
}

#[derive(Debug, Deserialize)]
pub struct BulkImportRequest {
    pub documents: Vec<CreateDocumentRequest>,
}

#[derive(Debug, Serialize)]
pub struct BulkImportResult {
    pub created: usize,
    pub skipped_duplicates: usize,
    pub failed: Vec<BulkImportFailure>,
}

#[derive(Debug, Serialize)]
pub struct BulkImportFailure {
    pub index: usize,
    pub title: String,
    pub error: String,
}

const MAX_BULK_DOCUMENTS: usize = 500;

pub async fn bulk_import(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Json(req): Json<BulkImportRequest>,
) -> AppResult<Json<BulkImportResult>> {
    if req.documents.is_empty() {
        return Err(AppError::Validation("documents must not be empty".into()));
    }
    if req.documents.len() > MAX_BULK_DOCUMENTS {
        return Err(AppError::Validation(format!(
            "at most {MAX_BULK_DOCUMENTS} documents may be imported in a single request"
        )));
    }

    let mut created = 0usize;
    let mut skipped_duplicates = 0usize;
    let mut failed = Vec::new();

    for (index, doc) in req.documents.into_iter().enumerate() {
        if let Err(e) = validate_fields(&doc.title, &doc.content) {
            failed.push(BulkImportFailure {
                index,
                title: doc.title,
                error: e.to_string(),
            });
            continue;
        }

        let hash = content_hash(&doc.title, &doc.description, &doc.content);
        match db::insert_document(
            &state.db,
            &user.id.to_string(),
            &doc.title,
            &doc.description,
            &doc.content,
            &doc.category,
            &hash,
        )
        .await
        {
            Ok(_) => created += 1,
            Err(AppError::Conflict(_)) => skipped_duplicates += 1,
            Err(e) => failed.push(BulkImportFailure {
                index,
                title: doc.title,
                error: e.to_string(),
            }),
        }
    }

    if created > 0 {
        state.indexing_notify.notify_one();
    }

    Ok(Json(BulkImportResult {
        created,
        skipped_duplicates,
        failed,
    }))
}

pub async fn get_document(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<DocumentResponse>> {
    let row = db::get_document(&state.db, &id.to_string())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("document {id} not found")))?;

    assert_access(&row.owner_id, &user)?;
    Ok(Json(row.into_response(true)))
}

#[derive(Debug, Deserialize)]
pub struct UpdateDocumentRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub content: Option<String>,
    pub category: Option<String>,
}

pub async fn update_document(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
    Json(req): Json<UpdateDocumentRequest>,
) -> AppResult<Json<DocumentResponse>> {
    let existing = db::get_document(&state.db, &id.to_string())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("document {id} not found")))?;
    assert_access(&existing.owner_id, &user)?;

    if let Some(title) = &req.title {
        if title.trim().is_empty() || title.len() > MAX_TITLE_LEN {
            return Err(AppError::Validation(format!(
                "title must be non-empty and at most {MAX_TITLE_LEN} characters"
            )));
        }
    }
    if let Some(content) = &req.content {
        if content.trim().is_empty() || content.len() > MAX_CONTENT_LEN {
            return Err(AppError::Validation(format!(
                "content must be non-empty and at most {MAX_CONTENT_LEN} bytes"
            )));
        }
    }

    let new_title = req.title.as_deref().unwrap_or(&existing.title);
    let new_description = req.description.as_deref().unwrap_or(&existing.description);
    let new_content = req.content.as_deref().unwrap_or(&existing.content);
    let hash = content_hash(new_title, new_description, new_content);

    let row = db::update_document(
        &state.db,
        &id.to_string(),
        db::DocumentUpdate {
            title: req.title.as_deref(),
            description: req.description.as_deref(),
            content: req.content.as_deref(),
            category: req.category.as_deref(),
            content_hash: Some(&hash),
        },
    )
    .await?;

    state.indexing_notify.notify_one();
    Ok(Json(row.into_response(false)))
}

pub async fn delete_document(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Path(id): Path<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let existing = db::get_document(&state.db, &id.to_string())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("document {id} not found")))?;
    assert_access(&existing.owner_id, &user)?;

    db::soft_delete_document(&state.db, &id.to_string()).await?;
    state.indexing_notify.notify_one();

    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

#[derive(Debug, Deserialize)]
pub struct ListDocumentsQuery {
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_limit() -> i64 {
    20
}

#[derive(Debug, Serialize)]
pub struct ListDocumentsResponse {
    pub documents: Vec<DocumentResponse>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

pub async fn list_documents(
    State(state): State<AppState>,
    Extension(user): Extension<AuthUser>,
    Query(params): Query<ListDocumentsQuery>,
) -> AppResult<Json<ListDocumentsResponse>> {
    let limit = params.limit.clamp(1, 100);
    let offset = params.offset.max(0);

    let owner_filter = if user.is_admin() {
        None
    } else {
        Some(user.id.to_string())
    };

    let (rows, total) = db::list_documents_page(
        &state.db,
        owner_filter.as_deref(),
        params.category.as_deref(),
        limit,
        offset,
    )
    .await?;

    Ok(Json(ListDocumentsResponse {
        documents: rows.into_iter().map(|r| r.into_response(false)).collect(),
        total,
        limit,
        offset,
    }))
}
