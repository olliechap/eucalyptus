//! ACHT-02: the fire bucket never refuses an honest shot. The real weapon step fires every fire
//! mode at 60 to 3,600 rpm, at 60 and 128 Hz, held for a minute and tapped at random, with a
//! magazine large enough to fire throughout and with one that reloads under a held trigger, and
//! each shot spends the bucket from the same def's limits: no shot overdraws it.

use euc_ecs::{World, WorldDesc};
use euc_gameplay::{GameplayClock, PawnActions, TagRegistry, TagTable};
use euc_gameplay_net::fire_limits;
use euc_gameplay_weapons::{step_weapon, Weapon, WeaponDef, WeaponLibrary, WeaponStep};
use euc_netcode::FireBucket;

const MODES: [&str; 3] = ["Auto", "Single", "Burst(count: 3)"];
const RPMS: [f32; 4] = [60.0, 600.0, 900.0, 3600.0];
const RATES: [u32; 3] = [30, 60, 128];

fn def(mode: &str, rpm: f32, mag: u16) -> WeaponDef {
    WeaponDef::from_ron(&format!(
        r#"(
            name: "bucket_test",
            fire_mode: {mode},
            rpm: {rpm:.1},
            delivery: Hitscan(range_m: 100.0),
            damage: (base: 10.0, damage_type: "Damage.Bullet", falloff: [], impulse: 0.0),
            mag_size: {mag},
            reload_secs: 0.5,
        )"#
    ))
    .unwrap()
}

/// A seeded generator for the taps.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// Fires `def` for 60 s at `hz`, the trigger held or tapped, and returns (shots, overdraws).
fn run(def: &WeaponDef, hz: u32, held: bool, seed: u64) -> (u64, u64) {
    let tags = TagRegistry::from_table(&TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    })
    .unwrap();
    let mut library = WeaponLibrary::default();
    let id = library.add(def.clone(), &tags).unwrap();
    let mut world = World::new(WorldDesc::default());
    let owner = world.spawn();
    let mut w = Weapon::new(id, owner, &library);
    let def = library.get(id).unwrap();
    let limits = fire_limits(def, hz);
    let mut bucket = FireBucket::default();
    let mut out = WeaponStep::default();
    let mut rng = Lcg(seed);
    let mut down = false;
    let mut shots = 0;
    for tick in 0..u64::from(hz) * 60 {
        let clock = GameplayClock {
            tick,
            tick_dt: 1.0 / hz as f32,
        };
        let fire = if held {
            true
        } else {
            // Taps of 1 to 4 ticks, 0 to 20 ticks apart.
            if rng.below(if down { 3 } else { 10 }) == 0 {
                down = !down;
            }
            down
        };
        let actions = PawnActions {
            fire,
            ..PawnActions::default()
        };
        step_weapon(&mut w, def, actions, u32::MAX, &clock, &mut out);
        for _ in &out.shots {
            shots += 1;
            bucket.spend(&limits, tick, hz);
        }
    }
    (shots, bucket.overdrawn())
}

#[test]
fn an_honest_weapon_step_never_overdraws_its_bucket() {
    let mut cases = 0;
    for mode in MODES {
        for rpm in RPMS {
            for hz in RATES {
                for mag in [4000, 30] {
                    let d = def(mode, rpm, mag);
                    for (held, seed) in [(true, 0), (false, 1), (false, 2), (false, 3)] {
                        let (shots, over) = run(&d, hz, held, seed);
                        assert!(shots > 0, "{mode} {rpm} rpm {hz} Hz fired nothing");
                        assert_eq!(
                            over, 0,
                            "{mode} at {rpm} rpm, {hz} Hz, magazine {mag}, held {held}, seed \
                             {seed}: {over} of {shots} shots overdrew"
                        );
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 3 * 4 * RATES.len() * 2 * 4);
}

#[test]
fn a_step_with_no_cooldown_overdraws() {
    // The injected fault: the cooldown cleared before every tick, so an automatic at 600 rpm
    // fires every tick at 60 Hz.
    let d = def("Auto", 600.0, 4000);
    let tags = TagRegistry::from_table(&TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    })
    .unwrap();
    let mut library = WeaponLibrary::default();
    let id = library.add(d, &tags).unwrap();
    let mut world = World::new(WorldDesc::default());
    let mut w = Weapon::new(id, world.spawn(), &library);
    let def = library.get(id).unwrap();
    let limits = fire_limits(def, 60);
    let mut bucket = FireBucket::default();
    let mut out = WeaponStep::default();
    for tick in 0..600 {
        w.cooldown = 0.0;
        let clock = GameplayClock {
            tick,
            tick_dt: 1.0 / 60.0,
        };
        let actions = PawnActions {
            fire: true,
            ..PawnActions::default()
        };
        step_weapon(&mut w, def, actions, u32::MAX, &clock, &mut out);
        for _ in &out.shots {
            bucket.spend(&limits, tick, 60);
        }
    }
    // 600 shots against 2 + 100 tokens.
    assert!(bucket.overdrawn() >= 490, "{}", bucket.overdrawn());
}
