//! BEH-10: server bot fill. Twelve bots on the server's own seats and four simulated clients
//! over transport share one networked session.
//!
//! Each bot's brain and bot controller make its intent; `gameplay_net.bot_frames` turns that
//! into the seat's input frame (quantised as a client's, `BOT` set), and the server's one
//! prediction step moves and fires the bot from it. Anti-cheat judges the seats with every
//! validator, and their findings go to the seat tally, never the case book.
//!
//! - The soak: 60 s (3,600 server ticks), tick-driven and seeded. Two squads of six patrol
//!   crossing lanes west of the course and fight when they see each other; they show
//!   themselves for 6 s in every 20 s, so engagements come and go. It asserts:
//!   - no bot is stuck (a 240-tick window, alive, past 2 s, asked to move more than 1 m away,
//!     its feet moving less than 0.5 m);
//!   - every bot walks at least 10 m;
//!   - every bot that held an attack token fired (its `FireBucket` spent), and at least 10 of
//!     the 12 fired;
//!   - 0 `Review` and 0 `Restrict` in the seat tally and in the clients' events;
//!   - every seat frame carries `BOT` and no client frame does.
//! - The ten-minute run is ignored and run in release; it reports the server tick and the bots'
//!   own systems' time and projects them to 48 bots at 128 Hz.
//! - The bot frame system runs after `gameplay.bot_controllers` and before the first server
//!   prediction system.
//! - Two runs of the same bot session are identical: the server's input record, each tick's
//!   seat frames as wire bytes, each bot weapon's `FireBucket` (spent and last tick) and the
//!   seat tally, with at least one shot and one seat finding in each run.
//! - A bot's pawn and weapon reach the clients; its `TeamOnly` value reaches only its team and
//!   its `OwnerOnly` values reach no client.
//! - A bot's pawn is handed to a client and back: the client predicts it, the seat is reported
//!   as left, anti-cheat starts the pawn's movement over on its new owner, and every tick the
//!   pawn's current owner, seat or client, has a frame.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::ac::{installed, with_anticheat};
use common::*;
use euc_anticheat::{
    AntiCheatHandle, CheckCounters, SeatTally, Severity, SubjectId, ViolationEvent, ViolationKind,
};
use euc_anticheat_integrity::IntegrityClient;
use euc_behavior::{
    Blackboard, Brain, BrainActions, BrainAsset, BrainAssetDef, BrainLibrary, BtTaskRegistry,
    FactionId, Perceivable, Perception, Squad,
};
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::{
    spawn_player, BotsPlugin, CombatPlugin, ControllerKind, MovementParams, PlayerId, TagRegistry,
    TagTable, BOT_CONTROLLERS, BOT_EYES,
};
use euc_gameplay_net::{
    hand_to_client, hand_to_seat, make_networked, make_networked_weapon, seat_bot, BotSeatsPlugin,
    NetPawn, NetWeapon, NetWeaponBinding, NetWeaponSeed, BOT_FRAMES,
};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponDef, WeaponLibrary, WeaponsPlugin};
use euc_input::InputFrameFlags;
use euc_kernel::FramePhase;
use euc_math::{Vec3, WorldPos};
use euc_netcode::{FireBucket, LocalSeats, Predicted, ServerInputs, SERVER_BEFORE};
use euc_physics::WorldTransform;
use euc_replication::{NetTeam, Owner, ReplicationRegistry};
use euc_transport::ConnectionId;

/// The clients' automatic and the bots' rifle: one hitscan automatic, no spread, a deep
/// magazine so a fight is never a reload.
const RIFLE: &str = r#"(
    name: "fill_rifle",
    fire_mode: Auto,
    rpm: 600.0,
    delivery: Hitscan(range_m: 100.0),
    damage: (base: 1.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
    mag_size: 10000,
    reload_secs: 0.5,
)"#;

/// Patrols between `a` and `b` while calm; in combat, engages with an attack token and
/// suppresses without one (BEH-07's squad soldier).
const BRAIN: &str = r#"(
    version: 1,
    name: "fill_soldier",
    blackboard: [
        (name: "a", type: Pos),
        (name: "b", type: Pos),
        (name: "attack_token", type: Bool),
        (name: "squad_target", type: Entity),
    ],
    trees: [
        ("patrol", Sequence([
            Succeed(Task(name: "move_to", params: {"key": Key("a"), "arrive_m": Num(0.75)})),
            Task(name: "wait", params: {"ticks": Num(30)}),
            Succeed(Task(name: "move_to", params: {"key": Key("b"), "arrive_m": Num(0.75)})),
            Task(name: "wait", params: {"ticks": Num(30)}),
        ])),
        ("fight", Selector([
            Condition(key: "attack_token", op: IsSet, abort: Both, child: Task(name: "engage", params: {"token": Key("attack_token")})),
            Task(name: "suppress"),
        ])),
    ],
    machine: Some((
        initial: "calm",
        states: [
            (name: "calm", tree: Some("patrol"), transitions: [
                (to: "combat", when: Key(key: "squad_target", op: IsSet)),
            ]),
            (name: "combat", tree: Some("fight"), transitions: [
                (to: "calm", when: Key(key: "squad_target", op: NotSet)),
            ]),
        ],
    )),
)"#;

