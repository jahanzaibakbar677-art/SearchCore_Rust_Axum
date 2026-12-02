//! Reproducible search-latency benchmark across different dataset sizes.
//!
//! This is a plain `harness = false` binary (no external benchmarking
//! crate) so it has no dependency beyond the `searchcore` library itself.
//! Run it with:
//!
//!     cargo bench --bench search_bench
//!
//! It builds a fresh, temporary Tantivy index for each dataset size,
//! indexes N synthetically generated documents, commits once, then times
//! QUERY_REPEATS repetitions of a fixed keyword query and a fixed phrase
//! query, reporting min/avg/max latency in microseconds.
//!
//! NOTE ON VERIFICATION: this benchmark has not actually been executed in
//! this environment (no network access to download the `tantivy`/`sqlx`/
//! `axum` crates from crates.io — see PROJECT_REPORT.md). The numbers it
//! would print have therefore not been measured; do not treat any figure
//! quoted elsewhere in this project's documentation as having come from a
//! real run of this file unless PROJECT_REPORT.md explicitly says so.

use std::time::Instant;

use searchcore::search::{SearchIndex, SearchQuery};

const DATASET_SIZES: [usize; 3] = [100, 1_000, 10_000];
const QUERY_REPEATS: usize = 50;

fn lorem_words() -> &'static [&'static str] {
    &[
        "rust",
        "axum",
        "tokio",
        "sqlite",
        "tantivy",
        "serde",
        "index",
        "search",
        "document",
        "performance",
        "ownership",
        "borrow",
        "async",
        "future",
        "handler",
        "route",
        "query",
        "token",
        "cache",
        "latency",
        "throughput",
        "schema",
        "field",
        "score",
        "relevance",
    ]
}

fn synthetic_content(seed: usize) -> (String, String, String, String) {
    let words = lorem_words();
    let title = format!(
        "{} {} Report {}",
        words[seed % words.len()],
        words[(seed + 3) % words.len()],
        seed
    );
    let description = format!(
        "A document about {} and {}.",
        words[(seed + 5) % words.len()],
        words[(seed + 7) % words.len()]
    );
    let mut content = String::new();
    for i in 0..40 {
        content.push_str(words[(seed + i) % words.len()]);
        content.push(' ');
    }
    // Guarantee every document can be found by the fixed benchmark query.
    content.push_str("rust performance benchmark");
    let category = ["guides", "tips", "reports"][seed % 3].to_string();
    (title, description, content, category)
}

fn percentile_stats(mut samples: Vec<u128>) -> (u128, f64, u128) {
    samples.sort_unstable();
    let min = *samples.first().unwrap();
    let max = *samples.last().unwrap();
    let avg = samples.iter().sum::<u128>() as f64 / samples.len() as f64;
    (min, avg, max)
}

fn run_for_size(size: usize) {
    let tmp = tempfile::tempdir().expect("tmp dir");
    let index = SearchIndex::open_or_create(tmp.path().to_str().unwrap()).expect("open index");

    let index_start = Instant::now();
    for i in 0..size {
        let (title, description, content, category) = synthetic_content(i);
        index
            .upsert_document(
                &format!("doc-{i}"),
                "bench-owner",
                &title,
                &description,
                &content,
                &category,
                1_700_000_000 + i as i64,
            )
            .expect("upsert");
    }
    index.commit().expect("commit");
    let index_elapsed = index_start.elapsed();

    let keyword_query = SearchQuery {
        text: "rust performance".to_string(),
        limit: 10,
        ..Default::default()
    };
    let phrase_query = SearchQuery {
        text: "\"rust performance benchmark\"".to_string(),
        limit: 10,
        ..Default::default()
    };

    let mut keyword_samples = Vec::with_capacity(QUERY_REPEATS);
    for _ in 0..QUERY_REPEATS {
        let start = Instant::now();
        let (_, _total) = index.search(&keyword_query).expect("search");
        keyword_samples.push(start.elapsed().as_micros());
    }

    let mut phrase_samples = Vec::with_capacity(QUERY_REPEATS);
    for _ in 0..QUERY_REPEATS {
        let start = Instant::now();
        let (_, _total) = index.search(&phrase_query).expect("search");
        phrase_samples.push(start.elapsed().as_micros());
    }

    let (kw_min, kw_avg, kw_max) = percentile_stats(keyword_samples);
    let (ph_min, ph_avg, ph_max) = percentile_stats(phrase_samples);

    println!(
        "dataset_size={size:<6} index_build_ms={:<8.2} keyword_us(min/avg/max)={kw_min}/{kw_avg:.1}/{kw_max} phrase_us(min/avg/max)={ph_min}/{ph_avg:.1}/{ph_max}",
        index_elapsed.as_secs_f64() * 1000.0
    );
}

fn main() {
    println!(
        "SearchCore search benchmark — {QUERY_REPEATS} repetitions per query per dataset size\n"
    );
    for &size in &DATASET_SIZES {
        run_for_size(size);
    }
}
