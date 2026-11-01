//! The canvas's vertices: quads, ink stamps, the grade and the scale pass as batches.

use super::light::{drawn, snapped_centre};
use super::*;

/// Bytes per vertex: position (2), UV (2) and tint (4) as floats.
pub(super) const VERTEX_BYTES: usize = 32;

/// A run of vertices that sample one source and draw one way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Batch {
    pub(super) source: Source,
    pub(super) draw: Draw,
    pub(super) first: u32,
    pub(super) count: u32,
}

/// Vertices and their batches, built in draw order.
#[derive(Default)]
pub(super) struct Vertices {
    pub(super) verts: Vec<f32>,
    pub(super) batches: Vec<Batch>,
}

impl Vertices {
    pub(super) fn push(
        &mut self,
        corners: [[f32; 2]; 4],
        uvs: [[f32; 2]; 4],
        tint: [f32; 4],
        source: Source,
        draw: Draw,
    ) {
        let first = (self.verts.len() / 8) as u32;
        for i in [0usize, 1, 2, 0, 2, 3] {
            self.verts.extend_from_slice(&corners[i]);
            self.verts.extend_from_slice(&uvs[i]);
            self.verts.extend_from_slice(&tint);
        }
        match self.batches.last_mut() {
            Some(b) if b.source == source && b.draw == draw => b.count += 6,
            _ => self.batches.push(Batch {
                source,
                draw,
                first,
                count: 6,
            }),
        }
    }

    /// `quad` in canvas pixels through `to_clip`, if its texture exists. An indexed texture
    /// draws through its palette (or the quad's), and only in a quad draw.
    pub(super) fn push_quad(
        &mut self,
        quad: &CanvasQuad,
        known: &Known,
        to_clip: impl Fn([f32; 2]) -> [f32; 2],
        tint: [f32; 4],
        draw: Draw,
    ) {
        let Some(&(tw, th)) = known.sizes.get(&quad.texture.0) else {
            return;
        };
        let (source, draw) = match known.indexed.get(&quad.texture.0) {
            None => (Source::Texture(quad.texture.0), draw),
            Some(&own) => {
                let Some(draw) = draw.indexed() else {
                    return;
                };
                let palette = quad.palette.map_or(own, |p| p.0);
                (Source::Indexed(quad.texture.0, palette), draw)
            }
        };
        let [sx0, sy0, sw, sh] = quad.src;
        // A tiny inset keeps nearest sampling inside the source rectangle.
        let e = 1.0 / 512.0;
        let mut u0 = (sx0 as f32 + e) / tw as f32;
        let mut u1 = ((sx0 + sw) as f32 - e) / tw as f32;
        let mut v0 = (sy0 as f32 + e) / th as f32;
        let mut v1 = ((sy0 + sh) as f32 - e) / th as f32;
        if quad.flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        if quad.flip_y {
            std::mem::swap(&mut v0, &mut v1);
        }
        self.push(
            quad.corners().map(to_clip),
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            tint,
            source,
            draw,
        );
    }

    pub(super) fn into_parts(self) -> (Vec<f32>, Vec<Batch>) {
        (self.verts, self.batches)
    }
}

/// The live textures' sizes, and the indexed ones' palettes.
#[derive(Clone, Default)]
pub(super) struct Known {
    pub(super) sizes: HashMap<u32, (u32, u32)>,
    pub(super) indexed: HashMap<u32, u32>,
}

impl From<HashMap<u32, (u32, u32)>> for Known {
    fn from(sizes: HashMap<u32, (u32, u32)>) -> Self {
        Self {
            sizes,
            indexed: HashMap::new(),
        }
    }
}

/// Canvas pixels to the canvas target's clip space.
pub(super) fn canvas_clip(frame: &CanvasFrame) -> impl Fn([f32; 2]) -> [f32; 2] {
    let (cw, ch) = (frame.width.max(1) as f32, frame.height.max(1) as f32);
    move |[px, py]: [f32; 2]| [px / cw * 2.0 - 1.0, 1.0 - py / ch * 2.0]
}

/// The canvas's corners in its own clip space.
pub(super) fn full_canvas(frame: &CanvasFrame) -> [[f32; 2]; 4] {
    let (w, h) = (frame.width as f32, frame.height as f32);
    [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]].map(canvas_clip(frame))
}

/// The ink layers the frame draws, by index: those with stamps, up to the cap.
pub(super) fn drawn_inks(frame: &CanvasFrame) -> Vec<usize> {
    frame
        .inks
        .iter()
        .enumerate()
        .filter(|(_, layer)| !layer.stamps.is_empty())
        .map(|(i, _)| i)
        .take(MAX_INK_LAYERS)
        .collect()
}

/// An ink layer's stamps into its coverage mask.
pub(super) fn coverage_vertices(
    frame: &CanvasFrame,
    layer: &InkLayer,
    known: &Known,
) -> (Vec<f32>, Vec<Batch>) {
    let to_clip = canvas_clip(frame);
    let mut out = Vertices::default();
    for stamp in &layer.stamps {
        out.push_quad(
            stamp,
            known,
            &to_clip,
            [1.0, 1.0, 1.0, stamp.tint[3]],
            Draw::Coverage,
        );
    }
    out.into_parts()
}