const CLIENTS: usize = 4;
const BOTS: usize = 12;
/// The stuck window and the time after spawn before a bot is judged.
const STUCK_WINDOW: usize = 240;
const SETTLE_TICKS: u64 = 120;

/// The server's bots: their pawns, weapons and blackboards' token keys.
struct FillBots {
    pawns: Vec<Entity>,
    weapons: Vec<Entity>,
}

impl euc_ecs::Resource for FillBots {}

fn wp(x: f64, z: f64) -> WorldPos {
    euc_gameplay::harness::wp(x, 0.0, z)
}

/// Bot `i`'s team (0 or 1) and lane: team 0 starts at the west end of the open floor, team 1
/// at the east end, in lanes 1.75 m apart so no two bots walk into each other.
fn lane(i: usize) -> (usize, f64, (f64, f64)) {
    let team = i % 2;
    let z = (i / 2) as f64 * 3.5 + team as f64 * 1.75;
    let (from, to) = if team == 0 {
        (-16.0, -4.0)
    } else {
        (-3.0, -15.0)
    };
    (team, z, (from, to))
}

fn arsenal(world: &mut World) -> euc_gameplay_weapons::WeaponId {
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(WeaponDef::from_ron(RIFLE).unwrap(), &tags)
        .unwrap()
}

fn give_rifle(
    world: &mut World,
    reg: &ReplicationRegistry,
    pawn: Entity,
    rifle: euc_gameplay_weapons::WeaponId,
    seed: u64,
) -> Entity {
    let library = world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = world.spawn();
    world
        .insert(weapon, Weapon::new(rifle, pawn, &library).with_seed(seed))
        .unwrap();
    world.insert(pawn, ActiveWeapon(weapon)).unwrap();
    make_networked_weapon(world, weapon, pawn, 0, reg.class("weapon").unwrap()).unwrap();
    weapon
}

/// The server: the clients' pawns armed (clients 0 and 1 on teams 1 and 2), and twelve bots
/// in two squads, each on its own seat, wearing a team badge.
fn fill_server(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    let rifle = arsenal(world);
    for (i, &pawn) in pawns.iter().enumerate() {
        give_rifle(world, reg, pawn, rifle, 0xBE10_0000 + i as u64);
        if i < 2 {
            world.insert(pawn, NetTeam(i as u16 + 1)).unwrap();
        }
    }
    BotsPlugin.install(world);
    let registry = world.resource::<BtTaskRegistry>().unwrap().clone();
    let asset = BrainAsset::cook(&BrainAssetDef::from_ron(BRAIN).unwrap(), &registry).unwrap();
    let layout = asset.layout.clone();
    let brain = world
        .resource_mut::<BrainLibrary>()
        .unwrap()
        .add(asset)
        .unwrap();
    let class = reg.class("pawn").unwrap();
    let squads = [world.spawn(), world.spawn()];
    let mut bots = FillBots {
        pawns: Vec::new(),
        weapons: Vec::new(),
    };
    for i in 0..BOTS {
        let (team, z, (from, to)) = lane(i);
        let yaw = if team == 0 {
            euc_gameplay::harness::FACE_PLUS_X
        } else {
            euc_gameplay::harness::FACE_PLUS_X + std::f32::consts::PI
        };
        let (_, pawn) = spawn_player(
            world,
            PlayerId(100 + i as u64),
            ControllerKind::Bot,
            MovementParams::default(),
            wp(from, z),
            yaw,
        )
        .unwrap();
        make_networked(world, pawn, class).unwrap();
        let weapon = give_rifle(world, reg, pawn, rifle, 0xB0_7000 + i as u64);
        let faction = FactionId(team as u16 + 1);
        let mut bb = Blackboard::new(layout.clone());
        bb.set(layout.key::<WorldPos>("a").unwrap(), wp(from, z));
        bb.set(layout.key::<WorldPos>("b").unwrap(), wp(to, z));
        let mut b = Brain::new(brain);
        b.faction = faction;
        b.squad = Some(squads[team]);
        world.insert(pawn, b).unwrap();
        world.insert(pawn, bb).unwrap();
        world.insert(pawn, BrainActions::default()).unwrap();
        let facing = if team == 0 { 1.0 } else { -1.0 };
        world
            .insert(
                pawn,
                Perception {
                    faction,
                    look_dir: Vec3::new(facing, 0.0, 0.0),
                    // Sight only: the clients' and the other squad's gunfire would otherwise
                    // keep every bot in combat, and the show-and-hide cycle sets the fights.
                    hearing_scale: 0.0,
                    ..Perception::default()
                },
            )
            .unwrap();
        world
            .insert(
                pawn,
                Perceivable {
                    faction,
                    visibility: 0.0,
                    ..Perceivable::default()
                },
            )
            .unwrap();
        world.insert(pawn, NetTeam(team as u16 + 1)).unwrap();
        world
            .insert(
                pawn,
                TeamBadge {
                    value: 200 + i as u32,
                },
            )
            .unwrap();
        seat_bot(world, pawn).expect("a free seat");
        bots.pawns.push(pawn);
        bots.weapons.push(weapon);
    }
    for (team, squad) in squads.into_iter().enumerate() {
        let members = bots
            .pawns
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 2 == team)
            .map(|(_, p)| *p)
            .collect();
        world.insert(squad, Squad { members }).unwrap();
    }
    world.insert_resource(bots);
}

