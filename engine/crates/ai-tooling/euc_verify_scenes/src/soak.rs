//! `harness:soak` (VER-05): the players stand in pairs inside a walled yard. Each one aims at
//! the nearest player it draws, its partner at the start, walks head-on into it and pushes,
//! backs off, jumps, strafes, sprints, fires a hitscan rifle and reloads, on a 600-tick loop the
//! pair shares. The server
//! runs anti-cheat's server plugin with every engine validator; every client runs the
//! integrity plugin (`DevNull` on a dev server).
//!
//! The scene's state outside the worlds is per thread, as the scene is built and stepped on one:
//! [`set_idle`] lets every script go of its buttons, and [`take_anticheat`] hands over the
//! server's anti-cheat handle once [`setup`]'s server plugins have run.

pub mod records;
pub mod review_trace;
pub mod shot_log;

use std::cell::{Cell, RefCell};

use euc_anticheat::integrity::{anticheat_channels, IntegrityPolicy};
use euc_anticheat::{
    AntiCheatHandle, AntiCheatServerConfig, AntiCheatServerPlugin, AntiCheatSettings, InputLimits,
    MatchId,
};
use euc_anticheat_integrity::{DevNull, IntegrityClientPlugin, ProviderSource};
use euc_ecs::{Entity, With, Without, World};
use euc_gameplay::harness::{wp, GreyboxBuilder};
use euc_gameplay::{eye_of, look_angles_to};
use euc_gameplay_net::harness::{intent, Setup, HZ};
use euc_gameplay_net::{hitreg, make_networked_weapon, NetPawn};
use euc_gameplay_weapons::{ActiveWeapon, Weapon, WeaponId, WeaponLibrary};
use euc_kernel::App;
use euc_math::WorldPos;
use euc_netcode::Predicted;
use euc_physics::{drawn_transform, WorldTransform};
use euc_replication::{ReplicationPlugin, ReplicationRegistry};
use euc_transport::TransportPlugin;

/// The scene's name in every report, so its numbers are never read as a game's.
pub const SCENE: &str = "harness:soak";
/// Ticks in one script loop.
pub const LOOP: u64 = 600;
/// The yard: the course's open floor west of its features, walled on four sides.
pub const YARD_X: (f64, f64) = (-19.0, 8.5);
pub const YARD_Z: (f64, f64) = (-2.0, 20.0);

/// Sets whether every script on this thread lets go of its buttons (the soak's stand-still).
pub fn set_idle(idle: bool) {
    IDLE.with(|i| i.set(idle));
}

/// The anti-cheat handle and validator names the server plugins on this thread installed last,
/// taken: `None` until a server is built, and after it is taken.
pub fn take_anticheat() -> Option<(AntiCheatHandle, Vec<&'static str>)> {
    SERVER.with(|s| s.borrow_mut().take())
}

thread_local! {
    /// Set once the measured time is over: every script lets go of its buttons.
    static IDLE: Cell<bool> = const { Cell::new(false) };
    static SERVER: RefCell<Option<(AntiCheatHandle, Vec<&'static str>)>> = const { RefCell::new(None) };
}

pub fn pair_phase(i: usize) -> u64 {
    37 * (i / 2) as u64
}

/// Each player's buttons at script tick `t`. Both players of a pair keep the same phase, so
/// they walk into each other, push, and back off together before either jumps.
pub fn script(i: usize, t: u64) -> &'static [&'static str] {
    if IDLE.with(Cell::get) {
        return &[];
    }
    match (t + pair_phase(i)) % LOOP {
        0..90 => &["move_forward", "fire"],
        90..96 => &["move_forward"],
        96..120 => &["move_back", "fire"],
        120..126 => &["move_back", "jump"],
        126..150 => &["move_back"],
        150..180 => &["move_left"],
        180..240 => &["move_right", "fire"],
        240..270 => &["move_left"],
        270..330 => &["fire"],
        330..360 => &["move_forward", "sprint"],
        360..420 => &["move_back", "crouch"],
        420..450 => &["move_right"],
        450..510 => &["move_left", "fire"],
        510..540 => &["move_right"],
        540..575 => &["fire"],
        575..580 => &["reload"],
        _ => &[],
    }
}

pub fn moves(buttons: &[&str]) -> bool {
    buttons.iter().any(|b| b.starts_with("move_"))
}

/// Pair `i / 2` along x, 3.2 m apart: one player at z = 5 facing +Z, its partner
/// [`PARTNER_M`] further on facing back.
///
/// The pairs make the soak's pushes on purpose (PHYS-25 PR B, R98 and R109 of
/// `reviews/phys25-prb-measurement-plan-review.md`): a partner is nearer than any other player,
/// so each player aims at its partner and the script's first 90 ticks walk the pair head-on into
/// each other. Every pawn moves against the others' poses from the tick before, so a pair
/// closing in one tick overlaps by design, whatever the controller, and each pushes the other.
/// No pair starts overlapped: partners stand 1.7 m apart at the skins.
pub fn place(i: usize) -> (WorldPos, f32) {
    let x = -16.0 + 3.2 * (i / 2) as f64;
    if i.is_multiple_of(2) {
        (wp(x, 0.0, 5.0), std::f32::consts::PI)
    } else {
        (wp(x, 0.0, 5.0 + PARTNER_M), 0.0)
    }
}

