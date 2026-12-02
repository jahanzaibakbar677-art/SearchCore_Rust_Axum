//! Loads `seed_data/sample_documents.json` into the configured database and
//! search index, owned by the bootstrap admin user (creating one with
//! `SEED_ADMIN_API_KEY` if none exists yet — mirrors `main.rs`'s own
//! bootstrap logic). Run with:
//!
//!     cargo run --bin seed
//!
//! Safe to re-run: duplicate detection means documents already present
//! (matched by owner + content hash) are skipped rather than duplicated.

use std::sync::Arc;

use searchcore::config::Config;
use searchcore::search::SearchIndex;
use searchcore::{auth, db};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct SeedDocument {
    title: String,
    description: String,
    content: String,
    category: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt().init();

    let config = Config::from_env()?;
    let pool = db::connect(&config.database_url).await?;
    db::run_migrations(&pool).await?;

    let admin_id = ensure_admin(&pool).await?;

    let raw = std::fs::read_to_string("seed_data/sample_documents.json")?;
    let docs: Vec<SeedDocument> = serde_json::from_str(&raw)?;
    println!(
        "loaded {} documents from seed_data/sample_documents.json",
        docs.len()
    );

    let mut created = 0usize;
    let mut skipped = 0usize;

    for doc in &docs {
        let hash = content_hash(&doc.title, &doc.description, &doc.content);
        match db::insert_document(
            &pool,
            &admin_id,
            &doc.title,
            &doc.description,
            &doc.content,
            &doc.category,
            &hash,
        )
        .await
        {
            Ok(_) => created += 1,
            Err(_) => skipped += 1, // already present (duplicate content hash)
        }
    }

    println!("created {created} new documents, skipped {skipped} already-present duplicates");

    // Drain the indexing queue once, synchronously, so `cargo run --bin seed`
    // leaves behind a fully searchable index without needing the full HTTP
    // server (and its background workers) running at the same time.
    let search_index = Arc::new(SearchIndex::open_or_create(&config.tantivy_index_dir)?);
    let jobs = db::claim_pending_jobs(&pool, 10_000).await?;
    let mut indexed = 0usize;
    for job in &jobs {
        if job.job_type == "upsert" {
            if let Some(d) = db::get_document(&pool, &job.document_id).await? {
                let created_ts = searchcore::db::models::parse_ts(&d.created_at).timestamp();
                search_index.upsert_document(
                    &d.id,
                    &d.owner_id,
                    &d.title,
                    &d.description,
                    &d.content,
                    &d.category,
                    created_ts,
                )?;
                db::set_index_status(&pool, &d.id, "indexed", None).await?;
                indexed += 1;
            }
        } else {
            search_index.delete_document(&job.document_id)?;
        }
        db::complete_job(&pool, job.id).await?;
    }
    search_index.commit()?;

    println!(
        "indexed {indexed} documents into the Tantivy index at {}",
        config.tantivy_index_dir
    );
    Ok(())
}

async fn ensure_admin(pool: &sqlx::SqlitePool) -> anyhow::Result<String> {
    let existing: Option<(String,)> =
        sqlx::query_as("SELECT id FROM users WHERE role = 'admin' LIMIT 1")
            .fetch_optional(pool)
            .await?;

    if let Some((id,)) = existing {
        return Ok(id);
    }

    let raw_key =
        std::env::var("SEED_ADMIN_API_KEY").unwrap_or_else(|_| auth::apikey::generate_api_key());
    let hash = auth::apikey::hash_api_key(&raw_key);
    let user = db::create_user(pool, "admin", &hash, "admin").await?;
    println!("created bootstrap admin with API key: {raw_key}");
    Ok(user.id)
}

fn content_hash(title: &str, description: &str, content: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(title.as_bytes());
    hasher.update([0u8]);
    hasher.update(description.as_bytes());
    hasher.update([0u8]);
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}
