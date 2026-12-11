//! The aim-assist audit (ACHT-18): an honest pad client's sampled frames agree with the server's
//! recomputation; assist on mouse frames, past the bound, at a tier above the mode's, or that
//! differs from the recomputation is reported with its code, `ASSIST_DIFFERS` only as `Info`
//! unless a game opts in; the sample cannot be predicted by a client counting its frames; and
//! the sampled check keeps to its per-tick cap, sheds every connection alike and keeps to the
//! tick's budget.
//!
//! ACHT-21: the player's declared tier and gyro toggle are what the auditor recomputes at, so a
//! client hopping tiers between frames is caught where it was accepted before; a declared change
//! mid-life is counted; declarations are rate-limited on both ends; and the frame's target
//! matches by net id when the server orders its targets differently from the client.

use std::sync::Arc;

use euc_anticheat::{
    assist_codes, tier_code, AimAssistAuditor, AimAssistDeclaration, AssistAuditConfig,
    AssistDeclarer, InspectCtx, SampleKey, ServerAimTargets, ServerValidator, Severity, SubjectId,
    ViolationEvent,
};
use euc_ecs::{World, WorldDesc};
use euc_input::{
    AimAssist, AimAssistRunner, AimAssistSettings, AimTarget, AssistTier, InputFrame, InputSchema,
    PlayerSlot, ViewAngles,
};
use euc_math::Vec3;
use euc_netcode::ServerInputs;
use euc_platform::DeviceKind;
use euc_replication::{RpcInbox, RpcReceived};
use euc_transport::ConnectionId;

const HZ: u32 = 60;
const DT: f32 = 1.0 / HZ as f32;
const A: ConnectionId = ConnectionId(1);

fn schema() -> InputSchema {
    InputSchema::new(&["fire"], &[("move.x", 12), ("move.y", 12)]).unwrap()
}

/// Two targets about 10 m ahead, a little right of where the client starts looking, moving
/// across: the server's rewound state and the client's world agree on them.
fn targets() -> Vec<AimTarget> {
    let at = |deg: f32, speed: f32, net_id: u32| {
        let a = deg.to_radians();
        AimTarget {
            offset: Vec3::new(10.0 * a.sin(), 0.2, -10.0 * a.cos()),
            velocity: Vec3::new(speed, 0.0, 0.0),
            net_id,
            visible: true,
            priority: 1.0,
        }
    };
    vec![at(2.0, 4.0, 7), at(-5.0, -2.0, 9)]
}

struct Fixed;

impl ServerAimTargets for Fixed {
    fn targets(&self, _: &World, _: ConnectionId, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(targets());
    }
}

impl AimAssist for Fixed {
    fn targets(&self, _: PlayerSlot, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(targets());
    }
}

/// The mode's assist, from the server: at most `max_tier`.
fn mode(max_tier: AssistTier) -> AimAssistSettings {
    AimAssistSettings {
        max_tier,
        ..AimAssistSettings::default()
    }
}

/// The match's sample key: a fixed one, as a replay passes it in.
fn key() -> SampleKey {
    SampleKey::from_seed([0x5A; 32])
}

fn auditor(max_tier: AssistTier, config: AssistAuditConfig) -> AimAssistAuditor {
    AimAssistAuditor::new(Arc::new(Fixed), mode(max_tier), vec![0, 1], config, key())
}

fn every_frame() -> AssistAuditConfig {
    AssistAuditConfig {
        sample_n: 1,
        ..AssistAuditConfig::default()
    }
}

/// A client's runner at its player's `tier`, under the mode's `max_tier`.
fn client(tier: AssistTier, max_tier: AssistTier) -> AimAssistRunner {
    let mut runner = AimAssistRunner::new(
        AimAssistSettings {
            tier,
            ..mode(max_tier)
        },
        Arc::new(Fixed),
    );
    runner.set_motion_axes(&[0, 1]);
    runner
}

/// A pad frame for `tick` turning the view right along a stick sweep, filled in by `runner`
/// and quantised as the server decodes it.
fn pad_frame(runner: &mut AimAssistRunner, tick: u64, device: DeviceKind) -> InputFrame {
    look_frame(runner, tick, device, false)
}

/// [`pad_frame`], from the pad's gyro when `gyro`.
fn look_frame(
    runner: &mut AimAssistRunner,
    tick: u64,
    device: DeviceKind,
    gyro: bool,
) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    let s = (tick as f32 * 0.05).sin();
    f.axes[0] = 0.4 + 0.3 * s;
    f.axes[1] = 0.1;
    f.view.yaw = -0.002 * tick as f32 + 0.01 * s;
    f.view.pitch = 0.0005 * s;
    f.device_kind = device;
    if gyro {
        euc_input::LookSource::Gyro.mark(&mut f);
    }
    runner.apply(PlayerSlot(0), &mut f, DT);
    f.quantized(&schema())
}

/// A pad frame swaying a few degrees about the targets, so assist holds one every tick.
fn sway_frame(runner: &mut AimAssistRunner, tick: u64, phase: usize) -> InputFrame {
    let mut f = InputFrame::new(tick, 2);
    let s = (tick as f32 * 0.05 + phase as f32).sin();
    f.axes[0] = 0.5 * s;
    f.axes[1] = 0.1;
    f.view.yaw = -0.03 + 0.02 * s;
    f.device_kind = DeviceKind::Gamepad;
    runner.apply(PlayerSlot(0), &mut f, DT);
    f.quantized(&schema())
}

/// Runs `auditor` on `frames` (one per tick from tick 1), returning every event.
fn run(
    auditor: &mut AimAssistAuditor,
    frames: impl IntoIterator<Item = Vec<(ConnectionId, InputFrame)>>,
) -> Vec<ViolationEvent> {
    run_declared(auditor, frames, &[])
}

