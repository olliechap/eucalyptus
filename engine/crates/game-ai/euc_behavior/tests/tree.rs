//! Behaviour trees (BEH-03): the flat interpreter against a naive recursive one on random trees,
//! resume and observer aborts, the cooked format against random bytes, and the resume bench.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Rng, StreamId};

/// Returns a status that depends only on its `id` parameter and the tick, so both interpreters see
/// the same results.
struct Script;

fn scripted(id: f64, tick: u64) -> BtStatus {
    let mut x =
        (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ tick.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 29;
    match x % 10 {
        0..=3 => BtStatus::Running,
        4..=6 => BtStatus::Success,
        _ => BtStatus::Failure,
    }
}

impl BtTask for Script {
    fn start(&self, ctx: &mut BrainCtx<'_>, p: &TaskParams) -> BtStatus {
        scripted(p.num("id").unwrap_or(0.0), ctx.tick)
    }
}

fn registry() -> BtTaskRegistry {
    let mut r = BtTaskRegistry::new();
    r.register("script", Script);
    r
}

fn layout() -> Arc<BbLayout> {
    Arc::new(
        BbLayout::cook(&[
            BbKeyDef {
                name: "a".into(),
                ty: BbType::Bool,
            },
            BbKeyDef {
                name: "b".into(),
                ty: BbType::F32,
            },
        ])
        .unwrap(),
    )
}

fn random_tree(rng: &mut Rng, depth: u32, next_id: &mut u32) -> BtNodeDef {
    let leaf = depth == 0 || rng.range_u32(0..10) < 3;
    if leaf {
        *next_id += 1;
        let mut params = BTreeMap::new();
        params.insert("id".to_string(), ParamDef::Num(f64::from(*next_id)));
        return BtNodeDef::Task {
            name: "script".into(),
            params,
        };
    }
    match rng.range_u32(0..6) {
        0 | 1 => BtNodeDef::Sequence(
            (0..rng.range_u32(1..4))
                .map(|_| random_tree(rng, depth - 1, next_id))
                .collect(),
        ),
        2 | 3 => BtNodeDef::Selector(
            (0..rng.range_u32(1..4))
                .map(|_| random_tree(rng, depth - 1, next_id))
                .collect(),
        ),
        4 => {
            let (key, op, value) = if rng.range_u32(0..2) == 0 {
                ("a", CmpOp::IsSet, 0.0)
            } else {
                ("b", CmpOp::Gt, 0.5)
            };
            BtNodeDef::Condition {
                key: key.into(),
                op,
                value,
                abort: [
                    AbortMode::None,
                    AbortMode::Self_,
                    AbortMode::LowerPriority,
                    AbortMode::Both,
                ][rng.range_u32(0..4) as usize],
                child: Box::new(random_tree(rng, depth - 1, next_id)),
            }
        }
        _ => {
            let c = Box::new(random_tree(rng, depth - 1, next_id));
            if rng.range_u32(0..2) == 0 {
                BtNodeDef::Invert(c)
            } else {
                BtNodeDef::Succeed(c)
            }
        }
    }
}

/// A recursive interpreter over the definition with the same semantics, keyed by pre-order index.
struct Naive<'a> {
    layout: &'a BbLayout,
    mem: BTreeMap<usize, (bool, usize)>,
    trace: Vec<BtTrace>,
}

fn size(d: &BtNodeDef) -> usize {
    1 + match d {
        BtNodeDef::Sequence(c) | BtNodeDef::Selector(c) => c.iter().map(size).sum(),
        BtNodeDef::Condition { child, .. }
        | BtNodeDef::Invert(child)
        | BtNodeDef::Succeed(child) => size(child),
        BtNodeDef::Task { .. } => 0,
    }
}

