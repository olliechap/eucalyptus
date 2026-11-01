//! User parameters a running effect can take (VFX-18): their ids and the values that may be set.

use serde::{Deserialize, Serialize};

use crate::graph::{ParamType, ParamValue};

/// User parameters one fused kernel reads at run time, one `vec4` each.
pub const MAX_USER_PARAMS: usize = 16;

/// A user parameter's id: FNV-1a 32 of its name, as the impact table's `ImpactKind`. Loading
/// refuses two names with one id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ParamId(pub u32);

impl ParamId {
    pub const fn from_name(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash: u32 = 0x811c_9dc5;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u32;
            hash = hash.wrapping_mul(0x0100_0193);
            i += 1;
        }
        ParamId(hash)
    }
}

/// A value a running effect can take. Curves, choices and materials stay compile-time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum VfxParamValue {
    Float(f32),
    Int(i32),
    Bool(bool),
    Vec3([f32; 3]),
    Color([f32; 4]),
}

impl VfxParamValue {
    pub fn ty(&self) -> ParamType {
        match self {
            VfxParamValue::Float(_) => ParamType::Float,
            VfxParamValue::Int(_) => ParamType::Int,
            VfxParamValue::Bool(_) => ParamType::Bool,
            VfxParamValue::Vec3(_) => ParamType::Vec3,
            VfxParamValue::Color(_) => ParamType::Color,
        }
    }

    /// The graph value it stands for.
    pub fn to_param(self) -> ParamValue {
        match self {
            VfxParamValue::Float(v) => ParamValue::Float(v),
            VfxParamValue::Int(v) => ParamValue::Int(i64::from(v)),
            VfxParamValue::Bool(v) => ParamValue::Bool(v),
            VfxParamValue::Vec3([x, y, z]) => ParamValue::Vec3((x, y, z)),
            VfxParamValue::Color([r, g, b, a]) => ParamValue::Color((r, g, b, a)),
        }
    }

    /// The settable form of a graph value: `None` for curves, choices, materials and integers
    /// outside `i32`.
    pub fn from_param(value: &ParamValue) -> Option<Self> {
        Some(match value {
            ParamValue::Float(v) => VfxParamValue::Float(*v),
            ParamValue::Int(v) => VfxParamValue::Int(i32::try_from(*v).ok()?),
            ParamValue::Bool(v) => VfxParamValue::Bool(*v),
            ParamValue::Vec3((x, y, z)) => VfxParamValue::Vec3([*x, *y, *z]),
            ParamValue::Color((r, g, b, a)) => VfxParamValue::Color([*r, *g, *b, *a]),
            ParamValue::Curve(_)
            | ParamValue::ColorCurve(_)
            | ParamValue::Choice(_)
            | ParamValue::Material(_) => return None,
        })
    }

    /// The `vec4` a fused kernel reads: a float in `x`, a vector in `xyz`, a colour in all four.
    /// Integers and booleans are read on the CPU only and pack as their float value.
    pub fn to_vec4(self) -> [f32; 4] {
        match self {
            VfxParamValue::Float(v) => [v, 0.0, 0.0, 0.0],
            VfxParamValue::Int(v) => [v as f32, 0.0, 0.0, 0.0],
            VfxParamValue::Bool(v) => [f32::from(u8::from(v)), 0.0, 0.0, 0.0],
            VfxParamValue::Vec3([x, y, z]) => [x, y, z, 0.0],
            VfxParamValue::Color(c) => c,
        }
    }

    /// Whether every component is finite.
    pub fn is_finite(self) -> bool {
        self.to_vec4().iter().all(|v| v.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_id_is_fnv1a() {
        assert_eq!(ParamId::from_name("").0, 0x811c_9dc5);
        assert_eq!(ParamId::from_name("a").0, 0xe40c_292c);
        // A known FNV-1a 32 collision, which loading refuses.
        assert_eq!(
            ParamId::from_name("costarring"),
            ParamId::from_name("liquid")
        );
    }

    #[test]
    fn settable_values_round_trip() {
        for v in [
            VfxParamValue::Float(1.5),
            VfxParamValue::Int(-3),
            VfxParamValue::Bool(true),
            VfxParamValue::Vec3([1.0, 2.0, 3.0]),
            VfxParamValue::Color([0.1, 0.2, 0.3, 0.4]),
        ] {
            assert_eq!(VfxParamValue::from_param(&v.to_param()), Some(v));
            assert_eq!(v.to_param().ty(), v.ty());
        }
        assert_eq!(
            VfxParamValue::from_param(&ParamValue::Curve(vec![(0.0, 1.0)])),
            None
        );
    }
}
