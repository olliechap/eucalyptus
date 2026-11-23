//! Post volumes and per-camera overrides (POST-09): regions of the world that change the look
//! as a camera moves into them, and overrides a camera carries itself (a cinematic's lens and
//! grade). A view's stack is the base stack, then every volume that reaches the camera in
//! priority order, each blended in by how far inside it the camera is, then the camera's own
//! overrides, then the profile's rules, so no volume can turn on what a game mode forbids.
//!
//! This module is plain data and maths: who owns the volumes (entities, a level file, a
//! cinematic track) is the caller's business, and [`crate::PostHandle::set_volumes`] takes the
//! list.

use std::sync::Arc;

use euc_math::{Quat, Vec3, WorldPos};

use crate::color::{CubeLut, LutSpace, Tonemapper};
use crate::exposure::ExposureMode;
use crate::stack::{PostMaterial, PostStack};

/// The region a volume covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VolumeShape {
    Sphere {
        center: WorldPos,
        radius_m: f32,
    },
    /// A box with any rotation.
    Box {
        center: WorldPos,
        half_extents: Vec3,
        rotation: Quat,
    },
}

impl VolumeShape {
    /// How far outside the shape `position` is, in metres; 0 inside or on it.
    pub fn distance(&self, position: WorldPos) -> f32 {
        match *self {
            VolumeShape::Sphere { center, radius_m } => {
                (position.distance(center) as f32 - radius_m.max(0.0)).max(0.0)
            }
            VolumeShape::Box {
                center,
                half_extents,
                rotation,
            } => {
                let local = rotation.inverse().rotate(position.relative_to(center));
                let over = |v: f32, half: f32| (v.abs() - half.max(0.0)).max(0.0);
                let (dx, dy, dz) = (
                    over(local.x, half_extents.x),
                    over(local.y, half_extents.y),
                    over(local.z, half_extents.z),
                );
                (dx * dx + dy * dy + dz * dz).sqrt()
            }
        }
    }
}

/// The settings a volume or a camera changes. `None` leaves a setting as it is.
///
/// Numbers blend from the stack's value toward the override's by the weight. An effect that is
/// off blends in from nothing: a vignette, grain, chromatic aberration, a LUT, depth of field
/// and motion blur fade in from zero strength as the weight rises. What cannot be blended (the
/// tonemapper, manual exposure, one authored LUT for another) switches at half weight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostOverrides {
    /// Stops added after metering.
    pub exposure_compensation_ev: Option<f32>,
    /// A fixed exposure (manual EV100) in place of the stack's mode; switches at half weight.
    pub exposure_ev100: Option<f32>,
    pub bloom_intensity: Option<f32>,
    pub bloom_threshold: Option<f32>,
    pub white_balance_k: Option<f32>,
    pub tint: Option<f32>,
    pub saturation: Option<f32>,
    pub contrast: Option<f32>,
    pub lift: Option<[f32; 4]>,
    pub gamma: Option<[f32; 4]>,
    pub gain: Option<[f32; 4]>,
    /// An authored LUT and where it applies, at the weight [`Self::lut_weight`] (1 if unset).
    pub lut: Option<(Arc<CubeLut>, LutSpace)>,
    pub lut_weight: Option<f32>,
    /// Switches at half weight.
    pub tonemapper: Option<Tonemapper>,
    pub sharpen: Option<f32>,
    /// `Some(true)` turns depth of field on, its circle of confusion growing with the weight;
    /// `Some(false)` shrinks it and turns it off at full weight.
    pub dof_enabled: Option<bool>,
    pub dof_focus_distance_m: Option<f32>,
    pub dof_aperture_f: Option<f32>,
    /// As [`Self::dof_enabled`], through the shutter angle.
    pub motion_blur_enabled: Option<bool>,
    pub shutter_angle_deg: Option<f32>,
    /// Turns the vignette on at this intensity (0 fades it out).
    pub vignette_intensity: Option<f32>,
    /// Turns chromatic aberration on at this strength.
    pub chromatic_strength: Option<f32>,
    /// Turns film grain on at this intensity.
    pub grain_intensity: Option<f32>,
    /// Post-process materials (MAT-17). Each fades in from nothing to its weight by the
    /// volume's weight, after the stack's own; one already on the stack moves to its weight.
    pub materials: Option<Vec<PostMaterial>>,
}

