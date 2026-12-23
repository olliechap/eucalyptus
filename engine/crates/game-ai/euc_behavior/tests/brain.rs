//! State machines, the brain asset and the brain runtime (BEH-08, with BEH-01's determinism).

use euc_behavior::*;
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Rng, StreamId};

const GUARD: &str = include_str!("../examples/neutral.brain.ron");
const CIVILIAN: &str = include_str!("../examples/civilian.brain.ron");

fn guard() -> BrainAsset {
    BrainAsset::cook(
        &BrainAssetDef::from_ron(GUARD).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap()
}

fn state_name(a: &BrainAsset, rt: &BrainRuntime) -> String {
    let m = a.machine.as_ref().unwrap();
    m.path(rt.leaf.unwrap())
        .iter()
        .map(|s| m.states[usize::from(*s)].name.clone())
        .collect::<Vec<_>>()
        .join("/")
}

struct One {
    asset: BrainAsset,
    entity: Entity,
    bb: Blackboard,
    actions: BrainActions,
    rt: BrainRuntime,
    tick: u64,
}

impl One {
    fn new(asset: BrainAsset) -> Self {
        let mut w = World::new(WorldDesc::default());
        let entity = w.spawn();
        Self {
            bb: Blackboard::new(asset.layout.clone()),
            rt: BrainRuntime::new(&asset, 7, entity),
            asset,
            entity,
            actions: BrainActions::default(),
            tick: 0,
        }
    }

    fn think(&mut self) -> Option<BtStatus> {
        let reg = BtTaskRegistry::new();
        let r = think(
            &self.asset,
            &reg,
            ThinkParts {
                entity: self.entity,
                tick: self.tick,
                bb: &mut self.bb,
                squad_bb: None,
                actions: &mut self.actions,
                perception: None,
                outcomes: &[],
                runtime: &mut self.rt,
                tracing: true,
                pos: None,
                tier: None,
            },
        );
        self.tick += 1;
        r
    }

    fn set_bool(&mut self, key: &str, v: bool) {
        let k = self.asset.layout.key::<bool>(key).unwrap();
        self.bb.begin_tick(self.tick);
        self.bb.set(k, v);
    }
}

#[test]
fn hsm_transitions_follow_conditions_and_tree_results() {
    let mut b = One::new(guard());
    b.think();
    assert_eq!(state_name(&b.asset, &b.rt), "calm/idle");
    b.think();
    b.set_bool("alert", true);
    b.think();
    assert_eq!(
        state_name(&b.asset, &b.rt),
        "alert/search",
        "entered with its initial child"
    );
    // The idle tree was running and was interrupted on the way out.
    assert!(b
        .rt
        .trace
        .iter()
        .any(|(_, t)| matches!(t, BtTrace::Abort(_))));
    // The search waits three thinks, then sets `searched` and succeeds; TreeDone moves to report.
    for _ in 0..3 {
        b.think();
    }
    let searched = b.asset.layout.key::<i32>("searched").unwrap();
    assert_eq!(b.bb.get(searched), 1);
    b.think();
    assert_eq!(state_name(&b.asset, &b.rt), "alert/report");
    // Report sets `calm`, and the parent's transition takes the brain back.
    b.think();
    assert_eq!(state_name(&b.asset, &b.rt), "calm/idle");
    let changes: Vec<(u16, u16)> = b.rt.transitions.iter().map(|(_, a, c)| (*a, *c)).collect();
    assert_eq!(changes.len(), 3, "{changes:?}");
}

#[test]
fn a_parent_transition_wins_over_a_child() {
    // calm/idle has a child transition to `busy` and its parent one to `alert`, both firing.
    let def = r#"(version: 1, name: "p", blackboard: [(name: "go", type: Bool)],
        trees: [("t", Task(name: "succeed"))],
        machine: Some((initial: "top", states: [
            (name: "top", initial: Some("idle"), transitions: [(to: "alert", when: Key(key: "go", op: IsSet))]),
            (name: "idle", parent: Some("top"), tree: Some("t"), transitions: [(to: "busy", when: Always)]),
            (name: "busy", parent: Some("top"), tree: Some("t")),
            (name: "alert", tree: Some("t")),
        ])))"#;
    let a = BrainAsset::cook(
        &BrainAssetDef::from_ron(def).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap();
    let mut b = One::new(a);
    b.set_bool("go", true);
    b.think();
    assert_eq!(state_name(&b.asset, &b.rt), "alert");
}

#[test]
fn bad_machines_are_refused() {
    let reg = BtTaskRegistry::new();
    let base = BrainAssetDef::from_ron(GUARD).unwrap();
    let edits: [fn(&mut BrainAssetDef); 6] = [
        |d| d.version = 3,
        |d| d.machine.as_mut().unwrap().initial = "idle".into(),
        |d| d.machine.as_mut().unwrap().states[1].parent = Some("idle".into()),
        |d| d.machine.as_mut().unwrap().states[0].initial = Some("search".into()),
        |d| d.machine.as_mut().unwrap().states[0].transitions[0].to = "nowhere".into(),
        |d| d.trees.clear(),
    ];
    for edit in edits {
        let mut d = base.clone();
        edit(&mut d);
        assert!(BrainAsset::cook(&d, &reg).is_err());
    }
}

#[test]
fn the_brain_asset_round_trips() {
    let reg = BtTaskRegistry::new();
    let def = BrainAssetDef::from_ron(GUARD).unwrap();
    let again = BrainAssetDef::from_ron(&def.to_ron().unwrap()).unwrap();
    assert_eq!(again, def, "RON");
    let a = BrainAsset::cook(&def, &reg).unwrap();
    let bytes = a.to_bytes();
    let b = BrainAsset::from_bytes(&bytes, &reg).unwrap();
    assert_eq!(b, a, "cooked bytes");
    assert_eq!(
        &bytes[4..8],
        &BRAIN_FORMAT_VERSION.to_le_bytes(),
        "versioned"
    );
    let mut v3 = bytes.clone();
    v3[4] = 3;
    assert!(
        BrainAsset::from_bytes(&v3, &reg).is_err(),
        "another version is refused"
    );
}

#[test]
fn cooked_brains_survive_random_bytes() {
    let reg = BtTaskRegistry::new();
    let civilian = BrainAsset::cook(&BrainAssetDef::from_ron(CIVILIAN).unwrap(), &reg).unwrap();
    let mut rng = Rng::stream(3, StreamId(8));
    let mut loaded = 0;
    for bytes in [guard().to_bytes(), civilian.to_bytes()] {
        for _ in 0..3000 {
            let mut b = bytes.clone();
            for _ in 0..rng.range_u32(1..5) {
                let at = rng.range_u32(0..b.len() as u32) as usize;
                b[at] = rng.range_u32(0..256) as u8;
            }
            if rng.range_u32(0..5) == 0 {
                b.truncate(rng.range_u32(0..b.len() as u32) as usize);
            }
            if let Ok(a) = BrainAsset::from_bytes(&b, &reg) {
                loaded += 1;
                let mut one = One::new(a);
                for _ in 0..10 {
                    one.think();
                }
            }
        }
    }
    for len in 0..200 {
        let b: Vec<u8> = (0..len).map(|_| rng.range_u32(0..256) as u8).collect();
        assert!(BrainAsset::from_bytes(&b, &reg).is_err() || len > 8);
    }
    println!("{loaded} mutated brains still loaded and ran");
}

fn world_with_brains(n: usize, seed: u64) -> (World, Vec<Entity>) {
    let mut w = World::new(WorldDesc::default());
    BehaviorPlugin.install(&mut w);
    w.resource_mut::<BrainClock>().unwrap().seed = seed;
    // A tree that draws from the brain's random stream and records it, so order and seeds show.
    let def = r#"(version: 1, name: "dice", blackboard: [(name: "roll", type: U32)],
        trees: [("t", Task(name: "roll"))])"#;
    struct Roll;
    impl BtTask for Roll {
        fn start(&self, ctx: &mut BrainCtx<'_>, _: &TaskParams) -> BtStatus {
            let k = ctx.bb.layout().key::<u32>("roll").unwrap();
            let v = ctx.rng.range_u32(0..1_000_000);
            ctx.bb.set(k, v);
            BtStatus::Success
        }
    }
    let mut reg = BtTaskRegistry::new();
    reg.register("roll", Roll);
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(def).unwrap(), &reg).unwrap();
    w.insert_resource(reg);
    let id = w
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    let es: Vec<Entity> = (0..n)
        .map(|i| {
            let e = w.spawn();
            let lod = [AiLod::Full, AiLod::Reduced, AiLod::Minimal][i % 3];
            w.insert(e, Brain::new(id).with_lod(lod)).unwrap();
            e
        })
        .collect();
    (w, es)
}