fn fill_client(world: &mut World) {
    arsenal(world);
}

/// Each client walks out along its lane of the course and back, firing down range.
fn client_script(i: usize, t: u64) -> &'static [&'static str] {
    match (t + 50 * i as u64) % 300 {
        0..90 => &["move_forward"],
        90..120 => &["fire"],
        120..200 => &["move_back"],
        200..230 => &["aim", "fire"],
        _ => &[],
    }
}

/// The clients on lanes A, B, C and E of the course, facing +X, beside the bots' lanes: a
/// client walking back runs into the bots there, and a pawn pushed by another pawn is judged on
/// its own motion (ACHT-11).
fn client_place(i: usize) -> (WorldPos, f32) {
    (
        wp(1.0, [0.0, 6.0, 12.0, 18.0][i % 4]),
        euc_gameplay::harness::FACE_PLUS_X,
    )
}

/// Anti-cheat on the server, ticked after the world schedule with every validator, the
/// connected set being the transport's connections and the live seats, as a host runs it.
struct Watch {
    events: Arc<Mutex<Vec<ViolationEvent>>>,
    tally: Arc<Mutex<SeatTally>>,
    counters: Arc<CheckCounters>,
    /// Ticks the seat frames and the client frames were checked, and the misses.
    flags: Arc<Mutex<FlagCheck>>,
    /// When `Some`, each tick's seat frames as they would go on the wire, in seat order.
    seat_bytes: Arc<Mutex<Option<SeatBytes>>>,
    /// Pawns whose current owner must have a frame every tick.
    follow: Arc<Mutex<Vec<Entity>>>,
    server: AntiCheatHandle,
    clients: Vec<IntegrityClient>,
}

/// Each tick's seat frames as wire bytes.
type SeatBytes = Vec<(u64, Vec<u8>)>;

#[derive(Default, Debug)]
struct FlagCheck {
    ticks: u64,
    seat_frames: u64,
    seat_without_bot: u64,
    client_frames: u64,
    client_with_bot: u64,
    missing_seats: u64,
    /// Ticks a followed pawn had an owner, and the ticks that owner had no frame.
    followed: u64,
    owner_without_frame: u64,
}

