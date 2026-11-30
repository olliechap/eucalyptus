//! The card-capture contract between the material system and lighting (LGT-43).
//!
//! Lighting's surface cache holds a few axis-aligned cards a mesh, each a grid of texels with the
//! surface's albedo, emissive, normal and depth. A card is captured by drawing the mesh with each
//! of its materials' card-capture pipelines (`euc_materials`' `ShaderVariant::CardCapture`) into
//! targets of [`CARD_CAPTURE_FORMATS`] with a [`CARD_CAPTURE_DEPTH`] buffer, looking along the
//! card's axis through an orthographic projection. The pipelines take [`CARD_CAPTURE_WGSL`]'s
//! uniform at group 0 ([`card_capture_layout_desc`]), empty groups 1 and 2, and the material's own
//! group 3, and the renderer's static vertex layout at slot 0. The material system publishes them
//! as [`crate::CardCaptureDraw`]s for the materials lighting asks for
//! ([`crate::GpuScene::request_card_captures`]); lighting fills the uniform with
//! [`CardCaptureUniform::for_card`] and draws them.

use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, Format, ShaderStages};

/// The capture's colour targets in slot order:
/// 0. base colour (linear, times the vertex colour) and 1 in alpha where a surface was drawn;
/// 1. the shading normal in mesh space, and the depth into the card's box (0 at its face);
/// 2. emitted radiance in nits;
/// 3. roughness, metallic, occlusion, and 1 where the texel sees a front face (or any face of a
///    two-sided material).
pub const CARD_CAPTURE_FORMATS: [Format; 4] = [
    Format::Rgba8Unorm,
    Format::Rgba16Float,
    Format::Rgba16Float,
    Format::Rgba8Unorm,
];

/// The capture's depth buffer: cleared to 1, the nearest surface to the card's face wins
/// (`Less`).
pub const CARD_CAPTURE_DEPTH: Format = Format::Depth32Float;

/// Bytes of [`CardCaptureUniform`] on the GPU.
pub const CARD_CAPTURE_UNIFORM_BYTES: u64 = 112;

/// The capture uniform at group 0 binding 0, as the card-capture variant reads it.
pub const CARD_CAPTURE_WGSL: &str = r#"
struct CardCapture {
    // Mesh space to the card's clip space: x and y across the card, z from its face inward.
    mesh_to_clip: mat4x4<f32>,
    // The direction the card looks along, mesh space (into the mesh), and the box's extent
    // along it.
    look: vec4<f32>,
    // x: the face's coordinate along the axis, y: +1 for a card on the positive side, z: the
    // axis component (0, 1, 2), w: bit 0 a two-sided material, bit 1 the projection mirrors
    // the rasteriser's facing.
    face: vec4<f32>,
    // x: the material's time; yzw: unused.
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u_card: CardCapture;

// How far into the card's box `p` (mesh space) lies: 0 at the face, 1 at the far side.
fn card_depth(p: vec3<f32>) -> f32 {
    let k = u32(u_card.face.z);
    let d = (u_card.face.x - p[k]) * u_card.face.y;
    if (u_card.look.w <= 0.0) {
        return 0.0;
    }
    return clamp(d / u_card.look.w, 0.0, 1.0);
}
"#;

/// Group 0 of a card-capture pipeline: the uniform, read by both stages.
pub fn card_capture_layout_desc() -> BindGroupLayoutDesc {
    BindGroupLayoutDesc::new(
        "renderer.card_capture",
        vec![BindGroupLayoutEntry::new(
            0,
            ShaderStages::VERTEX_FRAGMENT,
            BindingType::UniformBuffer,
        )],
    )
}

/// One card's capture uniform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardCaptureUniform {
    /// Column-major, mesh space to clip space.
    pub mesh_to_clip: [[f32; 4]; 4],
    /// The look direction (mesh space) and the box's extent along it.
    pub look: [f32; 4],
    /// The face's coordinate, its side's sign, the axis component, and two-sidedness (bit 0)
    /// and a mirrored facing (bit 1).
    pub face: [f32; 4],
    /// The material's time.
    pub time: f32,
}

