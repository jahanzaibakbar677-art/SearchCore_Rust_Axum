mod common;

use axum::http::StatusCode;
use common::spawn_app;
use serde_json::json;

#[tokio::test]
async fn create_requires_api_key() {
    let app = spawn_app().await;
    let (status, _) = app
        .request(
            "POST",
            "/api/documents",
            None,
            Some(json!({"title": "No auth", "content": "body"})),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_rejects_invalid_api_key() {
    let app = spawn_app().await;
    let (status, _) = app
        .request(
            "POST",
            "/api/documents",
            Some("not-a-real-key"),
            Some(json!({"title": "No auth", "content": "body"})),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_and_fetch_document() {
    let app = spawn_app().await;
    let key = app.create_user("alice").await;

    let (status, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({
                "title": "Rust Ownership Guide",
                "description": "A deep dive",
                "content": "Ownership is Rust's most unique feature.",
                "category": "guides"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["title"], "Rust Ownership Guide");
    assert_eq!(body["index_status"], "pending");
    let id = body["id"].as_str().unwrap().to_string();

    let (status, body) = app
        .request("GET", &format!("/api/documents/{id}"), Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["content"], "Ownership is Rust's most unique feature.");
}

#[tokio::test]
async fn validation_rejects_empty_title() {
    let app = spawn_app().await;
    let key = app.create_user("bob").await;

    let (status, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({"title": "   ", "content": "something"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "validation_error");
}

#[tokio::test]
async fn duplicate_detection_rejects_identical_document() {
    let app = spawn_app().await;
    let key = app.create_user("carol").await;

    let payload = json!({"title": "Dup", "description": "", "content": "same content"});
    let (status, _) = app
        .request("POST", "/api/documents", Some(&key), Some(payload.clone()))
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = app
        .request("POST", "/api/documents", Some(&key), Some(payload))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"], "conflict");
}

#[tokio::test]
async fn ownership_blocks_cross_user_access() {
    let app = spawn_app().await;
    let alice_key = app.create_user("alice2").await;
    let mallory_key = app.create_user("mallory").await;

    let (_, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&alice_key),
            Some(json!({"title": "Private", "content": "only alice"})),
        )
        .await;
    let id = body["id"].as_str().unwrap().to_string();

    let (status, _) = app
        .request(
            "GET",
            &format!("/api/documents/{id}"),
            Some(&mallory_key),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = app
        .request(
            "DELETE",
            &format!("/api/documents/{id}"),
            Some(&mallory_key),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_can_access_any_document() {
    let app = spawn_app().await;
    let alice_key = app.create_user("alice3").await;

    let (_, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&alice_key),
            Some(json!({"title": "Admin visible", "content": "x"})),
        )
        .await;
    let id = body["id"].as_str().unwrap().to_string();

    let (status, _) = app
        .request(
            "GET",
            &format!("/api/documents/{id}"),
            Some(&app.admin_api_key),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn update_changes_fields_and_requeues_indexing() {
    let app = spawn_app().await;
    let key = app.create_user("dave").await;

    let (_, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({"title": "Old Title", "content": "old content"})),
        )
        .await;
    let id = body["id"].as_str().unwrap().to_string();

    let (status, body) = app
        .request(
            "PUT",
            &format!("/api/documents/{id}"),
            Some(&key),
            Some(json!({"title": "New Title"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["title"], "New Title");
    assert_eq!(body["index_status"], "pending");
}

#[tokio::test]
async fn delete_then_get_returns_not_found() {
    let app = spawn_app().await;
    let key = app.create_user("erin").await;

    let (_, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({"title": "Temp", "content": "will be deleted"})),
        )
        .await;
    let id = body["id"].as_str().unwrap().to_string();

    let (status, _) = app
        .request("DELETE", &format!("/api/documents/{id}"), Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = app
        .request("GET", &format!("/api/documents/{id}"), Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn list_documents_is_scoped_to_owner_and_paginates() {
    let app = spawn_app().await;
    let key = app.create_user("frank").await;

    for i in 0..5 {
        app.request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({"title": format!("Doc {i}"), "content": format!("body {i}")})),
        )
        .await;
    }

    let (status, body) = app
        .request("GET", "/api/documents?limit=2&offset=0", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 5);
    assert_eq!(body["documents"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn bulk_import_reports_created_duplicates_and_failures() {
    let app = spawn_app().await;
    let key = app.create_user("grace").await;

    let (status, body) = app
        .request(
            "POST",
            "/api/documents/bulk",
            Some(&key),
            Some(json!({
                "documents": [
                    {"title": "Bulk One", "content": "content one"},
                    {"title": "Bulk One", "content": "content one"},
                    {"title": "", "content": "invalid, empty title"}
                ]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["created"], 1);
    assert_eq!(body["skipped_duplicates"], 1);
    assert_eq!(body["failed"].as_array().unwrap().len(), 1);
}