impl Watch {
    fn attach(scene: &mut Scene) -> Self {
        // The scene's anti-cheat plugin (`common::ac`) runs every engine validator and the
        // integrity monitor; this callback, after the plugin's tick, reads what it filed.
        let installed = installed().expect("a scene built with `with_anticheat`");
        let counters = Arc::clone(&installed.checks.counters);
        let ac = installed.server.clone();
        let schema = intent().layout.schema().clone();
        let events: Arc<Mutex<Vec<ViolationEvent>>> = Arc::default();
        let tally: Arc<Mutex<SeatTally>> = Arc::default();
        let flags: Arc<Mutex<FlagCheck>> = Arc::default();
        let seat_bytes: Arc<Mutex<Option<SeatBytes>>> = Arc::default();
        let follow: Arc<Mutex<Vec<Entity>>> = Arc::default();
        let (bytes_out, follow_in) = (Arc::clone(&seat_bytes), Arc::clone(&follow));
        let world = Arc::clone(&scene.server_world);
        let (out, tally_out, flags_out) =
            (Arc::clone(&events), Arc::clone(&tally), Arc::clone(&flags));
        let mut last = None;
        scene.server.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            11,
            "test.anticheat",
            move |_| {
                let w = world.lock().unwrap();
                let Some(inputs) = w.resource::<ServerInputs>() else {
                    return;
                };
                let tick = inputs.tick;
                if last == Some(tick) {
                    return;
                }
                last = Some(tick);
                let seats = w
                    .resource::<LocalSeats>()
                    .map(|s| s.live().to_vec())
                    .unwrap_or_default();
                {
                    let mut f = flags_out.lock().unwrap();
                    f.ticks += 1;
                    for (conn, frame) in &inputs.by_connection {
                        let bot = frame.flags.contains(InputFrameFlags::BOT);
                        if conn.is_local_seat() {
                            f.seat_frames += 1;
                            f.seat_without_bot += u64::from(!bot);
                        } else {
                            f.client_frames += 1;
                            f.client_with_bot += u64::from(bot);
                        }
                    }
                    f.missing_seats += seats
                        .iter()
                        .filter(|s| !inputs.by_connection.contains_key(s))
                        .count() as u64;
                    for &pawn in follow_in.lock().unwrap().iter() {
                        if let Some(owner) = w.get::<Owner>(pawn) {
                            f.followed += 1;
                            f.owner_without_frame +=
                                u64::from(!inputs.by_connection.contains_key(&owner.0));
                        }
                    }
                }
                if let Some(record) = bytes_out.lock().unwrap().as_mut() {
                    let mut bytes = Vec::new();
                    for seat in &seats {
                        let Some(frame) = inputs.by_connection.get(seat) else {
                            continue;
                        };
                        let mut buf = [0u8; 256];
                        let mut bw = euc_transport::BitWriter::new(&mut buf);
                        frame.write(None, &mut bw, &schema).unwrap();
                        let used = bw.finish();
                        bytes.extend_from_slice(&buf[..used]);
                    }
                    record.push((tick, bytes));
                }
                drop(w);
                out.lock().unwrap().extend(ac.take_events());
                *tally_out.lock().unwrap() = ac.server(|ac| ac.seat_tally().clone()).unwrap();
            },
        );
        Self {
            events,
            tally,
            counters,
            flags,
            seat_bytes,
            follow,
            server: installed.server,
            clients: installed.clients,
        }
    }

    /// Starts keeping each tick's seat frame bytes.
    fn keep_seat_bytes(&self) {
        *self.seat_bytes.lock().unwrap() = Some(Vec::new());
    }

    /// Client events at `severity` or above.
    fn client_events(&self, at_least: Severity) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.severity >= at_least)
            .count()
    }
}

fn fill_scene() -> Scene {
    let scene = Scene::with(
        CLIENTS,
        Link {
            latency_ms: 40.0,
            loss: 0.0,
        },
        false,
        with_anticheat(Setup {
            server: fill_server,
            client: fill_client,
            script_for: Some(client_script),
            place: Some(client_place),
            ..Setup::pawn()
        }),
    );
    BotSeatsPlugin::default()
        .install(&mut scene.server_world.lock().unwrap())
        .unwrap();
    scene
}

/// What a fill run saw, per bot.
struct Run {
    walked: Vec<f64>,
    longest_still: Vec<usize>,
    stuck: Vec<u64>,
    held_token: Vec<bool>,
    spent: Vec<u64>,
    /// The server's frame time (one tick), per tick.
    frame_ns: Vec<u64>,
    /// What every pawn's pushes (ACHT-11) added up to: the metres, the largest in one tick and
    /// the pawn-ticks with one (NETC-20 reports them).
    push_m: f64,
    push_max_m: f64,
    push_ticks: u64,
}

