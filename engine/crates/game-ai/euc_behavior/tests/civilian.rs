//! The civilian library (BEH-11): the six tasks, `CallPolice`, and the spec's civilian plaza
//! test: 1,000 civilians in the P5 mix, a gunshot at the centre, everyone within 60 m fleeing or
//! cowering within 0.5 s, nobody moving toward the shot, and the same at any worker count.

use std::collections::BTreeMap;

use euc_behavior::*;
use euc_ecs::{Entity, ScheduleLabel, SystemDesc, World, WorldDesc};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, WorldTransform};

const CIVILIAN: &str = include_str!("../examples/civilian.brain.ron");

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn ent(n: u64) -> Entity {
    Entity::from_bits((1 << 32) | n).unwrap()
}

fn flat(a: WorldPos, b: WorldPos) -> f64 {
    let (dx, dz) = (a.0.x - b.0.x, a.0.z - b.0.z);
    (dx * dx + dz * dz).sqrt()
}

fn record(target: Entity, at: WorldPos) -> TargetMemory {
    TargetMemory {
        target,
        last_pos: at,
        last_vel: Vec3::ZERO,
        last_seen_tick: 0,
        last_checked_tick: 0,
        confidence: 1.0,
        meter: 1.0,
        awareness: Awareness::Alerted,
        sense: SenseKind::Hearing,
        visible: false,
        aim_point: at,
    }
}

// ------------------------------------------------------------------------------- task units

/// One task, driven by hand: the parts a `BrainCtx` borrows, kept between calls.
struct Bench {
    reg: BtTaskRegistry,
    task: u16,
    params: TaskParams,
    bb: Blackboard,
    actions: BrainActions,
    rng: Rng,
    perception: Option<PerceptionMemory>,
    outcomes: Vec<ActionResult>,
    pos: Option<WorldPos>,
    tick: u64,
    scratch: u64,
}

impl Bench {
    fn new(task: &str, params: &[(&str, Param)], seed: u64) -> Self {
        let reg = BtTaskRegistry::new();
        let layout = std::sync::Arc::new(
            BbLayout::cook(&[BbKeyDef {
                name: "home".into(),
                ty: BbType::Pos,
            }])
            .unwrap(),
        );
        Self {
            task: reg.index(task).unwrap(),
            reg,
            params: TaskParams(
                params
                    .iter()
                    .map(|(k, v)| ((*k).into(), v.clone()))
                    .collect(),
            ),
            bb: Blackboard::new(layout),
            actions: BrainActions::default(),
            rng: Rng::stream(seed, StreamId(1)),
            perception: None,
            outcomes: Vec::new(),
            pos: None,
            tick: 0,
            scratch: 0,
        }
    }

