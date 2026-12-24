//! Fading by view (REND-59): instances that opt in lose pixels to a screen-door pattern where
//! they are close to the camera, or where they stand between the camera and something it must
//! keep in sight, such as the player.
//!
//! An instance opts in with [`FLAG_NEAR_FADE`] and [`FLAG_SIGHT_FADE`]; a view says how far and
//! where with [`ViewFade`] in [`View::fade`]. Every main-view pass that draws scene instances
//! tests the same function (`view_faded_out` in [`crate::shaders::VIEW_WGSL`]), so props,
//! materials, skinned characters and crowds fade alike. The test is per pixel, so a long wall
//! opens only where it is in the way and nothing needs sorting, ray casts or a second draw.
//! [`ViewFade::share`] is its CPU twin.
//!
//! Shadows stay whole: a shadow view fades nothing, so a faded prop still darkens the ground.

use euc_math::{Vec3, WorldPos};

use crate::view::{Projection, View};

/// Instance flag: fades where it is close to the camera ([`ViewFade::near`]).
pub const FLAG_NEAR_FADE: u32 = 16;
/// Instance flag: fades where it hides a sight target ([`ViewFade::sight`]). Leave it off what
/// the targets themselves are drawn with, and off floors the camera looks along.
pub const FLAG_SIGHT_FADE: u32 = 32;
/// Most sight targets a view has: the players sharing one screen.
pub const MAX_SIGHT_TARGETS: usize = 4;

/// The fade by distance to the camera. Perspective views only: an orthographic camera has no
/// distance a player would notice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearFade {
    /// Gone at this distance from the camera and nearer, in metres.
    pub gone_m: f32,
    /// Solid at this distance and farther, in metres.
    pub solid_m: f32,
}

/// The fade of what stands between the camera and the targets: a hole of `radius_m` around each
/// target, as wide on screen at any distance as that radius is at the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SightFade {
    /// What to keep in sight, such as the middle of the player's body.
    pub targets: [Option<WorldPos>; MAX_SIGHT_TARGETS],
    /// The hole's radius at the target, in metres.
    pub radius_m: f32,
    /// The width of the hole's soft edge outside the radius, in metres at the target, and of
    /// the ramp towards the target past `clear_m`.
    pub feather_m: f32,
    /// What is nearer than this to the target along the view stays solid, in metres.
    pub clear_m: f32,
    /// The most that fades, 0 to 1. Below 1 a faded wall leaves a trace of itself; a game that
    /// wants the hole to open over time raises it from 0.
    pub amount: f32,
}

impl SightFade {
    /// A 1 m hole around `target` with a 0.5 m edge that leaves a tenth of what is in the way,
    /// and leaves alone what is within 0.75 m of the target.
    pub fn to(target: WorldPos) -> Self {
        Self {
            targets: [Some(target), None, None, None],
            radius_m: 1.0,
            feather_m: 0.5,
            clear_m: 0.75,
            amount: 0.9,
        }
    }

    /// The same fade with `target` in the first free place. A target past
    /// [`MAX_SIGHT_TARGETS`] is left out.
    pub fn and(mut self, target: WorldPos) -> Self {
        if let Some(free) = self.targets.iter_mut().find(|t| t.is_none()) {
            *free = Some(target);
        }
        self
    }
}

/// How a view fades the instances that opted in. The default fades nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewFade {
    /// For instances with [`FLAG_NEAR_FADE`].
    pub near: Option<NearFade>,
    /// For instances with [`FLAG_SIGHT_FADE`].
    pub sight: Option<SightFade>,
}

/// [`ViewFade`] as the view uniforms hold it, with values that are not finite or do nothing
/// turned off.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewFadeUniforms {
    /// `(gone m, solid m, sight targets, sight amount)`; a solid distance of 0 is no near fade.
    pub fade: [f32; 4],
    /// `(radius m, feather m, clear m, 0)`.
    pub sight: [f32; 4],
    /// Each target relative to the scene origin.
    pub targets: [[f32; 4]; MAX_SIGHT_TARGETS],
}

/// The narrowest ramp, so an edge of 0 m is a hard one and not a division by zero.
const MIN_RAMP_M: f32 = 1e-4;

impl ViewFade {
    /// The near fade alone.
    pub fn near(gone_m: f32, solid_m: f32) -> Self {
        Self {
            near: Some(NearFade { gone_m, solid_m }),
            sight: None,
        }
    }

    /// The same fade that also keeps `sight`'s targets in sight.
    pub fn with_sight(mut self, sight: SightFade) -> Self {
        self.sight = Some(sight);
        self
    }