fn is_task(d: &BtNodeDef, at: usize, target: usize) -> bool {
    // Whether pre-order node `target` under `d` (rooted at `at`) is a task.
    if at == target {
        return matches!(d, BtNodeDef::Task { .. });
    }
    let mut i = at + 1;
    let kids: Vec<&BtNodeDef> = match d {
        BtNodeDef::Sequence(c) | BtNodeDef::Selector(c) => c.iter().collect(),
        BtNodeDef::Condition { child, .. }
        | BtNodeDef::Invert(child)
        | BtNodeDef::Succeed(child) => vec![child],
        BtNodeDef::Task { .. } => vec![],
    };
    for k in kids {
        let s = size(k);
        if target < i + s {
            return is_task(k, i, target);
        }
        i += s;
    }
    false
}

impl Naive<'_> {
    fn cond(&self, bb: &Blackboard, d: &BtNodeDef) -> bool {
        match d {
            BtNodeDef::Condition { key, op, value, .. } => {
                op.eval(bb.get_dyn(self.layout.index(key).unwrap()), *value)
            }
            _ => false,
        }
    }

    fn abort(&mut self, root: &BtNodeDef, from: usize, end: usize) {
        for k in from..end {
            if self.mem.get(&k).is_some_and(|m| m.0) && is_task(root, 0, k) {
                self.trace.push(BtTrace::Abort(k as u16));
            }
            self.mem.remove(&k);
        }
    }

    fn exec(
        &mut self,
        root: &BtNodeDef,
        d: &BtNodeDef,
        i: usize,
        bb: &Blackboard,
        tick: u64,
        changed: &BbChangeMask,
    ) -> BtStatus {
        let (running, cursor) = self.mem.get(&i).copied().unwrap_or((false, 0));
        let changed_key = |key: &str| changed.contains(self.layout.index(key).unwrap());
        let mut new_cursor = 0;
        let r = match d {
            BtNodeDef::Task { params, .. } => {
                self.trace.push(if running {
                    BtTrace::Tick(i as u16)
                } else {
                    BtTrace::Start(i as u16)
                });
                let ParamDef::Num(id) = params["id"] else {
                    unreachable!()
                };
                let s = scripted(id, tick);
                self.mem.insert(i, (s == BtStatus::Running, 0));
                self.trace.push(BtTrace::Result(i as u16, s));
                return s;
            }
            BtNodeDef::Sequence(kids) | BtNodeDef::Selector(kids) => {
                let seq = matches!(d, BtNodeDef::Sequence(_));
                let starts: Vec<usize> = kids
                    .iter()
                    .scan(i + 1, |at, k| {
                        let s = *at;
                        *at += size(k);
                        Some(s)
                    })
                    .collect();
                let mut c = if running { cursor } else { 0 };
                if !seq && running {
                    for j in 0..c {
                        if let BtNodeDef::Condition { key, abort, .. } = &kids[j] {
                            let lower = matches!(abort, AbortMode::LowerPriority | AbortMode::Both);
                            if lower && changed_key(key) && self.cond(bb, &kids[j]) {
                                self.abort(root, starts[c], starts[c] + size(&kids[c]));
                                c = j;
                                break;
                            }
                        }
                    }
                }
                loop {
                    if c >= kids.len() {
                        break if seq {
                            BtStatus::Success
                        } else {
                            BtStatus::Failure
                        };
                    }
                    let r = self.exec(root, &kids[c], starts[c], bb, tick, changed);
                    match (r, seq) {
                        (BtStatus::Running, _) => {
                            new_cursor = c;
                            break r;
                        }
                        (BtStatus::Failure, true) | (BtStatus::Success, false) => break r,
                        _ => c += 1,
                    }
                }
            }
            BtNodeDef::Condition {
                key, abort, child, ..
            } => {
                if running {
                    if matches!(abort, AbortMode::Self_ | AbortMode::Both)
                        && changed_key(key)
                        && !self.cond(bb, d)
                    {
                        self.abort(root, i + 1, i + size(d));
                        BtStatus::Failure
                    } else {
                        self.exec(root, child, i + 1, bb, tick, changed)
                    }
                } else if self.cond(bb, d) {
                    self.exec(root, child, i + 1, bb, tick, changed)
                } else {
                    BtStatus::Failure
                }
            }
            BtNodeDef::Invert(child) => match self.exec(root, child, i + 1, bb, tick, changed) {
                BtStatus::Success => BtStatus::Failure,
                BtStatus::Failure => BtStatus::Success,
                s => s,
            },
            BtNodeDef::Succeed(child) => match self.exec(root, child, i + 1, bb, tick, changed) {
                BtStatus::Running => BtStatus::Running,
                _ => BtStatus::Success,
            },
        };
        self.mem.insert(
            i,
            (
                r == BtStatus::Running,
                if r == BtStatus::Running {
                    new_cursor
                } else {
                    0
                },
            ),
        );
        self.trace.push(BtTrace::Result(i as u16, r));
        r
    }
}

