//! Views: a camera, a projection, a viewport and a target. The main camera, shadow cascades,
//! captures and editor viewports are all views; features build passes per view.
//!
//! Positions are [`WorldPos`] (f64). Matrices are built relative to the GPU scene's origin,
//! which the renderer keeps near the main camera ([`crate::GpuScene::rebase`]), so the f32 maths
//! on the GPU stays camera-relative and precise far from the world origin.

use euc_math::{Quat, Vec3, WorldPos};
use euc_rhi::Texture;

use crate::math::{look_rotation, Mat4, Mat4Ext};

/// Identifies a view across frames; history textures and previous matrices key on it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewId(pub u32);

/// What a view is for. Shadow views draw depth only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ViewKind {
    #[default]
    Main,
    Shadow,
    Capture,
    Editor,
}

/// A reverse-Z projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// `far: None` is an infinite far plane.
    Perspective {
        fov_y: f32,
        near: f32,
        far: Option<f32>,
    },
    /// `height` metres tall; width follows the viewport aspect.
    Orthographic { height: f32, near: f32, far: f32 },
}

/// Where a view's final image goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewTarget {
    /// A graph texture the renderer keeps until the next frame; read it with
    /// [`crate::Renderer::output`] or [`crate::Renderer::capture`].
    #[default]
    Offscreen,
    /// An existing texture, such as a swapchain image. It must have `COLOR_TARGET` usage and the
    /// renderer's output format.
    Texture(Texture),
}

/// One view of the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub id: ViewId,
    pub kind: ViewKind,
    pub position: WorldPos,
    /// The camera looks down its local −Z with +Y up.
    pub rotation: Quat,
    pub projection: Projection,
    pub width: u32,
    pub height: u32,
    /// Sub-pixel jitter in pixels (+x right, +y down). The view uniforms shift the projection
    /// by it, so geometry lands `jitter` pixels away from where it would; motion vectors stay
    /// free of it. A feature sets it each frame through [`crate::RenderFeature::jitter`].
    pub jitter: [f32; 2],
    pub target: ViewTarget,
}

impl View {
    /// A main perspective view with a 0.1 m near plane and an infinite far plane.
    pub fn perspective(
        id: ViewId,
        position: WorldPos,
        fov_y: f32,
        width: u32,
        height: u32,
    ) -> Self {
        Self {
            id,
            kind: ViewKind::Main,
            position,
            rotation: Quat::IDENTITY,
            projection: Projection::Perspective {
                fov_y,
                near: 0.1,
                far: None,
            },
            width: width.max(1),
            height: height.max(1),
            jitter: [0.0; 2],
            target: ViewTarget::Offscreen,
        }
    }

    /// A shadow view: orthographic, `extent` metres across and `depth` metres deep, `size`
    /// texels square. It renders depth only, into [`crate::SHADOW_DEPTH`].
    pub fn shadow(id: ViewId, position: WorldPos, extent: f32, depth: f32, size: u32) -> Self {
        Self {
            id,
            kind: ViewKind::Shadow,
            position,
            rotation: Quat::IDENTITY,
            projection: Projection::Orthographic {
                height: extent,
                near: 0.0,
                far: depth,
            },
            width: size.max(1),
            height: size.max(1),
            jitter: [0.0; 2],
            target: ViewTarget::Offscreen,
        }
    }

    /// Turns the view to look at `target` with +Y up.
    pub fn looking_at(mut self, target: WorldPos) -> Self {
        let dir = target.relative_to(self.position);
        self.rotation = look_rotation(Vec3::ZERO, dir, Vec3::Y);
        self
    }

