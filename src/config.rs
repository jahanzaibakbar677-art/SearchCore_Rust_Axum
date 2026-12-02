use anyhow::Context;

/// Process-wide configuration, loaded once at startup from the environment
/// (and `.env` via dotenvy in `main`). Kept deliberately flat and cheap to
/// clone so it can live inside `AppState` without an extra lock.
#[derive(Debug, Clone)]
pub struct Config {
    pub database_url: String,
    pub tantivy_index_dir: String,
    pub host: String,
    pub port: u16,
    pub max_request_body_bytes: usize,
    pub rate_limit_per_minute: u32,
    pub indexing_worker_count: usize,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let database_url =
            std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://data/searchcore.db".into());
        let tantivy_index_dir =
            std::env::var("TANTIVY_INDEX_DIR").unwrap_or_else(|_| "data/tantivy_index".into());
        let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".into());
        let port: u16 = std::env::var("PORT")
            .unwrap_or_else(|_| "8080".into())
            .parse()
            .context("PORT must be a valid u16")?;
        let max_request_body_bytes: usize = std::env::var("MAX_REQUEST_BODY_BYTES")
            .unwrap_or_else(|_| "10485760".into())
            .parse()
            .context("MAX_REQUEST_BODY_BYTES must be a valid usize")?;
        let rate_limit_per_minute: u32 = std::env::var("RATE_LIMIT_PER_MINUTE")
            .unwrap_or_else(|_| "120".into())
            .parse()
            .context("RATE_LIMIT_PER_MINUTE must be a valid u32")?;
        let indexing_worker_count: usize = std::env::var("INDEXING_WORKER_COUNT")
            .unwrap_or_else(|_| "2".into())
            .parse()
            .context("INDEXING_WORKER_COUNT must be a valid usize")?;

        Ok(Self {
            database_url,
            tantivy_index_dir,
            host,
            port,
            max_request_body_bytes,
            rate_limit_per_minute,
            indexing_worker_count,
        })
    }
}