/// A declaration replication received at a server tick: (receipt tick, from, declaration).
type Received = (u64, ConnectionId, AimAssistDeclaration);

/// `conn` declares `tier` (gyro on) from tick 1, received at tick 1: an honest client's first
/// declaration of the session.
fn declare(conn: ConnectionId, tier: AssistTier) -> Received {
    (
        1,
        conn,
        AimAssistDeclaration {
            from_tick: 1,
            tier: tier_code(tier),
            gyro: true,
        },
    )
}

/// [`run`], with `declarations` put in replication's inbox at their receipt ticks, as its
/// receive does before the tick.
fn run_declared(
    auditor: &mut AimAssistAuditor,
    frames: impl IntoIterator<Item = Vec<(ConnectionId, InputFrame)>>,
    declarations: &[Received],
) -> Vec<ViolationEvent> {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(ServerInputs::default());
    world.insert_resource(RpcInbox::<AimAssistDeclaration>::default());
    let mut out = Vec::new();
    for (i, tick_frames) in frames.into_iter().enumerate() {
        let tick = i as u64 + 1;
        let mut connected: Vec<ConnectionId> = tick_frames.iter().map(|(c, _)| *c).collect();
        connected.sort();
        {
            let inputs = world.resource_mut::<ServerInputs>().unwrap();
            inputs.tick = tick;
            inputs.by_connection = tick_frames.into_iter().collect();
        }
        {
            let inbox = world
                .resource_mut::<RpcInbox<AimAssistDeclaration>>()
                .unwrap();
            inbox.drain();
            for &(at, from, rpc) in declarations.iter().filter(|d| d.0 == tick) {
                inbox.push(RpcReceived {
                    from,
                    rpc,
                    tick: at,
                    about: None,
                });
            }
        }
        let ctx = InspectCtx::new(&world, tick, HZ, &connected, &[], &[]);
        auditor.inspect(&ctx, &mut out);
    }
    out
}

fn codes(events: &[ViolationEvent]) -> Vec<(u16, Severity)> {
    events.iter().map(|e| (e.detail.code, e.severity)).collect()
}

#[test]
fn an_honest_pad_clients_sampled_frames_agree() {
    // At each tier a player may choose under the mode's, gyro look included.
    for (tier, device, gyro) in [
        (AssistTier::Standard, DeviceKind::Gamepad, false),
        (AssistTier::Low, DeviceKind::Gamepad, false),
        (AssistTier::High, DeviceKind::Gamepad, false),
        (AssistTier::Standard, DeviceKind::Gamepad, true),
    ] {
        let mut runner = client(tier, AssistTier::High);
        let frames: Vec<_> = (1..=240)
            .map(|t| vec![(A, look_frame(&mut runner, t, device, gyro))])
            .collect();
        // The client declares its tier (ACHT-21), so only that tier is recomputed.
        let mut audit = auditor(AssistTier::High, every_frame());
        let events = run_declared(&mut audit, frames, &[declare(A, tier)]);
        let stats = audit.stats();
        assert!(events.is_empty(), "{tier:?} gyro {gyro}: {events:#?}");
        assert!(stats.checked > 50, "{tier:?}: {stats:?}");
        assert_eq!(stats.agreed, stats.checked, "{tier:?}: {stats:?}");
        assert_eq!(stats.undeclared, 0, "{tier:?}: {stats:?}");
    }
}

#[test]
fn assist_on_a_mouse_frame_is_reported() {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let frames: Vec<_> = (1..=10)
        .map(|t| {
            let mut f = pad_frame(&mut runner, t, DeviceKind::Gamepad);
            // A modified client marks its pad frames as mouse frames, or adds assist to mouse.
            f.device_kind = DeviceKind::Mouse;
            vec![(A, f)]
        })
        .collect();
    let events = run(&mut auditor(AssistTier::High, every_frame()), frames);
    assert!(!events.is_empty());
    assert!(
        codes(&events)
            .iter()
            .all(|c| *c == (assist_codes::MOUSE_ASSIST, Severity::Review)),
        "{events:#?}"
    );
}

#[test]
fn a_delta_past_the_bound_is_reported() {
    let mut f = InputFrame::new(1, 2);
    f.device_kind = DeviceKind::Gamepad;
    f.aim_assist.yaw = euc_input::AIM_ASSIST_MAX_RAD * 1.5;
    f.aim_assist.target = Some(0);
    let events = run(
        &mut auditor(AssistTier::High, every_frame()),
        [vec![(A, f)]],
    );
    assert_eq!(
        codes(&events),
        [(assist_codes::ASSIST_OUT_OF_BOUNDS, Severity::Review)]
    );
}

/// 0.01 rad a tick more than the client's assist computed: about 34 degrees a second, more than
/// any tier the mode allows adds.
fn cheat(f: &mut InputFrame) {
    f.aim_assist.yaw = (f.aim_assist.yaw + 0.01).min(euc_input::AIM_ASSIST_MAX_RAD);
}

fn cheating_frames(ticks: u64) -> Vec<Vec<(ConnectionId, InputFrame)>> {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    (1..=ticks)
        .map(|t| {
            let mut f = pad_frame(&mut runner, t, DeviceKind::Gamepad);
            cheat(&mut f);
            vec![(A, f)]
        })
        .collect()
}