    fn call(
        &mut self,
        f: impl FnOnce(&dyn BtTask, &mut BrainCtx<'_>, &TaskParams) -> BtStatus,
    ) -> BtStatus {
        let task = self.reg.get(self.task).unwrap().clone();
        let mut ctx = BrainCtx {
            entity: ent(1),
            tick: self.tick,
            bb: &mut self.bb,
            squad_bb: None,
            actions: &mut self.actions,
            perception: self.perception.as_ref(),
            outcomes: &self.outcomes,
            rng: &mut self.rng,
            pos: self.pos,
            tier: None,
            scratch: self.scratch,
        };
        let s = f(task.as_ref(), &mut ctx, &self.params);
        self.scratch = ctx.scratch;
        self.tick += 1;
        s
    }

    fn start(&mut self) -> BtStatus {
        self.scratch = 0;
        self.call(|t, c, p| t.start(c, p))
    }

    fn tick(&mut self) -> BtStatus {
        self.call(|t, c, p| t.tick(c, p))
    }

    fn abort(&mut self) {
        self.call(|t, c, p| {
            t.abort(c, p);
            BtStatus::Success
        });
    }
}

#[test]
fn wander_stays_in_its_radius() {
    let home = wp(10.0, 0.0, -4.0);
    let goals = |seed: u64| {
        (0..1000)
            .map(|i| {
                let mut b = Bench::new(
                    "wander",
                    &[
                        ("home", Param::Key(0)),
                        ("radius_m", Param::Num(12.0)),
                        ("arrive_m", Param::Num(1.0)),
                    ],
                    seed * 10_000 + i,
                );
                b.bb.set_dyn(0, BbDyn::Pos(home)).unwrap();
                assert_eq!(b.start(), BtStatus::Running);
                assert!(!b.actions.sprint);
                b.actions.move_to.unwrap()
            })
            .collect::<Vec<_>>()
    };
    let a = goals(1);
    assert_eq!(a, goals(1), "the same per seed");
    assert_ne!(a, goals(2));
    let far = a.iter().filter(|g| flat(**g, home) > 0.7 * 12.0).count();
    assert!(a.iter().all(|g| flat(*g, home) <= 12.0 + 1e-4));
    assert!(far >= 250, "{far} of 1,000 past 0.7 × radius");
    // It follows the outcomes: Reached succeeds, Blocked fails.
    let mut b = Bench::new("wander", &[("home", Param::Key(0))], 3);
    b.bb.set_dyn(0, BbDyn::Pos(home)).unwrap();
    b.start();
    let goal = b.actions.move_to;
    assert_eq!(b.tick(), BtStatus::Running);
    assert_eq!(b.actions.move_to, goal, "the goal is kept");
    b.outcomes = vec![ActionResult::Reached];
    assert_eq!(b.tick(), BtStatus::Success);
    b.start();
    b.outcomes = vec![ActionResult::Blocked];
    assert_eq!(b.tick(), BtStatus::Failure);
}

#[test]
fn flee_runs_directly_away() {
    let shot = wp(0.0, 1.5, 0.0);
    let params = [
        ("distance_m", Param::Num(25.0)),
        ("safe_m", Param::Num(70.0)),
    ];
    let mut b = Bench::new("flee", &params, 1);
    b.perception = Some(PerceptionMemory {
        records: vec![record(ent(9), shot)],
    });
    b.pos = Some(wp(10.0, 1.6, 5.0));
    assert_eq!(b.start(), BtStatus::Running);
    assert!(b.actions.sprint);
    let goal = b.actions.move_to.unwrap();
    let (gx, gz) = (goal.0.x - 10.0, goal.0.z - 5.0);
    let len = (gx * gx + gz * gz).sqrt();
    assert!((len - 25.0).abs() < 1e-5);
    let away = (10.0 / 125f64.sqrt(), 5.0 / 125f64.sqrt());
    assert!((gx / len - away.0).abs() < 1e-5 && (gz / len - away.1).abs() < 1e-5);
    // Safe at 70 m.
    b.pos = Some(wp(70.0, 1.6, 0.0));
    assert_eq!(b.tick(), BtStatus::Success);
    assert_eq!(b.actions.move_to, None);
    assert!(!b.actions.sprint);
    // On the point itself: a drawn direction, still `distance_m` away.
    b.pos = Some(wp(0.0, 1.6, 0.0));
    assert_eq!(b.start(), BtStatus::Running);
    let g = b.actions.move_to.unwrap();
    assert!((flat(g, wp(0.0, 0.0, 0.0)) - 25.0).abs() < 1e-4);
    // No position fails; no record succeeds.
    b.pos = None;
    assert_eq!(b.start(), BtStatus::Failure);
    b.perception = None;
    assert_eq!(b.start(), BtStatus::Success);
}

#[test]
fn cower_crouches_and_clears_on_abort() {
    let mut b = Bench::new("cower", &[("ticks", Param::Num(5.0))], 1);
    b.perception = Some(PerceptionMemory {
        records: vec![record(ent(9), wp(3.0, 1.5, 0.0))],
    });
    b.actions.move_to = Some(wp(1.0, 0.0, 0.0));
    assert_eq!(b.start(), BtStatus::Running);
    assert!(b.actions.crouch);
    assert_eq!(b.actions.move_to, None);
    assert_eq!(b.actions.look_at, Some(wp(3.0, 1.5, 0.0)));
    b.abort();
    assert!(!b.actions.crouch);
    assert_eq!(b.actions.look_at, None);
    // Run out: succeeds after its ticks and stands up.
    b.start();
    let mut n = 0;
    while b.tick() == BtStatus::Running {
        n += 1;
    }
    assert_eq!(n, 4);
    assert!(!b.actions.crouch);
}

#[test]
fn notice_looks_at_the_last_known_point() {
    let mut b = Bench::new("notice", &[("ticks", Param::Num(10.0))], 1);
    assert_eq!(b.start(), BtStatus::Success, "no record");
    b.perception = Some(PerceptionMemory {
        records: vec![record(ent(9), wp(-4.0, 1.5, 2.0))],
    });
    b.actions.move_to = Some(wp(1.0, 0.0, 0.0));
    assert_eq!(b.start(), BtStatus::Running);
    assert_eq!(b.actions.look_at, Some(wp(-4.0, 1.5, 2.0)));
    assert_eq!(b.actions.move_to, None, "it stands");
    let mut n = 1;
    while b.tick() == BtStatus::Running {
        n += 1;
    }
    assert_eq!(n, 10);
    assert_eq!(b.actions.look_at, None);
}

#[test]
fn idle_waits_within_its_bounds() {
    let (lo, hi) = (60u64, 240u64);
    let mut drawn = Vec::new();
    for i in 0..500 {
        let mut b = Bench::new(
            "idle",
            &[
                ("min_ticks", Param::Num(lo as f64)),
                ("max_ticks", Param::Num(hi as f64)),
            ],
            i,
        );
        b.actions.move_to = Some(wp(1.0, 0.0, 0.0));
        b.actions.crouch = true;
        assert_eq!(b.start(), BtStatus::Running);
        assert_eq!(
            (b.actions.move_to, b.actions.crouch, b.actions.sprint),
            (None, false, false)
        );
        let mut n = 1;
        while b.tick() == BtStatus::Running {
            n += 1;
        }
        drawn.push(n);
    }
    assert!(drawn.iter().all(|n| (lo..=hi).contains(n)), "{drawn:?}");
    let third = (hi - lo) / 3;
    assert!(drawn.iter().any(|n| *n < lo + third));
    assert!(drawn.iter().any(|n| *n > hi - third));
}

const CALLER: &str = r#"(
    version: 2,
    name: "caller",
    trees: [("t", Sequence([
        Task(name: "call_police"),
        Task(name: "wait", params: {"ticks": Num(1000000)}),
    ]))],
)"#;

