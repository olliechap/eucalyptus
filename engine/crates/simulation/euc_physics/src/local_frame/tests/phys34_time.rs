//! PHYS-34's time per precise query by class (G9), with no reference, on the lib test build (its
//! `cfg(test)` path hooks compiled in; `tests/phys42_time.rs` times the build a game links). A
//! measurement, ignored in the suite; run it with `--release -- --ignored --nocapture`.

use super::{precise, precise_time};

#[test]
#[ignore = "a measurement: time per precise query by class, run in release"]
fn phys34_time() {
    let n: u32 = std::env::var("EUC_PHYS34_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    // `EUC_PHYS34_MUTANT=7` times U always in double-double, for the cost of the `f64` U.
    let m: u8 = std::env::var("EUC_PHYS34_MUTANT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let was = precise::PATH_MUTANT.with(|c| c.replace(m));
    // `EUC_PHYS41_ONLY=ball` times one class alone (PHYS-41).
    let only = std::env::var("EUC_PHYS41_ONLY").ok();
    for (name, n, certified, ns) in precise_time::run(n, only.as_deref()) {
        println!("phys34_time | {name} | {n} | {certified} | {ns:.0} |");
    }
    precise::PATH_MUTANT.with(|c| c.set(was));
}