#[test]
fn a_delta_that_differs_from_the_recompute_is_reported() {
    // By default only Info, however many: honest agreement is not measured yet.
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run(&mut audit, cheating_frames(60));
    let seen = codes(&events);
    assert!(seen.len() >= 50, "{seen:?}");
    assert!(
        seen.iter()
            .all(|c| *c == (assist_codes::ASSIST_DIFFERS, Severity::Info)),
        "{seen:?}"
    );
    assert_eq!(audit.stats().agreed, 0, "{:?}", audit.stats());
    // Opted in: Info, then Review at the third in the window; never Restrict.
    let mut audit = auditor(
        AssistTier::High,
        AssistAuditConfig {
            differs_review: true,
            ..every_frame()
        },
    );
    let seen = codes(&run(&mut audit, cheating_frames(60)));
    assert!(seen.len() >= 3, "{seen:?}");
    assert!(
        seen.iter().all(|(c, _)| *c == assist_codes::ASSIST_DIFFERS),
        "{seen:?}"
    );
    assert_eq!(seen[0].1, Severity::Info);
    assert!(seen.iter().any(|(_, s)| *s == Severity::Review), "{seen:?}");
    assert!(seen.iter().all(|(_, s)| *s != Severity::Restrict));
}

/// A client that counts its own assisted frames, as a counter sample would, sends honest assist
/// on every eighth and cheats on the rest: the keyed sample still lands on its cheated frames.
#[test]
fn a_client_counting_its_frames_cannot_dodge_the_sample() {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let mut count = 0u64;
    let frames: Vec<_> = (1..=3600u64)
        .map(|t| {
            let mut f = pad_frame(&mut runner, t, DeviceKind::Gamepad);
            count += 1;
            if !(count - 1).is_multiple_of(8) {
                cheat(&mut f);
            }
            vec![(A, f)]
        })
        .collect();
    let mut audit = auditor(AssistTier::High, AssistAuditConfig::default());
    let events = run_declared(&mut audit, frames, &[declare(A, AssistTier::Standard)]);
    let s = audit.stats();
    // About one in eight of 3,599 frames with a baseline.
    assert!((380..=520).contains(&s.checked), "{s:?}");
    // Seven in eight of them are cheated, and each is reported.
    assert!(s.differed * 10 > s.checked * 8, "{s:?}");
    assert_eq!(events.len() as u64, s.differed);
    // The same key draws the same sample again; another key draws another.
    let again = run_declared(
        &mut auditor(AssistTier::High, AssistAuditConfig::default()),
        {
            let mut runner = client(AssistTier::Standard, AssistTier::High);
            (1..=3600u64)
                .map(|t| vec![(A, pad_frame(&mut runner, t, DeviceKind::Gamepad))])
                .collect::<Vec<_>>()
        },
        &[declare(A, AssistTier::Standard)],
    );
    assert!(again.is_empty());
    let draws = |k: SampleKey| {
        let mut runner = client(AssistTier::Standard, AssistTier::High);
        let mut audit = AimAssistAuditor::new(
            Arc::new(Fixed),
            mode(AssistTier::High),
            vec![0, 1],
            AssistAuditConfig::default(),
            k,
        );
        let frames: Vec<_> = (1..=400u64)
            .map(|t| {
                let mut f = pad_frame(&mut runner, t, DeviceKind::Gamepad);
                cheat(&mut f);
                vec![(A, f)]
            })
            .collect();
        run_declared(&mut audit, frames, &[declare(A, AssistTier::Standard)])
            .iter()
            .map(|e| e.at_tick)
            .collect::<Vec<_>>()
    };
    assert_eq!(draws(key()), draws(key()));
    assert_ne!(draws(key()), draws(SampleKey::from_seed([1; 32])));
}

#[test]
fn assist_above_the_modes_tier_differs() {
    // The client runs High where the server's mode allows only Low: what High adds over Low is
    // not in any recomputation the server makes.
    let mut runner = client(AssistTier::High, AssistTier::High);
    let frames: Vec<_> = (1..=120)
        .map(|t| vec![(A, pad_frame(&mut runner, t, DeviceKind::Gamepad))])
        .collect();
    let mut audit = auditor(AssistTier::Low, every_frame());
    let events = run(&mut audit, frames);
    assert!(
        codes(&events)
            .iter()
            .any(|(c, _)| *c == assist_codes::ASSIST_DIFFERS),
        "{:?}",
        audit.stats()
    );
}

/// A frame whose delta is a recomputation's but which names another target (here one the
/// server does not have; a quantised view flips the choice between near-equal candidates the
/// same way) agrees: the target alone is never a strike.
#[test]
fn a_frame_differing_only_in_its_target_agrees() {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let frames: Vec<_> = (1..=60)
        .map(|t| {
            let mut f = pad_frame(&mut runner, t, DeviceKind::Gamepad);
            f.aim_assist.target = Some(5);
            vec![(A, f)]
        })
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run(&mut audit, frames);
    let s = audit.stats();
    assert!(events.is_empty(), "{events:#?}");
    assert!(s.target_only > 50, "{s:?}");
    assert_eq!(s.agreed, s.checked, "{s:?}");
}

/// The sample is one in `sample_n` per connection and at most `max_per_tick` a tick; the rest
/// are counted, not checked.
#[test]
fn the_sample_keeps_to_its_cap() {
    const CONNS: u32 = 32;
    let mut runners: Vec<_> = (0..CONNS)
        .map(|_| client(AssistTier::Standard, AssistTier::High))
        .collect();
    let frames: Vec<_> = (1..=60u64)
        .map(|t| {
            runners
                .iter_mut()
                .enumerate()
                .map(|(i, r)| {
                    (
                        ConnectionId(i as u32 + 1),
                        pad_frame(r, t, DeviceKind::Gamepad),
                    )
                })
                .collect()
        })
        .collect();
    let config = AssistAuditConfig {
        sample_n: 2,
        max_per_tick: 4,
        ..AssistAuditConfig::default()
    };
    let mut audit = auditor(AssistTier::High, config);
    let events = run(&mut audit, frames);
    let s = audit.stats();
    assert!(events.is_empty(), "{events:#?}");
    // 59 ticks with a baseline, at most 4 a tick.
    assert!(s.checked <= 4 * 60, "{s:?}");
    assert!(s.shed > 0 && s.sampled_out > 0, "{s:?}");
    assert_eq!(
        s.assisted,
        s.checked + s.sampled_out + s.shed + s.no_baseline,
        "{s:?}"
    );
}

