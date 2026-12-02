use std::sync::Arc;

use tokio::sync::Notify;
use tower_http::limit::RequestBodyLimitLayer;
use tracing_subscriber::EnvFilter;

use searchcore::config::Config;
use searchcore::search::SearchIndex;
use searchcore::state::{AppState, RateLimiter};
use searchcore::{auth, db, indexing, routes};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Loading .env is best-effort: in Docker/production, real environment
    // variables are expected to be set directly and a missing .env file is
    // not an error.
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let config = Config::from_env()?;
    tracing::info!(host = %config.host, port = config.port, "starting SearchCore");

    let db_pool = db::connect(&config.database_url).await?;
    db::run_migrations(&db_pool).await?;
    bootstrap_admin_if_needed(&db_pool).await?;

    let search_index = Arc::new(SearchIndex::open_or_create(&config.tantivy_index_dir)?);

    let state = AppState {
        db: db_pool,
        search: search_index,
        rate_limiter: Arc::new(RateLimiter::new()),
        indexing_notify: Arc::new(Notify::new()),
        config: config.clone(),
    };

    indexing::spawn_workers(state.clone());

    let app = routes::build_router(state)
        .layer(RequestBodyLimitLayer::new(config.max_request_body_bytes));

    let addr = format!("{}:{}", config.host, config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "SearchCore listening");

    // Graceful shutdown on Ctrl+C / SIGTERM lets in-flight requests and the
    // final indexing commit finish before the process exits.
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("SearchCore shut down cleanly");
    Ok(())
}

/// If no admin user exists yet, create one using `SEED_ADMIN_API_KEY` from
/// the environment (documented in `.env.example`). This only ever runs
/// once per database — subsequent startups see the existing admin and skip
/// it — so rotating the key afterwards must go through the admin API or a
/// direct database edit, not this env var.
async fn bootstrap_admin_if_needed(pool: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let existing_admin_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin'")
            .fetch_one(pool)
            .await?;

    if existing_admin_count > 0 {
        return Ok(());
    }

    let raw_key =
        std::env::var("SEED_ADMIN_API_KEY").unwrap_or_else(|_| auth::apikey::generate_api_key());
    let hash = auth::apikey::hash_api_key(&raw_key);

    db::create_user(pool, "admin", &hash, "admin").await?;
    tracing::warn!(
        api_key = %raw_key,
        "bootstrapped initial admin user — store this API key now, it will not be shown again"
    );

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
