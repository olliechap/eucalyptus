//! Masked shadows (MAT-01) on whatever adapter is present (lavapipe in CI): a masked panel
//! casts a cut-out shadow into lighting's shadow maps. Each test returns early without an
//! adapter.

use std::time::Duration;

use euc_lighting::units::luminance;
use euc_lighting::{
    AoMethod, GiMethod, LightDesc, LightingFeature, LightingHandle, LightingSettings, SkyLight,
    LIT_HDR,
};
use euc_materials::material::ALPHA_CUTOFF;
use euc_materials::{
    leaf_shading_model, standard_material, MaterialDomain, MaterialFeature, MaterialInstance,
    MaterialRuntime, MaterialSettings, ParameterValue, PbrAlphaMode, PbrMaterialData,
    SharedRuntime,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, MaterialId, MaterialParams, MaterialWeather, MeshData,
    Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 32;
const WAIT: Duration = Duration::from_secs(120);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

struct Scene {
    r: Renderer,
    runtime: SharedRuntime,
    lighting: LightingHandle,
    cube: GeometryId,
}

impl Scene {
    /// A floor lit by a sun travelling down and towards +X, direct light only.
    fn new() -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let runtime = MaterialRuntime::new(
            &device,
            MaterialSettings {
                param_buffer_mb: 16,
                ..MaterialSettings::default()
            },
        )
        .expect("runtime")
        .shared();
        r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .expect("materials");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        lighting.request_capture(&[LIT_HDR]);
        lighting.set_settings(LightingSettings {
            ao: AoMethod::Off,
            gi_method: GiMethod::Baked,
            ..LightingSettings::default()
        });
        let e = 45f32.to_radians();
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(e.cos(), -e.sin(), 0.0), 20_000.0),
        );
        lighting.set_sky(SkyLight {
            intensity_scale: 1.0,
            upper_hemisphere_color: [10.0; 3],
            lower_hemisphere_color: [10.0; 3],
        });
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        let mut s = Self {
            r,
            runtime,
            lighting,
            cube,
        };
        let floor = s.r.scene_mut().add_material(MaterialParams {
            base_color: [0.5, 0.5, 0.5, 1.0],
            roughness: 1.0,
            ..MaterialParams::default()
        });
        s.add_box(floor, Vec3::new(0.0, -0.5, 0.0), Vec3::new(40.0, 1.0, 40.0));
        Some(s)
    }

    fn add_box(&mut self, material: MaterialId, center: Vec3, size: Vec3) {
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        self.r.scene_mut().spawn(desc).expect("instance");
    }

    /// A thin 1 m panel one metre up, over the origin: its shadow falls around `(1, 0, 0)`.
    fn panel(&mut self, material: MaterialId) {
        self.add_box(
            material,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 0.05, 1.0),
        );
    }

    /// The scene's one masked instance of the standard material: alpha 0.3, cutoff `cutoff`.
    fn masked(&mut self, name: &str, cutoff: f32) -> MaterialId {
        let mut rt = self.runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Masked))
            .unwrap();
        let data = PbrMaterialData {
            name: name.into(),
            base_color: [0.8, 0.8, 0.8, 0.3],
            alpha_mode: PbrAlphaMode::Mask(cutoff),
            double_sided: true,
            ..PbrMaterialData::default()
        };
        rt.add_instance(self.r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    }

    /// Lit luminance of the floor at `(1, 0, 0)`, seen from straight above it.
    fn shadowed_floor(&mut self) -> f32 {
        self.runtime.lock().unwrap().wait_idle(WAIT);
        let view = View::perspective(ViewId(0), at(1.0, 5.0, 1.0), 0.5, SIZE, SIZE)
            .looking_at(at(1.0, 0.0, 0.0));
        for _ in 0..2 {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
        let hdr = self
            .lighting
            .read_capture(self.r.device(), view.id, LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("float texels");
        let c = (SIZE / 2 * SIZE + SIZE / 2) as usize;
        luminance([hdr[c][0], hdr[c][1], hdr[c][2]])
    }
}

#[test]
fn masked_surfaces_cast_cut_out_shadows() {
    let Some(mut open) = Scene::new() else {
        return;
    };
    let unshadowed = open.shadowed_floor();

    let mut solid = Scene::new().unwrap();
    let opaque = solid.r.scene_mut().add_material(MaterialParams::default());
    solid.panel(opaque);
    let opaque_shadow = solid.shadowed_floor();

    let mut cut = Scene::new().unwrap();
    let id = cut.masked("leaf", 0.5);
    cut.panel(id);
    let cut_shadow = cut.shadowed_floor();
    // The same panel with its mask above the cutoff casts a full shadow again.
    cut.runtime
        .lock()
        .unwrap()
        .set_parameter("leaf", ALPHA_CUTOFF, ParameterValue::Float(0.2))
        .unwrap();
    let kept_shadow = cut.shadowed_floor();
    eprintln!(
        "floor at (1, 0, 0): {unshadowed} open, {opaque_shadow} under an opaque panel, \
         {cut_shadow} under a cut-out panel, {kept_shadow} under a kept masked panel"
    );
    assert!(
        opaque_shadow < unshadowed * 0.5,
        "the opaque panel casts a shadow: {opaque_shadow} of {unshadowed}"
    );
    assert!(
        cut_shadow > unshadowed * 0.95,
        "alpha 0.3 under cutoff 0.5 casts no shadow: {cut_shadow} of {unshadowed}"
    );
    assert!(
        kept_shadow < unshadowed * 0.5,
        "alpha 0.3 over cutoff 0.2 casts a shadow: {kept_shadow} of {unshadowed}"
    );
}

/// `Material::fog` and an instance's own value reach the scene (ENV-45), where the fog passes
/// look for a material that asks for less than all of it.
#[test]
fn a_materials_fog_reaches_the_scene_and_an_instance_overrides_it() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    let runtime = s.runtime.clone();
    let mut rt = runtime.lock().unwrap();
    let mut half = standard_material(MaterialDomain::Surface);
    half.name = "half_fog".into();
    half.fog = 0.5;
    rt.add_material(half).unwrap();
    assert!(!s.r.scene().has_material_fog());

    let mut full = MaterialInstance::new("full", "half_fog");
    full.fog = Some(1.0);
    rt.add_instance(s.r.scene_mut(), full).unwrap();
    assert!(!s.r.scene().has_material_fog(), "the instance takes it all");

    let own = MaterialInstance::new("own", "half_fog");
    rt.add_instance(s.r.scene_mut(), own).unwrap();
    assert!(s.r.scene().has_material_fog(), "the material takes half");
}

