//! The device-free PSO cook: a build machine with no GPU writes the payload a runtime with the
//! same materials and cull states would, entry for entry.

use euc_materials::{
    standard_material, BlobLibrary, MaterialDomain, MaterialError, MaterialInstance,
    MaterialRuntime, MaterialSettings, PsoCook, PsoManifest, PSO_MANIFEST_FILE, STANDARD_OPAQUE,
};
use euc_renderer::{Renderer, RendererDesc};
use euc_rhi::Device;

fn settings() -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    }
}

fn cook() -> PsoCook {
    let mut cook = PsoCook::new(settings());
    for domain in [
        MaterialDomain::Surface,
        MaterialDomain::Masked,
        // Translucent compiles but has no pipelines in v1.
        MaterialDomain::Translucent,
    ] {
        cook.add_material(standard_material(domain)).unwrap();
    }
    cook.add_cull(STANDARD_OPAQUE, true).unwrap();
    cook
}

#[test]
fn the_device_free_cook_writes_a_payload() {
    let dir = std::env::temp_dir().join(format!("euc_materials_pso_cook_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = cook().cook(&dir).unwrap();
    // Opaque: one-sided and two-sided; masked: one-sided and its shadow depth pipeline. Both
    // vertex paths each.
    let labels: Vec<&str> = manifest.records.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(manifest.records.len(), 8, "{labels:?}");
    for label in [
        "materials.standard.opaque.two_sided.gbuffer.static",
        "materials.standard.masked.shadow.static",
        "materials.standard.masked.shadow.skinned",
    ] {
        assert!(labels.contains(&label), "{labels:?}");
    }
    let text = std::fs::read_to_string(dir.join(PSO_MANIFEST_FILE)).unwrap();
    assert_eq!(text, manifest.to_ron().unwrap());
    let back = PsoManifest::from_ron(&text).unwrap();
    for (a, b) in manifest.records.iter().zip(&back.records) {
        assert_eq!(a.id().unwrap(), b.id().unwrap());
    }
    // Every shader the manifest names has its blob.
    BlobLibrary::load(&dir).unwrap();
    let blobs = std::fs::read_dir(dir.join("blobs")).unwrap().count();
    assert_eq!(blobs, manifest.shaders().len());

    let mut cook = cook();
    assert!(matches!(
        cook.add_cull("standard.nothing", true),
        Err(MaterialError::Unknown(_))
    ));
    assert!(matches!(
        cook.add_material(standard_material(MaterialDomain::Surface)),
        Err(MaterialError::Duplicate(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_device_free_cook_matches_the_runtime() {
    let Ok(device) = Device::headless() else {
        return;
    };
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    for domain in [
        MaterialDomain::Surface,
        MaterialDomain::Masked,
        MaterialDomain::Translucent,
    ] {
        runtime.add_material(standard_material(domain)).unwrap();
    }
    let instance = MaterialInstance {
        two_sided: Some(true),
        ..MaterialInstance::new("two", STANDARD_OPAQUE)
    };
    runtime
        .add_instance(renderer.scene_mut(), instance)
        .unwrap();
    let from_runtime = runtime.pso_manifest().unwrap().to_ron().unwrap();
    let from_cook = cook().manifest().unwrap().to_ron().unwrap();
    assert_eq!(from_cook, from_runtime);
}

#[test]
fn masked_shadow_pipelines_do_not_count_against_the_permutation_budget() {
    // One permutation, two vertex paths: exactly the budget, shadow pipelines on top.
    let mut cook = PsoCook::new(MaterialSettings {
        max_permutations: 2,
        ..settings()
    });
    cook.add_material(standard_material(MaterialDomain::Masked))
        .unwrap();
    let manifest = cook.manifest().unwrap();
    assert_eq!(manifest.records.len(), 4);
    assert_eq!(
        manifest.shaders().len(),
        1,
        "one module for G-buffer and shadow"
    );
}