/// Steps `ticks` frames, each bot showing itself for 6 s in every 20 s, and measures each bot.
fn run(scene: &mut Scene, ticks: u64) -> Run {
    let (pawns, weapons) = {
        let w = scene.server_world.lock().unwrap();
        let bots = w.resource::<FillBots>().unwrap();
        (bots.pawns.clone(), bots.weapons.clone())
    };
    let n = pawns.len();
    let token = {
        let w = scene.server_world.lock().unwrap();
        w.get::<Blackboard>(pawns[0])
            .unwrap()
            .layout()
            .key::<bool>("attack_token")
            .unwrap()
    };
    let mut out = Run {
        walked: vec![0.0; n],
        longest_still: vec![0; n],
        stuck: vec![0; n],
        held_token: vec![false; n],
        spent: vec![0; n],
        frame_ns: Vec::new(),
        push_m: 0.0,
        push_max_m: 0.0,
        push_ticks: 0,
    };
    let everyone: Vec<Entity> = pawns.iter().chain(&scene.pawns).copied().collect();
    let mut pushed: Vec<Option<euc_math::DVec3>> = vec![None; everyone.len()];
    let mut last: Vec<Option<WorldPos>> = vec![None; n];
    // Per bot, the last `STUCK_WINDOW` ticks: (metres moved, asked to move more than 1 m away).
    let mut window: Vec<Vec<(f64, bool)>> = vec![Vec::new(); n];
    for t in 0..ticks {
        let shown = t % 1200 >= 600 && t % 1200 < 960;
        {
            let mut w = scene.server_world.lock().unwrap();
            for &p in &pawns {
                if let Some(v) = w.get_mut::<Perceivable>(p) {
                    v.visibility = if shown { 1.0 } else { 0.0 };
                }
            }
        }
        // The server's frame time (its tick): only for the ignored run's report.
        #[allow(clippy::disallowed_methods)]
        let started = Instant::now();
        scene.server.step_frames(1, DT);
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        out.frame_ns.push(started.elapsed().as_nanos() as u64);
        let per = scene.frames_per_tick.max(1);
        for c in &mut scene.clients {
            for _ in 0..per {
                c.app.step_frames(1, DT / f64::from(per));
            }
        }
        let w = scene.server_world.lock().unwrap();
        for (i, &p) in pawns.iter().enumerate() {
            let pos = w.get::<WorldTransform>(p).unwrap().position;
            let step = last[i].map_or(0.0, |l| {
                let d = pos.relative_to(l);
                f64::from(Vec3::new(d.x, 0.0, d.z).length())
            });
            last[i] = Some(pos);
            out.walked[i] += step;
            let actions = w.get::<BrainActions>(p).copied().unwrap_or_default();
            let wants = actions.move_to.is_some_and(|g| {
                let d = g.relative_to(pos);
                Vec3::new(d.x, 0.0, d.z).length() > 1.0
            });
            let win = &mut window[i];
            win.push((step, wants));
            if win.len() > STUCK_WINDOW {
                win.remove(0);
            }
            let still = win.iter().rev().take_while(|(_, w)| *w).count();
            out.longest_still[i] = out.longest_still[i].max(still);
            if t >= SETTLE_TICKS
                && win.len() == STUCK_WINDOW
                && win.iter().all(|(_, w)| *w)
                && win.iter().map(|(m, _)| m).sum::<f64>() < 0.5
            {
                out.stuck[i] += 1;
            }
            if w.get::<Blackboard>(p).is_some_and(|bb| bb.get(token)) {
                out.held_token[i] = true;
            }
        }
        for (i, &e) in weapons.iter().enumerate() {
            out.spent[i] = w.get::<FireBucket>(e).map_or(0, FireBucket::spent);
        }
        for (i, &p) in everyone.iter().enumerate() {
            let now = w.get::<euc_netcode::ServerMotion>(p).map(|m| m.pushed);
            if let (Some(now), Some(last)) = (now, pushed[i]) {
                let d = ((now.x - last.x).powi(2)
                    + (now.y - last.y).powi(2)
                    + (now.z - last.z).powi(2))
                .sqrt();
                if d > 0.0 {
                    out.push_m += d;
                    out.push_max_m = out.push_max_m.max(d);
                    out.push_ticks += 1;
                }
            }
            pushed[i] = now;
        }
    }
    out
}

