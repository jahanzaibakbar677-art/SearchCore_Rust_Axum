use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dashmap::DashMap;
use sqlx::SqlitePool;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::config::Config;
use crate::search::SearchIndex;

/// Shared application state, cloned (cheaply — everything inside is an
/// `Arc`/`Pool` handle) into every Axum handler via `State<AppState>`.
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub search: Arc<SearchIndex>,
    pub config: Config,
    pub rate_limiter: Arc<RateLimiter>,
    /// Woken by `enqueue_job` callers so the background indexing workers
    /// don't have to busy-poll the queue on an empty database.
    pub indexing_notify: Arc<Notify>,
}

/// Fixed-window per-user rate limiter. Deliberately simple (no external
/// crate, no distributed state) since a single-process SQLite-backed
/// service doesn't need more; documented as a known limitation if the
/// service is ever scaled horizontally.
pub struct RateLimiter {
    windows: DashMap<Uuid, (u64, u32)>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            windows: DashMap::new(),
        }
    }

    /// Returns `true` if the request is allowed, `false` if the caller has
    /// exceeded `limit_per_minute` requests in the current 60-second window.
    pub fn allow(&self, key: Uuid, limit_per_minute: u32) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let window = now / 60;

        let mut entry = self.windows.entry(key).or_insert((window, 0));
        if entry.0 != window {
            *entry = (window, 0);
        }
        entry.1 += 1;
        entry.1 <= limit_per_minute
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}
