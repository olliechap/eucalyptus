//! A seed from the system's randomness (PLAT-36): the OS source on native, and the page's
//! `crypto.getRandomValues` in a browser, so a game seeds a new run the same way everywhere.
//!
//! For seeding a run, a menu shuffle or a save name, outside the fixed tick. Sim code never
//! calls it: a run's draws come from seeded `euc_math` streams, and the seed is recorded with
//! the run so a replay draws the same.

use std::sync::atomic::{AtomicU64, Ordering};

/// The system's random source failed.
#[derive(Debug, thiserror::Error)]
#[error("the system's random source failed: {0}")]
pub struct EntropyError(String);

/// 64 random bits from the system's source, or why it failed.
pub fn try_entropy_seed() -> Result<u64, EntropyError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|e| EntropyError(e.to_string()))?;
    Ok(u64::from_le_bytes(bytes))
}

/// 64 random bits from the system's source. When that fails, the time since the epoch mixed
/// with a counter this process keeps, so two calls still differ. Never panics.
pub fn entropy_seed() -> u64 {
    try_entropy_seed().unwrap_or_else(|_| fallback_seed())
}

fn fallback_seed() -> u64 {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let n = CALLS.fetch_add(1, Ordering::Relaxed);
    let nanos = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    mix(nanos ^ mix(n.wrapping_add(0x9e37_79b9_7f4a_7c15)))
}

/// SplitMix64's finaliser.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_arch = "wasm32")]
    use wasm_bindgen_test::wasm_bindgen_test;

    // On wasm32 these run in node through `xtask wasm-test`, where getrandom reaches
    // `crypto.getRandomValues` as a page does.
    #[cfg_attr(not(target_arch = "wasm32"), test)]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    fn try_entropy_seed_works_on_this_platform() {
        try_entropy_seed().expect("the system's random source");
    }

    #[cfg_attr(not(target_arch = "wasm32"), test)]
    #[cfg_attr(target_arch = "wasm32", wasm_bindgen_test)]
    fn two_seeds_differ() {
        // 64 random bits twice: equal with probability 2^-64.
        assert_ne!(entropy_seed(), entropy_seed());
    }

    #[test]
    fn two_fallback_seeds_differ() {
        assert_ne!(fallback_seed(), fallback_seed());
    }
}
