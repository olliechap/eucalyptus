//! What a cooked material is to a light bake (LGT-68): one colour and one emission, as a surface
//! seen from far away has. `eucalyptus-cook world hlod --out` writes it beside the meshes, so
//! `eucalyptus-cook light bake` needs neither the materials nor their textures.

use euc_asset_db::AssetId;
use euc_asset_pipeline::ir::{AlphaMode, TextureRef};
use euc_asset_pipeline::{decode_material, CookedTexture};
use euc_geometry_build::sample::srgb_table;

use crate::HlodMaterialBytes;

/// A texture's mean is taken over its first level whose longer side is at most this.
const MEAN_SIDE: u32 = 64;

/// A cooked material as a light bake sees it: linear, and Lambert whatever its metalness.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BakeColour {
    /// Each from 0 to 1.
    pub albedo: [f32; 3],
    /// Nits, 0 or more: what the renderer adds to the light a surface sends back.
    pub emission: [f32; 3],
    /// Its back is not drawn, so it is the inside of something.
    pub one_sided: bool,
}

impl BakeColour {
    /// The `.bake_material` file: an entry of the bake file's `materials`, in RON.
    pub fn to_ron(&self) -> String {
        let [ar, ag, ab] = self.albedo;
        let [er, eg, eb] = self.emission;
        format!(
            "(albedo: ({ar:?}, {ag:?}, {ab:?}), emission: Some(({er:?}, {eg:?}, {eb:?})), \
             one_sided: {})\n",
            self.one_sided
        )
    }
}

/// The colour of a cooked material: its base colour and its emission, each its factor times the
/// mean of its texture in linear light. Under an alpha mask the base colour's texels weigh as much
/// as they cover. UV sets, vertex colours, metalness and roughness do not count.
pub fn bake_colour(material: &HlodMaterialBytes) -> Result<BakeColour, String> {
    let ids: Vec<AssetId> = material.textures.iter().map(|(id, _)| *id).collect();
    let ir = decode_material(&material.material, &ids).map_err(|e| e.to_string())?;
    let mean = |slot: Option<TextureRef>, masked: bool| match slot {
        None => Ok([1.0; 3]),
        Some(texture) => {
            let (id, bytes) = &material.textures[texture.texture as usize];
            mean_of(bytes, masked).map_err(|e| format!("texture {id}: {e}"))
        }
    };
    let base = mean(
        ir.base_color_texture,
        matches!(ir.alpha_mode, AlphaMode::Mask(_)),
    )?;
    let glow = mean(ir.emissive_texture, false)?;
    let albedo: [f32; 3] = std::array::from_fn(|i| ir.base_color[i] * base[i]);
    let emission: [f32; 3] = std::array::from_fn(|i| ir.emissive[i] * glow[i]);
    if !albedo.iter().chain(&emission).all(|v| v.is_finite()) {
        return Err("its colour is not finite".into());
    }
    Ok(BakeColour {
        albedo: albedo.map(|v| v.clamp(0.0, 1.0)),
        emission: emission.map(|v| v.max(0.0)),
        one_sided: !ir.double_sided,
    })
}

/// The mean of a cooked texture's texels, linear; with `masked` each weighs its alpha, unless every
/// one is clear.
fn mean_of(bytes: &[u8], masked: bool) -> Result<[f32; 3], String> {
    let texture = CookedTexture::decode(bytes).map_err(|e| e.to_string())?;
    let small = |level: &usize| {
        let (w, h) = texture.level_size(*level);
        w.max(h) <= MEAN_SIDE
    };
    let last = texture.mips.len().saturating_sub(1);
    let level = (0..last).find(small).unwrap_or(last);
    let texels = texture.level_rgba8(level).map_err(|e| e.to_string())?;
    let table = if texture.format.is_srgb() {
        srgb_table()
    } else {
        std::array::from_fn(|i| i as f32 / 255.0)
    };
    // The sum of the weights last.
    let sum = |masked: bool| {
        texels
            .as_chunks::<4>()
            .0
            .iter()
            .fold([0.0f64; 4], |sum, texel| {
                let weight = if masked { f64::from(texel[3]) } else { 1.0 };
                let light = |i: usize| f64::from(table[usize::from(texel[i])]);
                [
                    sum[0] + light(0) * weight,
                    sum[1] + light(1) * weight,
                    sum[2] + light(2) * weight,
                    sum[3] + weight,
                ]
            })
    };
    let mut total = sum(masked);
    if total[3] == 0.0 {
        total = sum(false);
    }
    if total[3] == 0.0 {
        return Err("it has no texels".into());
    }
    Ok(std::array::from_fn(|i| (total[i] / total[3]) as f32))
}
