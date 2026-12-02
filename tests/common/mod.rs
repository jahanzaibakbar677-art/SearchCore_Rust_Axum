use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

// SearchCore is built as both a library (`searchcore`) and a thin binary
// over it, specifically so integration tests exercise the exact same
// router/db/index code the server runs in production.
use searchcore::config::Config;
use searchcore::search::SearchIndex;
use searchcore::state::{AppState, RateLimiter};
use searchcore::{auth, db, indexing, routes};
use tokio::sync::Notify;

pub struct TestApp {
    pub router: axum::Router,
    pub admin_api_key: String,
    pub _tmp_db: tempfile::TempDir,
    pub _tmp_index: tempfile::TempDir,
}

pub async fn spawn_app() -> TestApp {
    let tmp_db = tempfile::tempdir().expect("tmp db dir");
    let tmp_index = tempfile::tempdir().expect("tmp index dir");

    let db_path = tmp_db.path().join("test.db");
    let database_url = format!("sqlite://{}", db_path.display());

    let pool = db::connect(&database_url).await.expect("connect db");
    db::run_migrations(&pool).await.expect("run migrations");

    let search_index = Arc::new(
        SearchIndex::open_or_create(tmp_index.path().to_str().unwrap()).expect("open search index"),
    );

    let config = Config {
        database_url,
        tantivy_index_dir: tmp_index.path().to_str().unwrap().to_string(),
        host: "127.0.0.1".into(),
        port: 0,
        max_request_body_bytes: 10 * 1024 * 1024,
        rate_limit_per_minute: 100_000, // effectively unbounded in tests
        indexing_worker_count: 1,
    };

    let admin_key = auth::apikey::generate_api_key();
    let admin_hash = auth::apikey::hash_api_key(&admin_key);
    db::create_user(&pool, "admin", &admin_hash, "admin")
        .await
        .expect("create admin");

    let state = AppState {
        db: pool,
        search: search_index,
        rate_limiter: Arc::new(RateLimiter::new()),
        indexing_notify: Arc::new(Notify::new()),
        config,
    };

    indexing::spawn_workers(state.clone());

    let router = routes::build_router(state);

    TestApp {
        router,
        admin_api_key: admin_key,
        _tmp_db: tmp_db,
        _tmp_index: tmp_index,
    }
}

impl TestApp {
    /// Creates a regular (non-admin) user and returns their raw API key.
    pub async fn create_user(&self, username: &str) -> String {
        let req = Request::builder()
            .method("POST")
            .uri("/api/users")
            .header("content-type", "application/json")
            .header("x-api-key", &self.admin_api_key)
            .body(Body::from(
                serde_json::json!({ "username": username, "role": "user" }).to_string(),
            ))
            .unwrap();

        let resp = self.router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = to_json(resp).await;
        body["api_key"].as_str().unwrap().to_string()
    }

    pub async fn request(
        &self,
        method: &str,
        uri: &str,
        api_key: Option<&str>,
        json_body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(key) = api_key {
            builder = builder.header("x-api-key", key);
        }

        let body = match json_body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };

        let req = builder.body(body).unwrap();
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let json = to_json(resp).await;
        (status, json)
    }

    /// Gives the background indexing worker a moment to drain the queue and
    /// commit. Tests poll on `/api/index/stats` rather than sleeping blindly
    /// where possible, but a short fixed wait keeps simple search tests
    /// readable.
    pub async fn wait_for_indexing(&self) {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

async fn to_json(resp: axum::response::Response) -> Value {
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}
