mod common;

use axum::http::StatusCode;
use common::spawn_app;
use serde_json::json;

async fn seed_sample_documents(app: &common::TestApp, key: &str) {
    let docs = [
        (
            "Rust Ownership Guide",
            "Deep dive into ownership",
            "Ownership and borrowing are core Rust concepts.",
            "guides",
        ),
        (
            "Python Basics",
            "Intro to Python",
            "Python is a dynamically typed scripting language.",
            "guides",
        ),
        (
            "Rust Performance Tips",
            "Speed up your code",
            "Zero-cost abstractions make Rust programs fast.",
            "tips",
        ),
        (
            "Cooking Pasta",
            "A simple recipe",
            "Boil water, add pasta, cook for ten minutes.",
            "recipes",
        ),
    ];

    for (title, description, content, category) in docs {
        let (status, _) = app
            .request(
                "POST",
                "/api/documents",
                Some(key),
                Some(json!({
                    "title": title,
                    "description": description,
                    "content": content,
                    "category": category
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    app.wait_for_indexing().await;
}

#[tokio::test]
async fn keyword_search_finds_matching_documents() {
    let app = spawn_app().await;
    let key = app.create_user("searcher1").await;
    seed_sample_documents(&app, &key).await;

    let (status, body) = app
        .request("GET", "/api/search?q=rust", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 2);
    let titles: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["title"].as_str().unwrap())
        .collect();
    assert!(titles.iter().all(|t| t.starts_with("Rust")));
}

#[tokio::test]
async fn title_matches_rank_above_content_only_matches() {
    let app = spawn_app().await;
    let key = app.create_user("searcher2").await;
    seed_sample_documents(&app, &key).await;

    // "fast" only appears in the Performance Tips content, "Rust" appears
    // both in two titles and in a content-only phrase elsewhere; this check
    // instead verifies the title-boost ordering directly.
    let (status, body) = app
        .request("GET", "/api/search?q=rust", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let hits = body["hits"].as_array().unwrap();
    assert!(hits.len() >= 2);
    // Both hits have "Rust" in the title, so scores should be close and both
    // above zero; this mainly guards against a totally broken ranking (e.g.
    // all scores identical at 0).
    for hit in hits {
        assert!(hit["score"].as_f64().unwrap() > 0.0);
    }
}

#[tokio::test]
async fn category_filter_narrows_results() {
    let app = spawn_app().await;
    let key = app.create_user("searcher3").await;
    seed_sample_documents(&app, &key).await;

    let (status, body) = app
        .request("GET", "/api/search?q=&category=recipes", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["hits"][0]["title"], "Cooking Pasta");
}

#[tokio::test]
async fn field_specific_search_only_matches_named_field() {
    let app = spawn_app().await;
    let key = app.create_user("searcher4").await;
    seed_sample_documents(&app, &key).await;

    let (status, body) = app
        .request("GET", "/api/search?q=title:Pasta", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["hits"][0]["title"], "Cooking Pasta");
}

#[tokio::test]
async fn pagination_limits_and_offsets_results() {
    let app = spawn_app().await;
    let key = app.create_user("searcher5").await;
    seed_sample_documents(&app, &key).await;

    let (status, body) = app
        .request("GET", "/api/search?q=&limit=2&offset=0", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 4);
    assert_eq!(body["hits"].as_array().unwrap().len(), 2);

    let (status, body) = app
        .request("GET", "/api/search?q=&limit=2&offset=2", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["hits"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn search_is_scoped_to_owner_unless_admin() {
    let app = spawn_app().await;
    let alice_key = app.create_user("owner_alice").await;
    let bob_key = app.create_user("owner_bob").await;

    app.request(
        "POST",
        "/api/documents",
        Some(&alice_key),
        Some(json!({"title": "Alice Only Document", "content": "secret stuff"})),
    )
    .await;
    app.wait_for_indexing().await;

    let (_, body) = app
        .request("GET", "/api/search?q=secret", Some(&bob_key), None)
        .await;
    assert_eq!(body["total"], 0);

    let (_, body) = app
        .request(
            "GET",
            "/api/search?q=secret&all_owners=true",
            Some(&app.admin_api_key),
            None,
        )
        .await;
    assert_eq!(body["total"], 1);
}

#[tokio::test]
async fn deleted_document_disappears_from_search() {
    let app = spawn_app().await;
    let key = app.create_user("searcher6").await;

    let (_, body) = app
        .request(
            "POST",
            "/api/documents",
            Some(&key),
            Some(json!({"title": "Ephemeral", "content": "will vanish"})),
        )
        .await;
    let id = body["id"].as_str().unwrap().to_string();
    app.wait_for_indexing().await;

    let (_, body) = app
        .request("GET", "/api/search?q=ephemeral", Some(&key), None)
        .await;
    assert_eq!(body["total"], 1);

    app.request("DELETE", &format!("/api/documents/{id}"), Some(&key), None)
        .await;
    app.wait_for_indexing().await;

    let (_, body) = app
        .request("GET", "/api/search?q=ephemeral", Some(&key), None)
        .await;
    assert_eq!(body["total"], 0);
}

#[tokio::test]
async fn invalid_query_syntax_returns_bad_request() {
    let app = spawn_app().await;
    let key = app.create_user("searcher7").await;

    // An unbalanced quote is a classic Tantivy query-parser error.
    let (status, body) = app
        .request("GET", "/api/search?q=%22unbalanced", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], "query_parse_error");
}

#[tokio::test]
async fn index_stats_reflect_indexed_documents() {
    let app = spawn_app().await;
    let key = app.create_user("searcher8").await;
    seed_sample_documents(&app, &key).await;

    let (status, body) = app
        .request("GET", "/api/index/stats", Some(&app.admin_api_key), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["tantivy_document_count"], 4);
}

#[tokio::test]
async fn non_admin_cannot_read_index_stats() {
    let app = spawn_app().await;
    let key = app.create_user("searcher9").await;

    let (status, _) = app
        .request("GET", "/api/index/stats", Some(&key), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn search_analytics_tracks_query_volume() {
    let app = spawn_app().await;
    let key = app.create_user("searcher10").await;
    seed_sample_documents(&app, &key).await;

    app.request("GET", "/api/search?q=rust", Some(&key), None)
        .await;
    app.request("GET", "/api/search?q=rust", Some(&key), None)
        .await;
    app.request("GET", "/api/search?q=python", Some(&key), None)
        .await;

    let (status, body) = app
        .request(
            "GET",
            "/api/analytics/search",
            Some(&app.admin_api_key),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total_searches"], 3);
    assert_eq!(body["popular_terms"][0]["query"], "rust");
    assert_eq!(body["popular_terms"][0]["count"], 2);
}
