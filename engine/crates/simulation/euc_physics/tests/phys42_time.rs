//! PHYS-42: the precise query's time per query by class on the build a game links, with the lib
//! built without `cfg(test)` so PHYS-34's path hooks are constants (`faults::precise_time`;
//! the lib test `phys34_time` times the same cases with the hooks compiled in). A measurement,
//! ignored in the suite. Run it in release:
//! `EUC_PHYS34_N=200000 EUC_PHYS41_ONLY=ball cargo test --release -p euc_physics --test
//! phys42_time -- --ignored --nocapture`.

#[test]
#[ignore = "a measurement: time per precise query by class, run in release"]
fn phys42_time() {
    let n: u32 = std::env::var("EUC_PHYS34_N")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let only = std::env::var("EUC_PHYS41_ONLY").ok();
    for (name, n, certified, ns) in euc_physics::faults::precise_time(n, only.as_deref()) {
        println!("phys42_time | {name} | {n} | {certified} | {ns:.0} |");
    }
}
