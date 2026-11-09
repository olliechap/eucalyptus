//! GAME-14: validators read the limits `euc_gameplay_net` publishes in netcode's
//! `ValidationLimits` and each pawn's `NetValidation`, from a real server world, through the real
//! `AntiCheatServer` schedule. The validators here are the test's own, minimal ones; ACHT-02
//! builds the real movement and fire-rate checks on the same fixture.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_anticheat::{
    AntiCheatServer, CaseBook, InspectCtx, MatchId, ServerValidator, Severity, SubjectId,
    ViolationDetail, ViolationEvent, ViolationKind,
};
use euc_ecs::{Entity, Resource, World, WorldDesc};
use euc_gameplay::harness::standard_course;
use euc_gameplay::{
    spawn_player, CharacterMovement, CombatPlugin, ControllerKind, GameplayPlugin, IntentBindings,
    MovementMode, MovementParams, PlayerId, RespawnRules, TagRegistry, TagTable,
};
use euc_gameplay_net::{
    make_networked, mode_code, validation_coverage, GameplayNetPlugin, NetIntent, NetSide,
};
use euc_gameplay_weapons::{WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_input::{ActionMap, InputAction, InputFrameAssembler};
use euc_math::{DVec3, WorldPos};
use euc_netcode::{NetValidation, ServerInputs, ValidationLimits};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, WorldTransform};
use euc_replication::{NetClassDesc, ReplicationRegistry};
use euc_transport::ConnectionId;

const HZ: u32 = 60;
const DT: f64 = 1.0 / 60.0;
/// ACHT-02's slack for a tick of collision resolution.
const SLACK: f32 = 1.05;

const RIFLE: &str = r#"(
    name: "test_rifle",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 10.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 30,
    reload_secs: 1.5,
)"#;

/// Reason codes of the test's validators.
const OVER_ENVELOPE: u16 = 1;
const TOO_SOON: u16 = 2;
const NO_DATA: u16 = 3;

/// What the test's validators found, in order: (tick, kind, severity, code).
type Findings = Arc<Mutex<Vec<(u64, ViolationKind, Severity, u16)>>>;

/// The pawn under watch, and the shots the test says the server fired: (tick, weapon id).
#[derive(Default)]
struct Watched {
    pawn: Option<Entity>,
    shots: Vec<(u64, u32)>,
}

impl Resource for Watched {}

fn subject() -> SubjectId {
    SubjectId::Connection(1)
}

fn report(
    out: &mut Vec<ViolationEvent>,
    findings: &Findings,
    at_tick: u64,
    (kind, severity, code): (ViolationKind, Severity, u16),
    (observed, limit): (f32, f32),
) {
    findings
        .lock()
        .unwrap()
        .push((at_tick, kind, severity, code));
    out.push(ViolationEvent {
        at_tick,
        subject: subject(),
        kind,
        severity,
        detail: ViolationDetail {
            code,
            observed,
            limit,
            suppressed: 0,
        },
    });
}

/// Horizontal speed against the pawn's own envelope for its mode, else the default; with no
/// envelope at all, an `Info` "no data" finding.
struct EnvelopeCheck {
    last: Option<WorldPos>,
    findings: Findings,
}

impl ServerValidator for EnvelopeCheck {
    fn name(&self) -> &'static str {
        "test.envelope"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        let w = ctx.world;
        let Some(pawn) = w.resource::<Watched>().and_then(|r| r.pawn) else {
            return;
        };
        let (Some(at), Some(m)) = (
            w.get::<WorldTransform>(pawn).map(|t| t.position),
            w.get::<CharacterMovement>(pawn),
        ) else {
            return;
        };
        let last = self.last.replace(at);
        let Some(last) = last else {
            return;
        };
        let (dx, dz) = (at.0.x - last.0.x, at.0.z - last.0.z);
        let speed = ((dx * dx + dz * dz).sqrt() * f64::from(ctx.tick_rate)) as f32;
        let mode = mode_code(m.mode);
        let envelope = w
            .get::<NetValidation>(pawn)
            .and_then(|v| v.envelope(mode).copied())
            .or_else(|| {
                w.resource::<ValidationLimits>()
                    .and_then(|l| l.movement(mode).copied())
            });
        match envelope {
            None => report(
                out,
                &self.findings,
                ctx.tick,
                (ViolationKind::Movement, Severity::Info, NO_DATA),
                (speed, 0.0),
            ),
            Some(e) if speed > e.max_horizontal_mps * SLACK => report(
                out,
                &self.findings,
                ctx.tick,
                (ViolationKind::Movement, Severity::Review, OVER_ENVELOPE),
                (speed, e.max_horizontal_mps),
            ),
            Some(_) => {}
        }
    }
}