#[test]
fn call_police_sends_one_event() {
    for lod in [AiLod::Full, AiLod::Minimal] {
        let mut w = World::new(WorldDesc::default());
        BehaviorPlugin.install(&mut w);
        let asset = BrainAsset::cook(
            &BrainAssetDef::from_ron(CALLER).unwrap(),
            &BtTaskRegistry::new(),
        )
        .unwrap();
        let id = w
            .resource_mut::<BrainLibrary>()
            .unwrap()
            .add(asset)
            .unwrap();
        let shooter = w.spawn();
        let caller = w.spawn();
        w.insert(caller, Brain::new(id).with_lod(lod)).unwrap();
        w.insert(caller, WorldTransform::at(wp(30.0, 0.0, 40.0)))
            .unwrap();
        w.insert(
            caller,
            PerceptionMemory {
                records: vec![record(shooter, wp(0.0, 1.5, 0.0))],
            },
        )
        .unwrap();
        let mut calls = Vec::new();
        for _ in 0..60 {
            w.run_schedule();
            calls.extend(w.read_events::<CallPolice>());
        }
        assert_eq!(calls.len(), 1, "{lod:?}: {calls:?}");
        let c = calls[0];
        assert_eq!(c.caller, caller);
        assert_eq!(c.at, wp(30.0, 0.0, 40.0));
        assert_eq!(c.suspect, Some(shooter));
        assert_eq!(c.seen_at, Some(wp(0.0, 1.5, 0.0)));
    }
}

// ----------------------------------------------------------------------------------- the plaza

struct Plaza {
    w: World,
    asset: std::sync::Arc<BrainAsset>,
    shooter: Entity,
    civilians: Vec<Entity>,
    calls: Vec<CallPolice>,
}

const SHOT: WorldPos = WorldPos(DVec3 {
    x: 0.0,
    y: 1.5,
    z: 0.0,
});

/// The P5 mix by distance: (count, r0, r1, lod) rings.
fn rings(full: usize, reduced: usize, minimal: usize) -> [(usize, f64, f64, AiLod); 3] {
    [
        (full, 2.0, 50.0, AiLod::Full),
        (reduced, 50.0, 150.0, AiLod::Reduced),
        (minimal, 150.0, 400.0, AiLod::Minimal),
    ]
}