fn rolls(w: &World, es: &[Entity]) -> Vec<Option<u32>> {
    es.iter()
        .map(|e| {
            w.get::<Blackboard>(*e)
                .map(|b| b.get(b.layout().key::<u32>("roll").unwrap()))
        })
        .collect()
}

#[test]
fn same_seed_same_think_order_and_results() {
    let run = |seed| {
        let (mut w, es) = world_with_brains(200, seed);
        w.resource_mut::<BrainScheduler>().unwrap().decide_budget_us = 60.0;
        let mut log = Vec::new();
        for _ in 0..30 {
            w.run_schedule();
            log.push(rolls(&w, &es));
            log.push(
                es.iter()
                    .map(|e| w.get::<Brain>(*e).unwrap().last_think.map(|t| t as u32))
                    .collect(),
            );
        }
        log
    };
    assert_eq!(run(5), run(5));
    assert_ne!(run(5), run(6), "the seed reaches the brains");
}

#[test]
fn a_wake_reaches_a_sleeping_brain_through_the_world() {
    let (mut w, es) = world_with_brains(3, 1);
    let minimal = es[2];
    for _ in 0..20 {
        w.run_schedule();
    }
    let last = w.get::<Brain>(minimal).unwrap().last_think.unwrap();
    w.resource_mut::<BrainScheduler>()
        .unwrap()
        .wake(minimal, WakeReason::Damaged);
    w.run_schedule();
    let now = w.get::<Brain>(minimal).unwrap().last_think.unwrap();
    assert_eq!(now, 20, "woken at once (it last thought at {last})");
}

