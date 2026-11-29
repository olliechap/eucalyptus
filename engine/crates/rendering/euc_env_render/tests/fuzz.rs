//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): a game's star
//! catalogue and the cooked cloud noise set. One test, so the counting allocator measures one
//! input at a time. `cargo test` runs a short smoke; the nightly `xtask fuzz` runs each target
//! for longer with a new seed.

use euc_env_render::noise_set::{CloudNoiseSet, CloudNoiseVolume};
use euc_env_render::stars::{Star, StarCatalogue};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{
    round_trip, AllocProbe, Fuzzer, Target, CASES_ENV, REPLAY_ENV, SECONDS_ENV,
};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn catalogues() -> Vec<Vec<u8>> {
    let few = StarCatalogue::new(vec![
        Star {
            ra_rad: 0.0,
            dec_rad: 1.5,
            magnitude: -1.46,
            bv: 0.0,
        },
        Star {
            ra_rad: 5.0,
            dec_rad: -0.3,
            magnitude: 6.5,
            bv: 1.8,
        },
    ]);
    [
        StarCatalogue::default(),
        few,
        StarCatalogue::procedural(7, 16),
    ]
    .iter()
    .map(StarCatalogue::to_bytes)
    .collect()
}

/// A set with recognisable texels (the procedural one is slow in a debug build).
fn noise_set(salt: usize) -> Vec<u8> {
    let shape = (0..CloudNoiseVolume::Shape.texels())
        .map(|i| [((i + salt) % 251) as u8, (i % 241) as u8])
        .collect();
    let detail = (0..CloudNoiseVolume::Detail.texels())
        .map(|i| ((i + salt) % 239) as u8)
        .collect();
    let cover = (0..CloudNoiseVolume::Cover.texels())
        .map(|i| ((i + salt) * 7919 % 65_536) as u16)
        .collect();
    CloudNoiseSet::new(shape, detail, cover).unwrap().encode()
}

#[test]
fn fuzz_decoders() {
    let catalogues = catalogues();
    for s in &catalogues {
        StarCatalogue::from_bytes(s).unwrap();
    }
    // Every set is the same size: the volumes' sizes are fixed (128³ pairs, 32³, 256² u16s).
    let sets = vec![noise_set(0)];
    let set_len = sets[0].len();
    for s in &sets {
        CloudNoiseSet::decode(s).unwrap();
    }

    let stars = Target::new("env_star_catalogue", catalogues, |bytes| {
        round_trip(bytes, StarCatalogue::from_bytes, StarCatalogue::to_bytes);
    });
    // A set is 4.3 MB, so every input is one (inputs may grow a little past it), and one input
    // takes about 0.2 s in a debug build: the debug smoke leaves the target out unless a run
    // asks for inputs, time or a replay. A release build (the nightly gate) always runs it.
    let noise = Target::new("env_cloud_noise", sets, |bytes| {
        round_trip(bytes, CloudNoiseSet::decode, CloudNoiseSet::encode);
        if let Ok(set) = CloudNoiseSet::decode(bytes) {
            let _ = set.cover_values();
        }
    })
    .max_len(set_len + 4096);
    let asked = [CASES_ENV, SECONDS_ENV, REPLAY_ENV]
        .iter()
        .any(|v| std::env::var_os(v).is_some());
    let mut fuzzer = Fuzzer::new(Some(PROBE)).target(stars);
    if asked || !cfg!(debug_assertions) {
        fuzzer = fuzzer.target(noise);
    }
    fuzzer.run_or_panic();
}
