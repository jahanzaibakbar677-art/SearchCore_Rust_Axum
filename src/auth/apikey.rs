use rand::RngCore;
use sha2::{Digest, Sha256};

/// Generates a new random API key: `sc_live_<32 random hex chars>`. Only the
/// SHA-256 hash of this value is ever persisted — the raw key is returned
/// exactly once, at creation time, exactly like a typical cloud API's keys.
pub fn generate_api_key() -> String {
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    let hex = hex::encode(bytes);
    format!("sc_live_{hex}")
}

pub fn hash_api_key(raw_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw_key.as_bytes());
    hex::encode(hasher.finalize())
}
