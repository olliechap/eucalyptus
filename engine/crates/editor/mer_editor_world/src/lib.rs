//! Snap, a gizmo axis, surface placement, an outliner, prefabs, and a top-down preview.
//! The studio draws the loaded mesh in a perspective view. Dragging that view
//! orbits the camera. Gizmos and editor lights are not in that view.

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

#[derive(Clone, Debug)]
pub struct Placed {
    pub name: String,
    pub position: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct PreviewLight {
    pub position: Vec3,
    pub radius: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Viewport {
    pub placed: Vec<Placed>,
    pub lights: Vec<PreviewLight>,
}

impl Viewport {
    pub fn box_preview() -> Self {
        Self {
            placed: vec![Placed {
                name: "box".into(),
                position: Vec3::new(1.0, 0.0, 2.0),
            }],
            lights: vec![PreviewLight {
                position: Vec3::new(1.0, 3.0, 2.0),
                radius: 5.0,
            }],
        }
    }
}

pub fn project_top(point: Vec3) -> (f32, f32) {
    (point.x, point.z)
}

pub fn lights_at(lights: &[PreviewLight], point: Vec3) -> Vec<usize> {
    lights
        .iter()
        .enumerate()
        .filter_map(|(index, light)| {
            let reach = light.radius.max(0.0);
            ((light.position - point).length() <= reach).then_some(index)
        })
        .collect()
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
        let point = Vec3::new(1.0, 0.0, 2.0);
        assert_eq!(project_top(point), (1.0, 2.0));
        let lights = [PreviewLight {
            position: Vec3::new(1.0, 3.0, 2.0),
            radius: 4.0,
        }];
        assert_eq!(lights_at(&lights, point), vec![0]);
        assert!(lights_at(&lights, Vec3::new(20.0, 0.0, 0.0)).is_empty());
    }
}
