//! Builders shared by `tests/utility.rs` and `tests/utility_alloc.rs`: layouts, options, sets,
//! the curves the sets cycle through, and the bench's 1,000 brains on one 12 × 4 set.
#![allow(dead_code)]

use std::sync::Arc;

use euc_behavior::*;
use euc_ecs::Entity;
use euc_math::{DVec3, Rng, StreamId, WorldPos};

/// A test entity: index `n`, generation 1.
pub fn ent(n: u64) -> Entity {
    Entity::from_bits((1 << 32) | n).unwrap()
}

pub fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn layout(keys: &[(&str, BbType)]) -> Arc<BbLayout> {
    let defs: Vec<BbKeyDef> = keys
        .iter()
        .map(|(n, t)| BbKeyDef {
            name: (*n).into(),
            ty: *t,
        })
        .collect();
    Arc::new(BbLayout::cook(&defs).unwrap())
}

pub fn con(input: UtilityInput) -> ConsiderationDef {
    ConsiderationDef {
        input,
        range: (0.0, 1.0),
        curve: ResponseCurve::Linear { m: 1.0, b: 0.0 },
        missing: 0.0,
    }
}

pub fn opt(
    name: &str,
    rank: u8,
    weight: f32,
    considerations: Vec<ConsiderationDef>,
) -> UtilityOptionDef {
    UtilityOptionDef {
        name: name.into(),
        tree: "t".into(),
        rank,
        weight,
        considerations,
    }
}

pub fn set_def(options: Vec<UtilityOptionDef>, top_n: u8, inertia: f32) -> UtilitySetDef {
    UtilitySetDef {
        options,
        inertia,
        top_n,
    }
}

pub fn cook(def: &UtilitySetDef, l: &BbLayout, reg: &BtTaskRegistry) -> UtilitySet {
    UtilitySet::cook("s", def, l, reg, |n| (n == "t").then_some(0)).unwrap()
}

pub fn try_cook(
    def: &UtilitySetDef,
    l: &BbLayout,
    reg: &BtTaskRegistry,
) -> Result<UtilitySet, BehaviorError> {
    UtilitySet::cook("s", def, l, reg, |n| (n == "t").then_some(0))
}

const CURVES: [ResponseCurve; 3] = [
    ResponseCurve::Linear { m: 0.8, b: 0.1 },
    ResponseCurve::Logistic { k: 8.0, x0: 0.4 },
    ResponseCurve::Exponential { k: 1.7 },
];

pub fn curve(i: usize) -> ResponseCurve {
    if i % 4 == 3 {
        ResponseCurve::Piecewise(vec![(0.0, 0.1), (0.3, 0.9), (0.7, 0.4), (1.0, 1.0)])
    } else {
        CURVES[i % 4].clone()
    }
}

/// The bench's layout and set definition.
pub fn bench_set_def() -> (Arc<BbLayout>, UtilitySetDef) {
    let mut keys: Vec<(String, BbType)> = (0..12).map(|i| (format!("f{i}"), BbType::F32)).collect();
    keys.push(("p0".into(), BbType::Pos));
    keys.push(("p1".into(), BbType::Pos));
    let refs: Vec<(&str, BbType)> = keys.iter().map(|(n, t)| (n.as_str(), *t)).collect();
    let l = layout(&refs);
    let mut c = 0usize;
    let options = (0..12)
        .map(|i| {
            let cons = (0..4)
                .map(|j| {
                    let input = if i < 4 && j == 3 {
                        UtilityInput::DistanceTo(format!("p{}", i % 2))
                    } else if (4..8).contains(&i) && j == 3 {
                        UtilityInput::TicksSinceChosen
                    } else {
                        UtilityInput::Key(format!("f{}", (i + j * 5) % 12))
                    };
                    let range = match input {
                        UtilityInput::DistanceTo(_) => (0.0, 60.0),
                        UtilityInput::TicksSinceChosen => (0.0, 600.0),
                        _ => (0.0, 1.0),
                    };
                    c += 1;
                    ConsiderationDef {
                        input,
                        range,
                        curve: curve(c),
                        missing: 0.5,
                    }
                })
                .collect();
            opt(&format!("o{i}"), (i % 2) as u8, 1.0, cons)
        })
        .collect();
    (l, set_def(options, 3, 0.1))
}

/// 1,000 brains of 12 F32 keys, 2 Pos keys and a position, and one set of 12 options × 4
/// considerations (40 `Key`, 4 `DistanceTo`, 4 `TicksSinceChosen`).
pub fn bench_world() -> (
    BtTaskRegistry,
    UtilitySet,
    Vec<(Blackboard, WorldPos, UtilityState)>,
) {
    let reg = BtTaskRegistry::new();
    let (l, def) = bench_set_def();
    let set = cook(&def, &l, &reg);
    let mut rng = Rng::stream(12, StreamId(4));
    let brains = (0..1000)
        .map(|_| {
            let mut bb = Blackboard::new(l.clone());
            for k in 0..12u16 {
                bb.set_dyn(k, BbDyn::F32(rng.f32())).unwrap();
            }
            for k in 12..14u16 {
                bb.set_dyn(
                    k,
                    BbDyn::Pos(wp(
                        f64::from(rng.f32()) * 80.0,
                        0.0,
                        f64::from(rng.f32()) * 80.0,
                    )),
                )
                .unwrap();
            }
            let at = wp(
                f64::from(rng.f32()) * 80.0,
                0.0,
                f64::from(rng.f32()) * 80.0,
            );
            let st = UtilityState {
                current: None,
                last_chosen: (0..12).map(|_| rng.range_u32(0..500) as u64).collect(),
                last_scores: Vec::with_capacity(12),
            };
            (bb, at, st)
        })
        .collect();
    (reg, set, brains)
}
