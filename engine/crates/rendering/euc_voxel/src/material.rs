//! The pixel-art surface material: base colour from a texture sampled nearest, so each voxel
//! face shows whole texels with no blur between them.

use euc_materials::{
    BuiltinTexture, Material, MaterialDomain, MaterialGraph, MaterialInstance, NodeOp,
    ParameterDecl, ParameterValue, SamplerAddress, SamplerFilter, SamplerValue, TextureRef,
};

/// The material's name in the runtime.
pub const PIXEL_MATERIAL: &str = "voxel.pixel";
/// The texture the faces' UVs address.
pub const PIXEL_MAP: &str = "pixel_map";
/// Its sampler: nearest, clamped.
pub const PIXEL_SAMPLER: &str = "pixel_sampler";
/// Multiplies the texel colour (linear RGBA).
pub const PIXEL_COLOR_FACTOR: &str = "color_factor";
pub const PIXEL_ROUGHNESS: &str = "roughness_factor";
/// Emitted radiance as a multiple of the texel colour, to lift shade towards the art's own
/// colours.
pub const PIXEL_EMISSIVE: &str = "emissive_factor";

/// The pixel-art material, opaque, for [`euc_materials::MaterialRuntime::add_material`]:
/// `color_factor * pixel_map` (sampled nearest) as base colour, a roughness and no metal,
/// and `emissive_factor * pixel_map` as emission.
pub fn pixel_material() -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Surface);
    graph.parameters = vec![
        ParameterDecl::texture(PIXEL_MAP, TextureRef::Builtin(BuiltinTexture::White)),
        ParameterDecl::sampler(
            PIXEL_SAMPLER,
            SamplerValue {
                filter: SamplerFilter::Nearest,
                address: SamplerAddress::Clamp,
                anisotropy: 1,
            },
        ),
        ParameterDecl::color(PIXEL_COLOR_FACTOR, [1.0; 4]),
        ParameterDecl::float(PIXEL_ROUGHNESS, 0.9),
        ParameterDecl::vec3(PIXEL_EMISSIVE, [0.0; 3]),
    ];
    let param =
        |graph: &mut MaterialGraph, name: &str| graph.add(NodeOp::Parameter { name: name.into() });
    let texture = param(&mut graph, PIXEL_MAP);
    let sampler = param(&mut graph, PIXEL_SAMPLER);
    let sample = graph.add(NodeOp::TextureSample);
    graph.connect(texture, "out", sample, "texture");
    graph.connect(sampler, "out", sample, "sampler");

    let factor = param(&mut graph, PIXEL_COLOR_FACTOR);
    let base = graph.add(NodeOp::Multiply);
    graph.connect(sample, "rgba", base, "a");
    graph.connect(factor, "out", base, "b");
    graph.connect_output(base, "out", "base_color");

    let roughness = param(&mut graph, PIXEL_ROUGHNESS);
    graph.connect_output(roughness, "out", "roughness");

    let glow = param(&mut graph, PIXEL_EMISSIVE);
    let emissive = graph.add(NodeOp::Multiply);
    graph.connect(sample, "rgb", emissive, "a");
    graph.connect(glow, "out", emissive, "b");
    graph.connect_output(emissive, "out", "emissive");
    Material::new(PIXEL_MATERIAL, graph)
}

/// An instance of [`pixel_material`] named `name` that samples the runtime texture `texture`
/// (registered with `MaterialRuntime::upload_texture`, as sRGB).
pub fn pixel_instance(
    name: impl Into<String>,
    texture: impl Into<String>,
    roughness: f32,
    emissive: f32,
) -> MaterialInstance {
    MaterialInstance::new(name, PIXEL_MATERIAL)
        .with(
            PIXEL_MAP,
            ParameterValue::Texture(TextureRef::Named(texture.into())),
        )
        .with(PIXEL_ROUGHNESS, ParameterValue::Float(roughness))
        .with(PIXEL_EMISSIVE, ParameterValue::Vec3([emissive; 3]))
}

#[cfg(test)]
mod tests {
    use euc_materials::CompileOptions;

    use super::*;

    #[test]
    fn the_pixel_material_compiles_with_one_nearest_sample() {
        let material = pixel_material();
        let compiled = material
            .graph
            .compile(&CompileOptions::default())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(compiled.cost.texture_samples, 1);
        assert_eq!(compiled.layout.texture_names().len(), 1);
        assert_eq!(compiled.layout.sampler_names().len(), 1);
        let instance = pixel_instance("map", "maps/town", 0.8, 0.1);
        assert_eq!(instance.parent, PIXEL_MATERIAL);
        assert!(instance.overrides.contains_key(PIXEL_MAP));
    }
}