/// `a` toward `b`; exactly `b` at full weight.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    if t >= 1.0 {
        b
    } else {
        a + (b - a) * t
    }
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| lerp(a[i], b[i], t))
}

/// Blends an effect's strength toward `target`, turning it on when the result is above zero.
/// An effect that is off counts as strength zero.
fn fade(on: &mut bool, strength: &mut f32, target: f32, weight: f32) {
    let from = if *on { *strength } else { 0.0 };
    let value = lerp(from, target.max(0.0), weight);
    if value > 0.0 {
        *on = true;
        *strength = value;
    } else {
        *on = false;
    }
}

impl PostOverrides {
    /// Whether nothing is overridden.
    pub fn is_empty(&self) -> bool {
        *self == PostOverrides::default()
    }

    /// Blends these overrides into `stack` at `weight` (0 leaves it, 1 replaces each overridden
    /// setting). The stack's profile rules are not applied here; [`blend_volumes`] does that
    /// once at the end.
    pub fn apply(&self, stack: &mut PostStack, weight: f32) {
        let w = weight.clamp(0.0, 1.0);
        if w <= 0.0 {
            return;
        }
        let switch = w >= 0.5;
        let blend = |slot: &mut f32, target: Option<f32>| {
            if let Some(target) = target {
                *slot = lerp(*slot, target, w);
            }
        };
        blend(
            &mut stack.exposure.compensation_ev,
            self.exposure_compensation_ev,
        );
        if let (Some(ev100), true) = (self.exposure_ev100, switch) {
            stack.exposure.mode = ExposureMode::Manual { ev100 };
        }
        blend(&mut stack.bloom.intensity, self.bloom_intensity);
        blend(&mut stack.bloom.threshold, self.bloom_threshold);
        let grade = &mut stack.grade;
        blend(&mut grade.white_balance_k, self.white_balance_k);
        blend(&mut grade.tint, self.tint);
        blend(&mut grade.saturation, self.saturation);
        blend(&mut grade.contrast, self.contrast);
        if let Some(lift) = self.lift {
            grade.lift = lerp4(grade.lift, lift, w);
        }
        if let Some(gamma) = self.gamma {
            grade.gamma = lerp4(grade.gamma, gamma, w);
        }
        if let Some(gain) = self.gain {
            grade.gain = lerp4(grade.gain, gain, w);
        }
        if let Some((lut, space)) = &self.lut {
            let target = self.lut_weight.unwrap_or(1.0).clamp(0.0, 1.0);
            let same = grade
                .lut
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, lut) || old == lut)
                && grade.lut_space == *space;
            if same {
                grade.lut_weight = lerp(grade.lut_weight, target, w);
            } else if grade.lut.is_none() {
                // No LUT yet: this one fades in from nothing.
                grade.lut = Some(lut.clone());
                grade.lut_space = *space;
                grade.lut_weight = target * w;
            } else if switch {
                // One LUT for another cannot be blended without baking both.
                grade.lut = Some(lut.clone());
                grade.lut_space = *space;
                grade.lut_weight = target;
            }
        } else if grade.lut.is_some() {
            blend(&mut grade.lut_weight, self.lut_weight);
        }
        if let (Some(tonemapper), true) = (self.tonemapper, switch) {
            grade.tonemapper = tonemapper;
        }
        blend(&mut stack.access.sharpen, self.sharpen);
        for material in self.materials.iter().flatten() {
            let target = material.weight.clamp(0.0, 1.0);
            match stack
                .materials
                .iter_mut()
                .find(|m| m.material == material.material)
            {
                Some(on) => on.weight = lerp(on.weight, target, w),
                None => stack.materials.push(PostMaterial {
                    material: material.material,
                    weight: target * w,
                }),
            }
        }

        // Depth of field: the largest circle of confusion is its strength.
        let dof = &mut stack.dof;
        blend(&mut dof.focus_distance_m, self.dof_focus_distance_m);
        blend(&mut dof.camera.aperture_f, self.dof_aperture_f);
        match self.dof_enabled {
            Some(true) if !dof.enabled => {
                dof.enabled = true;
                dof.max_coc *= w;
            }
            Some(false) if dof.enabled => {
                dof.max_coc *= 1.0 - w;
                dof.enabled = dof.max_coc > 0.0;
            }
            _ => {}
        }
        // Motion blur: the shutter angle is its strength.
        let blur = &mut stack.motion_blur;
        match self.motion_blur_enabled {
            Some(true) => {
                let target = self.shutter_angle_deg.unwrap_or(blur.shutter_angle_deg);
                fade(&mut blur.enabled, &mut blur.shutter_angle_deg, target, w);
            }
            Some(false) => fade(&mut blur.enabled, &mut blur.shutter_angle_deg, 0.0, w),
            None if blur.enabled => blend(&mut blur.shutter_angle_deg, self.shutter_angle_deg),
            None => {}
        }
        let lens = &mut stack.lens;
        if let Some(v) = self.vignette_intensity {
            fade(&mut lens.vignette, &mut lens.vignette_intensity, v, w);
        }
        if let Some(v) = self.chromatic_strength {
            fade(
                &mut lens.chromatic_aberration,
                &mut lens.chromatic_strength,
                v,
                w,
            );
        }
        if let Some(v) = self.grain_intensity {
            fade(&mut lens.grain, &mut lens.grain_intensity, v, w);
        }
    }
}