    /// The uniforms for a view whose scene origin is `origin`.
    pub fn uniforms(&self, origin: WorldPos) -> ViewFadeUniforms {
        let mut out = ViewFadeUniforms::default();
        if let Some(near) = self.near
            && near.gone_m.is_finite()
            && near.solid_m.is_finite()
            && near.solid_m > 0.0
        {
            out.fade[0] = near.gone_m.clamp(0.0, near.solid_m);
            out.fade[1] = near.solid_m;
        }
        if let Some(s) = self.sight {
            let sizes = [s.radius_m, s.feather_m, s.clear_m];
            if sizes.iter().all(|v| v.is_finite()) && s.amount > 0.0 {
                let mut count = 0;
                for target in s.targets.iter().flatten() {
                    let t = target.relative_to(origin);
                    if t.x.is_finite() && t.y.is_finite() && t.z.is_finite() {
                        out.targets[count] = [t.x, t.y, t.z, 0.0];
                        count += 1;
                    }
                }
                if count > 0 {
                    out.fade[2] = count as f32;
                    out.fade[3] = s.amount.min(1.0);
                    let [radius, feather, clear] = sizes.map(|v| v.max(0.0));
                    out.sight = [radius, feather, clear, 0.0];
                }
            }
        }
        out
    }

    /// The share of its pixels, 0 to 1, an instance with `flags` loses at `point` in `view`:
    /// the CPU twin of the shaders' `view_fade_share`.
    pub fn share(&self, view: &View, point: WorldPos, flags: u32) -> f32 {
        let u = self.uniforms(view.position);
        let p = point.relative_to(view.position);
        let forward = view.rotation.rotate(-Vec3::Z);
        let perspective = matches!(view.projection, Projection::Perspective { .. });
        let mut share = 0.0f32;
        let [gone, solid, count, amount] = u.fade;
        if flags & FLAG_NEAR_FADE != 0 && solid > 0.0 && perspective {
            share = ((solid - p.length()) / (solid - gone).max(MIN_RAMP_M)).clamp(0.0, 1.0);
        }
        if flags & FLAG_SIGHT_FADE != 0 {
            let [radius, feather, clear, _] = u.sight;
            let ramp = feather.max(MIN_RAMP_M);
            for t in &u.targets[..count as usize] {
                let t = Vec3::new(t[0], t[1], t[2]);
                let (before, miss) = if perspective {
                    let reach = t.length().max(MIN_RAMP_M);
                    let depth = p.dot(t) / reach;
                    if depth <= 0.0 {
                        continue;
                    }
                    (reach - depth, (p * (reach / depth) - t).length())
                } else {
                    let to = t - p;
                    let before = to.dot(forward);
                    (before, (to - forward * before).length())
                };
                let front = ((before - clear) / ramp).clamp(0.0, 1.0);
                let inside = 1.0 - ((miss - radius) / ramp).clamp(0.0, 1.0);
                share = share.max(amount * front * inside);
            }
        }
        share
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::ViewId;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(euc_math::DVec3::new(x, y, z))
    }

    /// A camera at (1000, 2, 5) looking down -Z, far enough out that f32 positions would show.
    fn view() -> View {
        View::perspective(ViewId(0), at(1000.0, 2.0, 5.0), 1.0, 64, 64)
    }

    const BOTH: u32 = FLAG_NEAR_FADE | FLAG_SIGHT_FADE;

    #[test]
    fn the_near_fade_runs_from_gone_to_solid_and_only_for_instances_that_opt_in() {
        let fade = ViewFade::near(1.0, 3.0);
        let share = |d: f64, flags| fade.share(&view(), at(1000.0, 2.0, 5.0 - d), flags);
        assert_eq!(share(0.5, FLAG_NEAR_FADE), 1.0);
        assert_eq!(share(1.0, FLAG_NEAR_FADE), 1.0);
        assert!((share(2.0, FLAG_NEAR_FADE) - 0.5).abs() < 1e-5);
        assert_eq!(share(3.0, FLAG_NEAR_FADE), 0.0);
        assert_eq!(share(0.5, FLAG_SIGHT_FADE), 0.0);
        assert_eq!(share(0.5, 0), 0.0);
        assert_eq!(
            ViewFade::default().share(&view(), at(1000.0, 2.0, 4.9), BOTH),
            0.0
        );
    }

