//! `#[derive(PredictedComponent)]` (NETC-12) against the hand-written impl it replaces, and the
//! reflection attributes it leaves for replication.

use euc_ecs::Component;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{BodyPose, PredictedComponent, PredictedPose, VisualError};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::NetCodec;

const POS_STEP: f32 = 0.001;
const VEL_STEP: f32 = 0.01;

/// `tests/prediction.rs`'s pawn, derived.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
#[predicted(pose)]
struct Derived {
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    x: f32,
    #[net(range = -512.0..=512.0, precision = 0.001)]
    #[predict(tolerance = 0.002)]
    z: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    vx: f32,
    #[net(range = -64.0..=64.0, precision = 0.01)]
    #[predict(tolerance = 0.02)]
    vz: f32,
    grounded: bool,
    #[reflect(skip)]
    scratch: u32,
}
impl Component for Derived {}

impl PredictedPose for Derived {
    fn pose_error(old: &Self, new: &Self) -> VisualError {
        VisualError {
            translation: Vec3::new(new.x - old.x, 0.0, new.z - old.z),
            rotation: Quat::IDENTITY,
        }
    }

    fn pose_body(&self) -> Option<BodyPose> {
        Some(BodyPose {
            position: WorldPos(DVec3::new(f64::from(self.x), 0.0, f64::from(self.z))),
            rotation: Quat::IDENTITY,
            linear: Vec3::new(self.vx, 0.0, self.vz),
            angular: Vec3::ZERO,
        })
    }
}

/// The hand-written impl, as `tests/prediction.rs` had it (plus `grounded`).
fn hand_matches(p: &Derived, s: &Derived) -> bool {
    (p.x - s.x).abs() <= 2.0 * POS_STEP
        && (p.z - s.z).abs() <= 2.0 * POS_STEP
        && (p.vx - s.vx).abs() <= 2.0 * VEL_STEP
        && (p.vz - s.vz).abs() <= 2.0 * VEL_STEP
        && p.grounded == s.grounded
}

/// An exact compare, with no `#[predict]`.
#[derive(Reflect, NetCodec, Replicated, PredictedComponent, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = OwnerOnly)]
#[predicted]
enum Mode {
    Walk,
    Climb(#[net(range = 0..=7)] u8),
}
impl Component for Mode {}

/// xorshift64.
struct Xs(u64);

impl Xs {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// Within ±`span` of 0, often right at a tolerance edge.
    fn f(&mut self, span: f32) -> f32 {
        match self.next() % 4 {
            0 => 0.0,
            1 => span,
            2 => -span,
            _ => ((self.next() % 20_001) as f32 / 10_000.0 - 1.0) * span,
        }
    }
}

#[test]
fn the_derive_matches_the_hand_written_impl() {
    let mut rng = Xs(0x5EED);
    let mut both = [0u32; 2];
    for _ in 0..20_000 {
        let s = Derived {
            x: rng.f(500.0),
            z: rng.f(500.0),
            vx: rng.f(60.0),
            vz: rng.f(60.0),
            grounded: rng.next().is_multiple_of(2),
            scratch: rng.next() as u32,
        };
        let p = Derived {
            x: s.x + rng.f(3.0 * POS_STEP),
            z: s.z + rng.f(3.0 * POS_STEP),
            vx: s.vx + rng.f(3.0 * VEL_STEP),
            vz: s.vz + rng.f(3.0 * VEL_STEP),
            grounded: if rng.next().is_multiple_of(8) {
                !s.grounded
            } else {
                s.grounded
            },
            scratch: rng.next() as u32,
        };
        let derived = Derived::matches(&p, &s);
        assert_eq!(derived, hand_matches(&p, &s), "{p:?} vs {s:?}");
        both[usize::from(derived)] += 1;
    }
    // Both outcomes are exercised.
    assert!(both[0] > 1_000 && both[1] > 200, "{both:?}");

    let a = Derived {
        x: 1.0,
        z: 2.0,
        vx: 3.0,
        vz: 4.0,
        grounded: true,
        scratch: 0,
    };
    let b = Derived { x: 1.5, ..a };
    assert_eq!(
        Derived::visual_error(&a, &b),
        Some(Derived::pose_error(&a, &b))
    );
    assert_eq!(PredictedComponent::body_pose(&b), b.pose_body());
}

#[test]
fn an_enum_compares_exactly_and_carries_no_pose() {
    assert!(Mode::matches(&Mode::Climb(3), &Mode::Climb(3)));
    assert!(!Mode::matches(&Mode::Climb(3), &Mode::Climb(4)));
    assert!(!Mode::matches(&Mode::Walk, &Mode::Climb(0)));
    assert_eq!(Mode::visual_error(&Mode::Walk, &Mode::Climb(1)), None);
    assert_eq!(Mode::Walk.body_pose(), None);
}

/// Reflection stores the marker and the tolerances, which replication reads (REPL-25).
#[test]
fn reflection_stores_the_predicted_attributes() {
    let info = Derived::type_info();
    let keys: Vec<(&str, Option<&str>)> = info.attrs.iter().map(|a| (a.key, a.value)).collect();
    assert!(keys.contains(&("predicted", None)), "{keys:?}");
    assert!(keys.contains(&("predicted.pose", None)), "{keys:?}");
    assert!(keys.contains(&("replicated", None)), "{keys:?}");
    let x: Vec<(&str, Option<&str>)> = info
        .field("x")
        .unwrap()
        .attrs
        .iter()
        .map(|a| (a.key, a.value))
        .collect();
    assert!(x.contains(&("predict.tolerance", Some("0.002"))), "{x:?}");
    assert!(x.contains(&("net.precision", Some("0.001"))), "{x:?}");
    let grounded = info.field("grounded").unwrap().attrs;
    assert!(grounded.iter().all(|a| !a.key.starts_with("predict")));

    let mode: Vec<&str> = Mode::type_info().attrs.iter().map(|a| a.key).collect();
    assert!(mode.contains(&"predicted"), "{mode:?}");
}
