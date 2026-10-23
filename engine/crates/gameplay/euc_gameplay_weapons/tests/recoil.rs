//! Recoil and spread: the spray pattern, seeded spread, and agreement between two worlds that
//! share a weapon seed (GAME-08).

use euc_ecs::Entity;
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::Vec3;

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

fn held(aim: bool) -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        actions: PawnActions {
            fire: true,
            aim,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    }
}

fn idle() -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        ..MoveIntent::default()
    }
}

fn shooter(edit: impl FnOnce(&mut WeaponDef), seed: u64) -> (TraversalHarness, Entity) {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    h.world
        .insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    def.mag_size = 1000;
    def.ammo_item = None;
    edit(&mut def);
    let tags = h.world.resource::<TagRegistry>().unwrap().clone();
    let id = h
        .world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(def, &tags)
        .unwrap();
    let library = h.world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = h.world.spawn();
    h.world
        .insert(weapon, Weapon::new(id, h.pawn, &library).with_seed(seed))
        .unwrap();
    h.world.insert(h.pawn, ActiveWeapon(weapon)).unwrap();
    (h, weapon)
}

/// Fires for `ticks` and returns every shot's direction.
fn spray(h: &mut TraversalHarness, ticks: u32, aim: bool) -> Vec<Vec3> {
    let mut dirs = Vec::new();
    for _ in 0..ticks {
        h.step(held(aim));
        dirs.extend(h.world.read_events::<WeaponFired>().iter().map(|s| s.dir));
    }
    dirs
}

/// Degrees up from the horizontal and right of +X.
fn angles(d: Vec3) -> (f32, f32) {
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    (d.y.atan2(flat).to_degrees(), d.z.atan2(d.x).to_degrees())
}