fn assert_fill(scene: &Scene, watch: &Watch, run: &Run, ticks: u64) {
    println!(
        "pushes: {:.3} m over {} pawn-ticks, largest {:.4} m; rollbacks per client {:?}",
        run.push_m,
        run.push_ticks,
        run.push_max_m,
        (0..scene.clients.len())
            .map(|i| scene.rollbacks(i))
            .collect::<Vec<_>>()
    );
    let tally = watch.tally.lock().unwrap().clone();
    let flags = watch.flags.lock().unwrap();
    let fired = run.spent.iter().filter(|&&s| s > 0).count();
    let info: Vec<_> = tally
        .iter()
        .filter(|((_, _, s), _)| *s == Severity::Info)
        .collect();
    println!(
        "bot fill: {ticks} ticks, {BOTS} bots and {CLIENTS} clients; walked {:?} m; shots {:?}; \
         held a token {:?}; stuck windows {:?}; longest asked-to-move run {:?} ticks",
        run.walked.iter().map(|w| w.round()).collect::<Vec<_>>(),
        run.spent,
        run.held_token,
        run.stuck,
        run.longest_still,
    );
    println!(
        "seat tally: Info {:?}, Review {}, Restrict {}; client events at Review or above {}; \
         movement excess {} (unowned {}); frames {flags:?}",
        info,
        tally.at(Severity::Review),
        tally.at(Severity::Restrict),
        watch.client_events(Severity::Review),
        watch.counters.movement_excess(),
        watch.counters.movement_excess_unowned(),
    );
    for i in 0..BOTS {
        assert_eq!(run.stuck[i], 0, "bot {i} was stuck");
        assert!(run.walked[i] >= 10.0, "bot {i} walked {} m", run.walked[i]);
        if run.held_token[i] {
            assert!(
                run.spent[i] > 0,
                "bot {i} held an attack token and never fired"
            );
        }
    }
    assert!(fired >= 10, "{fired} of {BOTS} bots fired");
    assert_eq!(tally.at(Severity::Review), 0, "{tally:?}");
    assert_eq!(tally.at(Severity::Restrict), 0, "{tally:?}");
    assert_eq!(
        watch.client_events(Severity::Review),
        0,
        "{:?}",
        watch.events.lock().unwrap()
    );
    assert_eq!(watch.counters.movement_excess_unowned(), 0);
    // Every seat had its BOT frame every tick, and no client frame carried BOT.
    assert!(flags.seat_frames >= flags.ticks.saturating_sub(5) * BOTS as u64);
    assert_eq!(flags.seat_without_bot, 0);
    assert_eq!(flags.missing_seats, 0);
    assert!(flags.client_frames > 0);
    assert_eq!(flags.client_with_bot, 0);
    // ACHT-10, M8: integrity is required on this server and a seat never attests, yet no seat
    // joined the monitor (only the clients did), none was sent a policy or a notice, none was
    // disconnected, no integrity finding was filed or tallied for one, and the case book is
    // empty.
    let wire = watch.server.wire_counts();
    println!(
        "integrity: {wire:?}; monitor {:?}",
        watch.server.integrity_counts()
    );
    assert_eq!(watch.server.integrity_counts().connections, CLIENTS as u32);
    assert_eq!(wire.policies_sent, CLIENTS as u64);
    assert_eq!((wire.notices_sent, wire.kicks), (0, 0));
    assert!(tally
        .iter()
        .all(|((kind, _, _), _)| kind != ViolationKind::Integrity));
    assert!(watch
        .events
        .lock()
        .unwrap()
        .iter()
        .all(|e| e.kind != ViolationKind::Integrity));
    let (validators, cases) = watch
        .server
        .server(|ac| (ac.validators().count(), ac.cases().cases().count()))
        .unwrap();
    assert_eq!((validators, cases), (6, 0));
    assert!(watch.clients.iter().all(|c| c.attested()));
    assert_eq!(watch.server.internal_errors(), 0);
    // No case was opened for a seat.
    let w = scene.server_world.lock().unwrap();
    let seats = w.resource::<LocalSeats>().unwrap();
    assert_eq!(seats.len(), BOTS);
    for e in watch.events.lock().unwrap().iter() {
        assert!(
            !matches!(e.subject, SubjectId::Connection(c) if ConnectionId(c).is_local_seat()),
            "a seat's event reached the case book's events: {e:?}"
        );
    }
}

#[test]
fn twelve_bots_and_four_clients_fill_a_minute_clean() {
    let mut scene = fill_scene();
    let watch = Watch::attach(&mut scene);
    scene.connect_and_own();
    let ticks = 60 * u64::from(HZ);
    let run = run(&mut scene, ticks);
    assert_fill(&scene, &watch, &run, ticks);
}