/// Shots of one weapon closer than its `min_interval_ticks`; with no limits for the weapon, an
/// `Info` "no data" finding.
struct FireCheck {
    seen: usize,
    last: BTreeMap<u32, u64>,
    findings: Findings,
}

impl ServerValidator for FireCheck {
    fn name(&self) -> &'static str {
        "test.fire"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, out: &mut Vec<ViolationEvent>) {
        let w = ctx.world;
        let Some(watched) = w.resource::<Watched>() else {
            return;
        };
        let limits = w.resource::<ValidationLimits>();
        for &(tick, weapon) in &watched.shots[self.seen..] {
            match limits.and_then(|l| l.fire(weapon)) {
                None => report(
                    out,
                    &self.findings,
                    ctx.tick,
                    (ViolationKind::FireRate, Severity::Info, NO_DATA),
                    (weapon as f32, 0.0),
                ),
                Some(f) => {
                    if let Some(prev) = self.last.get(&weapon) {
                        let gap = tick - prev;
                        if gap < u64::from(f.min_interval_ticks) {
                            report(
                                out,
                                &self.findings,
                                ctx.tick,
                                (ViolationKind::FireRate, Severity::Review, TOO_SOON),
                                (gap as f32, f.min_interval_ticks as f32),
                            );
                        }
                    }
                }
            }
            self.last.insert(weapon, tick);
        }
        self.seen = watched.shots.len();
    }
}

/// Checks that the tick the host passed is netcode's `ServerInputs::tick`, which is what every
/// `NetValidation` tick counts in (ACHT-02, C1).
struct TickProbe;

impl ServerValidator for TickProbe {
    fn name(&self) -> &'static str {
        "test.tick_probe"
    }

    fn cadence_ticks(&self) -> u32 {
        1
    }

    fn inspect(&mut self, ctx: &InspectCtx<'_>, _: &mut Vec<ViolationEvent>) {
        let inputs = ctx.world.resource::<ServerInputs>().map(|i| i.tick);
        assert_eq!(inputs, Some(ctx.tick), "the host passed another tick");
    }
}

fn intent() -> NetIntent {
    let map = ActionMap::new(&[
        InputAction::button("move_forward"),
        InputAction::button("fire"),
    ]);
    NetIntent {
        layout: InputFrameAssembler::from_map(&map, 8).unwrap(),
        bindings: IntentBindings::default(),
        slots: Vec::new(),
    }
}

fn tags() -> TagRegistry {
    TagRegistry::from_table(&TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    })
    .unwrap()
}

/// A server world as a game builds it: physics, gameplay, the server's net layer, a weapon
/// library and one networked pawn.
struct Server {
    world: World,
    ac: AntiCheatServer,
    tick: u64,
    pawn: Entity,
    start: WorldPos,
    findings: Findings,
}

impl Server {
    fn new() -> Self {
        Self::new_at(0)
    }