/// With more sampled frames a tick than the cap, the cap sheds every connection alike: the start
/// moves on each tick, so the highest id is checked as often as the lowest.
#[test]
fn the_cap_sheds_every_connection_alike() {
    const CONNS: u32 = 40;
    let mut runners: Vec<_> = (0..CONNS)
        .map(|_| client(AssistTier::Standard, AssistTier::High))
        .collect();
    let frames: Vec<_> = (1..=401u64)
        .map(|t| {
            runners
                .iter_mut()
                .enumerate()
                .map(|(i, r)| {
                    let mut f = pad_frame(r, t, DeviceKind::Gamepad);
                    // Every frame differs, so each check is an event naming its connection.
                    cheat(&mut f);
                    (ConnectionId(i as u32 + 1), f)
                })
                .collect()
        })
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run(&mut audit, frames);
    let s = audit.stats();
    assert_eq!(s.checked, 16 * 400, "{s:?}");
    let mut per = vec![0u32; CONNS as usize];
    for e in &events {
        let SubjectId::Connection(c) = e.subject else {
            panic!("{e:?}")
        };
        per[c as usize - 1] += 1;
    }
    let (lo, hi) = (*per.iter().min().unwrap(), *per.iter().max().unwrap());
    // 16 of 40 a tick over 400 ticks: 160 each, within 5%.
    assert!(lo * 100 >= hi * 95 && lo >= 152, "{per:?}");
}

/// Sixteen targets spread a few degrees about the view, all moving: the most a recomputation
/// scores.
struct Crowd;

fn crowd() -> Vec<AimTarget> {
    (0..16u32)
        .map(|i| {
            let a = (i as f32 * 0.7 - 5.0).to_radians();
            AimTarget {
                offset: Vec3::new(10.0 * a.sin(), 0.1 * i as f32 - 0.8, -10.0 * a.cos()),
                velocity: Vec3::new(if i % 2 == 0 { 3.0 } else { -3.0 }, 0.0, 0.0),
                net_id: 100 + i,
                visible: true,
                priority: 1.0,
            }
        })
        .collect()
}

impl ServerAimTargets for Crowd {
    fn targets(&self, _: &World, _: ConnectionId, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(crowd());
    }
}

impl AimAssist for Crowd {
    fn targets(&self, _: PlayerSlot, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(crowd());
    }
}

/// One case of [`bench_assist_audit_16`]: 16 pad players swaying about `targets`, every frame
/// assisted and sampled, at the default cap of 16 recomputations a tick; with `cheating`, every
/// frame differs, so every honest choice is tried. Returns the median and p99, in ms.
fn bench_case(name: &str, targets: Arc<dyn Both>, cheating: bool) -> (f64, f64) {
    let mut runners: Vec<_> = (0..16)
        .map(|_| {
            let mut r = AimAssistRunner::new(
                AimAssistSettings {
                    tier: AssistTier::Standard,
                    ..mode(AssistTier::High)
                },
                Arc::clone(&targets).client(),
            );
            r.set_motion_axes(&[0, 1]);
            r
        })
        .collect();
    let config = AssistAuditConfig {
        sample_n: 1,
        ..AssistAuditConfig::default()
    };
    let mut audit = AimAssistAuditor::new(
        Arc::clone(&targets).server(),
        mode(AssistTier::High),
        vec![0, 1],
        config,
        key(),
    );
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(ServerInputs::default());
    let connected: Vec<_> = (1..=16).map(ConnectionId).collect();
    // Honest players declare Standard at the start (ACHT-21). The cheating ones do not, which
    // is the costlier case: every tier the mode allows is tried.
    let mut inbox = RpcInbox::<AimAssistDeclaration>::default();
    for &c in connected.iter().filter(|_| !cheating) {
        let (_, _, rpc) = declare(c, AssistTier::Standard);
        inbox.push(RpcReceived {
            from: c,
            rpc,
            tick: 1,
            about: None,
        });
    }
    world.insert_resource(inbox);
    let mut times = Vec::new();
    let mut out = Vec::new();
    for tick in 1..=6600u64 {
        let frames: Vec<_> = runners
            .iter_mut()
            .enumerate()
            .map(|(i, r)| {
                let mut f = sway_frame(r, tick, i);
                if cheating {
                    cheat(&mut f);
                }
                (ConnectionId(i as u32 + 1), f)
            })
            .collect();
        world.resource_mut::<ServerInputs>().unwrap().by_connection = frames.into_iter().collect();
        let ctx = InspectCtx::new(&world, tick, HZ, &connected, &[], &[]);
        // Wall time measures the audit; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        audit.inspect(&ctx, &mut out);
        #[allow(clippy::disallowed_methods)]
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if tick > 600 {
            times.push(ms);
        }
        if !cheating {
            assert!(out.is_empty(), "{out:#?}");
        }
        out.clear();
    }
    times.sort_by(f64::total_cmp);
    let (median, p99) = (times[times.len() / 2], times[times.len() * 99 / 100]);
    let s = audit.stats();
    println!(
        "bench_assist_audit_16 {name}: median {median:.4} ms, p99 {p99:.4} ms, against the 0.15 ms \
         of every validator ({:.1}% at the median); {s:?}",
        100.0 * median / 0.15,
    );
    // Every frame but each connection's first, which has no baseline.
    assert_eq!(s.checked, 16 * 6600 - 16, "{s:?}");
    if cheating {
        assert_eq!(s.differed, s.checked, "{s:?}");
    }
    (median, p99)
}

