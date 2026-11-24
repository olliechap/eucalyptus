//! Sim code that breaks README rule 7 in each way the determinism lints catch.

pub fn tick_seconds() -> f64 {
    let start = std::time::Instant::now();
    start.elapsed().as_secs_f64()
}

pub fn date_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

pub fn names() -> Vec<String> {
    let mut seen = std::collections::HashMap::new();
    seen.insert("a".to_string(), 1);
    seen.into_keys().collect()
}

pub fn seed_hasher() -> std::collections::hash_map::RandomState {
    std::collections::hash_map::RandomState::new()
}

pub fn roll() -> u8 {
    let mut byte = [0u8; 1];
    let _ = getrandom::fill(&mut byte);
    byte[0]
}