/// The test's stand-in for gameplay's controller: a crouching civilian stays put; otherwise it
/// walks flat toward `move_to` (4.0 m/s sprinting, 1.4 m/s walking), stops within `arrive_m` and
/// reports `Reached` once per goal.
fn install_walker(w: &mut World) {
    let mut reached: BTreeMap<u64, [u64; 3]> = BTreeMap::new();
    w.add_system_with(
        SystemDesc {
            name: "test.walk",
            reads: &[AI_ACCESS],
            writes: &[euc_physics::PHYSICS_ACCESS],
        },
        move |w: &mut World| {
            let movers: Vec<(Entity, BrainActions, WorldPos)> = w
                .query::<Entity>()
                .iter(w)
                .filter_map(|e| {
                    Some((
                        e,
                        *w.get::<BrainActions>(e)?,
                        w.get::<WorldTransform>(e)?.position,
                    ))
                })
                .collect();
            for (e, a, at) in movers {
                let Some(goal) = a.move_to else {
                    continue;
                };
                if a.crouch {
                    continue;
                }
                let key = [goal.0.x.to_bits(), goal.0.y.to_bits(), goal.0.z.to_bits()];
                let d = flat(at, goal);
                if d <= f64::from(a.arrive_m) {
                    if reached.insert(e.to_bits(), key) != Some(key) {
                        w.send_event(ActionOutcome {
                            entity: e,
                            result: ActionResult::Reached,
                        });
                    }
                    continue;
                }
                let speed = if a.sprint { 4.0 } else { 1.4 };
                let step = (speed / 60.0f64).min(d);
                let (dx, dz) = (
                    (goal.0.x - at.0.x) / d * step,
                    (goal.0.z - at.0.z) / d * step,
                );
                let to = wp(at.0.x + dx, at.0.y, at.0.z + dz);
                let _ = w.insert(e, WorldTransform::at(to));
            }
        },
    );
    w.chain(ScheduleLabel::Tick, &[DECIDE, "test.walk"]);
}

fn plaza(full: usize, reduced: usize, minimal: usize, jobs: Option<usize>, seed: u64) -> Plaza {
    let mut w = World::new(WorldDesc::default());
    if let Some(workers) = jobs {
        w.insert_resource(euc_physics::SimJobs::new(workers));
    }
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    if jobs.is_none() {
        w.remove_resource::<euc_physics::SimJobs>();
    }
    BehaviorPlugin.install(&mut w);
    w.insert_resource(BrainClock { tick: 0, seed });
    install_walker(&mut w);
    let asset = BrainAsset::cook(
        &BrainAssetDef::from_ron(CIVILIAN).unwrap(),
        &BtTaskRegistry::new(),
    )
    .unwrap();
    let layout = asset.layout.clone();
    let id = w
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    let asset = w
        .resource::<BrainLibrary>()
        .unwrap()
        .get(id)
        .unwrap()
        .clone();
    let shooter = w.spawn();
    w.insert(shooter, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        shooter,
        Perceivable {
            faction: FactionId(1),
            visibility: 0.0,
            ..Perceivable::default()
        },
    )
    .unwrap();
    let home = layout.index("home").unwrap();
    let mut civilians = Vec::new();
    for (n, r0, r1, lod) in rings(full, reduced, minimal) {
        for k in 0..n {
            let r = (r0 * r0 + (r1 * r1 - r0 * r0) * (k as f64 + 0.5) / n as f64).sqrt();
            let a = k as f64 * 2.399963;
            let at = wp(r * a.cos(), 0.0, r * a.sin());
            let c = w.spawn();
            w.insert(c, WorldTransform::at(at)).unwrap();
            w.insert(
                c,
                Perception {
                    faction: FactionId(2),
                    memory_s: 30.0,
                    ..Perception::default()
                },
            )
            .unwrap();
            w.insert(c, Brain::new(id).with_lod(lod)).unwrap();
            let mut bb = Blackboard::new(layout.clone());
            bb.set_dyn(home, BbDyn::Pos(at)).unwrap();
            w.insert(c, bb).unwrap();
            w.insert(c, BrainActions::default()).unwrap();
            civilians.push(c);
        }
    }
    Plaza {
        w,
        asset,
        shooter,
        civilians,
        calls: Vec::new(),
    }
}

impl Plaza {
    fn shoot(&mut self) {
        self.w.send_event(Stimulus {
            kind: StimulusKind::Gunshot,
            pos: SHOT,
            radius_m: 80.0,
            instigator: Some(self.shooter),
            target: None,
        });
    }

    fn step(&mut self) {
        self.w.run_schedule();
        self.calls.extend(self.w.read_events::<CallPolice>());
    }

    fn pos(&self, c: Entity) -> WorldPos {
        self.w.get::<WorldTransform>(c).unwrap().position
    }