/// Targets for both ends of [`bench_case`].
trait Both: Send + Sync {
    fn client(self: Arc<Self>) -> Arc<dyn AimAssist>;
    fn server(self: Arc<Self>) -> Arc<dyn ServerAimTargets>;
}

impl<T: AimAssist + ServerAimTargets + 'static> Both for T {
    fn client(self: Arc<Self>) -> Arc<dyn AimAssist> {
        self
    }
    fn server(self: Arc<Self>) -> Arc<dyn ServerAimTargets> {
        self
    }
}

/// The audit's share of the anti-cheat tick budget (`bench_ac_16`'s row, 0.15 ms for every
/// validator at 16 players), with every frame sampled at the default cap of 16 recomputations a
/// tick: honest clients over two targets, and the worst case, sixteen targets and every frame
/// differing. Run with `cargo test --release -p euc_anticheat --test assist -- --ignored
/// --nocapture`.
#[test]
#[ignore = "a benchmark"]
fn bench_assist_audit_16() {
    let _alone = euc_verify_harness::bench::exclusive();
    let (honest, _) = bench_case("honest, 2 targets", Arc::new(Fixed), false);
    let (worst, _) = bench_case("every frame differing, 16 targets", Arc::new(Crowd), true);
    assert!(honest < 0.15, "median {honest:.4} ms");
    assert!(worst < 0.3, "median {worst:.4} ms");
}

/// Two still targets 1.5 degrees right and 3 degrees left of where the view starts.
struct Pair;

fn pair() -> Vec<AimTarget> {
    let at = |deg: f32, net_id: u32| {
        let a = deg.to_radians();
        AimTarget {
            offset: Vec3::new(10.0 * a.sin(), 0.0, -10.0 * a.cos()),
            velocity: Vec3::new(1.0, 0.0, 0.0),
            net_id,
            visible: true,
            priority: 1.0,
        }
    };
    vec![at(1.5, 7), at(-3.0, 9)]
}

impl ServerAimTargets for Pair {
    fn targets(&self, _: &World, _: ConnectionId, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(pair());
    }
}

impl AimAssist for Pair {
    fn targets(&self, _: PlayerSlot, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(pair());
    }
}

/// An honest client keeps the target it holds until another beats it by the switch margin, so
/// while the view sweeps from one target to the other it holds one the server, starting from no
/// target, would not pick. The server allows the target the frame names as the held one.
#[test]
fn an_honest_client_holding_its_target_agrees() {
    let mut runner = AimAssistRunner::new(mode(AssistTier::High), Arc::new(Pair));
    runner.set_motion_axes(&[0, 1]);
    let mut held = Vec::new();
    let frames: Vec<_> = (1..=40u64)
        .map(|t| {
            let mut f = InputFrame::new(t, 2);
            f.axes[0] = -0.5;
            // Left, from the right target towards the left one.
            f.view.yaw = 0.0025 * t as f32;
            f.device_kind = DeviceKind::Gamepad;
            runner.apply(PlayerSlot(0), &mut f, DT);
            held.push(f.aim_assist.target);
            vec![(A, f.quantized(&schema()))]
        })
        .collect();
    let mut audit = AimAssistAuditor::new(
        Arc::new(Pair),
        mode(AssistTier::High),
        vec![0, 1],
        every_frame(),
        key(),
    );
    let events = run(&mut audit, frames);
    assert!(events.is_empty(), "{events:#?}\nheld {held:?}");
    assert!(audit.stats().checked > 30, "{:?}", audit.stats());
}

// ---------- ACHT-21: the declared tier, and targets by net id ----------

/// Sway frames from a client whose player's tier is `tier_at(tick)` each tick.
fn hopping_frames(
    ticks: u64,
    tier_at: fn(u64) -> AssistTier,
) -> Vec<Vec<(ConnectionId, InputFrame)>> {
    let mut runner = client(AssistTier::High, AssistTier::High);
    (1..=ticks)
        .map(|t| {
            runner.settings.tier = tier_at(t);
            vec![(A, sway_frame(&mut runner, t, 0))]
        })
        .collect()
}

fn low_high(t: u64) -> AssistTier {
    if t.is_multiple_of(2) {
        AssistTier::High
    } else {
        AssistTier::Low
    }
}

fn off_high(t: u64) -> AssistTier {
    if t.is_multiple_of(2) {
        AssistTier::High
    } else {
        AssistTier::Off
    }
}

/// The #983 review's tier-hopping: a client at `Low` (or `Off`) on one frame and `High` on the
/// next, each an honest tier under a High mode. Undeclared, every frame is some honest tier's
/// and agrees, as ACHT-18 accepted it; declared `High`, the other tier's frames differ: the
/// `Low` frames' smaller assist, and the `Off` frames' none where `High` gives some.
#[test]
fn a_client_hopping_tiers_between_frames_is_caught_once_declared() {
    for (name, hop) in [
        ("low/high", low_high as fn(u64) -> AssistTier),
        ("off/high", off_high),
    ] {
        let mut before = auditor(AssistTier::High, every_frame());
        let events = run(&mut before, hopping_frames(100, hop));
        let s = before.stats();
        assert!(
            codes(&events)
                .iter()
                .all(|(c, _)| *c != assist_codes::ASSIST_DIFFERS),
            "{name}: {events:#?}"
        );
        assert_eq!(s.agreed, s.checked, "{name}: {s:?}");
        assert!(s.checked > 40 && s.undeclared == s.checked, "{name}: {s:?}");

        let mut audit = auditor(AssistTier::High, every_frame());
        let events = run_declared(
            &mut audit,
            hopping_frames(100, hop),
            &[declare(A, AssistTier::High)],
        );
        let s = audit.stats();
        let differs: Vec<u64> = events
            .iter()
            .filter(|e| e.detail.code == assist_codes::ASSIST_DIFFERS)
            .map(|e| e.at_tick)
            .collect();
        // Every hopped frame (odd ticks, past the first, which has no baseline) differs, and no
        // High frame does.
        assert_eq!(differs.len(), 49, "{name}: {s:?} {differs:?}");
        assert!(differs.iter().all(|t| t % 2 == 1), "{name}: {differs:?}");
        assert_eq!(s.differed, 49, "{name}: {s:?}");
        assert_eq!(s.undeclared, 0, "{name}: {s:?}");
        if name == "off/high" {
            // The Off frames carry no assist; under a declared High they are owed some.
            assert_eq!(s.owed, 50, "{s:?}");
        }
    }
}