fn hash(dirs: &[Vec3]) -> u64 {
    // FNV-1a over the direction bits.
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for d in dirs {
        for v in [d.x, d.y, d.z] {
            for b in v.to_bits().to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    h
}

#[test]
fn spray_follows_the_pattern() {
    // No noise or spread: shot k is the view turned by the sum of the kicks before it.
    let (mut h, _) = shooter(
        |d| {
            d.recoil.noise_deg = 0.0;
            d.spread = SpreadModel::default();
        },
        1,
    );
    let def = WeaponDef::from_ron(RIFLE).unwrap();
    h.step(idle());
    let dirs = spray(&mut h, 60, false);
    assert_eq!(dirs.len(), 10);
    let (mut pitch, mut yaw) = (0.0f32, 0.0f32);
    for (k, d) in dirs.iter().enumerate() {
        let (p, y) = angles(*d);
        assert!(
            (p - pitch).abs() < 0.02 && (y - yaw).abs() < 0.02,
            "shot {k}: ({p}, {y}), expected ({pitch}, {yaw})"
        );
        let kick = def.recoil.kicks[k.min(def.recoil.kicks.len() - 1)];
        pitch += kick.0;
        yaw += kick.1;
    }
    // Releasing the trigger brings the view back and restarts the spray.
    for _ in 0..120 {
        h.step(idle());
    }
    let first = spray(&mut h, 1, false);
    let (p, y) = angles(first[0]);
    assert!(p.abs() < 1e-3 && y.abs() < 1e-3, "({p}, {y})");
}

#[test]
fn recoil_holds_while_the_trigger_is_held() {
    // Recovery only once released: a held spray climbs past the first kick.
    let (mut h, w) = shooter(|d| d.recoil.noise_deg = 0.0, 3);
    h.step(idle());
    spray(&mut h, 30, false);
    let climbed = h.world.get::<Weapon>(w).unwrap().recoil.pitch_deg;
    assert!(climbed > 2.0, "{climbed}");
    h.step(idle());
    assert!(h.world.get::<Weapon>(w).unwrap().recoil.pitch_deg < climbed);
}

#[test]
fn spread_stays_in_its_cone_and_aiming_narrows_it() {
    let worst = |aim: bool| {
        let (mut h, _) = shooter(
            |d| {
                d.recoil = RecoilPattern::default();
                d.spread = SpreadModel {
                    base_deg: 2.0,
                    per_shot_deg: 0.0,
                    max_deg: 2.0,
                    recovery_deg_per_s: 0.0,
                    aim_multiplier: 0.25,
                };
            },
            7,
        );
        h.step(idle());
        spray(&mut h, 600, aim)
            .iter()
            .map(|d| d.dot(Vec3::X).clamp(-1.0, 1.0).acos().to_degrees())
            .fold(0.0f32, f32::max)
    };
    let hip = worst(false);
    let aimed = worst(true);
    assert!(hip <= 2.0 + 1e-3 && hip > 1.5, "hip {hip}");
    assert!(aimed <= 0.5 + 1e-3 && aimed > 0.3, "aimed {aimed}");
}

#[test]
fn spread_blooms_and_recovers() {
    let (mut h, w) = shooter(|_| {}, 9);
    let def = WeaponDef::from_ron(RIFLE).unwrap();
    h.step(idle());
    spray(&mut h, 120, false);
    let r = h.world.get::<Weapon>(w).unwrap().recoil;
    assert_eq!(r.spread_deg(&def.spread, false), def.spread.max_deg);
    for _ in 0..120 {
        h.step(idle());
    }
    let r = h.world.get::<Weapon>(w).unwrap().recoil;
    assert_eq!(r.spread_deg(&def.spread, false), def.spread.base_deg);
}

#[test]
fn spread_seeded_same_on_both_sides() {
    // Two worlds, the "client" and the "server", with the same seed: the same bits.
    let run = |seed| {
        let (mut h, _) = shooter(|_| {}, seed);
        h.step(idle());
        let mut dirs = spray(&mut h, 90, false);
        for _ in 0..30 {
            h.step(idle());
        }
        dirs.extend(spray(&mut h, 90, true));
        dirs
    };
    let client = run(0xC0FFEE);
    let server = run(0xC0FFEE);
    assert_eq!(hash(&client), hash(&server));
    assert_eq!(client.len(), 30);
    assert_ne!(hash(&client), hash(&run(0xBEEF)), "the seed matters");
    // The pure function agrees with what the weapon fired.
    let r = RecoilState::default();
    let first = shot_direction(Vec3::X, &r, 0.3, 0xC0FFEE, 0);
    assert!((first - client[0]).length() < 1e-5);
}

#[test]
fn spray_golden() {
    // The example rifle's first two sprays from seed 42; a change here changes every shot. Strict
    // mode makes the trigonometry the same bits on every platform.
    euc_math::det::set_strict(true);
    let (mut h, _) = shooter(|_| {}, 42);
    h.step(idle());
    let mut dirs = spray(&mut h, 60, false);
    for _ in 0..60 {
        h.step(idle());
    }
    dirs.extend(spray(&mut h, 60, true));
    let golden = hash(&dirs);
    println!("spray golden {golden:#018x}");
    assert_eq!(golden, SPRAY_GOLDEN);
}

const SPRAY_GOLDEN: u64 = 0x5a6c_e808_6627_7f67;

#[test]
fn bad_recoil_and_spread_are_refused() {
    let base = WeaponDef::from_ron(RIFLE).unwrap();
    for edit in [
        (|d: &mut WeaponDef| d.recoil.noise_deg = -1.0) as fn(&mut WeaponDef),
        |d| d.recoil.kicks.push((f32::NAN, 0.0)),
        |d| d.spread.base_deg = -0.5,
        |d| d.spread.max_deg = 120.0,
        |d| d.spread.aim_multiplier = f32::INFINITY,
    ] {
        let mut d = base.clone();
        edit(&mut d);
        assert!(d.validate().is_err());
    }
}
