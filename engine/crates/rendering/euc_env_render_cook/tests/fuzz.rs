//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): the cloud noise
//! step's recipe, read back from the derived-data cache's inputs. One test, so the counting
//! allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_env_render_cook::CloudNoiseRecipe;
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

#[test]
fn fuzz_decoders() {
    let other = CloudNoiseRecipe {
        generator: 0,
        shape: 0,
        detail: 1,
        cover: u32::from(u16::MAX),
    };
    let recipes: Vec<Vec<u8>> = [CloudNoiseRecipe::engine(), other]
        .iter()
        .map(CloudNoiseRecipe::encode)
        .collect();
    for r in &recipes {
        CloudNoiseRecipe::decode(r).unwrap();
    }
    Fuzzer::new(Some(PROBE))
        .target(Target::new("env_cloud_noise_recipe", recipes, |bytes| {
            round_trip(bytes, CloudNoiseRecipe::decode, CloudNoiseRecipe::encode);
            if let Ok(recipe) = CloudNoiseRecipe::decode(bytes) {
                let _ = recipe.check();
            }
        }))
        .run_or_panic();
}
