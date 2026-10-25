//! A capture of `scene.hdr`, the G-buffer and shadow depth at `PostOpaque` (after the sprites
//! draw at `Translucency`), a ray caster for oriented boxes, and the id-edge test: as
//! `euc_renderer`'s translucency tests.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_math::{Quat, Vec3, WorldPos};
use euc_renderer::{
    BuildContext, GraphTextureDesc, InsertionPoint, Mat4, PassKind, RenderFeature, RenderGraph,
    ResourceUse, TextureRead, UseKind, View, ViewId, ViewKind, GBUFFER_ALBEDO, GBUFFER_DEPTH,
    GBUFFER_EMISSIVE, GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, SCENE_HDR, SHADOW_DEPTH,
};
use euc_rhi::{Device, Texture, TextureDesc, TextureRegion, TextureUsage};

/// Main-view targets captured, in this order.
pub const CAPTURED: [&str; 7] = [
    SCENE_HDR,
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    GBUFFER_DEPTH,
];

type Captures = Arc<Mutex<BTreeMap<(u32, &'static str), (Texture, GraphTextureDesc)>>>;

/// Copies [`CAPTURED`] from main views and `shadow.depth` from shadow views at `PostOpaque`.
#[derive(Clone, Default)]
pub struct Capture {
    captures: Captures,
}

/// One view's captured textures, read back as raw bytes.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub textures: BTreeMap<&'static str, Vec<u8>>,
}

impl Frame {
    /// `scene.hdr` as RGBA floats.
    pub fn hdr(&self) -> Vec<[f32; 4]> {
        let bytes = &self.textures[SCENE_HDR];
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|t| std::array::from_fn(|c| f16(u16::from_le_bytes([t[2 * c], t[2 * c + 1]]))))
            .collect()
    }

    /// `gbuffer.ids`.
    pub fn ids(&self) -> Vec<u32> {
        self.textures[GBUFFER_IDS]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes(*b))
            .collect()
    }

    /// `gbuffer.depth`, reverse-Z.
    pub fn depth(&self) -> Vec<f32> {
        self.textures[GBUFFER_DEPTH]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }
}

fn f16(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let man = (bits & 0x3ff) as f32;
    sign * match exp {
        0 => man * 2f32.powi(-24),
        31 => f32::INFINITY,
        e => (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

impl Capture {
    pub const NAME: &'static str = "test.capture";

    pub fn new() -> Self {
        Self::default()
    }

    /// The textures of `view` from the last frame.
    pub fn read(&self, device: &Device, view: ViewId) -> Frame {
        let captures = self.captures.lock().unwrap();
        let mut textures = BTreeMap::new();
        let (mut width, mut height) = (0, 0);
        for (&(id, name), &(texture, desc)) in captures.iter() {
            if id != view.0 {
                continue;
            }
            let data = device.read_texture(texture, 0, 0).expect("readback");
            (width, height) = (desc.width, desc.height);
            textures.insert(name, data.bytes);
        }
        Frame {
            width,
            height,
            textures,
        }
    }
}

impl RenderFeature for Capture {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        CAPTURED
            .iter()
            .chain(&[SHADOW_DEPTH])
            .map(|name| ResourceUse::new(InsertionPoint::PostOpaque, name, UseKind::Read))
            .collect()
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let names: Vec<&'static str> = if view.kind == ViewKind::Shadow {
            vec![SHADOW_DEPTH]
        } else {
            CAPTURED.to_vec()
        };
        let device = ctx.device;
        let mut targets = Vec::new();
        {
            let mut captures = self.captures.lock().unwrap();
            for name in names {
                let Some(desc) = graph.texture(name).and_then(|t| graph.texture_desc(t)) else {
                    continue;
                };
                let key = (view.id.0, name);
                let texture = match captures.get(&key).copied() {
                    Some((t, d)) if d == desc => t,
                    other => {
                        if let Some((t, _)) = other {
                            device.destroy_texture(t);
                        }
                        let t = device
                            .create_texture(&TextureDesc::d2(
                                format!("test.capture.{name}"),
                                desc.width,
                                desc.height,
                                desc.format,
                                TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                            ))
                            .expect("capture texture");
                        captures.insert(key, (t, desc));
                        t
                    }
                };
                targets.push((name, texture, desc.width, desc.height));
            }
        }
        graph.add_pass(
            "test.capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                pass.side_effect();
                let copies: Vec<_> = targets
                    .into_iter()
                    .map(|(name, dst, w, h)| {
                        let src = pass
                            .texture(name)
                            .map(|t| pass.read_texture(t, TextureRead::Copy));
                        (src, dst, w, h)
                    })
                    .collect();
                Box::new(move |ctx| {
                    for (src, dst, w, h) in copies {
                        if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    }
                })
            },
        );
    }
}

