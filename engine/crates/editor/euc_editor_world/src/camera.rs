//! The viewport camera: fly (right mouse and WASD), orbit, pan and zoom (Alt and the mouse),
//! focus on a selection, and the projection the overlay and picking share with the renderer.
//!
//! Positions are `f64`, so the camera works as well a hundred kilometres from the origin as at
//! it. Fly speed grows with the distance to what the camera looks at, so crossing a big level
//! and nudging up to a crate both feel right; `world_editor.camera_speed_scale` multiplies it.

use euc_renderer::{View, ViewId, ViewKind};

use crate::math::{Quatd, Ray, Vec3d};

/// How fast the camera flies with nothing near: metres per second.
pub const BASE_SPEED: f64 = 4.0;
const MIN_PITCH: f64 = -1.553;
const MAX_PITCH: f64 = 1.553;

/// The camera of one viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub position: Vec3d,
    /// Radians about +Y; 0 looks along −Z.
    pub yaw: f64,
    /// Radians about the camera's X; positive looks up.
    pub pitch: f64,
    /// Vertical field of view in degrees.
    pub fov_y_deg: f64,
    /// Metres from the camera to the point it orbits and zooms around.
    pub pivot_distance: f64,
    /// The fly speed multiplier the scroll wheel sets while flying (1 = normal).
    pub speed: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self::looking_at(Vec3d::new(8.0, 6.0, 10.0), Vec3d::ZERO)
    }
}

/// Which keys are held while flying, each −1, 0 or 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlyInput {
    pub forward: f64,
    pub right: f64,
    pub up: f64,
    /// Shift: four times faster.
    pub fast: bool,
}