/// How far a player's partner starts from it, metres: under the 3.2 m between pairs, so each
/// player's nearest is its partner.
pub const PARTNER_M: f64 = 2.4;

/// A client's look: at the chest of the nearest other player as this client draws it.
pub fn aim(world: &mut World, _i: usize) -> Option<(f32, f32)> {
    let own = world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()?;
    let at = world.get::<WorldTransform>(own)?.position;
    let remote: Vec<Entity> = world
        .query_filtered::<Entity, (With<NetPawn>, Without<Predicted>)>()
        .iter(world)
        .collect();
    let target = remote
        .into_iter()
        .filter_map(|e| drawn_transform(world, e))
        .min_by(|a, b| {
            a.position
                .relative_to(at)
                .length()
                .total_cmp(&b.position.relative_to(at).length())
        })?;
    let point = target
        .position
        .offset(
            target
                .rotation
                .rotate(euc_math::Vec3::new(0.0, hitreg::CHEST_Y, 0.0)),
        );
    let eye = eye_of(world, own)?;
    Some(look_angles_to(world, own, eye, point))
}

pub fn yard(world: &mut World) {
    let (x0, x1) = YARD_X;
    let (z0, z1) = YARD_Z;
    GreyboxBuilder::new()
        .block(wp(x0 - 1.0, 0.0, z0 - 1.0), wp(x0, 4.0, z1 + 1.0), 0)
        .block(wp(x1, 0.0, z0 - 1.0), wp(x1 + 1.0, 4.0, z1 + 1.0), 0)
        .block(wp(x0, 0.0, z0 - 1.0), wp(x1, 4.0, z0), 0)
        .block(wp(x0, 0.0, z1), wp(x1, 4.0, z1 + 1.0), 0)
        .spawn(world);
}

pub fn server_world(world: &mut World, reg: &ReplicationRegistry, pawns: &[Entity]) {
    yard(world);
    hitreg::arsenal(world);
    let Some(class) = reg.class("weapon") else {
        return;
    };
    let Some(library) = world.resource::<WeaponLibrary>().cloned() else {
        return;
    };
    for (p, &pawn) in pawns.iter().enumerate() {
        let weapon = world.spawn();
        let _ = world.insert(
            weapon,
            Weapon::new(WeaponId(0), pawn, &library).with_seed(0x50AC + p as u64),
        );
        let _ = world.insert(pawn, ActiveWeapon(weapon));
        let _ = make_networked_weapon(world, weapon, pawn, 0, class);
    }
}

pub fn client_world(world: &mut World) {
    yard(world);
    hitreg::arsenal(world);
}

pub fn server_plugins(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    let settings = AntiCheatSettings {
        integrity_required: true,
        heartbeat_s: 5,
        ..AntiCheatSettings::default()
    };
    // A dev server: integrity required, dev attestations accepted. Its accepted set comes from
    // the launch reader a dedicated server uses, which gives a dev server with no
    // `EUC_ACCEPTED_MANIFESTS` an empty set (PKG-13).
    let mut policy = IntegrityPolicy::from_settings(&settings);
    policy.accept_dev = true;
    // Fail closed, loudly, as a dedicated server's launch does: a bad folder named by
    // `EUC_ACCEPTED_MANIFESTS` stops the soak rather than running it without anti-cheat.
    let accepted = euc_anticheat_server::accepted_for_launch(&policy)
        .unwrap_or_else(|err| panic!("the soak server cannot launch: {err}"));
    let mut config = AntiCheatServerConfig::from_settings(MatchId(5), HZ, settings, accepted);
    config.accept_dev = true;
    let Ok(plugin) = AntiCheatServerPlugin::new(replication, transport.poll_time(), config) else {
        return;
    };
    let schema = intent().layout.schema().clone();
    if plugin
        .register_engine_validators(&schema, InputLimits::default())
        .is_err()
        || plugin.install(app).is_err()
    {
        return;
    }
    let validators = plugin
        .handle()
        .server(|s| s.validators().collect::<Vec<_>>())
        .unwrap_or_default();
    SERVER.with(|s| *s.borrow_mut() = Some((plugin.handle(), validators)));
}

pub fn client_plugins(app: &mut App, replication: &ReplicationPlugin, transport: &TransportPlugin) {
    if let Ok(plugin) = IntegrityClientPlugin::new(
        replication,
        transport.poll_time(),
        ProviderSource::Ready(Box::new(DevNull::new())),
    ) {
        let _ = plugin.install(app);
    }
}

/// The scene's setup: the yard, a rifle each, the script, the aim and anti-cheat on both ends.
pub fn setup() -> Setup {
    Setup {
        script: |_| &[],
        server: server_world,
        client: client_world,
        place: Some(place),
        script_for: Some(script),
        aim: Some(aim),
        channels: Some(anticheat_channels),
        server_plugins: Some(server_plugins),
        client_plugins: Some(client_plugins),
        ..Setup::pawn()
    }
}