/// An honest player switches from Standard to High at tick 30. The client's declarer holds the
/// change until a second has passed since the session's first declaration, so its runner stays
/// at Standard until tick 61 and declares High from there; the declaration arrives two ticks
/// before its first frame is taken. Every frame agrees, and the change is counted.
#[test]
fn a_declared_tier_change_mid_life_is_counted() {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let mut declarer = AssistDeclarer::new(1.0, HZ);
    let mut declarations = Vec::new();
    let mut tiers = Vec::new();
    let frames: Vec<_> = (1..=180u64)
        .map(|t| {
            let mut wanted = AimAssistSettings {
                tier: if t < 30 {
                    AssistTier::Standard
                } else {
                    AssistTier::High
                },
                ..mode(AssistTier::High)
            };
            if let Some(d) = declarer.apply(t, &mut wanted) {
                declarations.push((t.saturating_sub(2).max(1), A, d));
            }
            runner.settings = wanted;
            tiers.push(wanted.tier);
            vec![(A, sway_frame(&mut runner, t, 0))]
        })
        .collect();
    assert_eq!(declarations.len(), 2, "{declarations:?}");
    assert_eq!(declarations[1].2.from_tick, 61);
    assert_eq!(declarations[1].2.assist_tier(), AssistTier::High);
    assert_eq!(tiers[59], AssistTier::Standard, "held until it is declared");
    assert_eq!(tiers[60], AssistTier::High);
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run_declared(&mut audit, frames, &declarations);
    let s = audit.stats();
    assert!(events.is_empty(), "{events:#?}");
    assert_eq!(s.agreed, s.checked, "{s:?}");
    assert!(s.checked > 170, "{s:?}");
    assert_eq!((s.declarations, s.tier_changes), (2, 1), "{s:?}");
    // Had the server applied the change on receipt (tick 59), not from its first tick, frames
    // 59 and 60 would differ: the first tick is what keeps the switch clean.
}

/// The server's targets in the reverse of the client's order.
struct Reversed;

impl ServerAimTargets for Reversed {
    fn targets(&self, _: &World, _: ConnectionId, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.extend(pair().into_iter().rev());
    }
}

/// The held-target sweep of [`an_honest_client_holding_its_target_agrees`], with the server
/// listing the two targets in the other order. The frame names its target by net id, so the
/// server finds the one the client held: every frame agrees outright, none only by its target.
/// With an index, the client's 0 would have named the server's other target.
#[test]
fn the_target_matches_by_net_id_when_the_lists_are_ordered_differently() {
    let mut runner = AimAssistRunner::new(mode(AssistTier::High), Arc::new(Pair));
    runner.set_motion_axes(&[0, 1]);
    let mut held = Vec::new();
    let frames: Vec<_> = (1..=40u64)
        .map(|t| {
            let mut f = InputFrame::new(t, 2);
            f.axes[0] = -0.5;
            f.view.yaw = 0.0025 * t as f32;
            f.device_kind = DeviceKind::Gamepad;
            runner.apply(PlayerSlot(0), &mut f, DT);
            held.push(f.aim_assist.target);
            vec![(A, f.quantized(&schema()))]
        })
        .collect();
    // The client names its targets by their net ids, 7 and 9.
    assert!(held.contains(&Some(7)), "{held:?}");
    assert!(
        held.iter().all(|t| matches!(t, None | Some(7) | Some(9))),
        "{held:?}"
    );
    let mut audit = AimAssistAuditor::new(
        Arc::new(Reversed),
        mode(AssistTier::High),
        vec![0, 1],
        every_frame(),
        key(),
    );
    let events = run_declared(&mut audit, frames, &[declare(A, AssistTier::Standard)]);
    let s = audit.stats();
    assert!(events.is_empty(), "{events:#?}\nheld {held:?}");
    assert!(s.checked > 30, "{s:?}");
    assert_eq!((s.agreed, s.target_only), (s.checked, 0), "{s:?}");
}

