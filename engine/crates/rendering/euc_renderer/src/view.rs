//! Views: a camera, a projection, a viewport and a target. The main camera, shadow cascades,
//! captures and editor viewports are all views; features build passes per view.
//!
//! Positions are [`WorldPos`] (f64). Matrices are built relative to the GPU scene's origin,
//! which the renderer keeps near the main camera ([`crate::GpuScene::rebase`]), so the f32 maths
//! on the GPU stays camera-relative and precise far from the world origin.

use euc_math::{Quat, Vec3, WorldPos};
use euc_rhi::{Format, Texture};

use crate::graph::GraphTextureDesc;
use crate::math::{look_rotation, Mat4, Mat4Ext};
use crate::view_fade::{ViewFade, ViewFadeUniforms};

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
    /// The render size: what the scene is drawn at. Callers set it to the output size; in a
    /// frame the renderer scales it by [`crate::RenderFeature::render_scale`] and keeps the
    /// output size in [`Self::output_width`] and [`Self::output_height`].
    pub width: u32,
    pub height: u32,
    /// The size of the view's output (`scene.output`), set by the renderer from `width` and
    /// `height` at the start of a frame. Equal to them at native scale.
    pub output_width: u32,
    pub output_height: u32,
    /// The size render-size textures are allocated at ([`Self::render_desc`]): the render size
    /// at the largest scale the view can take this frame
    /// ([`crate::RenderFeature::max_render_scale`]), set by the renderer. The scene is drawn in
    /// its top-left `width` by `height` rectangle, so a dynamic-resolution step allocates
    /// nothing. Equal to the render size unless a feature asks for more.
    pub alloc_width: u32,
    pub alloc_height: u32,
    /// Sub-pixel jitter in pixels (+x right, +y down). The view uniforms shift the projection
    /// by it, so geometry lands `jitter` pixels away from where it would; motion vectors stay
    /// free of it. A feature sets it each frame through [`crate::RenderFeature::jitter`].
    pub jitter: [f32; 2],
    /// Moves the picture by these fractions of the screen, right and down, without turning the
    /// camera (REND-66): what it looks at lands off the middle and straight lines stay straight.
    /// Held to half a screen either way.
    pub lens_shift: [f32; 2],
    pub target: ViewTarget,
    /// How the view fades the instances that opted in with [`crate::FLAG_NEAR_FADE`] and
    /// [`crate::FLAG_SIGHT_FADE`]. The default fades nothing.
    pub fade: ViewFade,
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
            output_width: width.max(1),
            output_height: height.max(1),
            alloc_width: width.max(1),
            alloc_height: height.max(1),
            jitter: [0.0; 2],
            lens_shift: [0.0; 2],
            target: ViewTarget::Offscreen,
            fade: ViewFade::default(),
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
            output_width: size.max(1),
            output_height: size.max(1),
            alloc_width: size.max(1),
            alloc_height: size.max(1),
            jitter: [0.0; 2],
            lens_shift: [0.0; 2],
            target: ViewTarget::Offscreen,
            fade: ViewFade::default(),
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

    pub fn with_fade(mut self, fade: ViewFade) -> Self {
        self.fade = fade;
        self
    }

    pub fn with_lens_shift(mut self, shift: [f32; 2]) -> Self {
        self.lens_shift = shift;
        self
    }

    /// [`Self::lens_shift`] as it moves normalised device coordinates (+y up).
    pub fn lens_ndc(&self) -> [f32; 2] {
        let clean = |v: f32| {
            if v.is_finite() {
                v.clamp(-0.5, 0.5)
            } else {
                0.0
            }
        };
        let [x, y] = self.lens_shift.map(clean);
        [2.0 * x, -2.0 * y]
    }

    pub fn with_target(mut self, target: ViewTarget) -> Self {
        self.target = target;
        self
    }

    /// From the output size, so rounding the render size never distorts the image and a scale
    /// change never looks like camera motion.
    pub fn aspect(&self) -> f32 {
        self.output_width.max(1) as f32 / self.output_height.max(1) as f32
    }

    /// `[output_width, output_height]`.
    pub fn output_size(&self) -> [u32; 2] {
        [self.output_width, self.output_height]
    }

    /// The size render-size textures are allocated at.
    pub fn alloc_size(&self) -> [u32; 2] {
        [self.alloc_width, self.alloc_height]
    }

    /// A render-size texture: allocated at [`Self::alloc_size`], drawn in the top-left
    /// `width` by `height` rectangle ([`GraphTextureDesc::viewport`]). Without dynamic
    /// resolution the two sizes are equal and the desc is a plain one of the render size.
    pub fn render_desc(&self, format: Format) -> GraphTextureDesc {
        let [aw, ah] = self.alloc_size();
        GraphTextureDesc::new(aw.max(self.width), ah.max(self.height), format)
            .with_viewport([self.width, self.height])
    }

    /// Render size over output size per axis: `[1, 1]` at native scale.
    pub fn render_ratio(&self) -> [f32; 2] {
        [
            self.width as f32 / self.output_width.max(1) as f32,
            self.height as f32 / self.output_height.max(1) as f32,
        ]
    }

    /// Clip from view space.
    pub fn projection_matrix(&self) -> Mat4 {
        let [x, y] = self.lens_ndc();
        match self.projection {
            Projection::Perspective { fov_y, near, far } => {
                let mut m = crate::math::perspective_reverse_z(fov_y, self.aspect(), near, far);
                // clip.w is -z.
                m.cols[2].x -= x;
                m.cols[2].y -= y;
                m
            }
            Projection::Orthographic { height, near, far } => {
                let mut m = crate::math::orthographic_reverse_z(height, self.aspect(), near, far);
                m.cols[3].x += x;
                m.cols[3].y += y;
                m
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

/// The render size for an output size at `scale`: rounded per axis, never 0.
pub fn scaled_size(output: [u32; 2], scale: f32) -> [u32; 2] {
    output.map(|n| ((n as f32 * scale).round() as u32).clamp(1, n.max(1)))
}

/// `(width, height, 1 / width, 1 / height)`.
fn viewport_of([w, h]: [u32; 2]) -> [f32; 4] {
    [
        w as f32,
        h as f32,
        1.0 / w.max(1) as f32,
        1.0 / h.max(1) as f32,
    ]
}

/// The per-view uniform block every pass can bind at group 0. 640 bytes, std140-compatible.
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
    /// `(width, height, 1/width, 1/height)` at the render size.
    pub viewport: [f32; 4],
    /// `(near, far or 0 for infinite, time, frame)`.
    pub params: [f32; 4],
    /// `(jitter x, jitter y, pixels per metre at 1 m, 0)`.
    pub jitter: [f32; 4],
    /// `(debug view, view id, view kind, lens shift)`: [`View::lens_ndc`] as two 16-bit snorms,
    /// `view_lens()` in WGSL.
    pub info: [u32; 4],
    /// Frustum planes from [`Mat4::frustum_planes`].
    pub planes: [[f32; 4]; 6],
    /// `(output width, output height, render width / output width, render height / output
    /// height)`: a pass that writes the output reads render-size inputs at `pos.xy * output.zw`.
    pub output: [f32; 4],
    /// `(allocation width, allocation height, render width / allocation width, render height /
    /// allocation height)`: a render-size texture's UV of a render-rectangle UV `uv` is
    /// `uv * alloc.zw` ([`View::render_desc`]).
    pub alloc: [f32; 4],
    /// `(width, height, 1 / width, 1 / height)` of last frame's render size, for reading a
    /// render-size history: a previous UV `p` is texel `p * prev_viewport.xy`. Equal to
    /// `viewport` on a view's first frame and whenever the size did not change.
    pub prev_viewport: [f32; 4],
    /// The view's [`View::fade`] (REND-59). A shadow view's is off, so shadows stay whole.
    pub fade: ViewFadeUniforms,
}

impl ViewUniforms {
    /// Size of the uniform block in bytes.
    pub const SIZE: u64 = 640;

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
            viewport: viewport_of([view.width, view.height]),
            params: [near, far, time, frame as f32],
            jitter: [
                view.jitter[0],
                view.jitter[1],
                view.pixels_per_metre(1.0),
                0.0,
            ],
            info: [
                debug_view,
                view.id.0,
                kind,
                view.lens_ndc().iter().rev().fold(0, |word, v| {
                    word << 16 | u32::from((v * 32767.0).round() as i16 as u16)
                }),
            ],
            planes: view_proj.frustum_planes(),
            output: {
                let [rx, ry] = view.render_ratio();
                [view.output_width as f32, view.output_height as f32, rx, ry]
            },
            alloc: {
                let [aw, ah] = view.alloc_size().map(|n| n.max(1));
                let (aw, ah) = (aw.max(view.width), ah.max(view.height));
                [
                    aw as f32,
                    ah as f32,
                    view.width as f32 / aw as f32,
                    view.height as f32 / ah as f32,
                ]
            },
            prev_viewport: viewport_of([view.width, view.height]),
            fade: if view.kind == ViewKind::Shadow {
                ViewFadeUniforms::default()
            } else {
                view.fade.uniforms(origin)
            },
        }
    }

    /// The block with last frame's render size in `prev_viewport`.
    pub fn with_prev_viewport(mut self, size: [u32; 2]) -> Self {
        self.prev_viewport = viewport_of(size);
        self
    }

    /// The block as GPU bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::SIZE as usize);
        self.write_bytes(&mut out);
        out
    }

    /// Appends the block's GPU bytes to `out`, so a caller can keep one list from frame to
    /// frame (REND-56).
    pub fn write_bytes(&self, out: &mut Vec<u8>) {
        for m in [
            &self.view_proj,
            &self.inv_view_proj,
            &self.prev_view_proj,
            &self.view,
            &self.proj,
        ] {
            m.to_bytes(out);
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
        let sizes = [self.output, self.alloc, self.prev_viewport];
        let fade = [self.fade.fade, self.fade.sight];
        for v in sizes.iter().chain(&fade).chain(&self.fade.targets) {
            for f in v {
                out.extend(f.to_le_bytes());
            }
        }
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
    fn uniforms_are_640_bytes_and_camera_relative() {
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
        assert_eq!(uniforms.output, [64.0, 32.0, 1.0, 1.0]);
        assert_eq!(uniforms.alloc, [64.0, 32.0, 1.0, 1.0]);
        assert_eq!(uniforms.prev_viewport, uniforms.viewport);
        let mut scaled = view.clone();
        [scaled.width, scaled.height] = scaled_size(scaled.output_size(), 0.5);
        let half = ViewUniforms::new(&scaled, far, None, 7, 0.5, 2);
        assert_eq!(half.output, [64.0, 32.0, 0.5, 0.5]);
        assert_eq!(half.viewport[..2], [32.0, 16.0]);
        let tail: Vec<u8> = [64f32, 32.0, 0.5, 0.5]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        assert_eq!(half.to_bytes()[496..512], tail[..]);
    }

    #[test]
    fn uniforms_carry_the_allocation_and_the_previous_viewport() {
        // POST-18: a view drawn at 32x24 in targets allocated at 64x48, after a frame at 48x36.
        let mut view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 64, 48);
        [view.width, view.height] = [32, 24];
        [view.alloc_width, view.alloc_height] = [64, 48];
        let uniforms = ViewUniforms::new(&view, WorldPos::ORIGIN, None, 0, 0.0, 0)
            .with_prev_viewport([48, 36]);
        assert_eq!(uniforms.viewport, [32.0, 24.0, 1.0 / 32.0, 1.0 / 24.0]);
        assert_eq!(uniforms.alloc, [64.0, 48.0, 0.5, 0.5]);
        assert_eq!(uniforms.prev_viewport, [48.0, 36.0, 1.0 / 48.0, 1.0 / 36.0]);
        let bytes = uniforms.to_bytes();
        assert_eq!(bytes.len() as u64, ViewUniforms::SIZE);
        let lane = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
        // After the 512 bytes the block had before.
        assert_eq!(
            (128..136).map(lane).collect::<Vec<_>>(),
            [64.0, 48.0, 0.5, 0.5, 48.0, 36.0, 1.0 / 48.0, 1.0 / 36.0]
        );
        let desc = view.render_desc(Format::Rgba16Float);
        assert_eq!(
            (desc.width, desc.height, desc.viewport),
            (64, 48, Some([32, 24]))
        );
        view.alloc_width = 32;
        view.alloc_height = 24;
        assert_eq!(view.render_desc(Format::Rgba16Float).viewport, None);
    }

    #[test]
    fn scaled_size_rounds_per_axis_and_never_reaches_zero() {
        assert_eq!(scaled_size([1920, 1080], 0.67), [1286, 724]);
        assert_eq!(scaled_size([1920, 1080], 0.5), [960, 540]);
        assert_eq!(scaled_size([1920, 1080], 1.0), [1920, 1080]);
        assert_eq!(scaled_size([3, 1], 0.1), [1, 1]);
        assert_eq!(
            scaled_size([64, 48], 2.0),
            [64, 48],
            "never above the output"
        );
    }

    #[test]
    fn render_scale_keeps_the_projection() {
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 1920, 1080)
            .looking_at(at(1.0, 0.5, -10.0));
        let mut scaled = view.clone();
        [scaled.width, scaled.height] = scaled_size(view.output_size(), 0.67);
        assert_eq!(
            view.view_proj(WorldPos::ORIGIN),
            scaled.view_proj(WorldPos::ORIGIN)
        );
        // A half-pixel jitter moves a projected point by half a render pixel.
        let point = Vec3::new(0.3, 0.2, -5.0);
        let base = ViewUniforms::new(&scaled, WorldPos::ORIGIN, None, 0, 0.0, 0);
        scaled.jitter = [0.5, 0.0];
        let moved = ViewUniforms::new(&scaled, WorldPos::ORIGIN, None, 0, 0.0, 0);
        let px = |u: &ViewUniforms| {
            let c = u.view_proj.clip_point(point);
            (c[0] / c[3] * 0.5 + 0.5) * scaled.width as f32
        };
        assert!(
            (px(&moved) - px(&base) - 0.5).abs() < 1e-3,
            "{}",
            px(&moved) - px(&base)
        );
    }

    #[test]
    fn lens_shift_moves_the_picture_and_the_culling_with_it() {
        let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 200, 100)
            .with_lens_shift([0.25, 0.1]);
        let ahead = Vec3::new(0.0, 0.0, -7.0);
        let c = view.view_proj(WorldPos::ORIGIN).clip_point(ahead);
        // A quarter of the screen right of the middle and a tenth below it.
        assert!((c[0] / c[3] - 0.5).abs() < 1e-6 && (c[1] / c[3] + 0.2).abs() < 1e-6);
        // What the picture shows on its left is culled no more, and on its right sooner.
        let tan = 0.5f32.tan() * 2.0;
        let inside = |x: f32| {
            view.view_proj(WorldPos::ORIGIN)
                .frustum_planes()
                .iter()
                .all(|p| p[0] * x * tan - p[2] + p[3] >= 0.0)
        };
        assert!(inside(-1.49) && !inside(-1.51) && inside(0.49) && !inside(0.51));
        let word = ViewUniforms::new(&view, WorldPos::ORIGIN, None, 0, 0.0, 0).info[3];
        let half = |w: u32| f32::from(w as u16 as i16) / 32767.0;
        assert!((half(word) - 0.5).abs() < 1e-4 && (half(word >> 16) + 0.2).abs() < 1e-4);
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
