//! NETC-17: `#[derive(Interpolated)]` against the hand-written impls of `NetPawn` and
//! `NetProjectile`. A mirror of each type with the derive, field for field, gives the same
//! `interpolate`, `extrapolate` and `pose` bit for bit over a sweep of states, `t` and `dt`.
//! (Moving the real types onto the derive is a follow-up.)

use euc_ecs::Component;
use euc_gameplay_net::{NetMode, NetPawn, NetProjectile};
use euc_math::{Quat, WorldPos};
use euc_netcode::{Interpolated, InterpolatedPose};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

#[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[interpolated(pose)]
struct PawnMirror {
    #[interpolate(hermite = vx)]
    x: f32,
    #[interpolate(hermite = vy)]
    y: f32,
    #[interpolate(hermite = vz)]
    z: f32,
    #[interpolate(angle)]
    yaw: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    #[interpolate(step)]
    mode: NetMode,
    grounded: bool,
    crouched: bool,
    hanging: bool,
}

impl Component for PawnMirror {}

impl InterpolatedPose for PawnMirror {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        Interpolated::pose(&pawn(self)).unwrap()
    }
}

fn pawn(m: &PawnMirror) -> NetPawn {
    NetPawn {
        x: m.x,
        y: m.y,
        z: m.z,
        yaw: m.yaw,
        vx: m.vx,
        vy: m.vy,
        vz: m.vz,
        mode: m.mode,
        grounded: m.grounded,
        crouched: m.crouched,
        hanging: m.hanging,
    }
}

#[derive(Reflect, NetCodec, Replicated, Interpolated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All)]
#[interpolated(pose)]
struct ProjectileMirror {
    #[interpolate(hermite = vx)]
    x: f32,
    #[interpolate(hermite = vy)]
    y: f32,
    #[interpolate(hermite = vz)]
    z: f32,
    vx: f32,
    vy: f32,
    vz: f32,
    age: u32,
    pellet: u8,
}

impl Component for ProjectileMirror {}

impl InterpolatedPose for ProjectileMirror {
    fn interpolated_pose(&self) -> (WorldPos, Quat) {
        Interpolated::pose(&projectile(self)).unwrap()
    }
}

fn projectile(m: &ProjectileMirror) -> NetProjectile {
    NetProjectile {
        x: m.x,
        y: m.y,
        z: m.z,
        vx: m.vx,
        vy: m.vy,
        vz: m.vz,
        age: m.age,
        pellet: m.pellet,
    }
}

/// A deterministic spread of values in `-scale..scale`.
fn value(seed: u64, scale: f32) -> f32 {
    let h = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(17)
        .wrapping_mul(0xBF58_476D_1CE4_E5B9);
    ((h >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * scale
}

const MODES: [NetMode; 4] = [
    NetMode::Walking,
    NetMode::Falling,
    NetMode::Ladder,
    NetMode::External,
];

fn pawn_state(s: u64) -> PawnMirror {
    PawnMirror {
        x: value(s, 900.0),
        y: value(s + 1, 50.0),
        z: value(s + 2, 900.0),
        yaw: value(s + 3, std::f32::consts::PI),
        vx: value(s + 4, 12.0),
        vy: value(s + 5, 12.0),
        vz: value(s + 6, 12.0),
        mode: MODES[(s % 4) as usize],
        grounded: s.is_multiple_of(2),
        crouched: s.is_multiple_of(3),
        hanging: s.is_multiple_of(5),
    }
}

fn projectile_state(s: u64) -> ProjectileMirror {
    ProjectileMirror {
        x: value(s, 900.0),
        y: value(s + 1, 50.0),
        z: value(s + 2, 900.0),
        vx: value(s + 3, 400.0),
        vy: value(s + 4, 400.0),
        vz: value(s + 5, 400.0),
        age: (s % 300) as u32,
        pellet: (s % 9) as u8,
    }
}

const TS: [f32; 6] = [0.0, 0.125, 0.33, 0.5, 0.9, 1.0];
const DTS: [f32; 4] = [1.0 / 60.0, 1.0 / 30.0, 0.05, 0.1];

#[test]
fn the_derive_matches_net_pawns_hand_written_impl() {
    let mut cases = 0;
    for s in 0..80u64 {
        let (a, b) = (pawn_state(s * 11), pawn_state(s * 11 + 7));
        for &t in &TS {
            for &dt in &DTS {
                let derived = PawnMirror::interpolate(&a, &b, t, dt);
                let hand = NetPawn::interpolate(&pawn(&a), &pawn(&b), t, dt);
                assert_eq!(pawn(&derived), hand, "s {s} t {t} dt {dt}");
                assert_eq!(derived.pose(), hand.pose());
                cases += 1;
            }
        }
        for &dt in &DTS {
            let derived = PawnMirror::extrapolate(&a, dt);
            let hand = NetPawn::extrapolate(&pawn(&a), dt);
            assert_eq!(pawn(&derived), hand, "s {s} dt {dt}");
            cases += 1;
        }
    }
    assert!(cases > 2000);
}

#[test]
fn the_derive_matches_net_projectiles_hand_written_impl() {
    for s in 0..80u64 {
        let (a, b) = (projectile_state(s * 13), projectile_state(s * 13 + 5));
        for &t in &TS {
            for &dt in &DTS {
                let derived = ProjectileMirror::interpolate(&a, &b, t, dt);
                let hand = NetProjectile::interpolate(&projectile(&a), &projectile(&b), t, dt);
                assert_eq!(projectile(&derived), hand, "s {s} t {t} dt {dt}");
                assert_eq!(derived.pose(), hand.pose());
            }
        }
        for &dt in &DTS {
            let derived = ProjectileMirror::extrapolate(&a, dt);
            let hand = NetProjectile::extrapolate(&projectile(&a), dt);
            assert_eq!(projectile(&derived), hand, "s {s} dt {dt}");
        }
    }
}