    pub fn with_kind(mut self, kind: ViewKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn with_target(mut self, target: ViewTarget) -> Self {
        self.target = target;
        self
    }

    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    /// Clip from view space.
    pub fn projection_matrix(&self) -> Mat4 {
        match self.projection {
            Projection::Perspective { fov_y, near, far } => {
                crate::math::perspective_reverse_z(fov_y, self.aspect(), near, far)
            }
            Projection::Orthographic { height, near, far } => {
                crate::math::orthographic_reverse_z(height, self.aspect(), near, far)
            }
        }
    }

    /// View from world space, with world positions measured from `origin`.
    pub fn view_matrix(&self, origin: WorldPos) -> Mat4 {
        crate::math::view_matrix(self.position.relative_to(origin), self.rotation)
    }

    /// Clip from world space (relative to `origin`).
    pub fn view_proj(&self, origin: WorldPos) -> Mat4 {
        self.projection_matrix() * self.view_matrix(origin)
    }

    /// Clip-space shift for [`Self::jitter`]: left-multiplying a clip-from-world matrix by it moves
    /// every projected point by the jitter in pixels.
    pub fn jitter_matrix(&self) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        // clip.x += jx_ndc * clip.w, clip.y += jy_ndc * clip.w (pixel +y is NDC -y).
        m.cols[3].x = 2.0 * self.jitter[0] / self.width.max(1) as f32;
        m.cols[3].y = -2.0 * self.jitter[1] / self.height.max(1) as f32;
        m
    }

    /// Pixels per metre at `distance` metres: the scale LOD selection and culling use.
    pub fn pixels_per_metre(&self, distance: f32) -> f32 {
        match self.projection {
            Projection::Perspective { fov_y, .. } => {
                self.height as f32 / (2.0 * (fov_y * 0.5).tan() * distance.max(1e-3))
            }
            Projection::Orthographic { height, .. } => self.height as f32 / height.max(1e-6),
        }
    }
}

/// The per-view uniform block every pass can bind at group 0. 496 bytes, std140-compatible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewUniforms {
    pub view_proj: Mat4,
    pub inv_view_proj: Mat4,
    /// Last frame's clip-from-world, for motion vectors and HZB tests. Equal to `view_proj` on a
    /// view's first frame. It carries this frame's jitter, so motion vectors exclude jitter.
    pub prev_view_proj: Mat4,
    pub view: Mat4,
    pub proj: Mat4,
    /// Camera position relative to the scene origin; `w` is 1 for perspective, 0 for ortho.
    pub camera_pos: [f32; 4],
    /// `(width, height, 1/width, 1/height)`.
    pub viewport: [f32; 4],
    /// `(near, far or 0 for infinite, time, frame)`.
    pub params: [f32; 4],
    /// `(jitter x, jitter y, pixels per metre at 1 m, 0)`.
    pub jitter: [f32; 4],
    /// `(debug view, view id, view kind, 0)`.
    pub info: [u32; 4],
    /// Frustum planes from [`Mat4::frustum_planes`].
    pub planes: [[f32; 4]; 6],
}

impl ViewUniforms {
    /// Size of the uniform block in bytes.
    pub const SIZE: u64 = 496;

    /// Uniforms for `view` this frame.
    ///
    /// `view_proj` and `proj` include the view's jitter; `prev_view_proj` is given without
    /// jitter and gets this frame's jitter too.
    pub fn new(
        view: &View,
        origin: WorldPos,
        prev_view_proj: Option<Mat4>,
        frame: u64,
        time: f32,
        debug_view: u32,
    ) -> Self {
        let view_m = view.view_matrix(origin);
        let jitter = view.jitter_matrix();
        let proj = jitter * view.projection_matrix();
        let view_proj = proj * view_m;
        let prev_view_proj = prev_view_proj.map(|m| jitter * m);
        let (near, far, perspective) = match view.projection {
            Projection::Perspective { near, far, .. } => (near, far.unwrap_or(0.0), 1.0),
            Projection::Orthographic { near, far, .. } => (near, far, 0.0),
        };
        let eye = view.position.relative_to(origin);
        let kind = match view.kind {
            ViewKind::Main => 0,
            ViewKind::Shadow => 1,
            ViewKind::Capture => 2,
            ViewKind::Editor => 3,
        };
        Self {
            view_proj,
            inv_view_proj: view_proj.inverse().unwrap_or(Mat4::IDENTITY),
            prev_view_proj: prev_view_proj.unwrap_or(view_proj),
            view: view_m,
            proj,
            camera_pos: [eye.x, eye.y, eye.z, perspective],
            viewport: [
                view.width as f32,
                view.height as f32,
                1.0 / view.width.max(1) as f32,
                1.0 / view.height.max(1) as f32,
            ],
            params: [near, far, time, frame as f32],
            jitter: [
                view.jitter[0],
                view.jitter[1],
                view.pixels_per_metre(1.0),
                0.0,
            ],
            info: [debug_view, view.id.0, kind, 0],
            planes: view_proj.frustum_planes(),
        }
    }