    fn actions(&self, c: Entity) -> BrainActions {
        self.w.get::<BrainActions>(c).copied().unwrap_or_default()
    }

    fn state(&self, c: Entity) -> Option<&str> {
        let rt = self.w.get::<BrainRuntime>(c)?;
        let m = self.asset.machine.as_ref()?;
        Some(&m.states[usize::from(rt.leaf?)].name)
    }

    fn current(&self, c: Entity, set: usize) -> Option<u8> {
        self.w.get::<BrainRuntime>(c)?.utility.get(set)?.current
    }

    fn heard(&self, c: Entity) -> bool {
        self.w
            .get::<PerceptionMemory>(c)
            .is_some_and(|m| m.last_known(self.shooter).is_some())
    }

    fn reacting(&self, c: Entity) -> bool {
        let a = self.actions(c);
        self.state(c) == Some("panic") && ((a.sprint && a.move_to.is_some()) || a.crouch)
    }

    /// FNV-1a 64 over every civilian in entity order: its bits, leaf, each set's current, every
    /// `BrainActions` field and its position.
    fn hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |v: u64| {
            for b in v.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        let p = |eat: &mut dyn FnMut(u64), at: Option<WorldPos>| match at {
            Some(at) => {
                eat(1);
                eat(at.0.x.to_bits());
                eat(at.0.y.to_bits());
                eat(at.0.z.to_bits());
            }
            None => eat(0),
        };
        for &c in &self.civilians {
            eat(c.to_bits());
            let rt = self.w.get::<BrainRuntime>(c);
            eat(rt.and_then(|r| r.leaf).map_or(u64::MAX, u64::from));
            for s in 0..2 {
                eat(self.current(c, s).map_or(u64::MAX, u64::from));
            }
            let a = self.actions(c);
            p(&mut eat, a.move_to);
            eat(u64::from(a.arrive_m.to_bits()));
            p(&mut eat, a.look_at);
            for f in [
                a.fire,
                a.aim,
                a.reload,
                a.use_,
                a.crouch,
                a.sprint,
                a.jump,
                a.call_police,
            ] {
                eat(u64::from(f));
            }
            eat(u64::from(a.recoil_comp.to_bits()));
            p(&mut eat, Some(self.pos(c)));
        }
        h
    }
}

