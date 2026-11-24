//! ENV-21: the cloud noise set through the derived-data cache. The step's bytes are the
//! procedural set's, the same on any worker count, a second cook reads them from the cache,
//! and the double-cook finds them the same.

use std::path::PathBuf;
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepError, StepRunner};
use euc_env_render::CloudNoiseSet;
use euc_env_render_cook::{CloudNoiseCookError, CloudNoiseCooker, CloudNoiseRecipe};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc-env-render-cook-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &std::path::Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

#[test]
fn the_cooked_set_is_the_procedural_set_on_any_worker_count() {
    let (a, b) = (scratch("a"), scratch("b"));
    let recipe = CloudNoiseRecipe::engine();

    // Four workers, every step double-cooked: a miss, cooked again on one worker and the same.
    let four = runner_at(&a, 4, 100);
    let first = CloudNoiseCooker { runner: &four }.cook(&recipe).unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.verified, Some(true));
    assert_eq!(four.stats().mismatches, 0);

    // Two workers into another cache: the same bytes.
    let two = runner_at(&b, 2, 0);
    let second = CloudNoiseCooker { runner: &two }.cook(&recipe).unwrap();
    assert!(!second.cache_hit);
    assert_eq!(second.bytes, first.bytes);
    assert_eq!(second.key, first.key);

    // One worker on the first cache: a hit, the same bytes and set.
    let one = runner_at(&a, 1, 0);
    let third = CloudNoiseCooker { runner: &one }.cook(&recipe).unwrap();
    assert!(third.cache_hit);
    assert_eq!(third.bytes, first.bytes);
    assert_eq!(third.set, first.set);

    // The bytes are the procedural set made on one thread, in the MCNS format.
    let procedural = CloudNoiseSet::procedural();
    assert_eq!(first.set, procedural);
    assert_eq!(first.bytes, procedural.encode());
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn a_recipe_this_build_cannot_make_is_refused() {
    let dir = scratch("refused");
    let runner = runner_at(&dir, 1, 0);
    let cooker = CloudNoiseCooker { runner: &runner };
    let other = CloudNoiseRecipe {
        generator: CloudNoiseRecipe::engine().generator + 1,
        ..CloudNoiseRecipe::engine()
    };
    match cooker.cook(&other) {
        Err(CloudNoiseCookError::Step(StepError::Failed { step, reason })) => {
            assert_eq!(step, euc_env_render_cook::CLOUD_NOISE_STEP);
            assert!(reason.contains("version"), "{reason}");
        }
        other => panic!("not refused: {other:?}"),
    }
    // Another recipe is another key.
    assert_ne!(cooker.key(&other), cooker.key(&CloudNoiseRecipe::engine()));
    let _ = std::fs::remove_dir_all(&dir);
}
