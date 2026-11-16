//! The tyre model seam (vehicles spec, Tyre model). VEH-01 declares the trait and its inputs
//! and outputs; the brush, Magic Formula and lookup models arrive with VEH-04.

use crate::desc::TyreParams;

/// What a tyre model is asked about: one wheel at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TyreContext {
    /// Vertical load on the contact patch, in newtons.
    pub load_n: f32,
    /// Longitudinal slip ratio: 0 rolling freely, positive under drive, negative under braking.
    pub slip_ratio: f32,
    /// Slip angle in radians: the angle between where the wheel points and where it travels.
    pub slip_angle: f32,
    /// The surface's grip multiplier, wetness already applied.
    pub surface_grip: f32,
    /// Camber in radians.
    pub camber: f32,
    /// Speed of the contact patch over the ground, in metres per second.
    pub speed_mps: f32,
}

/// What a tyre model answers, in the wheel's frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TyreForces {
    /// Longitudinal force in newtons.
    pub fx: f32,
    /// Lateral force in newtons.
    pub fy: f32,
    /// Self-aligning torque in newton metres, for steering feedback and haptics.
    pub mz: f32,
}

/// A pluggable tyre model. It must be pure and deterministic: the same parameters and context
/// give the same forces on every machine, with no state of its own (module invariant 1).
pub trait TyreModel: Send + Sync + 'static {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces;
    fn name(&self) -> &'static str;
}
