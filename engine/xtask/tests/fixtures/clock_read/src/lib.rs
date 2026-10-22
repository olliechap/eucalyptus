//! Sim code that breaks README rule 7 twice.

pub fn tick_seconds() -> f64 {
    let start = std::time::Instant::now();
    start.elapsed().as_secs_f64()
}

pub fn names() -> Vec<String> {
    let mut seen = std::collections::HashMap::new();
    seen.insert("a".to_string(), 1);
    seen.into_keys().collect()
}