impl Camera {
    /// A camera at `position` looking at `target`.
    pub fn looking_at(position: Vec3d, target: Vec3d) -> Self {
        let mut camera = Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            fov_y_deg: 60.0,
            pivot_distance: 10.0,
            speed: 1.0,
        };
        camera.look_at(target);
        camera
    }

    /// Turns to look at `target` and makes it the pivot.
    pub fn look_at(&mut self, target: Vec3d) {
        let d = target - self.position;
        let len = d.length();
        if len < 1e-9 || !len.is_finite() {
            return;
        }
        let d = d * (1.0 / len);
        self.yaw = (-d.x).atan2(-d.z);
        self.pitch = d.y.clamp(-1.0, 1.0).asin().clamp(MIN_PITCH, MAX_PITCH);
        self.pivot_distance = len;
    }

    pub fn rotation(&self) -> Quatd {
        Quatd::from_axis_angle(Vec3d::Y, self.yaw) * Quatd::from_axis_angle(Vec3d::X, self.pitch)
    }

    pub fn forward(&self) -> Vec3d {
        self.rotation().rotate(Vec3d::new(0.0, 0.0, -1.0))
    }

    pub fn right(&self) -> Vec3d {
        self.rotation().rotate(Vec3d::X)
    }

    pub fn up(&self) -> Vec3d {
        self.rotation().rotate(Vec3d::Y)
    }

    /// The point the camera orbits and zooms around.
    pub fn pivot(&self) -> Vec3d {
        self.position + self.forward() * self.pivot_distance
    }

    /// Metres per second at the current pivot distance.
    pub fn fly_speed(&self, scale: f64) -> f64 {
        let reach = (self.pivot_distance / 10.0).clamp(0.25, 1.0e5);
        BASE_SPEED * reach * self.speed * scale.max(0.0)
    }

    /// Moves for `dt` seconds with `input` held. The pivot moves with the camera.
    pub fn fly(&mut self, input: FlyInput, dt: f64, scale: f64) {
        let mut speed = self.fly_speed(scale);
        if input.fast {
            speed *= 4.0;
        }
        let step =
            (self.forward() * input.forward + self.right() * input.right + Vec3d::Y * input.up)
                * (speed * dt.clamp(0.0, 0.25));
        if step.is_finite() {
            self.position += step;
        }
    }

    /// Turns the camera in place by a mouse move of `dx`, `dy` pixels.
    pub fn look(&mut self, dx: f64, dy: f64) {
        self.yaw -= dx * 0.005;
        self.pitch = (self.pitch - dy * 0.005).clamp(MIN_PITCH, MAX_PITCH);
    }

    /// Orbits around the pivot by a mouse move of `dx`, `dy` pixels.
    pub fn orbit(&mut self, dx: f64, dy: f64) {
        let pivot = self.pivot();
        self.look(dx, dy);
        self.position = pivot - self.forward() * self.pivot_distance;
    }

    /// Slides the camera and pivot so the point under the mouse follows it, for a viewport
    /// `height` pixels tall.
    pub fn pan(&mut self, dx: f64, dy: f64, height: f64) {
        let metres = self.metres_per_pixel(self.pivot_distance, height);
        let step = self.right() * (-dx * metres) + self.up() * (dy * metres);
        if step.is_finite() {
            self.position += step;
        }
    }

    /// Moves towards the pivot (`steps` > 0) or away from it.
    pub fn zoom(&mut self, steps: f64) {
        let pivot = self.pivot();
        let distance = (self.pivot_distance * 0.85f64.powf(steps)).clamp(0.05, 1.0e7);
        self.pivot_distance = distance;
        self.position = pivot - self.forward() * distance;
    }

    /// Changes the fly speed by scroll `steps` while flying.
    pub fn change_speed(&mut self, steps: f64) {
        self.speed = (self.speed * 1.25f64.powf(steps)).clamp(0.01, 100.0);
    }

    /// Frames a sphere: keeps the direction, moves back until it fills about two thirds of
    /// the view.
    pub fn focus(&mut self, center: Vec3d, radius: f64) {
        let radius = radius.max(0.1);
        let half = (self.fov_y_deg.to_radians() * 0.5).max(0.05);
        let distance = (radius / half.sin()) * 1.2;
        self.pivot_distance = distance;
        self.position = center - self.forward() * distance;
    }

    /// Metres a pixel covers at `distance` in a viewport `height` pixels tall.
    pub fn metres_per_pixel(&self, distance: f64, height: f64) -> f64 {
        let half = (self.fov_y_deg.to_radians() * 0.5).tan();
        2.0 * distance.max(1e-3) * half / height.max(1.0)
    }

    /// The renderer's view of this camera.
    pub fn view(&self, id: ViewId, width: u32, height: u32) -> View {
        let mut view = View::perspective(
            id,
            self.position.to_world(),
            self.fov_y_deg.to_radians() as f32,
            width,
            height,
        )
        .with_kind(ViewKind::Editor);
        view.rotation = self.rotation().to_f32();
        view
    }

    /// Where `p` lands in a `width` × `height` viewport: pixel x, pixel y (down) and the
    /// distance in front of the camera. `None` behind the near plane.
    pub fn project(&self, p: Vec3d, width: f64, height: f64) -> Option<[f64; 3]> {
        let local = self.rotation().conjugate().rotate(p - self.position);
        let depth = -local.z;
        if depth < 0.05 {
            return None;
        }
        let half = (self.fov_y_deg.to_radians() * 0.5).tan();
        let aspect = width / height.max(1.0);
        let nx = local.x / (depth * half * aspect);
        let ny = local.y / (depth * half);
        Some([(nx + 1.0) * 0.5 * width, (1.0 - ny) * 0.5 * height, depth])
    }

    /// The ray through pixel (`x`, `y`) of a `width` × `height` viewport.
    pub fn ray(&self, x: f64, y: f64, width: f64, height: f64) -> Ray {
        let half = (self.fov_y_deg.to_radians() * 0.5).tan();
        let aspect = width / height.max(1.0);
        let nx = (x / width.max(1.0)) * 2.0 - 1.0;
        let ny = 1.0 - (y / height.max(1.0)) * 2.0;
        let local = Vec3d::new(nx * half * aspect, ny * half, -1.0);
        Ray::new(self.position, self.rotation().rotate(local))
    }

    /// The distance along the view axis of a point `distance` metres down the ray through a
    /// pixel: what the depth readback holds.
    pub fn view_depth(&self, ray: &Ray, distance: f64) -> f64 {
        ray.dir.dot(self.forward()) * distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_and_ray_agree() {
        let camera = Camera::looking_at(Vec3d::new(3.0, 4.0, 12.0), Vec3d::new(0.0, 1.0, 0.0));
        let target = Vec3d::new(0.0, 1.0, 0.0);
        let [x, y, depth] = camera.project(target, 800.0, 600.0).unwrap();
        assert!((x - 400.0).abs() < 1e-6 && (y - 300.0).abs() < 1e-6);
        assert!((depth - camera.pivot_distance).abs() < 1e-9);
        let p = Vec3d::new(1.5, -0.25, 2.0);
        let [x, y, depth] = camera.project(p, 800.0, 600.0).unwrap();
        let ray = camera.ray(x, y, 800.0, 600.0);
        let (miss, t) = ray.distance_to_point(p);
        assert!(miss < 1e-9, "{miss}");
        assert!((camera.view_depth(&ray, t) - depth).abs() < 1e-9);
    }

    #[test]
    fn orbit_keeps_the_pivot_and_zoom_moves_towards_it() {
        let mut camera = Camera::default();
        let pivot = camera.pivot();
        camera.orbit(120.0, -40.0);
        assert!(camera.pivot().distance(pivot) < 1e-9);
        let before = camera.pivot_distance;
        camera.zoom(2.0);
        assert!(camera.pivot_distance < before);
        assert!(camera.pivot().distance(pivot) < 1e-9);
        camera.focus(Vec3d::new(5.0, 0.0, 5.0), 1.0);
        assert!(camera.pivot().distance(Vec3d::new(5.0, 0.0, 5.0)) < 1e-9);
    }

    #[test]
    fn fly_speed_grows_with_distance_and_far_from_the_origin() {
        let near = Camera {
            pivot_distance: 2.0,
            ..Camera::default()
        };
        let mut far = near;
        far.pivot_distance = 2000.0;
        assert!(far.fly_speed(1.0) > near.fly_speed(1.0) * 100.0);
        // A hundred kilometres out, a small step still moves the camera exactly.
        let mut camera = Camera::looking_at(
            Vec3d::new(100_000.0, 2.0, -100_000.0),
            Vec3d::new(100_000.0, 0.0, -100_010.0),
        );
        let start = camera.position;
        camera.fly(
            FlyInput {
                forward: 1.0,
                ..FlyInput::default()
            },
            0.01,
            1.0,
        );
        let moved = camera.position.distance(start);
        assert!((moved - camera.fly_speed(1.0) * 0.01).abs() < 1e-9);
    }
}
