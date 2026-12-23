//! The tyre model seam (vehicles spec, Tyre model): what a model is asked, what it answers and
//! which one a game picks. The models are in `tyre_models`.
//!
//! The wheel's frame: forward is where the wheel points, right is to its right, up is the
//! ground's normal. A model sees one contact patch at one instant and has no memory; the lag of
//! a real tyre (its relaxation length) is the wheel step's.

use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::desc::TyreParams;
use crate::tyre_models::{BrushTyre, MagicFormulaTyre};

/// What a tyre model is asked about: one wheel at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TyreContext {
    /// Vertical load on the contact patch, in newtons.
    pub load_n: f32,
    /// Longitudinal slip ratio: 0 rolling freely, positive under drive, negative under braking,
    /// -1 for a locked wheel.
    pub slip_ratio: f32,
    /// Slip angle in radians: the angle between where the wheel points and where it travels,
    /// positive when it travels to the right of where it points.
    pub slip_angle: f32,
    /// The surface's grip multiplier, wetness already applied.
    pub surface_grip: f32,
    /// Camber in radians. No model here reads it: a leaning wheel's thrust comes with the
    /// two-wheelers (VEH-10).
    pub camber: f32,
    /// Speed of the contact patch over the ground, in metres per second. No model here reads it.
    pub speed_mps: f32,
}

/// What a tyre model answers, in the wheel's frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TyreForces {
    /// Longitudinal force in newtons, positive forward.
    pub fx: f32,
    /// Lateral force in newtons, positive to the right: against the slip angle's sign.
    pub fy: f32,
    /// Self-aligning torque about up in newton metres, for steering feedback and haptics:
    /// positive turns the wheel to the left. It turns the wheel towards where it travels.
    pub mz: f32,
}

/// A pluggable tyre model. It must be pure and deterministic: the same parameters and context
/// give the same forces on every machine, with no state of its own (module invariant 1). It
/// answers a context that is not a number with no force (invariant 6).
pub trait TyreModel: Send + Sync + 'static {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces;
    fn name(&self) -> &'static str;
}

/// The models a game can choose for full fidelity (`vehicles.tyre_model`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(path = "euc_vehicles::TyreModelKind")]
pub enum TyreModelKind {
    #[default]
    Brush,
    MagicFormula,
}

impl TyreModelKind {
    pub const ALL: [Self; 2] = [Self::Brush, Self::MagicFormula];

    /// The setting's value for this model, which is also the model's name.
    pub fn key(self) -> &'static str {
        self.model().name()
    }

    /// The model a value of the setting names.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }

    pub fn model(self) -> &'static dyn TyreModel {
        match self {
            Self::Brush => &BrushTyre,
            Self::MagicFormula => &MagicFormulaTyre,
        }
    }
}