    #[test]
    fn the_sight_fade_opens_a_hole_as_wide_on_screen_wherever_the_wall_stands() {
        let target = at(1000.0, 2.0, -5.0);
        let sight = SightFade {
            amount: 0.8,
            ..SightFade::to(target)
        };
        let fade = ViewFade::default().with_sight(sight);
        let share = |x: f64, z: f64| fade.share(&view(), at(1000.0 + x, 2.0, z), FLAG_SIGHT_FADE);
        // Ten metres to the target: a wall half way has a hole of half the radius.
        assert_eq!(share(0.0, 0.0), 0.8);
        assert!((share(0.49, 0.0) - 0.8).abs() < 1e-5);
        assert!((share(0.625, 0.0) - 0.4).abs() < 1e-3);
        assert_eq!(share(0.76, 0.0), 0.0);
        assert!((share(0.09, 4.0) - 0.8).abs() < 1e-5);
        assert_eq!(share(0.16, 4.0), 0.0);
        // At, just before and past the target, and behind the camera: solid.
        assert_eq!(share(0.0, -4.5), 0.0);
        assert_eq!(share(0.0, -5.0), 0.0);
        assert_eq!(share(0.0, -8.0), 0.0);
        assert_eq!(share(0.0, 6.0), 0.0);
    }

    #[test]
    fn an_orthographic_view_fades_by_sight_and_never_by_distance() {
        let mut view = view();
        view.projection = Projection::Orthographic {
            height: 20.0,
            near: 0.1,
            far: 100.0,
        };
        let fade = ViewFade::near(1.0, 3.0).with_sight(SightFade::to(at(1003.0, 2.0, -5.0)));
        assert_eq!(fade.share(&view, at(1003.0, 2.0, 4.0), BOTH), 0.9);
        assert_eq!(fade.share(&view, at(1003.9, 2.0, 4.0), BOTH), 0.9);
        assert_eq!(fade.share(&view, at(1000.0, 2.0, 4.0), BOTH), 0.0);
        assert_eq!(fade.share(&view, at(1003.0, 2.0, -6.0), BOTH), 0.0);
    }

    #[test]
    fn several_targets_each_get_a_hole_and_a_fifth_is_left_out() {
        let mut sight = SightFade::to(at(998.0, 2.0, -5.0));
        for x in [1002.0, 1006.0, 994.0, 1000.0] {
            sight = sight.and(at(x, 2.0, -5.0));
        }
        let fade = ViewFade::default().with_sight(sight);
        // Half way to each target.
        let share = |x: f64| fade.share(&view(), at(1000.0 + x, 2.0, 0.0), FLAG_SIGHT_FADE);
        for x in [-1.0, 1.0, 3.0, -3.0] {
            assert_eq!(share(x), 0.9, "{x}");
        }
        assert!(share(0.0) < 0.9);
    }

    #[test]
    fn values_that_are_not_finite_fade_nothing() {
        let origin = WorldPos::ORIGIN;
        let off = ViewFadeUniforms::default();
        assert_eq!(ViewFade::near(f32::NAN, 2.0).uniforms(origin), off);
        assert_eq!(ViewFade::near(1.0, f32::INFINITY).uniforms(origin), off);
        assert_eq!(ViewFade::near(0.0, 0.0).uniforms(origin), off);
        let bad = SightFade {
            radius_m: f32::NAN,
            ..SightFade::to(origin)
        };
        assert_eq!(ViewFade::default().with_sight(bad).uniforms(origin), off);
        let none = SightFade {
            amount: f32::NAN,
            ..SightFade::to(origin)
        };
        assert_eq!(ViewFade::default().with_sight(none).uniforms(origin), off);
        let lost = SightFade::to(at(f64::NAN, 0.0, 0.0));
        assert_eq!(ViewFade::default().with_sight(lost).uniforms(origin), off);
    }

    #[test]
    fn the_flags_fit_a_compact_static_instance() {
        assert_eq!(BOTH & !crate::STATIC_FLAG_MASK, 0);
        let used = crate::FLAG_CAST_SHADOW
            | crate::FLAG_HIDDEN
            | crate::FLAG_NO_DECALS
            | crate::FLAG_MIRRORED;
        assert_eq!(BOTH & used, 0);
        let wgsl = crate::shaders::VIEW_WGSL;
        assert!(wgsl.contains(&format!("INSTANCE_NEAR_FADE: u32 = {FLAG_NEAR_FADE}u;")));
        assert!(wgsl.contains(&format!("INSTANCE_SIGHT_FADE: u32 = {FLAG_SIGHT_FADE}u;")));
        assert!(wgsl.contains(&format!(
            "sight_targets: array<vec4<f32>, {MAX_SIGHT_TARGETS}>"
        )));
    }
}