struct Harness {
    entity: Entity,
    bb: Blackboard,
    actions: BrainActions,
    rng: Rng,
}

impl Harness {
    fn new(layout: Arc<BbLayout>) -> Self {
        let mut w = World::new(WorldDesc::default());
        Self {
            entity: w.spawn(),
            bb: Blackboard::new(layout),
            actions: BrainActions::default(),
            rng: Rng::stream(1, StreamId(1)),
        }
    }

    fn ctx(&mut self, tick: u64) -> BrainCtx<'_> {
        BrainCtx {
            entity: self.entity,
            tick,
            bb: &mut self.bb,
            squad_bb: None,
            actions: &mut self.actions,
            perception: None,
            outcomes: &[],
            rng: &mut self.rng,
            pos: None,
            tier: None,
            scratch: 0,
        }
    }
}

#[test]
fn flat_interpreter_matches_a_naive_one() {
    let reg = registry();
    let layout = layout();
    let a = layout.key::<bool>("a").unwrap();
    let b = layout.key::<f32>("b").unwrap();
    let mut aborts = 0;
    for seed in 0..300u64 {
        let mut rng = Rng::stream(seed, StreamId(3));
        let mut ids = 0;
        let def = random_tree(&mut rng, 5, &mut ids);
        let tree = BehaviorTree::cook("random", &def, &reg, &layout).unwrap();
        assert_eq!(tree.node_count(), size(&def));
        let mut h = Harness::new(layout.clone());
        let mut nb = Blackboard::new(layout.clone());
        let mut state = tree.new_state();
        let mut naive = Naive {
            layout: &layout,
            mem: BTreeMap::new(),
            trace: Vec::new(),
        };
        let mut trace = Vec::new();
        for tick in 0..40u64 {
            // Mutate the blackboard between thinks, the same on both sides.
            if rng.range_u32(0..3) == 0 {
                let v = rng.range_u32(0..2) == 1;
                h.bb.set(a, v);
                nb.set(a, v);
            }
            if rng.range_u32(0..3) == 0 {
                let v = rng.range_u32(0..3) as f32 * 0.4;
                h.bb.set(b, v);
                nb.set(b, v);
            }
            let changed = h.bb.take_changes();
            let nchanged = nb.take_changes();
            assert_eq!(changed, nchanged);
            let mut runner = BtRunner {
                registry: &reg,
                trace: Some(&mut trace),
            };
            let s = runner.tick(&tree, &mut state, &mut h.ctx(tick), &changed);
            let ns = naive.exec(&def, &def, 0, &nb, tick, &nchanged);
            assert_eq!(s, ns, "seed {seed} tick {tick}");
            assert_eq!(trace, naive.trace, "seed {seed} tick {tick}\n{def:?}");
        }
        aborts += trace
            .iter()
            .filter(|t| matches!(t, BtTrace::Abort(_)))
            .count();
    }
    assert!(
        aborts > 50,
        "the random trees exercise observer aborts: {aborts}"
    );
}

fn task(name: &str) -> BtNodeDef {
    BtNodeDef::Task {
        name: name.into(),
        params: BTreeMap::new(),
    }
}

fn wait(ticks: f64) -> BtNodeDef {
    let mut params = BTreeMap::new();
    params.insert("ticks".to_string(), ParamDef::Num(ticks));
    BtNodeDef::Task {
        name: "wait".into(),
        params,
    }
}