/// `Material::weather` and an instance's own reach the scene (ENV-35), where the environment's
/// surface pass looks, beside the material's flags and without touching them.
#[test]
fn a_materials_weather_reaches_the_scene_and_an_instance_overrides_it() {
    let Some(mut s) = Scene::new() else {
        return;
    };
    let runtime = s.runtime.clone();
    let mut rt = runtime.lock().unwrap();
    let shiny = MaterialWeather {
        porosity: Some(0.0),
        puddles: Some(false),
        ..MaterialWeather::default()
    };
    let mut glazed = standard_material(MaterialDomain::Surface);
    glazed.name = "glazed".into();
    glazed.weather = shiny;
    rt.add_material(glazed).unwrap();
    let own = MaterialInstance::new("own", "glazed");
    let own = rt.add_instance(s.r.scene_mut(), own).unwrap();
    assert_eq!(s.r.scene().material_weather(own), Some(shiny));
    assert_eq!(s.r.scene().material_flags(own) >> 16, 0);

    let indoors = MaterialWeather {
        wets: false,
        snow: Some(false),
        ..MaterialWeather::default()
    };
    let mut dry = MaterialInstance::new("dry", "own");
    dry.weather = Some(indoors);
    let dry = rt.add_instance(s.r.scene_mut(), dry).unwrap();
    assert_eq!(s.r.scene().material_weather(dry), Some(indoors));

    // From an imported material: written only where it says something, and refused if odd.
    let mut data = PbrMaterialData::default();
    assert_eq!(data.to_instance().unwrap().weather, None);
    data.weather = indoors;
    assert_eq!(data.to_instance().unwrap().weather, Some(indoors));
    data.weather.porosity = Some(f32::NAN);
    assert!(data.to_instance().is_err());
}