    /// The block as GPU bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::SIZE as usize);
        for m in [
            &self.view_proj,
            &self.inv_view_proj,
            &self.prev_view_proj,
            &self.view,
            &self.proj,
        ] {
            m.to_bytes(&mut out);
        }
        for v in [self.camera_pos, self.viewport, self.params, self.jitter] {
            for f in v {
                out.extend(f.to_le_bytes());
            }
        }
        for u in self.info {
            out.extend(u.to_le_bytes());
        }
        for plane in self.planes {
            for f in plane {
                out.extend(f.to_le_bytes());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3 { x, y, z })
    }

    #[test]
    fn uniforms_are_496_bytes_and_camera_relative() {
        let far = at(1.0e7, 0.0, 1.0e7);
        let view =
            View::perspective(ViewId(3), far, 1.0, 64, 32).looking_at(at(1.0e7, 0.0, 1.0e7 - 10.0));
        let uniforms = ViewUniforms::new(&view, far, None, 7, 0.5, 2);
        assert_eq!(uniforms.to_bytes().len() as u64, ViewUniforms::SIZE);
        assert_eq!(uniforms.camera_pos[..3], [0.0, 0.0, 0.0]);
        assert_eq!(uniforms.info, [2, 3, 0, 0]);
        // A point 10 m ahead projects to the centre of the screen.
        let clip = uniforms.view_proj.clip_point(Vec3::new(0.0, 0.0, -10.0));
        assert!((clip[0] / clip[3]).abs() < 1e-5 && (clip[1] / clip[3]).abs() < 1e-5);
        assert_eq!(uniforms.prev_view_proj, uniforms.view_proj);
    }

    #[test]
    fn jitter_shifts_the_projection_but_not_motion() {
        let mut view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 32);
        view.jitter = [0.25, -0.5];
        let still = ViewUniforms::new(
            &view,
            WorldPos::ORIGIN,
            Some(view.view_proj(WorldPos::ORIGIN)),
            1,
            0.0,
            0,
        );
        let clip = still.view_proj.clip_point(Vec3::new(0.0, 0.0, -10.0));
        // Pixel offset of a point on the axis: +0.25 px right, -0.5 px down (so up).
        let px = clip[0] / clip[3] * 32.0;
        let py = -clip[1] / clip[3] * 16.0;
        assert!(
            (px - 0.25).abs() < 1e-4 && (py + 0.5).abs() < 1e-4,
            "{px} {py}"
        );
        // A still camera has the same jittered matrix this frame and last: zero motion.
        assert_eq!(still.prev_view_proj, still.view_proj);
    }

    #[test]
    fn pixels_per_metre_falls_with_distance() {
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 100, 100);
        assert!(view.pixels_per_metre(1.0) > view.pixels_per_metre(10.0) * 9.9);
        let shadow = View::shadow(ViewId(1), WorldPos::ORIGIN, 20.0, 50.0, 1024);
        assert!((shadow.pixels_per_metre(5.0) - 51.2).abs() < 1e-3);
    }
}