/// On the client, a player flipping tiers every tick gets at most one declaration a second, and
/// the runner's tier changes only when one goes out; the settled choice goes out once the
/// interval passes. On the server, a client declaring every ten ticks has all but one a second
/// refused, each an `Info`, and replication's own limit is four a second.
#[test]
fn declarations_are_rate_limited() {
    use euc_replication::Rpc;
    let mut declarer = AssistDeclarer::new(1.0, HZ);
    let mut sent = Vec::new();
    let mut in_force = Vec::new();
    for t in 1..=400u64 {
        let mut s = AimAssistSettings {
            tier: if t > 300 {
                AssistTier::High
            } else {
                low_high(t)
            },
            ..mode(AssistTier::High)
        };
        if let Some(d) = declarer.apply(t, &mut s) {
            sent.push(d);
        }
        in_force.push((t, s.tier));
    }
    assert!(sent.len() <= 400 / 60 + 1, "{sent:?}");
    assert!(sent.len() >= 5, "{sent:?}");
    assert!(
        sent.windows(2)
            .all(|w| w[1].from_tick - w[0].from_tick >= 60),
        "{sent:?}"
    );
    for w in in_force.windows(2) {
        if w[0].1 != w[1].1 {
            assert!(sent.iter().any(|d| d.from_tick == w[1].0), "{w:?} {sent:?}");
        }
    }
    assert_eq!(
        in_force.last().unwrap().1,
        AssistTier::High,
        "the settled choice"
    );
    assert_eq!(AimAssistDeclaration::MAX_PER_SECOND, 4);

    // The server, which never rests on the declarer: a client declaring every ten ticks, each
    // naming its receipt tick, Low and High in turn. After the first, each comes into force no
    // sooner than a second after the last, so the rest are deferred, until the pending cap
    // refuses the surplus.
    let declarations: Vec<Received> = (0..24u64)
        .map(|i| {
            let t = 1 + i * 10;
            (
                t,
                A,
                AimAssistDeclaration {
                    from_tick: t,
                    tier: tier_code(if i % 2 == 0 {
                        AssistTier::Low
                    } else {
                        AssistTier::High
                    }),
                    gyro: true,
                },
            )
        })
        .collect();
    let mut runner = client(AssistTier::Low, AssistTier::High);
    let frames: Vec<_> = (1..=240u64)
        .map(|t| vec![(A, sway_frame(&mut runner, t, 0))])
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run_declared(&mut audit, frames, &declarations);
    let s = audit.stats();
    // In force at ticks 1, 61, 121 and 181 only: three changes in 240 ticks.
    assert_eq!(s.tier_changes, 3, "{s:?}");
    assert_eq!(s.declarations + s.declarations_refused, 24, "{s:?}");
    assert_eq!(s.declarations_deferred, s.declarations - 1, "{s:?}");
    let rate: Vec<_> = events
        .iter()
        .filter(|e| e.detail.code == assist_codes::ASSIST_DECLARE_RATE)
        .collect();
    assert_eq!(rate.len() as u64, s.declarations_refused, "{events:#?}");
    assert!(s.declarations_refused > 0, "{s:?}");
    // Every refusal is the pending cap's, an `Info`.
    assert!(rate
        .iter()
        .all(|e| e.severity == Severity::Info && e.detail.limit == 8.0));
    // The Low client's frames differ only while High is in force: from 61 to 120 and from 181.
    assert!(
        events
            .iter()
            .filter(|e| e.detail.code == assist_codes::ASSIST_DIFFERS)
            .all(|e| (61..121).contains(&e.at_tick) || e.at_tick >= 181),
        "{events:#?}"
    );
}

/// A connection that sends assisted frames for the grace (2 s) with no declaration is reported
/// once, `Info`, and its frames are still checked at any tier the mode allows.
#[test]
fn an_undeclared_client_is_reported_once() {
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let frames: Vec<_> = (1..=300u64)
        .map(|t| vec![(A, sway_frame(&mut runner, t, 0))])
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run(&mut audit, frames);
    assert_eq!(
        codes(&events),
        [(assist_codes::ASSIST_UNDECLARED, Severity::Info)],
        "{events:#?}"
    );
    assert_eq!(events[0].at_tick, 121);
    let s = audit.stats();
    assert_eq!((s.undeclared, s.agreed), (s.checked, s.checked), "{s:?}");
}

/// The declaration registers with replication, as both ends do.
#[test]
fn the_declaration_registers() {
    let mut b = euc_replication::ReplicationRegistry::builder();
    euc_anticheat::register_assist_declaration(&mut b).unwrap();
    let mut world = World::new(WorldDesc::default());
    let registry = b.finish(&mut world).unwrap();
    assert!(registry.rpc_id::<AimAssistDeclaration>().is_some());
}

// ---------- The #1010 review's conditions: the server's rules against hostile schedules ----------

/// A declaration of `tier` from `from_tick`, received at `at`.
fn declared_at(at: u64, from_tick: u64, tier: AssistTier) -> Received {
    (
        at,
        A,
        AimAssistDeclaration {
            from_tick,
            tier: tier_code(tier),
            gyro: true,
        },
    )
}

/// The #1010 review's R1, fed to the server's inbox directly (condition 4). A client declares
/// Low at tick 1, idles 20 s, then sends declarations as fast as replication's server bucket
/// admits: 12 in consecutive ticks (its 3 s burst), then one every 15 ticks. Each names a first
/// tick one interval after the one before, all back-dated past what it has used, alternating
/// High and Low, and the client's runner follows each from the tick it is sent. Before the
/// condition every one was due on arrival: 24 changes in 5 s. Now each comes into force no
/// sooner than an interval after the last, so the changes are at most one a second, and the
/// frames the client hopped ahead of the server differ.
#[test]
fn back_dated_declarations_buy_no_rate() {
    const IDLE: u64 = 20 * HZ as u64;
    const END: u64 = IDLE + 5 * HZ as u64;
    let interval = u64::from(HZ);
    let mut declarations = vec![declared_at(1, 1, AssistTier::Low)];
    let mut sends: Vec<u64> = (IDLE + 1..=IDLE + 12).collect();
    sends.extend((IDLE + 12 + 15..=END).step_by(15));
    let mut from = 1;
    for (i, &at) in sends.iter().enumerate() {
        from += interval;
        let tier = if i % 2 == 0 {
            AssistTier::High
        } else {
            AssistTier::Low
        };
        declarations.push(declared_at(at, from, tier));
    }
    let mut runner = client(AssistTier::Low, AssistTier::High);
    let frames: Vec<_> = (1..=END)
        .map(|t| {
            if let Some(d) = declarations.iter().rev().find(|d| d.0 <= t) {
                runner.settings.tier = d.2.assist_tier();
            }
            vec![(A, sway_frame(&mut runner, t, 0))]
        })
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run_declared(&mut audit, frames, &declarations);
    let s = audit.stats();
    // One change an interval at most over the 5 s after the idle.
    assert!(s.tier_changes <= (END - IDLE) / interval, "{s:?}");
    assert!(s.tier_changes >= 1, "{s:?}");
    assert!(s.declarations_deferred > 0, "{s:?}");
    // The frames the client ran ahead of the server's in-force tier differ.
    let differs: Vec<u64> = events
        .iter()
        .filter(|e| e.detail.code == assist_codes::ASSIST_DIFFERS)
        .map(|e| e.at_tick)
        .collect();
    assert!(differs.len() > 60, "{s:?} {differs:?}");
    assert!(differs.iter().all(|t| *t > IDLE), "{differs:?}");
    assert!(events.iter().all(|e| e.severity == Severity::Info));
}