/// A region of the world that changes the look of a camera inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct PostVolume {
    pub shape: VolumeShape,
    /// Volumes apply in rising priority, so a higher one has the last word; equal priorities
    /// apply in list order.
    pub priority: i16,
    /// How far outside the shape the volume still reaches, its weight falling from 1 on the
    /// shape to 0 at this distance. 0 is a hard edge.
    pub blend_distance_m: f32,
    pub overrides: PostOverrides,
    /// Covers the whole world at full weight, whatever the shape: a level's base look.
    pub unbounded: bool,
}

impl PostVolume {
    /// A volume of `shape` with these overrides, priority 0 and a hard edge.
    pub fn new(shape: VolumeShape, overrides: PostOverrides) -> Self {
        Self {
            shape,
            priority: 0,
            blend_distance_m: 0.0,
            overrides,
            unbounded: false,
        }
    }

    /// How much of the volume a camera at `position` gets: 1 inside, falling to 0 over the
    /// blend distance outside.
    pub fn weight(&self, position: WorldPos) -> f32 {
        if self.unbounded {
            return 1.0;
        }
        let distance = self.shape.distance(position);
        if distance <= 0.0 {
            1.0
        } else if self.blend_distance_m > 0.0 {
            (1.0 - distance / self.blend_distance_m).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// The stack a camera at `position` gets: `base`, then every volume that reaches it in priority
/// order at its weight, then `camera` (a camera's own overrides, at full weight), then the
/// stack's profile rules.
pub fn blend_volumes(
    base: &PostStack,
    volumes: &[PostVolume],
    position: WorldPos,
    camera: Option<&PostOverrides>,
) -> PostStack {
    let mut stack = base.clone();
    let mut reached: Vec<(i16, usize, f32)> = volumes
        .iter()
        .enumerate()
        .filter_map(|(index, volume)| {
            let weight = volume.weight(position);
            (weight > 0.0).then_some((volume.priority, index, weight))
        })
        .collect();
    reached.sort_by_key(|(priority, index, _)| (*priority, *index));
    for (_, index, weight) in reached {
        volumes[index].overrides.apply(&mut stack, weight);
    }
    if let Some(camera) = camera {
        camera.apply(&mut stack, 1.0);
    }
    stack.enforce();
    stack
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;
    use crate::stack::PostProfile;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    fn sphere(x: f64, radius_m: f32) -> VolumeShape {
        VolumeShape::Sphere {
            center: at(x, 0.0, 0.0),
            radius_m,
        }
    }

    fn saturation(value: f32) -> PostOverrides {
        PostOverrides {
            saturation: Some(value),
            ..PostOverrides::default()
        }
    }

    #[test]
    fn shapes_measure_the_distance_outside() {
        let s = sphere(10.0, 2.0);
        assert_eq!(s.distance(at(10.0, 0.0, 0.0)), 0.0);
        assert_eq!(s.distance(at(11.5, 0.0, 0.0)), 0.0);
        assert!((s.distance(at(15.0, 0.0, 0.0)) - 3.0).abs() < 1e-5);
        let b = VolumeShape::Box {
            center: at(0.0, 0.0, 0.0),
            half_extents: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::IDENTITY,
        };
        assert_eq!(b.distance(at(0.9, -1.9, 2.9)), 0.0);
        assert!((b.distance(at(3.0, 0.0, 0.0)) - 2.0).abs() < 1e-5);
        // Off a corner: the straight line to it.
        assert!((b.distance(at(4.0, 6.0, 3.0)) - 5.0).abs() < 1e-5);
        // Turned a quarter about the up axis, the long side lies along x.
        let turned = VolumeShape::Box {
            center: at(0.0, 0.0, 0.0),
            half_extents: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f32::consts::FRAC_PI_2),
        };
        assert!(turned.distance(at(2.9, 0.0, 0.0)) < 1e-4);
        assert!((turned.distance(at(0.0, 0.0, 2.0)) - 1.0).abs() < 1e-4);
        // Far from the origin the distance is still exact to the metre's fraction.
        let far = sphere(1.0e7, 5.0);
        assert!((far.distance(at(1.0e7 + 8.0, 0.0, 0.0)) - 3.0).abs() < 1e-3);
    }

    #[test]
    fn weight_is_one_inside_and_falls_over_the_blend_distance() {
        let mut volume = PostVolume::new(sphere(0.0, 10.0), saturation(0.0));
        assert_eq!(volume.weight(at(3.0, 0.0, 0.0)), 1.0);
        assert_eq!(volume.weight(at(10.5, 0.0, 0.0)), 0.0, "a hard edge");
        volume.blend_distance_m = 4.0;
        assert_eq!(volume.weight(at(10.0, 0.0, 0.0)), 1.0);
        assert!((volume.weight(at(11.0, 0.0, 0.0)) - 0.75).abs() < 1e-5);
        assert!((volume.weight(at(13.0, 0.0, 0.0)) - 0.25).abs() < 1e-5);
        assert_eq!(volume.weight(at(14.0, 0.0, 0.0)), 0.0);
        assert_eq!(volume.weight(at(100.0, 0.0, 0.0)), 0.0);
        volume.unbounded = true;
        assert_eq!(volume.weight(at(1.0e6, 0.0, 0.0)), 1.0);
    }

    #[test]
    fn numbers_blend_by_the_weight_and_no_volume_is_the_base() {
        let base = PostStack::default();
        assert_eq!(blend_volumes(&base, &[], at(0.0, 0.0, 0.0), None), base);
        let mut volume = PostVolume::new(sphere(0.0, 10.0), saturation(0.0));
        volume.blend_distance_m = 10.0;
        volume.overrides.exposure_compensation_ev = Some(2.0);
        volume.overrides.gain = Some([1.0, 0.5, 0.5, 1.0]);
        let volumes = [volume];
        let inside = blend_volumes(&base, &volumes, at(1.0, 0.0, 0.0), None);
        assert_eq!(inside.grade.saturation, 0.0);
        assert_eq!(inside.exposure.compensation_ev, 2.0);
        assert_eq!(inside.grade.gain, [1.0, 0.5, 0.5, 1.0]);
        let halfway = blend_volumes(&base, &volumes, at(15.0, 0.0, 0.0), None);
        assert!((halfway.grade.saturation - 0.5).abs() < 1e-5);
        assert!((halfway.exposure.compensation_ev - 1.0).abs() < 1e-5);
        assert!((halfway.grade.gain[1] - 0.75).abs() < 1e-5);
        // Everything the volume does not name is the base's.
        assert_eq!(halfway.bloom, base.bloom);
        assert_eq!(halfway.grade.contrast, base.grade.contrast);
        let outside = blend_volumes(&base, &volumes, at(25.0, 0.0, 0.0), None);
        assert_eq!(outside, base);
    }

    #[test]
    fn higher_priority_has_the_last_word() {
        let base = PostStack::default();
        let mut low = PostVolume::new(sphere(0.0, 10.0), saturation(0.2));
        let mut high = PostVolume::new(sphere(0.0, 10.0), saturation(1.8));
        high.priority = 5;
        let p = at(0.0, 0.0, 0.0);
        for volumes in [[low.clone(), high.clone()], [high.clone(), low.clone()]] {
            let stack = blend_volumes(&base, &volumes, p, None);
            assert_eq!(stack.grade.saturation, 1.8, "whatever the list order");
        }
        // Equal priorities apply in list order.
        low.priority = 5;
        let stack = blend_volumes(&base, &[high.clone(), low.clone()], p, None);
        assert_eq!(stack.grade.saturation, 0.2);
        // A partly reached high volume blends over the low one's result.
        low.priority = 0;
        high.shape = sphere(20.0, 10.0);
        high.blend_distance_m = 20.0;
        let stack = blend_volumes(&base, &[low, high], p, None);
        assert!(
            (stack.grade.saturation - 1.0).abs() < 1e-5,
            "0.2 half way to 1.8"
        );
    }

    #[test]
    fn effects_fade_in_from_nothing() {
        let base = PostStack::default();
        let overrides = PostOverrides {
            vignette_intensity: Some(0.6),
            grain_intensity: Some(0.1),
            chromatic_strength: Some(0.02),
            dof_enabled: Some(true),
            dof_focus_distance_m: Some(3.0),
            motion_blur_enabled: Some(true),
            shutter_angle_deg: Some(270.0),
            ..PostOverrides::default()
        };
        let mut half = base.clone();
        overrides.apply(&mut half, 0.5);
        assert!(half.lens.vignette && (half.lens.vignette_intensity - 0.3).abs() < 1e-6);
        assert!(half.lens.grain && (half.lens.grain_intensity - 0.05).abs() < 1e-6);
        assert!(half.lens.chromatic_aberration);
        assert!(half.dof.enabled);
        assert!((half.dof.max_coc - base.dof.max_coc * 0.5).abs() < 1e-6);
        assert!(
            (half.dof.focus_distance_m - 4.0).abs() < 1e-5,
            "5 m half way to 3 m"
        );
        assert!(half.motion_blur.enabled);
        assert!((half.motion_blur.shutter_angle_deg - 135.0).abs() < 1e-4);
        let mut full = base.clone();
        overrides.apply(&mut full, 1.0);
        assert_eq!(full.dof.max_coc, base.dof.max_coc);
        assert_eq!(full.motion_blur.shutter_angle_deg, 270.0);
        // And out again: a volume that turns them off.
        let off = PostOverrides {
            vignette_intensity: Some(0.0),
            dof_enabled: Some(false),
            motion_blur_enabled: Some(false),
            ..PostOverrides::default()
        };
        let mut fading = full.clone();
        off.apply(&mut fading, 0.5);
        assert!(fading.lens.vignette && (fading.lens.vignette_intensity - 0.3).abs() < 1e-6);
        assert!(fading.dof.enabled && fading.motion_blur.enabled);
        let mut gone = full.clone();
        off.apply(&mut gone, 1.0);
        assert!(!gone.lens.vignette && !gone.dof.enabled && !gone.motion_blur.enabled);
        // Zero weight changes nothing.
        let mut same = base.clone();
        overrides.apply(&mut same, 0.0);
        assert_eq!(same, base);
    }

    #[test]
    fn what_cannot_blend_switches_at_half_weight() {
        let base = PostStack::default();
        let overrides = PostOverrides {
            tonemapper: Some(Tonemapper::AcesFitted),
            exposure_ev100: Some(9.0),
            ..PostOverrides::default()
        };
        let mut under = base.clone();
        overrides.apply(&mut under, 0.49);
        assert_eq!(under, base);
        let mut over = base.clone();
        overrides.apply(&mut over, 0.5);
        assert_eq!(over.grade.tonemapper, Tonemapper::AcesFitted);
        assert_eq!(over.exposure.mode, ExposureMode::Manual { ev100: 9.0 });
    }

    fn tiny_lut(value: f32) -> Arc<CubeLut> {
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for _ in 0..8 {
            text.push_str(&format!("{value} {value} {value}\n"));
        }
        Arc::new(CubeLut::parse(&text).unwrap())
    }

    #[test]
    fn a_lut_fades_in_and_another_lut_switches() {
        let base = PostStack::default();
        let first = tiny_lut(0.25);
        let look = PostOverrides {
            lut: Some((first.clone(), LutSpace::Log)),
            lut_weight: Some(0.8),
            ..PostOverrides::default()
        };
        let mut half = base.clone();
        look.apply(&mut half, 0.5);
        assert!(half.grade.lut.is_some());
        assert_eq!(half.grade.lut_space, LutSpace::Log);
        assert!((half.grade.lut_weight - 0.4).abs() < 1e-6);
        // The same LUT again blends its weight.
        look.apply(&mut half, 1.0);
        assert!((half.grade.lut_weight - 0.8).abs() < 1e-6);
        // Another LUT takes over at half weight, not before.
        let second = PostOverrides {
            lut: Some((tiny_lut(0.75), LutSpace::Display)),
            ..PostOverrides::default()
        };
        let mut early = half.clone();
        second.apply(&mut early, 0.3);
        assert_eq!(early.grade.lut, Some(first));
        let mut late = half.clone();
        second.apply(&mut late, 0.7);
        assert_eq!(late.grade.lut_space, LutSpace::Display);
        assert_eq!(late.grade.lut_weight, 1.0);
    }

    #[test]
    fn a_cameras_overrides_come_last_and_the_profile_has_the_final_say() {
        let base = PostStack::default();
        let volume = PostVolume::new(sphere(0.0, 10.0), saturation(0.0));
        let camera = PostOverrides {
            saturation: Some(1.4),
            dof_enabled: Some(true),
            vignette_intensity: Some(0.5),
            exposure_compensation_ev: Some(3.0),
            ..PostOverrides::default()
        };
        let p = at(0.0, 0.0, 0.0);
        let stack = blend_volumes(&base, std::slice::from_ref(&volume), p, Some(&camera));
        assert_eq!(stack.grade.saturation, 1.4, "the camera over the volume");
        assert!(stack.dof.enabled && stack.lens.vignette);
        assert!(PostOverrides::default().is_empty() && !camera.is_empty());
        // In the competitive profile neither a volume nor a camera turns on what it forbids,
        // and a ranged setting is pulled back inside.
        let mut competitive = PostStack::default();
        competitive.set_profile(PostProfile::Competitive);
        let stack = blend_volumes(&competitive, &[volume], p, Some(&camera));
        assert!(!stack.dof.enabled && !stack.lens.vignette);
        assert_eq!(stack.exposure.compensation_ev, 1.0);
        assert_eq!(stack.grade.saturation, 1.4, "the grade is not ruled");
    }

    #[test]
    fn a_volume_fades_its_post_materials_in_by_weight() {
        use crate::stack::PostMaterial;
        use euc_renderer::MaterialId;
        let (outline, haze, rain) = (MaterialId(4), MaterialId(7), MaterialId(9));
        let base = PostStack {
            materials: vec![PostMaterial {
                material: outline,
                weight: 1.0,
            }],
            ..PostStack::default()
        };
        let volume = |materials: Vec<PostMaterial>| PostVolume {
            blend_distance_m: 10.0,
            ..PostVolume::new(
                sphere(0.0, 5.0),
                PostOverrides {
                    materials: Some(materials),
                    ..PostOverrides::default()
                },
            )
        };
        let rainy = volume(vec![
            PostMaterial {
                material: haze,
                weight: 0.8,
            },
            PostMaterial {
                material: outline,
                weight: 0.0,
            },
        ]);
        // Inside, the volume's materials are at their weights, after the stack's own.
        let inside = blend_volumes(&base, std::slice::from_ref(&rainy), at(0.0, 0.0, 0.0), None);
        assert_eq!(
            inside.materials,
            vec![
                PostMaterial {
                    material: outline,
                    weight: 0.0
                },
                PostMaterial {
                    material: haze,
                    weight: 0.8
                },
            ]
        );
        // Halfway through the blend, each is halfway from where it was.
        let half = blend_volumes(
            &base,
            std::slice::from_ref(&rainy),
            at(10.0, 0.0, 0.0),
            None,
        );
        assert_eq!(half.materials[0].weight, 0.5);
        assert!((half.materials[1].weight - 0.4).abs() < 1e-6);
        // Outside, nothing changes; a later volume adds after the first.
        let outside = blend_volumes(
            &base,
            std::slice::from_ref(&rainy),
            at(20.0, 0.0, 0.0),
            None,
        );
        assert_eq!(outside.materials, base.materials);
        let wet = volume(vec![PostMaterial {
            material: rain,
            weight: 1.0,
        }]);
        let both = blend_volumes(&base, &[rainy, wet], at(0.0, 0.0, 0.0), None);
        let order: Vec<MaterialId> = both.materials.iter().map(|m| m.material).collect();
        assert_eq!(order, [outline, haze, rain]);
        // A camera's own list applies at full weight.
        let camera = PostOverrides {
            materials: Some(vec![PostMaterial::new(haze)]),
            ..PostOverrides::default()
        };
        let cinematic = blend_volumes(&base, &[], at(0.0, 0.0, 0.0), Some(&camera));
        assert_eq!(cinematic.materials[1], PostMaterial::new(haze));
    }
}