impl CardCaptureUniform {
    /// The uniform for a card over the box `lo..hi` (mesh space) on axis component `k` (0, 1 or
    /// 2), facing its positive side when `positive`, whose texel rows run along `uv_axes`, of a
    /// mesh whose bounds are `mesh_lo..mesh_hi`. Texel `(i, j)`'s centre is
    /// `lo[u] + (i + 0.5) × (hi[u] − lo[u]) / w` along the first uv axis and likewise along the
    /// second, row 0 at the top of the target; depth runs from the card's face inward over the
    /// whole mesh, so surfaces past the box's far side are still captured (at depth 1), as the
    /// CPU capture's rays find them.
    #[allow(clippy::too_many_arguments)]
    pub fn for_card(
        lo: [f32; 3],
        hi: [f32; 3],
        k: usize,
        positive: bool,
        uv_axes: (usize, usize),
        mesh_lo: [f32; 3],
        mesh_hi: [f32; 3],
        two_sided: bool,
    ) -> Self {
        let (ua, va) = uv_axes;
        let sign = if positive { 1.0 } else { -1.0 };
        let face = if positive { hi[k] } else { lo[k] };
        // How far the mesh reaches from the face, inward; a little past it each way so faces on
        // the card's face and at the mesh's far side are inside the clip volume.
        let far_mesh = if positive {
            face - mesh_lo[k]
        } else {
            mesh_hi[k] - face
        };
        let pad = 1e-4 * (1.0 + far_mesh.abs());
        let range = far_mesh.max(0.0) + 2.0 * pad;
        let mut m = [[0.0f32; 4]; 4];
        // x = 2 (p[u] − lo[u]) / (hi[u] − lo[u]) − 1
        let su = 2.0 / (hi[ua] - lo[ua]).max(1e-12);
        m[ua][0] = su;
        m[3][0] = -lo[ua] * su - 1.0;
        // y = 1 − 2 (p[v] − lo[v]) / (hi[v] − lo[v]): row 0 at the top.
        let sv = 2.0 / (hi[va] - lo[va]).max(1e-12);
        m[va][1] = -sv;
        m[3][1] = lo[va] * sv + 1.0;
        // z = ((face − p[k]) × sign + pad) / range
        m[k][2] = -sign / range;
        m[3][2] = (face * sign + pad) / range;
        m[3][3] = 1.0;
        // The facing the rasteriser reports is mirrored when the map from mesh space to clip
        // space keeps orientation (its determinant's sign: the uv axes' permutation and the
        // side): `face.w` bit 1 tells the shader.
        let parity = {
            let p = [ua, va, k];
            let inversions = (0..3)
                .flat_map(|i| (i + 1..3).map(move |j| (i, j)))
                .filter(|&(i, j)| p[i] > p[j])
                .count();
            if inversions % 2 == 0 {
                1.0
            } else {
                -1.0
            }
        };
        let flip = parity * sign > 0.0;
        let mut look = [0.0f32; 4];
        look[k] = -sign;
        look[3] = hi[k] - lo[k];
        Self {
            mesh_to_clip: m,
            look,
            face: [
                face,
                sign,
                k as f32,
                f32::from(u8::from(two_sided) + 2 * u8::from(flip)),
            ],
            time: 0.0,
        }
    }

    pub fn to_bytes(&self) -> [u8; CARD_CAPTURE_UNIFORM_BYTES as usize] {
        let mut out = [0u8; CARD_CAPTURE_UNIFORM_BYTES as usize];
        let params = [self.time, 0.0, 0.0, 0.0];
        let words = self
            .mesh_to_clip
            .iter()
            .flatten()
            .chain(&self.look)
            .chain(&self.face)
            .chain(&params);
        for (i, w) in words.enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Clip-space position of mesh point `p` (tests).
    pub fn clip(&self, p: [f32; 3]) -> [f32; 4] {
        let m = &self.mesh_to_clip;
        std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_maps_its_box_onto_the_target_and_its_face_to_depth_zero() {
        // A +Z card over x in 0..2, y in 0..4, z in 0..1, rows along y.
        let u = CardCaptureUniform::for_card(
            [0.0, 0.0, 0.0],
            [2.0, 4.0, 1.0],
            2,
            true,
            (0, 1),
            [0.0, 0.0, -1.0],
            [2.0, 4.0, 1.0],
            false,
        );
        let c = u.clip([0.0, 0.0, 1.0]);
        assert!((c[0] + 1.0).abs() < 1e-6 && (c[1] - 1.0).abs() < 1e-6);
        assert!(c[2] > 0.0 && c[2] < 1e-3, "{c:?}");
        let c = u.clip([2.0, 4.0, -1.0]);
        assert!((c[0] - 1.0).abs() < 1e-6 && (c[1] + 1.0).abs() < 1e-6);
        assert!(c[2] < 1.0 && c[2] > 0.999, "{c:?}");
        assert_eq!(u.look, [0.0, 0.0, -1.0, 1.0]);
        // A −X card: the face at lo.x, looking along +x.
        let u = CardCaptureUniform::for_card(
            [0.0, 0.0, 0.0],
            [2.0, 4.0, 1.0],
            0,
            false,
            (2, 1),
            [0.0, 0.0, 0.0],
            [2.0, 4.0, 1.0],
            true,
        );
        assert!(u.clip([0.0, 2.0, 0.5])[2] < 1e-3);
        assert!(u.clip([2.0, 2.0, 0.5])[2] > 0.999);
        assert_eq!(u.face[..3], [0.0, -1.0, 0.0]);
        assert_eq!(u.face[3] as u32 & 1, 1);
        assert_eq!(u.to_bytes().len() as u64, CARD_CAPTURE_UNIFORM_BYTES);
    }
}