#[test]
fn running_branches_resume_without_restarting() {
    let reg = registry();
    let layout = layout();
    // succeed, then wait 3: the first child starts once, then only the wait ticks.
    let def = BtNodeDef::Sequence(vec![task("succeed"), wait(3.0), task("succeed")]);
    let tree = BehaviorTree::cook("t", &def, &reg, &layout).unwrap();
    let mut h = Harness::new(layout.clone());
    let mut state = tree.new_state();
    let mut trace = Vec::new();
    let mut results = Vec::new();
    for tick in 0..5 {
        let mut runner = BtRunner {
            registry: &reg,
            trace: Some(&mut trace),
        };
        results.push(runner.tick(
            &tree,
            &mut state,
            &mut h.ctx(tick),
            &BbChangeMask::default(),
        ));
    }
    use BtStatus::*;
    assert_eq!(results, vec![Running, Running, Running, Success, Running]);
    let starts: Vec<u16> = trace
        .iter()
        .filter_map(|t| {
            if let BtTrace::Start(i) = t {
                Some(*i)
            } else {
                None
            }
        })
        .collect();
    // Node 1 (the first succeed) and node 2 (the wait) start at tick 0; node 3 at tick 3; then the
    // tree restarts at tick 4.
    assert_eq!(starts, vec![1, 2, 3, 1, 2]);
}

#[test]
fn observer_aborts_interrupt_the_right_branch() {
    let reg = registry();
    let layout = layout();
    let a = layout.key::<bool>("a").unwrap();
    // Selector: [Condition(a, LowerPriority) -> succeed, wait 100]. Setting `a` interrupts the
    // long wait; a Self abort on the wait's own guard fails it when `a` is cleared.
    let def = BtNodeDef::Selector(vec![
        BtNodeDef::Condition {
            key: "a".into(),
            op: CmpOp::IsSet,
            value: 0.0,
            abort: AbortMode::LowerPriority,
            child: Box::new(task("succeed")),
        },
        BtNodeDef::Condition {
            key: "a".into(),
            op: CmpOp::NotSet,
            value: 0.0,
            abort: AbortMode::Self_,
            child: Box::new(wait(100.0)),
        },
    ]);
    let tree = BehaviorTree::cook("t", &def, &reg, &layout).unwrap();
    let mut h = Harness::new(layout.clone());
    let mut state = tree.new_state();
    let mut trace = Vec::new();
    let tick = |h: &mut Harness, state: &mut BtState, t: u64, trace: &mut Vec<BtTrace>| {
        let changed = h.bb.take_changes();
        let mut runner = BtRunner {
            registry: &reg,
            trace: Some(trace),
        };
        runner.tick(&tree, state, &mut h.ctx(t), &changed)
    };
    assert_eq!(tick(&mut h, &mut state, 0, &mut trace), BtStatus::Running);
    assert_eq!(tick(&mut h, &mut state, 1, &mut trace), BtStatus::Running);
    h.bb.set(a, true);
    trace.clear();
    assert_eq!(tick(&mut h, &mut state, 2, &mut trace), BtStatus::Success);
    assert!(trace.contains(&BtTrace::Abort(4)), "{trace:?}");
    // Without the lower-priority abort the wait would keep running; check the Self abort alone.
    let def = BtNodeDef::Condition {
        key: "a".into(),
        op: CmpOp::NotSet,
        value: 0.0,
        abort: AbortMode::Self_,
        child: Box::new(wait(100.0)),
    };
    let tree = BehaviorTree::cook("t", &def, &reg, &layout).unwrap();
    let mut h = Harness::new(layout.clone());
    let mut state = tree.new_state();
    let run = |h: &mut Harness, state: &mut BtState, t: u64| {
        let changed = h.bb.take_changes();
        BtRunner {
            registry: &reg,
            trace: None,
        }
        .tick(&tree, state, &mut h.ctx(t), &changed)
    };
    assert_eq!(run(&mut h, &mut state, 0), BtStatus::Running);
    h.bb.set(a, true);
    assert_eq!(run(&mut h, &mut state, 1), BtStatus::Failure);
}

