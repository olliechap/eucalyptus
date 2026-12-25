//! Imported glTF materials map onto the standard PBR material. The importer's `MaterialIr`
//! converts field by field into `PbrMaterialData`; a loader names each texture by the key it
//! registers the texture under in the runtime.

use euc_asset_pipeline::ir::{AlphaMode, MaterialIr, TextureRef as IrTexture};
use euc_materials::material::{
    ALPHA_CUTOFF, BASE_COLOR_FACTOR, BASE_COLOR_MAP, EMISSIVE_MAP, METAL_ROUGH_MAP, NORMAL_MAP,
    NORMAL_SCALE,
};
use euc_materials::{
    standard_material, MaterialDomain, ParameterValue, PbrAlphaMode, PbrMaterialData, TextureRef,
    STANDARD_MASKED,
};

/// The mapping a loader writes: textures are named `<asset>/texture<index>`.
fn from_ir(asset: &str, ir: &MaterialIr) -> PbrMaterialData {
    let name = |t: &Option<IrTexture>| t.map(|t| format!("{asset}/texture{}", t.texture));
    PbrMaterialData {
        name: ir.name.clone(),
        base_color: ir.base_color,
        base_color_texture: name(&ir.base_color_texture),
        metallic: ir.metallic,
        roughness: ir.roughness,
        metallic_roughness_texture: name(&ir.metallic_roughness_texture),
        normal_texture: name(&ir.normal_texture),
        normal_scale: ir.normal_scale,
        emissive: ir.emissive,
        emissive_texture: name(&ir.emissive_texture),
        occlusion_texture: name(&ir.occlusion_texture),
        occlusion_strength: ir.occlusion_strength,
        occlusion_uv_set: ir.occlusion_texture.map_or(0, |t| t.uv_set),
        alpha_mode: match ir.alpha_mode {
            AlphaMode::Opaque => PbrAlphaMode::Opaque,
            AlphaMode::Mask(cutoff) => PbrAlphaMode::Mask(cutoff),
            AlphaMode::Blend => PbrAlphaMode::Blend,
        },
        double_sided: ir.double_sided,
        ..PbrMaterialData::default()
    }
}

#[test]
fn an_imported_material_becomes_a_standard_instance() {
    let texture = |index| {
        Some(IrTexture {
            texture: index,
            uv_set: 0,
        })
    };
    let ir = MaterialIr {
        name: "fern".into(),
        base_color: [0.4, 0.7, 0.3, 1.0],
        base_color_texture: texture(0),
        metallic: 0.0,
        roughness: 0.9,
        metallic_roughness_texture: texture(1),
        normal_texture: texture(2),
        normal_scale: 0.5,
        emissive_texture: texture(3),
        alpha_mode: AlphaMode::Mask(0.35),
        double_sided: true,
        ..MaterialIr::default()
    };
    let data = from_ir("plants/fern.gltf", &ir);
    // Defaults agree, so an empty glTF material maps onto the glTF defaults.
    assert_eq!(
        from_ir("a", &MaterialIr::default()),
        PbrMaterialData::default()
    );
    let instance = data.to_instance().unwrap();
    assert_eq!(instance.parent, STANDARD_MASKED);
    assert_eq!(instance.two_sided, Some(true));
    let named =
        |n: u32| ParameterValue::Texture(TextureRef::Named(format!("plants/fern.gltf/texture{n}")));
    assert_eq!(instance.overrides[BASE_COLOR_MAP], named(0));
    assert_eq!(instance.overrides[METAL_ROUGH_MAP], named(1));
    assert_eq!(instance.overrides[NORMAL_MAP], named(2));
    assert_eq!(instance.overrides[EMISSIVE_MAP], named(3));
    assert_eq!(instance.overrides[NORMAL_SCALE], ParameterValue::Float(0.5));
    assert_eq!(
        instance.overrides[ALPHA_CUTOFF],
        ParameterValue::Float(0.35)
    );
    assert_eq!(
        instance.overrides[BASE_COLOR_FACTOR],
        ParameterValue::Vec4([0.4, 0.7, 0.3, 1.0])
    );
    let material = standard_material(MaterialDomain::Masked);
    for (name, value) in &instance.overrides {
        let decl = material.graph.parameters.iter().find(|d| &d.name == name);
        assert!(decl.is_some_and(|d| value.fits(d.ty)), "{name}");
    }
}
