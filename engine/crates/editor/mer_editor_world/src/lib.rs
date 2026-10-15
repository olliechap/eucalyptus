//! Snap, a gizmo axis, surface placement, an outliner, and a prefab list.
//! The viewport that draws these is still the studio shell's later work.

#![forbid(unsafe_code)]

use mer_math::Vec3;

pub fn snap(value: f32, step: f32) -> f32 {
    if step.abs() <= f32::EPSILON {
        return value;
    }
    (value / step).round() * step
}

#[derive(Clone, Copy, Debug)]
pub struct GizmoAxis {
    pub direction: Vec3,
}

pub fn place_on_surface(origin: Vec3, normal: Vec3, offset: f32) -> Vec3 {
    origin + normal.normalize_or_zero() * offset
}

#[derive(Clone, Debug, Default)]
pub struct Outliner {
    pub names: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Prefab {
    pub name: String,
    pub parts: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_place_and_lists() {
        assert!((snap(1.2, 0.5) - 1.0).abs() < 1e-4);
        let placed = place_on_surface(Vec3::ZERO, Vec3::Y, 2.0);
        assert!((placed.y - 2.0).abs() < 1e-4);
        let mut outliner = Outliner::default();
        outliner.names.push("root".into());
        let prefab = Prefab {
            name: "prop".into(),
            parts: vec!["mesh".into()],
        };
        assert_eq!(outliner.names.len(), 1);
        assert_eq!(prefab.parts.len(), 1);
        let _axis = GizmoAxis { direction: Vec3::X };
    }
}
