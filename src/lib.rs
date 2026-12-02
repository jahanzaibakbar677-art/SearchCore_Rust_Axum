//! SearchCore library crate.
//!
//! Everything the binary (`src/main.rs`) needs lives here so that
//! integration tests and benchmarks can exercise the real application code
//! — the full Axum router, database layer and Tantivy index wrapper —
//! instead of a hand-rolled stand-in.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod indexing;
pub mod routes;
pub mod search;
pub mod state;