/// Lit luminance of one leaf 3 m up, seen from above and from below, with the sun above it.
fn leaf_sides(keep_normal: bool, light_through: f32) -> Option<[f32; 2]> {
    let mut s = Scene::new()?;
    let material = {
        let mut rt = s.runtime.lock().unwrap();
        rt.register_shading_model(leaf_shading_model()).unwrap();
        rt.add_material(standard_material(MaterialDomain::Masked))
            .unwrap();
        let data = PbrMaterialData {
            name: "leaf".into(),
            base_color: [0.3, 0.6, 0.2, 1.0],
            metallic: 0.0,
            alpha_mode: PbrAlphaMode::Mask(0.5),
            double_sided: true,
            keep_normal,
            light_through,
            ..PbrMaterialData::default()
        };
        rt.add_instance(s.r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    };
    let card = MeshData {
        positions: vec![
            [-1.0, 0.0, -1.0],
            [-1.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 0.0, -1.0],
        ],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..MeshData::default()
    };
    let device = s.r.device().clone();
    let mesh = s.r.scene_mut().meshes_mut().upload(&device, &card).unwrap();
    let geometry = s.r.scene_mut().meshes_mut().single(mesh).unwrap();
    let mut desc = InstanceDesc::new(geometry, at(0.0, 3.0, 0.0));
    desc.material = material;
    s.r.scene_mut().spawn(desc).unwrap();
    s.runtime.lock().unwrap().wait_idle(WAIT);
    Some([5.0, 1.0].map(|eye| {
        let view = View::perspective(ViewId(0), at(0.0, eye, 0.4), 0.5, SIZE, SIZE)
            .looking_at(at(0.0, 3.0, 0.0));
        for _ in 0..2 {
            s.r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
        }
        assert_eq!(s.lighting.shading_model_error(), None);
        let hdr = s
            .lighting
            .read_capture(s.r.device(), view.id, LIT_HDR)
            .expect("capture")
            .to_f32()
            .expect("float texels");
        let c = hdr[(SIZE / 2 * SIZE + SIZE / 2) as usize];
        luminance([c[0], c[1], c[2]])
    }))
}

#[test]
fn a_leaf_can_be_lit_alike_from_both_sides_or_let_light_through() {
    let Some([top, under]) = leaf_sides(false, 0.0) else {
        return;
    };
    assert!(
        under < 0.05 * top,
        "a plain leaf is dark below: {under} of {top}"
    );
    let [kept_top, kept] = leaf_sides(true, 0.0).unwrap();
    assert!((kept_top / top - 1.0).abs() < 1e-3, "{kept_top} of {top}");
    assert!((kept / top - 1.0).abs() < 0.05, "kept: {kept} of {top}");
    let [half_top, half] = leaf_sides(false, 0.5).unwrap();
    let [_, whole] = leaf_sides(false, 1.0).unwrap();
    eprintln!("top {top}, under {under}, kept {kept}, half {half}, whole {whole}");
    assert!((half_top / top - 1.0).abs() < 1e-3, "{half_top} of {top}");
    assert!(
        (whole / top - 1.0).abs() < 0.1,
        "all through: {whole} of {top}"
    );
    assert!(((half - under) / (whole - under) - 0.5).abs() < 0.01);
}