    /// A server whose first simulated tick is `start`, as when the limits filler is installed
    /// into a match already running (ACHT-02, C1).
    fn new_at(start: u64) -> Self {
        let mut world = World::new(WorldDesc::default());
        // Netcode's tick for the tick being simulated; the host passes the same to anti-cheat.
        world.insert_resource(ServerInputs::default());
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            tick_hz: HZ,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .unwrap();
        let (course, layout) = standard_course(&MovementParams::default());
        GameplayPlugin {
            respawn: RespawnRules {
                kill_height: layout.kill_height,
            },
        }
        .install(&mut world)
        .unwrap();
        course.spawn(&mut world);
        GameplayNetPlugin::new(NetSide::Server, intent(), MovementParams::default())
            .install(&mut world);
        world.insert_resource(tags());
        CombatPlugin.install(&mut world);
        WeaponsPlugin.install(&mut world);
        world
            .resource_mut::<WeaponLibrary>()
            .unwrap()
            .add(WeaponDef::from_ron(RIFLE).unwrap(), &tags())
            .unwrap();
        let mut b = ReplicationRegistry::builder();
        GameplayNetPlugin::register_replication(&mut b).unwrap();
        b.register_class(NetClassDesc::new("pawn", 150.0)).unwrap();
        let reg = b.finish(&mut world).unwrap();
        let (_, pawn) = spawn_player(
            &mut world,
            PlayerId(1),
            ControllerKind::Bot,
            MovementParams::default(),
            layout.ladder.offset(euc_math::Vec3::new(0.0, 0.0, 6.0)),
            0.0,
        )
        .unwrap();
        make_networked(&mut world, pawn, reg.class("pawn").unwrap()).unwrap();
        world.insert_resource(Watched {
            pawn: Some(pawn),
            shots: Vec::new(),
        });
        let findings = Findings::default();
        let mut ac = AntiCheatServer::new(MatchId(14), HZ, 1.0, CaseBook::default());
        ac.register_validator(Box::new(EnvelopeCheck {
            last: None,
            findings: Arc::clone(&findings),
        }));
        ac.register_validator(Box::new(FireCheck {
            seen: 0,
            last: BTreeMap::new(),
            findings: Arc::clone(&findings),
        }));
        ac.register_validator(Box::new(TickProbe));
        let mut server = Self {
            world,
            ac,
            tick: start,
            pawn,
            start: WorldPos(DVec3::new(0.0, 0.0, 0.0)),
            findings,
        };
        // Settle on the ground, then remember where.
        for _ in 0..30 {
            server.tick += 1;
            server.set_inputs_tick();
            server.world.run_schedule();
        }
        server.tick -= 30;
        server.start = server.world.get::<WorldTransform>(pawn).unwrap().position;
        server
    }

    /// One server tick: the world schedule, then the test moves the pawn along +X at `speed`
    /// (metres a second, cumulative from the start) sprinting, then anti-cheat's tick.
    fn step(&mut self, speed: f32) {
        self.tick += 1;
        self.set_inputs_tick();
        self.world.run_schedule();
        let x = self.start.0.x + f64::from(speed) * DT * self.tick as f64;
        let mut at = self.start;
        at.0.x = x;
        let _ = self.world.insert(self.pawn, WorldTransform::at(at));
        if let Some(m) = self.world.get_mut::<CharacterMovement>(self.pawn) {
            m.mode = MovementMode::Sprinting;
        }
        self.ac.tick(&self.world, self.tick, &[ConnectionId(1)]);
        self.ac.take_events();
    }

    /// Steps `n` ticks at `speed`, keeping the motion continuous from the last position.
    fn run(&mut self, n: u64, speed: f32) {
        for _ in 0..n {
            let last = self
                .world
                .get::<WorldTransform>(self.pawn)
                .unwrap()
                .position;
            self.start = last;
            self.start.0.x -= f64::from(speed) * DT * self.tick as f64;
            self.step(speed);
        }
    }

    fn set_inputs_tick(&mut self) {
        self.world.resource_mut::<ServerInputs>().unwrap().tick = self.tick;
    }

    fn set_params(&mut self, p: MovementParams) {
        self.world.insert(self.pawn, p).unwrap();
    }

    fn shoot(&mut self, weapon: u32) {
        let tick = self.tick;
        self.world
            .resource_mut::<Watched>()
            .unwrap()
            .shots
            .push((tick, weapon));
    }

    /// Findings since `from` of `kind` and `severity`.
    fn found(&self, from: usize, kind: ViolationKind, severity: Severity) -> usize {
        self.findings.lock().unwrap()[from..]
            .iter()
            .filter(|f| f.1 == kind && f.2 == severity)
            .count()
    }

    fn mark(&self) -> usize {
        self.findings.lock().unwrap().len()
    }
}

