//! `VehicleInput`: what a driver asks of a vehicle for one tick (vehicles spec, Public API
//! sketch).

use euc_ecs::Component;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// A gear change asked for this tick. One asked for during a shift waits for its end; of several
/// the last counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::GearRequest")]
pub enum GearRequest {
    #[default]
    None,
    Up,
    Down,
    /// A gear by number: -1 reverse, 0 neutral, 1 and up forward.
    Set(i32),
}

/// One switch per assist layer. In [`VehicleInput::assists_override`] it replaces the
/// description's [`crate::AssistDesc`] switches for the tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::AssistMask")]
#[serde(default)]
pub struct AssistMask {
    pub abs: bool,
    pub tcs: bool,
    pub esc: bool,
    pub steering: bool,
    pub countersteer: bool,
    /// Two-wheelers: somebody holds it up. A parked one keeps it on, as its stand.
    pub balance: bool,
}

impl AssistMask {
    /// Every assist on.
    pub const ALL: Self = Self {
        abs: true,
        tcs: true,
        esc: true,
        steering: true,
        countersteer: true,
        balance: true,
    };
    /// Every assist off.
    pub const NONE: Self = Self {
        abs: false,
        tcs: false,
        esc: false,
        steering: false,
        countersteer: false,
        balance: false,
    };
}

/// Control input for one tick. Gameplay writes it, for players and for behaviour's `Drive`
/// requests; vehicles reads it and never writes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::VehicleInput")]
#[serde(default)]
pub struct VehicleInput {
    /// 0 to 1.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub throttle: f32,
    /// 0 to 1.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub brake: f32,
    /// -1 (full left) to 1 (full right).
    #[reflect(hint(range(min = -1, max = 1)))]
    pub steer: f32,
    pub handbrake: bool,
    /// 0 (engaged) to 1 (pedal down). Manual gearboxes only.
    #[reflect(hint(range(min = 0, max = 1)))]
    pub clutch: f32,
    pub gear_request: GearRequest,
    /// Aircraft: -1 to 1.
    #[reflect(hint(range(min = -1, max = 1)))]
    pub collective: f32,
    #[reflect(hint(range(min = -1, max = 1)))]
    pub pitch: f32,
    #[reflect(hint(range(min = -1, max = 1)))]
    pub roll: f32,
    #[reflect(hint(range(min = -1, max = 1)))]
    pub yaw: f32,
    /// Replaces the description's assist switches for this tick.
    pub assists_override: Option<AssistMask>,
}

impl Component for VehicleInput {}

impl VehicleInput {
    /// The input with every axis in its range and no NaN or infinity: a non-finite axis reads
    /// as 0. The step sanitises what it is given, so a bad writer cannot put a NaN into the
    /// simulation (module invariant 6).
    pub fn sanitised(self) -> Self {
        fn unit(value: f32) -> f32 {
            if value.is_finite() {
                value.clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
        fn signed(value: f32) -> f32 {
            if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }
        Self {
            throttle: unit(self.throttle),
            brake: unit(self.brake),
            steer: signed(self.steer),
            handbrake: self.handbrake,
            clutch: unit(self.clutch),
            gear_request: self.gear_request,
            collective: signed(self.collective),
            pitch: signed(self.pitch),
            roll: signed(self.roll),
            yaw: signed(self.yaw),
            assists_override: self.assists_override,
        }
    }
}