/// An oriented box: `cube(0.5)` scaled, rotated and placed.
#[derive(Clone, Copy, Debug)]
pub struct OrientedBox {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

/// Where a ray enters a box.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub t: f32,
    pub point: Vec3,
    /// The entered face's outward normal, in world space.
    pub normal: Vec3,
    /// The entry point in the unit box (−0.5..0.5 per axis).
    pub local: Vec3,
    /// The axis of the entered face: 0 x, 1 y, 2 z.
    pub axis: usize,
}

fn axis(v: Vec3, i: usize) -> f32 {
    [v.x, v.y, v.z][i]
}

impl OrientedBox {
    /// The entry hit and the exit hit (with the exit face's outward normal), slab test in box
    /// space.
    pub fn cast(&self, origin: Vec3, dir: Vec3) -> Option<(Hit, Hit)> {
        let inv = self.rotation.inverse();
        let to_local = |v: Vec3| {
            let r = inv.rotate(v);
            Vec3::new(r.x / self.scale.x, r.y / self.scale.y, r.z / self.scale.z)
        };
        let o = to_local(origin - self.position);
        let d = to_local(dir);
        let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
        let (mut near_axis, mut far_axis) = (0, 0);
        for i in 0..3 {
            let (oi, di) = (axis(o, i), axis(d, i));
            if di.abs() < 1e-12 {
                if oi.abs() > 0.5 {
                    return None;
                }
                continue;
            }
            let (a, b) = ((-0.5 - oi) / di, (0.5 - oi) / di);
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            if lo > near {
                (near, near_axis) = (lo, i);
            }
            if hi < far {
                (far, far_axis) = (hi, i);
            }
        }
        if near > far || near <= 0.0 {
            return None;
        }
        let hit = |t: f32, i: usize, sign: f32| {
            let local = o + d * t;
            let mut n = [0.0; 3];
            n[i] = sign / axis(self.scale, i);
            let normal = self
                .rotation
                .rotate(Vec3::new(n[0], n[1], n[2]))
                .normalize_or_zero();
            Hit {
                t,
                point: origin + dir * t,
                normal,
                local,
                axis: i,
            }
        };
        let entry_sign = if axis(d, near_axis) > 0.0 { -1.0 } else { 1.0 };
        let exit_sign = if axis(d, far_axis) > 0.0 { 1.0 } else { -1.0 };
        Some((
            hit(near, near_axis, entry_sign),
            hit(far, far_axis, exit_sign),
        ))
    }
}

/// The world-space ray through the centre of pixel `(x, y)`, relative to `origin`.
pub fn pixel_ray(view: &View, origin: WorldPos, x: u32, y: u32) -> (Vec3, Vec3) {
    let inv: Mat4 = view.view_proj(origin).inverse().unwrap();
    let ndc_x = (x as f32 + 0.5) / view.width as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - (y as f32 + 0.5) / view.height as f32 * 2.0;
    let far = inv.project_point(Vec3::new(ndc_x, ndc_y, 0.5));
    let eye = view.position.relative_to(origin);
    (eye, (far - eye).normalize_or_zero())
}

/// Reverse-Z depth of a world point in `view`.
pub fn depth_of(view: &View, origin: WorldPos, p: Vec3) -> f32 {
    let c = view.view_proj(origin).project_point(p);
    c.z
}

/// True when any of the eight neighbours of pixel `i` holds another id.
pub fn neighbourhood_edge(ids: &[u32], width: u32, height: u32, i: usize) -> bool {
    let (x, y) = ((i as u32 % width) as i32, (i as u32 / width) as i32);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                continue;
            }
            if ids[(ny as u32 * width + nx as u32) as usize] != ids[i] {
                return true;
            }
        }
    }
    false
}

/// `|gpu − twin| ≤ 2e-3 + 1e-2·|twin|` on each of RGB.
pub fn within(gpu: [f32; 4], twin: [f32; 4]) -> bool {
    (0..3).all(|c| (gpu[c] - twin[c]).abs() <= 2e-3 + 1e-2 * twin[c].abs())
}