#[test]
fn movement_is_checked_against_the_pawns_own_envelope() {
    let mut s = Server::new();
    let base = MovementParams::default();
    let sprint = base.sprint_speed;
    // Clean at 95% of sprint.
    let m = s.mark();
    s.run(30, sprint * 0.95);
    assert_eq!(s.found(m, ViolationKind::Movement, Severity::Review), 0);
    // A speed hack at 1.5 times the envelope is caught.
    let m = s.mark();
    s.run(5, sprint * 1.5);
    assert!(s.found(m, ViolationKind::Movement, Severity::Review) >= 4);
    s.run(1, 0.0);
    // A buffed pawn at its buffed sprint speed is clean.
    let mut buffed = base.clone();
    buffed.sprint_speed *= 1.5;
    s.set_params(buffed.clone());
    let m = s.mark();
    s.run(30, buffed.sprint_speed * 0.95);
    assert_eq!(s.found(m, ViolationKind::Movement, Severity::Review), 0);
    // The buff ends; the pawn slows over its stop time and is clean.
    s.set_params(base.clone());
    let m = s.mark();
    s.run(4, buffed.sprint_speed * 0.95);
    s.run(2, sprint * 0.95);
    assert_eq!(s.found(m, ViolationKind::Movement, Severity::Review), 0);
    // Once the hold has passed, 1.5 times the base envelope is caught again.
    let m = s.mark();
    s.run(5, sprint * 1.5);
    assert!(s.found(m, ViolationKind::Movement, Severity::Review) >= 4);
    assert_eq!(s.found(0, ViolationKind::Movement, Severity::Info), 0);
}

#[test]
fn fire_rate_is_checked_against_the_weapons_limits() {
    let mut s = Server::new();
    assert!(validation_coverage(&mut s.world).is_ok());
    // 600 rpm at 60 Hz: 6 ticks apart is clean.
    let m = s.mark();
    for _ in 0..5 {
        s.shoot(0);
        s.run(6, 0.0);
    }
    assert_eq!(s.found(m, ViolationKind::FireRate, Severity::Review), 0);
    // Rapid fire, 2 ticks apart, is caught.
    let m = s.mark();
    for _ in 0..3 {
        s.shoot(0);
        s.run(2, 0.0);
    }
    assert!(s.found(m, ViolationKind::FireRate, Severity::Review) >= 2);
    // A weapon with no limits is reported, never flagged.
    let missing = s
        .world
        .resource::<ValidationLimits>()
        .unwrap()
        .check_coverage(&[], &[9])
        .unwrap_err();
    assert_eq!(missing.weapons, vec![9]);
    let m = s.mark();
    for _ in 0..3 {
        s.shoot(9);
        s.run(1, 0.0);
    }
    assert_eq!(s.found(m, ViolationKind::FireRate, Severity::Review), 0);
    assert_eq!(s.found(m, ViolationKind::FireRate, Severity::Info), 3);
}

#[test]
fn a_hold_counts_server_ticks_after_a_late_install_and_a_skipped_run() {
    // Installed into a match at server tick 5,000.
    let mut s = Server::new_at(5_000);
    let v = s.world.get::<NetValidation>(s.pawn).unwrap();
    assert!(v.changed_tick() > 5_000, "{}", v.changed_tick());
    let base = MovementParams::default();
    let hold = (f64::from(base.stop_time) * f64::from(HZ)).ceil() as u64 + 1;
    let mut buffed = base.clone();
    buffed.sprint_speed *= 1.5;
    s.set_params(buffed);
    s.run(5, 0.0);
    // The buff ends at server tick `t0`.
    s.set_params(base);
    s.run(1, 0.0);
    let t0 = s.tick;
    let v = s.world.get::<NetValidation>(s.pawn).unwrap().clone();
    assert_eq!(v.changed_tick(), t0);
    assert!(v.holding(t0));
    // Two server ticks pass with no run of the filler (a skipped run), then it runs again: the
    // hold still ends `hold` server ticks after `t0`, not `hold` runs.
    s.tick += 2;
    for _ in 0..hold + 2 {
        s.run(1, 0.0);
        let v = s.world.get::<NetValidation>(s.pawn).unwrap();
        assert_eq!(v.holding(s.tick), s.tick < t0 + hold, "at tick {}", s.tick);
    }
}