/// The #1010 review's R3: a first declaration naming the wire's last tick is further ahead of
/// its receipt than a client may lead, so it is refused (`Info`) and moves nothing: a later
/// honest one is taken and in force at once. Later, one a tick past the lead is refused, and the
/// next, a tick inside it, is taken undeferred: the refusal did not move the interval.
#[test]
fn a_declaration_too_far_ahead_is_refused_and_moves_nothing() {
    // `netcode.max_lead_ms` 300 at 60 Hz: 18 ticks.
    let declarations = [
        declared_at(1, (1 << 53) - 1, AssistTier::High),
        declared_at(5, 5, AssistTier::Standard),
        declared_at(100, 100 + 19, AssistTier::Low),
        declared_at(101, 101 + 18, AssistTier::High),
    ];
    let mut runner = client(AssistTier::Standard, AssistTier::High);
    let frames: Vec<_> = (1..=200u64)
        .map(|t| {
            runner.settings.tier = if t >= 119 {
                AssistTier::High
            } else {
                AssistTier::Standard
            };
            vec![(A, sway_frame(&mut runner, t, 0))]
        })
        .collect();
    let mut audit = auditor(AssistTier::High, every_frame());
    let events = run_declared(&mut audit, frames, &declarations);
    let s = audit.stats();
    let rate: Vec<_> = events
        .iter()
        .filter(|e| e.detail.code == assist_codes::ASSIST_DECLARE_RATE)
        .map(|e| (e.at_tick, e.severity))
        .collect();
    assert_eq!(
        rate,
        [(1, Severity::Info), (100, Severity::Info)],
        "{events:#?}"
    );
    assert_eq!(
        (
            s.declarations,
            s.declarations_refused,
            s.declarations_deferred,
            s.tier_changes
        ),
        (2, 2, 0, 1),
        "{s:?}"
    );
    // Only frames before tick 5 are checked undeclared; every frame agrees.
    assert!(s.undeclared <= 3, "{s:?}");
    assert_eq!(s.agreed, s.checked, "{s:?} {events:#?}");
    assert!(codes(&events)
        .iter()
        .all(|(c, _)| *c == assist_codes::ASSIST_DECLARE_RATE));
}

/// The #1010 review's R2: an honest player's own tier, High, under a Standard mode. The declarer
/// declares High; the client's runner caps it to Standard; the server caps the declared tier the
/// same way, so every frame agrees and none is checked undeclared.
#[test]
fn a_declared_tier_above_the_modes_is_capped() {
    let mut runner = client(AssistTier::High, AssistTier::Standard);
    let mut declarer = AssistDeclarer::new(1.0, HZ);
    let mut declarations = Vec::new();
    let frames: Vec<_> = (1..=240u64)
        .map(|t| {
            let mut wanted = AimAssistSettings {
                tier: AssistTier::High,
                ..mode(AssistTier::Standard)
            };
            if let Some(d) = declarer.apply(t, &mut wanted) {
                declarations.push((t, A, d));
            }
            runner.settings = wanted;
            vec![(A, sway_frame(&mut runner, t, 0))]
        })
        .collect();
    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].2.assist_tier(), AssistTier::High);
    let mut audit = auditor(AssistTier::Standard, every_frame());
    let events = run_declared(&mut audit, frames, &declarations);
    let s = audit.stats();
    assert!(events.is_empty(), "{events:#?}");
    assert!(s.checked > 200, "{s:?}");
    assert_eq!((s.agreed, s.undeclared), (s.checked, 0), "{s:?}");
}

/// Condition 3: replication's inbox holds a tick's arrivals until its next receive, so in a
/// frame that runs several ticks the auditor sees one arrival more than once. Each declaration
/// is taken once, never again on a later tick: two in an inbox no one drains over four ticks
/// give two declarations, the second deferred, and no event.
#[test]
fn a_declaration_seen_by_several_ticks_is_taken_once() {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(RpcInbox::<AimAssistDeclaration>::default());
    let mut audit = auditor(AssistTier::High, every_frame());
    let mut out = Vec::new();
    let connected = [A];
    let arrivals = [
        declared_at(1, 1, AssistTier::Standard),
        declared_at(3, 3, AssistTier::High),
    ];
    for tick in 1..=4u64 {
        {
            let inbox = world
                .resource_mut::<RpcInbox<AimAssistDeclaration>>()
                .unwrap();
            for &(at, from, rpc) in arrivals.iter().filter(|d| d.0 == tick) {
                inbox.push(RpcReceived {
                    from,
                    rpc,
                    tick: at,
                    about: None,
                });
            }
        }
        let ctx = InspectCtx::new(&world, tick, HZ, &connected, &[], &[]);
        audit.inspect(&ctx, &mut out);
    }
    let s = audit.stats();
    assert!(out.is_empty(), "{out:#?}");
    assert_eq!(
        (
            s.declarations,
            s.declarations_deferred,
            s.declarations_refused
        ),
        (2, 1, 0),
        "{s:?}"
    );
}