/// The build spec's ten-minute run, in release, with the server's frame time and a projection
/// to behaviour's 48-bot, 128 Hz row.
#[test]
#[ignore = "ten minutes of 12 bots and 4 clients; run in release for the Built note: cargo test -p euc_gameplay_net --release --test bot_fill -- --ignored"]
fn twelve_bots_and_four_clients_fill_ten_minutes_clean() {
    let mut scene = fill_scene();
    let watch = Watch::attach(&mut scene);
    scene.connect_and_own();
    let ticks = 10 * 60 * u64::from(HZ);
    let run = run(&mut scene, ticks);
    assert_fill(&scene, &watch, &run, ticks);
    let mut ns = run.frame_ns.clone();
    ns.sort_unstable();
    let p = |q: f64| Duration::from_nanos(ns[((ns.len() - 1) as f64 * q) as usize]);
    let decide = {
        let w = scene.server_world.lock().unwrap();
        w.system_timings()
            .into_iter()
            .filter(|(name, _)| {
                name.starts_with("ai.") || [BOT_CONTROLLERS, BOT_EYES, BOT_FRAMES].contains(name)
            })
            .map(|(_, n)| n)
            .sum::<u128>()
    };
    let per_tick = decide as f64 / ticks as f64 / 1e6;
    let per_bot = per_tick / BOTS as f64;
    println!(
        "ten-minute fill: server tick p50 {:?}, p99 {:?}; bots' perceive, squads, decide, \
         controllers and frames {per_tick:.4} ms a tick, {per_bot:.4} ms a bot; projected to 48 \
         bots at 128 Hz: {:.3} ms a tick",
        p(0.5),
        p(0.99),
        per_bot * 48.0,
    );
}

/// The order the server ran its systems in, last tick.
fn order(scene: &Scene) -> Vec<&'static str> {
    let w = scene.server_world.lock().unwrap();
    w.last_plan().iter().flatten().copied().collect()
}

#[test]
fn the_bot_frames_run_after_the_bot_controllers_and_before_the_server_step() {
    let mut scene = fill_scene();
    scene.frames(3);
    let order = order(&scene);
    let at = |name: &str| {
        order
            .iter()
            .position(|s| *s == name)
            .unwrap_or_else(|| panic!("{name} is not in {order:?}"))
    };
    let pinned = [BOT_CONTROLLERS, BOT_FRAMES, SERVER_BEFORE].map(at);
    assert!(pinned.is_sorted(), "{pinned:?} in {order:?}");
    // Netcode's take runs before the world schedule: every seat has a frame for this tick.
    let w = scene.server_world.lock().unwrap();
    let inputs = w.resource::<ServerInputs>().unwrap();
    let seats = w.resource::<LocalSeats>().unwrap();
    for s in seats.live() {
        let f = inputs.by_connection.get(s).expect("a frame for every seat");
        assert_eq!(f.tick, inputs.tick);
        assert!(f.flags.contains(InputFrameFlags::BOT));
    }
}

/// The server's record of every predicted pawn after each tick.
fn record(scene: &Scene) -> Vec<(u64, Vec<PawnRow>)> {
    scene
        .server_record
        .lock()
        .unwrap()
        .iter()
        .map(|(t, rows)| (*t, rows.clone()))
        .collect()
}

#[test]
fn two_runs_of_a_bot_session_are_identical() {
    let runs: Vec<_> = (0..2)
        .map(|_| {
            let mut scene = fill_scene();
            let watch = Watch::attach(&mut scene);
            watch.keep_seat_bytes();
            scene.connect_and_own();
            run(&mut scene, 900);
            let buckets: Vec<(u64, Option<u64>)> = {
                let w = scene.server_world.lock().unwrap();
                w.resource::<FillBots>()
                    .unwrap()
                    .weapons
                    .iter()
                    .map(|&wpn| {
                        let b = w.get::<FireBucket>(wpn).expect("a bot weapon's bucket");
                        (b.spent(), b.last_tick())
                    })
                    .collect()
            };
            let bytes = watch.seat_bytes.lock().unwrap().take().unwrap();
            let tally = watch.tally.lock().unwrap().clone();
            (record(&scene), bytes, buckets, tally)
        })
        .collect();
    let (record0, bytes0, buckets0, tally0) = &runs[0];
    assert!(record0.len() > 800);
    // Bots' rows are in every tick's record.
    assert!(record0.iter().all(|(_, rows)| rows.len() >= BOTS));
    // Each run has a shot and a seat finding to compare.
    assert!(buckets0.iter().any(|(spent, _)| *spent > 0), "no bot fired");
    assert!(tally0.iter().next().is_some(), "no seat finding");
    assert!(bytes0.len() > 800 && bytes0.iter().all(|(_, b)| !b.is_empty()));
    let (record1, bytes1, buckets1, tally1) = &runs[1];
    assert_eq!(record0, record1, "the two runs' records differ");
    if let Some(at) = bytes0.iter().zip(bytes1).position(|(a, b)| a != b) {
        panic!("the seat frames differ first at tick {}", bytes0[at].0);
    }
    assert_eq!(bytes0.len(), bytes1.len());
    assert_eq!(buckets0, buckets1, "the bots' fire buckets differ");
    assert_eq!(tally0, tally1, "the seat tallies differ");
}