/// The frame's vertices in the canvas target's clip space, and the runs that share a source
/// and a draw: the background, the lit quads with each ink layer at its index, the grade, then
/// the HUD quads.
pub(super) fn build_vertices(frame: &CanvasFrame, known: &Known) -> (Vec<f32>, Vec<Batch>) {
    let to_clip = canvas_clip(frame);
    let full = full_canvas(frame);
    let whole = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut out = Vertices::default();
    // The background: a solid quad the size of the canvas, drawn with no texture. An overlay
    // has none.
    if !frame.overlay {
        out.push(full, [[0.5; 2]; 4], frame.clear, Source::White, Draw::Alpha);
    }
    let lit = frame.lit_end();
    let layers = drawn_inks(frame);
    let inks_at = |out: &mut Vertices, at: usize| {
        for (slot, &i) in layers.iter().enumerate() {
            let layer = &frame.inks[i];
            if layer.before.min(lit) == at {
                out.push(
                    full,
                    whole,
                    layer.colour,
                    Source::Pass(slot),
                    Draw::ink(layer.blend),
                );
            }
        }
    };
    for (k, quad) in frame.quads[..lit].iter().enumerate() {
        inks_at(&mut out, k);
        out.push_quad(quad, known, &to_clip, quad.tint, Draw::quad(quad.blend));
    }
    inks_at(&mut out, lit);
    // The light buffer comes after the ink masks among the pass inputs.
    if frame.lighting.is_some() {
        out.push(
            full,
            whole,
            [1.0; 4],
            Source::Pass(layers.len()),
            Draw::LightMultiply,
        );
    }
    if let Some(grade) = frame.grade {
        if grade.multiply != [1.0; 3] {
            let [r, g, b] = grade.multiply;
            out.push(
                full,
                [[0.5; 2]; 4],
                [r, g, b, 1.0],
                Source::White,
                Draw::Multiply,
            );
        }
        // An overlay's add would brighten the world below as well, so it is skipped there.
        if grade.add != [0.0; 3] && !frame.overlay {
            let [r, g, b] = grade.add;
            out.push(
                full,
                [[0.5; 2]; 4],
                [r, g, b, 1.0],
                Source::White,
                Draw::Additive,
            );
        }
    }
    for quad in &frame.quads[lit..] {
        out.push_quad(quad, known, &to_clip, quad.tint, Draw::quad(quad.blend));
    }
    out.into_parts()
}

/// Bytes per light vertex: a vertex, then the falloff and the bands.
pub(super) const LIGHT_VERTEX_BYTES: usize = 40;

/// One quad per light over its bounding square, in the canvas target's clip space. The UV is
/// the offset from the light's snapped centre over its radius, so the fragment at a pixel's
/// centre has the distance [`light_at`] uses.
pub(super) fn light_vertices(frame: &CanvasFrame, lighting: &CanvasLighting) -> Vec<f32> {
    let to_clip = canvas_clip(frame);
    let (w, h) = (frame.width as f32, frame.height as f32);
    let mut verts = Vec::with_capacity(lighting.lights.len() * 6 * 10);
    for light in lighting.lights.iter().filter(|l| drawn(l)) {
        let [cx, cy] = snapped_centre(light.at);
        let r = light.radius;
        // The light's square clipped to the canvas, so a huge radius keeps its clip coordinates
        // small; the offset over the radius stays affine, so it is exact at every pixel centre.
        let (x0, x1) = ((cx - r).max(0.0), (cx + r).min(w));
        let (y0, y1) = ((cy - r).max(0.0), (cy + r).min(h));
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        for i in [0usize, 1, 2, 0, 2, 3] {
            let [x, y]: [f32; 2] = corners[i];
            verts.extend_from_slice(&to_clip([x, y]));
            verts.extend_from_slice(&[(x - cx) / r, (y - cy) / r]);
            let [lr, lg, lb] = light.colour;
            verts.extend_from_slice(&[lr, lg, lb, 1.0]);
            verts.extend_from_slice(&[light.falloff.max(1e-3), light.bands as f32]);
        }
    }
    verts
}

/// The emissive masks of the lit quads, into the light buffer. A HUD quad's mask, a missing
/// mask and one of another size than the quad's texture are skipped.
pub(super) fn emissive_vertices(frame: &CanvasFrame, known: &Known) -> (Vec<f32>, Vec<Batch>) {
    let to_clip = canvas_clip(frame);
    let mut out = Vertices::default();
    for quad in &frame.quads[..frame.lit_end()] {
        let Some(mask) = quad.emissive else {
            continue;
        };
        let sizes = &known.sizes;
        let (Some(own), Some(theirs)) = (sizes.get(&quad.texture.0), sizes.get(&mask.0)) else {
            continue;
        };
        if own != theirs {
            continue;
        }
        let masked = CanvasQuad {
            texture: mask,
            ..*quad
        };
        out.push_quad(&masked, known, &to_clip, quad.tint, Draw::Emissive);
    }
    out.into_parts()
}

/// One quad covering the canvas's viewport in the output's clip space, sampling the whole
/// target.
pub(super) fn scale_vertices(frame: &CanvasFrame, out_w: u32, out_h: u32) -> Vec<f32> {
    let [vx, vy, vw, vh] = canvas_viewport(frame, out_w, out_h);
    let (ow, oh) = (out_w.max(1) as f32, out_h.max(1) as f32);
    let to_clip = |[x, y]: [f32; 2]| [x / ow * 2.0 - 1.0, 1.0 - y / oh * 2.0];
    let mut out = Vertices::default();
    out.push(
        [[vx, vy], [vx + vw, vy], [vx + vw, vy + vh], [vx, vy + vh]].map(to_clip),
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        [1.0; 4],
        Source::Input,
        Draw::Scale,
    );
    out.verts
}
