//! A warm utility evaluator allocates nothing (BEH-11, R6): the bench's 1,000 brains on one
//! 12 × 4 set, plus a registered scorer, scored by one kept [`UtilityBatch`] and selected each
//! round. Decide as a whole still allocates as `run_brains` does (BEH-25).

use euc_behavior::*;
use euc_math::{Rng, StreamId};
use euc_memory::CountingAllocator;

mod utility_world;
use utility_world::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// A scorer reading the brain's own first key.
struct FirstKey;

impl UtilityScorer for FirstKey {
    fn score(&self, view: &UtilityView<'_>) -> f32 {
        match view.bb.get_dyn(0) {
            Some(BbDyn::F32(x)) => x,
            _ => f32::NAN,
        }
    }
}

fn main() {
    let (mut reg, _, mut brains) = bench_world();
    reg.register_scorer("first", FirstKey);
    // The bench's set with one more option scored by the registered scorer.
    let (_, def) = bench_set_def();
    let mut def = def;
    def.options.push(opt(
        "scored",
        1,
        1.0,
        vec![con(UtilityInput::Scorer("first".into()))],
    ));
    let set = cook(&def, brains[0].0.layout(), &reg);
    let n = set.len();
    let mut batch = UtilityBatch::default();
    let mut scores = vec![0.0f32; n * brains.len()];
    let mut rngs: Vec<Rng> = (0..brains.len())
        .map(|i| Rng::stream(2, StreamId(i as u64)))
        .collect();
    let mut round = |tick: u64, brains: &mut Vec<_>| {
        let bs: &mut Vec<(Blackboard, euc_math::WorldPos, UtilityState)> = brains;
        let s = batch.score(&set, &reg, bs.len(), |i| UtilityView {
            entity: ent(i as u64),
            tick,
            bb: &bs[i].0,
            perception: None,
            pos: Some(bs[i].1),
            state: &bs[i].2,
        });
        scores.copy_from_slice(s);
        let mut picked = 0usize;
        for (i, b) in bs.iter_mut().enumerate() {
            picked += usize::from(
                set.select(
                    &scores[i * n..(i + 1) * n],
                    &mut b.2,
                    i % 3 != 0,
                    tick,
                    &mut rngs[i],
                )
                .is_some(),
            );
        }
        picked
    };
    for tick in 0..3 {
        round(600 + tick, &mut brains);
    }
    let before = GLOBAL.report();
    let mut picked = 0;
    for tick in 3..103 {
        picked += round(600 + tick, &mut brains);
    }
    let after = GLOBAL.report();
    assert!(picked > 0, "the rounds chose options");
    assert_eq!(
        after.allocations - before.allocations,
        0,
        "the warm evaluator allocated"
    );
    println!("utility_alloc: ok (100 warm rounds of 1,000 brains, {picked} picks, 0 allocations)");
}