#[test]
fn cooking_refuses_unknown_tasks_and_keys() {
    let reg = registry();
    let layout = layout();
    assert!(matches!(
        BehaviorTree::cook("t", &task("teleport"), &reg, &layout),
        Err(BehaviorError::UnknownTask(..))
    ));
    let bad_key = BtNodeDef::Condition {
        key: "nope".into(),
        op: CmpOp::IsSet,
        value: 0.0,
        abort: AbortMode::None,
        child: Box::new(task("succeed")),
    };
    assert!(matches!(
        BehaviorTree::cook("t", &bad_key, &reg, &layout),
        Err(BehaviorError::MissingKey(..))
    ));
    assert!(BehaviorTree::cook("t", &BtNodeDef::Sequence(vec![]), &reg, &layout).is_err());
}

#[test]
fn cooked_trees_round_trip_and_survive_random_bytes() {
    let reg = registry();
    let layout = layout();
    let mut rng = Rng::stream(9, StreamId(4));
    let mut ok = 0;
    for _ in 0..200 {
        let mut ids = 0;
        let def = random_tree(&mut rng, 5, &mut ids);
        let tree = BehaviorTree::cook("random", &def, &reg, &layout).unwrap();
        let bytes = tree.to_bytes();
        assert_eq!(
            BehaviorTree::from_bytes(&bytes, &reg, &layout).unwrap(),
            tree
        );
        // Flip bytes and truncate: an error or a valid tree, never a panic.
        for _ in 0..20 {
            let mut b = bytes.clone();
            let n = rng.range_u32(1..4);
            for _ in 0..n {
                let at = rng.range_u32(0..b.len() as u32) as usize;
                b[at] ^= 1 << rng.range_u32(0..8);
            }
            if rng.range_u32(0..4) == 0 {
                b.truncate(rng.range_u32(0..b.len() as u32) as usize);
            }
            if let Ok(t) = BehaviorTree::from_bytes(&b, &reg, &layout) {
                ok += 1;
                // Whatever loads runs.
                let mut h = Harness::new(layout.clone());
                let mut state = t.new_state();
                for tick in 0..5 {
                    BtRunner {
                        registry: &reg,
                        trace: None,
                    }
                    .tick(
                        &t,
                        &mut state,
                        &mut h.ctx(tick),
                        &BbChangeMask::default(),
                    );
                }
            }
        }
    }
    for len in 0..300 {
        let b: Vec<u8> = (0..len).map(|_| rng.range_u32(0..256) as u8).collect();
        let _ = BehaviorTree::from_bytes(&b, &reg, &layout);
        let mut magic = b"EBT\0\x01\x00".to_vec();
        magic.extend_from_slice(&b);
        let _ = BehaviorTree::from_bytes(&magic, &reg, &layout);
    }
    println!("{ok} mutated trees still loaded");
}

#[test]
#[ignore = "bench: cargo test -p euc_behavior --release -- --ignored bench_bt_resume"]
fn bench_bt_resume() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // 1,000 brains on a 121-node tree, each resuming a running leaf deep in the tree.
    let reg = registry();
    let layout = layout();
    let leaf = |i: usize| -> BtNodeDef {
        if i == 39 {
            wait(1e9)
        } else {
            task("fail")
        }
    };
    let branch = |k: usize| {
        BtNodeDef::Sequence(
            (0..3)
                .map(|j| BtNodeDef::Invert(Box::new(leaf(k * 3 + j))))
                .collect(),
        )
    };
    let def = BtNodeDef::Selector((0..17).map(branch).collect());
    let tree = BehaviorTree::cook("bench", &def, &reg, &layout).unwrap();
    assert!(tree.node_count() > 100, "{}", tree.node_count());
    let mut brains: Vec<(Harness, BtState)> = (0..1000)
        .map(|_| (Harness::new(layout.clone()), tree.new_state()))
        .collect();
    let none = BbChangeMask::default();
    let mut tick = 0;
    euc_verify_harness::bench::measure("euc_behavior::bench_bt_resume", || {
        tick += 1;
        let mut running = 0;
        for (h, s) in &mut brains {
            let r = BtRunner {
                registry: &reg,
                trace: None,
            }
            .tick(&tree, s, &mut h.ctx(tick), &none);
            if r == BtStatus::Running {
                running += 1;
            }
        }
        running
    });
}