/// BEH-22: a brain that changes state every think keeps a fixed number of transitions.
#[test]
fn the_transition_log_stays_bounded_over_10000_state_changes() {
    let def = r#"(version: 1, name: "flip", blackboard: [],
        trees: [("t", Task(name: "succeed"))],
        machine: Some((initial: "a", states: [
            (name: "a", tree: Some("t"), transitions: [(to: "b", when: Always)]),
            (name: "b", tree: Some("t"), transitions: [(to: "a", when: Always)]),
        ])))"#;
    let a = BrainAsset::cook(
        &BrainAssetDef::from_ron(def).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap();
    let mut b = One::new(a);
    let mut capacity = 0;
    for i in 0..10_000 {
        b.think();
        b.rt.trace.clear();
        assert!(b.rt.transitions.len() <= MAX_KEPT_TRANSITIONS);
        if i == 100 {
            capacity = b.rt.transitions.capacity();
        }
    }
    assert_eq!(b.rt.transitions.len(), MAX_KEPT_TRANSITIONS);
    assert_eq!(
        b.rt.transitions.capacity(),
        capacity,
        "the log stopped growing"
    );
    // The newest change, this tick's, is the last one kept.
    let last = *b.rt.transitions.last().unwrap();
    assert_eq!(last.0, b.tick - 1);
}

/// The neutral example cooked at format version 1, captured on 6fc9317a (before BEH-11).
const NEUTRAL_V1_HEX: &str = "4542524e010000000d006578616d706c655f677561726403000500616c657274000800736561726368656401040063616c6d00030035000000454254000100040069646c650100050100000000000100010005007469636b73000000000080842e410100000004007761697400006e0000004542540001000600736561726368030000030005020000000000050300010001000200010005007469636b73000000000000000840020003006b6579010100050076616c756500000000000000f03f020000000400776169740100030073657401000100080073656172636865644600000045425400010006007265706f72740100050100010000000100020003006b6579010200050076616c756500000000000000f03f01000100030073657401000200040063616c6d0100000500040063616c6dffffffff010001000200000000060000000000000000040069646c6500000000ffff00000500616c657274ffffffff030001000000000200060000000000000000060073656172636802000100ffff01000400010006007265706f727402000200ffff0000";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_civilian_brain_round_trips_and_version_1_still_loads() {
    let reg = BtTaskRegistry::new();
    let def = BrainAssetDef::from_ron(CIVILIAN).unwrap();
    assert_eq!(def.version, 2);
    assert_eq!(
        BrainAssetDef::from_ron(&def.to_ron().unwrap()).unwrap(),
        def,
        "RON"
    );
    let a = BrainAsset::cook(&def, &reg).unwrap();
    assert_eq!(a.utility.len(), 2);
    assert_eq!(a.utility_set("react"), Some(1));
    let b = BrainAsset::from_bytes(&a.to_bytes(), &reg).unwrap();
    assert_eq!(b, a, "cooked bytes");
    assert_eq!(b.to_bytes(), a.to_bytes());

    // The base commit's version 1 bytes of the neutral example still load, equal today's cook
    // of the same RON, and think the same.
    let v1 = BrainAsset::from_bytes(&unhex(NEUTRAL_V1_HEX), &reg).unwrap();
    assert_eq!(v1, guard(), "version 1 loads as the RON cooks");
    let (mut x, mut y) = (One::new(v1), One::new(guard()));
    for i in 0..50 {
        if i == 10 {
            x.set_bool("alert", true);
            y.set_bool("alert", true);
        }
        assert_eq!(x.think(), y.think(), "think {i}");
        assert_eq!(x.rt.leaf, y.rt.leaf);
        assert_eq!(x.rt.trace, y.rt.trace);
    }

    // Version 1 cannot use utility sets.
    let mut old = def.clone();
    old.version = 1;
    assert!(
        BrainAsset::cook(&old, &reg).is_err(),
        "a version 1 RON using utility is refused"
    );
}