#[test]
fn a_bots_pawn_and_weapon_reach_clients_and_its_team_and_owner_values_stay_in_bounds() {
    let mut scene = fill_scene();
    scene.connect_and_own();
    scene.frames(60);
    for i in 0..CLIENTS {
        let mut w = scene.clients[i].world.lock().unwrap();
        let remote = w
            .query_filtered::<&NetPawn, Without<Predicted>>()
            .iter(&w)
            .count();
        assert_eq!(remote, BOTS + CLIENTS - 1, "client {i} holds every pawn");
        // Every weapon's binding reaches every client; the owner-only state only its own.
        let bindings = w
            .query_filtered::<Entity, With<NetWeaponBinding>>()
            .iter(&w)
            .count();
        assert_eq!(bindings, BOTS + CLIENTS, "client {i}'s weapons");
        let owned = w
            .query_filtered::<Entity, With<NetWeapon>>()
            .iter(&w)
            .count();
        let seeds = w
            .query_filtered::<Entity, With<NetWeaponSeed>>()
            .iter(&w)
            .count();
        assert_eq!((owned, seeds), (1, 1), "client {i} holds only its own");
        // Team badges: bots on team 1 are 200, 202, ...; on team 2, 201, 203, ...
        let mut badges: Vec<u32> = w
            .query_filtered::<&TeamBadge, Without<Predicted>>()
            .iter(&w)
            .map(|b| b.value)
            .collect();
        badges.sort_unstable();
        let team = match i {
            0 => Some(0),
            1 => Some(1),
            _ => None,
        };
        let want: Vec<u32> = (0..BOTS as u32)
            .filter(|b| team.is_some_and(|t| *b as usize % 2 == t))
            .map(|b| 200 + b)
            .collect();
        assert_eq!(badges, want, "client {i}'s team badges");
    }
}

#[test]
fn a_bots_pawn_is_handed_to_a_client_and_back() {
    let mut scene = fill_scene();
    let watch = Watch::attach(&mut scene);
    scene.connect_and_own();
    scene.frames(60);
    let bot = scene
        .server_world
        .lock()
        .unwrap()
        .resource::<FillBots>()
        .unwrap()
        .pawns[0];
    let conn = scene.conn(3).unwrap();
    watch.follow.lock().unwrap().extend([bot, scene.pawns[3]]);
    // Client 3 leaves its own pawn to a seat and takes the bot's.
    let (seat, own_seat) = {
        let mut w = scene.server_world.lock().unwrap();
        let own = scene.pawns[3];
        let own_seat = hand_to_seat(&mut w, own).expect("a free seat");
        let seat = hand_to_client(&mut w, bot, conn).expect("the bot was seated");
        assert_eq!(w.get::<Owner>(bot), Some(&Owner(conn)));
        assert_eq!(w.get::<Owner>(own), Some(&Owner(own_seat)));
        let seats = w.resource::<LocalSeats>().unwrap();
        assert!(!seats.contains(seat) && seats.contains(own_seat));
        (seat, own_seat)
    };
    assert_ne!(seat, own_seat);
    scene.frames(120);
    // The client predicts the bot's old pawn now, and the seat's frames drive its own.
    let predicted = {
        let mut w = scene.clients[3].world.lock().unwrap();
        w.query_filtered::<&NetPawn, With<Predicted>>()
            .iter(&w)
            .count()
    };
    assert_eq!(predicted, 1);
    {
        let w = scene.server_world.lock().unwrap();
        let inputs = w.resource::<ServerInputs>().unwrap();
        assert!(inputs.by_connection.contains_key(&own_seat));
        assert!(!inputs.by_connection.contains_key(&seat));
    }
    // And back: the bot's pawn returns to a new seat.
    {
        let mut w = scene.server_world.lock().unwrap();
        let back = hand_to_seat(&mut w, bot).expect("a free seat");
        assert_ne!(back, seat, "a refilled seat takes a new generation");
    }
    scene.frames(120);
    // No seat or client reached Review across both hand-overs: the movement track started
    // over on each new owner.
    assert_eq!(watch.tally.lock().unwrap().at(Severity::Review), 0);
    assert_eq!(watch.client_events(Severity::Review), 0);
    // Every tick, before and after each hand-over, each pawn's owner had a frame.
    let f = watch.flags.lock().unwrap();
    assert!(f.followed >= 2 * 240, "{f:?}");
    assert_eq!(f.owner_without_frame, 0, "{f:?}");
}