#[test]
#[allow(clippy::disallowed_methods)]
fn civilian_plaza_gunshot() {
    let started = std::time::Instant::now();
    let mut p = plaza(200, 350, 450, None, 11);
    assert_eq!(p.civilians.len(), 1000);
    let mut worst_spent = 0.0f32;
    let check_budget = |p: &Plaza, worst: &mut f32| {
        let s = p.w.resource::<BrainScheduler>().unwrap().stats;
        assert_eq!(s.deferred, 0, "tick {}: deferred brains", s.tick);
        assert!(s.spent_us <= 1000.0, "tick {}: {} µs", s.tick, s.spent_us);
        *worst = worst.max(s.spent_us);
    };
    // Before the shot.
    for _ in 0..120 {
        p.step();
        check_budget(&p, &mut worst_spent);
        for &c in &p.civilians {
            assert_ne!(p.state(c), Some("panic"));
        }
    }
    assert!(p.calls.is_empty());
    let n = p.civilians.len();
    let moved = p
        .civilians
        .iter()
        .filter(|c| {
            let home = p.w.get::<Blackboard>(**c).unwrap();
            let BbDyn::Pos(h) = home.get_dyn(0).unwrap() else {
                unreachable!()
            };
            flat(p.pos(**c), h) >= 1.0
        })
        .count();
    let current = |o: u8| {
        p.civilians
            .iter()
            .filter(|c| p.current(**c, 0) == Some(o))
            .count()
    };
    let (idle, wander) = (current(0), current(1));
    assert!(
        moved * 10 >= n * 3,
        "{moved} of {n} 1 m from home at tick 119"
    );
    assert!(
        idle * 10 >= n && wander * 10 >= n,
        "idle {idle}, wander {wander}"
    );

    // The shot, before tick 120's run.
    let near: Vec<Entity> = p
        .civilians
        .iter()
        .copied()
        .filter(|c| flat(p.pos(*c), SHOT) <= 60.0)
        .collect();
    // Distances at tick 120: the shot is sent before that tick's run and heard on the next
    // (events are read the run after they are sent), so a walker may still step during it.
    let mut start_d: BTreeMap<u64, f64> = BTreeMap::new();
    p.shoot();
    let mut reacted: BTreeMap<u64, u64> = BTreeMap::new();
    let mut heard: Vec<Entity> = Vec::new();
    let (mut fled, mut cowered) = (Vec::new(), Vec::new());
    for tick in 120..1020u64 {
        p.step();
        check_budget(&p, &mut worst_spent);
        if tick == 120 {
            start_d = p
                .civilians
                .iter()
                .map(|c| (c.to_bits(), flat(p.pos(*c), SHOT)))
                .collect();
        }
        for &c in &p.civilians {
            if !heard.contains(&c) && p.heard(c) {
                heard.push(c);
            }
        }
        for &c in &heard {
            let a = p.actions(c);
            if p.reacting(c) {
                reacted.entry(c.to_bits()).or_insert(tick);
            }
            if p.state(c) == Some("panic") {
                if a.sprint && a.move_to.is_some() && !fled.contains(&c) {
                    fled.push(c);
                }
                if a.crouch && !cowered.contains(&c) {
                    cowered.push(c);
                }
                let at = p.pos(c);
                if let Some(g) = a.move_to {
                    let dot = (g.0.x - at.0.x) * (SHOT.0.x - at.0.x)
                        + (g.0.z - at.0.z) * (SHOT.0.z - at.0.z);
                    assert!(dot <= 0.0, "tick {tick}: {c:?} moves toward the shot");
                }
                assert!(
                    flat(at, SHOT) >= start_d[&c.to_bits()] - 0.01,
                    "tick {tick}: {c:?} came closer to the shot"
                );
            } else {
                assert!(
                    !reacted.contains_key(&c.to_bits()),
                    "tick {tick}: {c:?} left panic"
                );
            }
        }
    }
    // Tick 1,019's events arrive on the next run.
    p.step();
    // Reaction: everyone within 60 m by the end of tick 149.
    let mut ticks: Vec<u64> = Vec::new();
    for c in &near {
        let t = reacted.get(&c.to_bits()).copied();
        assert!(
            t.is_some_and(|t| t <= 149),
            "{c:?} at {:.1} m reacted at {t:?}",
            start_d[&c.to_bits()]
        );
        ticks.push(t.unwrap() - 120);
    }
    ticks.sort_unstable();
    assert!(!cowered.is_empty(), "nobody cowered");
    assert!(fled.len() >= 150, "{} fled", fled.len());
    // Calls.
    let mut callers: Vec<u64> = p.calls.iter().map(|c| c.caller.to_bits()).collect();
    callers.sort_unstable();
    callers.dedup();
    assert_eq!(callers.len(), p.calls.len(), "a caller called twice");
    assert!(p.calls.len() >= 40, "{} calls", p.calls.len());
    for c in &p.calls {
        assert_eq!(c.suspect, Some(p.shooter));
        assert!(c.seen_at.is_some_and(|s| s.distance(SHOT) <= 0.01));
        assert!(flat(c.at, SHOT) >= 70.0 - 1e-3, "{c:?}");
    }
    println!(
        "civilian plaza: {} within 60 m reacted in worst {} ticks, median {}; {} heard, {} fled, {} cowered, {} called; worst decide estimate {worst_spent} µs; {:.1} s",
        near.len(),
        ticks.last().unwrap(),
        ticks[ticks.len() / 2],
        heard.len(),
        fled.len(),
        cowered.len(),
        p.calls.len(),
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn civilian_plaza_is_deterministic_across_worker_counts() {
    let run = |jobs: Option<usize>, seed: u64| {
        let mut p = plaza(50, 90, 116, jobs, seed);
        let mut hashes = Vec::with_capacity(420);
        for tick in 0..420 {
            if tick == 60 {
                p.shoot();
            }
            p.step();
            hashes.push(p.hash());
        }
        let panicked = p
            .civilians
            .iter()
            .filter(|c| p.state(**c) == Some("panic"))
            .count();
        (hashes, p.calls, panicked)
    };
    let base = run(None, 11);
    assert!(base.2 >= 20, "{} in panic", base.2);
    assert!(!base.1.is_empty(), "no calls");
    for jobs in [Some(0), Some(4), Some(14)] {
        let other = run(jobs, 11);
        assert_eq!(other.0, base.0, "{jobs:?} workers: per-tick hashes");
        assert_eq!(other.1, base.1, "{jobs:?} workers: calls");
    }
    let seeded = run(None, 12);
    assert_ne!(seeded.0.last(), base.0.last(), "seed 12 differs");
}
