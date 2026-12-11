//! GPU tests of the volumetric fog (ENV-05) on whatever adapter is present (lavapipe in CI).
//! The lit froxels and the integrated volume are read back and compared with the CPU twin in
//! `euc_env_render::fog`; the composite with the closed form of a uniform medium; a sealed
//! room with lighting's cascades and probes for leaks; the temporal fog (ENV-17) with the twin's
//! jitter, reprojection and blend. Each test returns early without an adapter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_env_render::{
    add_smoke, integrate_column, lit_point, medium_at, medium_at_with, temporal_blend,
    AtmosphereSky, EnvironmentFeature, EnvironmentHandle, FogMedia, FogPoint, FogSettings,
    FogShape, FogVolume, FroxelGrid, Medium, SkyInputs, FOG_JITTER_FRAMES, FOG_TILE_PX,
};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, ProbeVolume, SkyLight};
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeOp, SharedRuntime,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::shaders::{FORWARD_FOG_WGSL, MEDIA_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_fog_layout_entries, media_fixed, media_layout_entries, ForwardFogReads, MediaGrid,
    MediaWrites, ResourceUse, TranslucentItem, TranslucentLayer, UseKind, ViewKind,
    TRANSLUCENT_QUEUE, VIEW_KEEP_FRAMES,
};
use euc_renderer::{
    BuildContext, ForwardDirectional, ForwardLight, FrameInput, GeometryId, InsertionPoint,
    InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData, PassKind, PrepareContext,
    RenderError, RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, TextureWrite,
    View, ViewId, FLAG_CAST_SHADOW, FLAG_HIDDEN, SCENE_HDR,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendMode, ColorTarget, ComputePassDesc, ComputePipelineDesc, DepthState,
    GraphicsPipelineDesc, PipelineDesc, PipelineHandle, ShaderStages,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};

const SIZE: u32 = 64;

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn hdr_texture(ctx: &PrepareContext<'_>, label: &str) -> Result<Texture, RenderError> {
    Ok(ctx.device.create_texture(&TextureDesc::d2(
        label,
        SIZE,
        SIZE,
        Format::Rgba16Float,
        TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
    ))?)
}

/// Clears `scene.hdr` to black after lighting, so what the fog adds is all there is.
struct Blackout(Option<Texture>);

impl RenderFeature for Blackout {
    fn name(&self) -> &'static str {
        "test.blackout"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let t = hdr_texture(ctx, "test.black")?;
        ctx.device.write_texture(
            t,
            &TextureRegion::full(SIZE, SIZE),
            &vec![0u8; (SIZE * SIZE * 8) as usize],
            None,
        )?;
        self.0 = Some(t);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(black) = self.0 else { return };
        graph.add_pass(
            "test.blackout",
            InsertionPoint::Lighting,
            PassKind::Copy,
            move |pass| {
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.write_texture(t, TextureWrite::Copy));
                Box::new(move |ctx| {
                    if let Some(dst) = hdr.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(black, &region, dst, &region);
                    }
                })
            },
        );
    }
}

/// Copies `scene.hdr` out after the environment's passes.
struct Grab(Arc<Mutex<Option<Texture>>>);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.0.lock().unwrap() = Some(hdr_texture(ctx, "test.grab")?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = *self.0.lock().unwrap() else {
            return;
        };
        graph.add_pass(
            "test.grab",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let hdr = pass
                    .texture(SCENE_HDR)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = hdr.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }
}

/// Sets the frame's forward light after the renderer's own stand-in, for tests without a
/// lighting feature.
struct LightSetter(Arc<Mutex<Option<ForwardLight>>>);

impl RenderFeature for LightSetter {
    fn name(&self) -> &'static str {
        "test.forward_light"
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if let Some(light) = self.0.lock().unwrap().clone() {
            ctx.scene.set_forward_light(light);
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {}
}

struct Rig {
    r: Renderer,
    light: Arc<Mutex<Option<ForwardLight>>>,
    env: EnvironmentHandle,
    lighting: Option<LightingHandle>,
    grab: Arc<Mutex<Option<Texture>>>,
    cube: GeometryId,
    materials: Option<SharedRuntime>,
}

impl Rig {
    fn new(blackout: bool, lighting: bool) -> Option<Self> {
        Self::build(blackout, lighting, false)
    }

    /// A rig whose fog volumes may name Volume materials.
    fn with_materials() -> Option<Self> {
        Self::build(false, false, true)
    }

    /// A rig with `writer` registered after the environment (ENV-18).
    fn with_writer(writer: Box<dyn RenderFeature>) -> Option<Self> {
        Self::build_with(false, false, false, Some(writer))
    }

    fn build(blackout: bool, lighting: bool, materials: bool) -> Option<Self> {
        Self::build_with(blackout, lighting, materials, None)
    }

    fn build_with(
        blackout: bool,
        lighting: bool,
        materials: bool,
        writer: Option<Box<dyn RenderFeature>>,
    ) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut env = EnvironmentFeature::new();
        let mut runtime = None;
        if materials {
            let shared = MaterialRuntime::new(
                &device,
                MaterialSettings {
                    param_buffer_mb: 16,
                    ..MaterialSettings::default()
                },
            )
            .expect("material runtime")
            .shared();
            r.add_feature(Box::new(MaterialFeature::new(shared.clone())))
                .expect("material feature");
            env = env.with_materials(shared.clone());
            runtime = Some(shared);
        }
        let handle = env.handle();
        let mut lit = None;
        let light = Arc::default();
        r.add_feature(Box::new(LightSetter(Arc::clone(&light))))
            .expect("light setter");
        if lighting {
            let feature = LightingFeature::new();
            lit = Some(feature.handle());
            env = env.with_lighting(feature.handle());
            r.add_feature(Box::new(feature)).expect("lighting");
        }
        if blackout {
            r.add_feature(Box::new(Blackout(None))).expect("blackout");
        }
        r.add_feature(Box::new(env)).expect("environment");
        if let Some(writer) = writer {
            r.add_feature(writer).expect("media writer");
        }
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        let mut rig = Self {
            r,
            light,
            env: handle,
            lighting: lit,
            grab,
            cube,
            materials: runtime,
        };
        // ENV-05's and ENV-15's tests sample the froxels' centres; the temporal tests (ENV-17)
        // turn it back on.
        rig.set("r.env.fog_temporal", SettingValue::Bool(false));
        Some(rig)
    }

    /// A Volume-domain material instance of `graph`.
    fn volume_material(&mut self, name: &str, graph: MaterialGraph) -> MaterialId {
        let runtime = self.materials.clone().expect("a rig with materials");
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new(name, graph))
            .expect("material");
        rt.add_instance(
            self.r.scene_mut(),
            MaterialInstance::new(format!("{name}.i"), name),
        )
        .expect("instance")
    }

    /// Waits for every material pipeline and renders `view` until a frame draws every
    /// material volume with its own pipeline (no `standard.volume` fallback), so instances
    /// are bound however slowly the pipelines compiled.
    fn settle(&mut self, view: &View) {
        for _ in 0..2 {
            self.frame(std::slice::from_ref(view));
        }
        let Some(runtime) = self.materials.clone() else {
            return;
        };
        for _ in 0..60 {
            runtime.lock().unwrap().wait_idle(Duration::from_secs(120));
            let before = self.env.fog_material_fallbacks();
            self.frame(std::slice::from_ref(view));
            if self.env.fog_material_fallbacks() == before {
                return;
            }
        }
        panic!("material volumes still draw standard.volume after 60 frames");
    }

    fn add_box(&mut self, center: Vec3, size: Vec3) -> InstanceId {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).expect("instance")
    }

    fn show(&mut self, id: InstanceId, shown: bool) {
        let flags = if shown {
            FLAG_CAST_SHADOW
        } else {
            FLAG_CAST_SHADOW | FLAG_HIDDEN
        };
        self.r.scene_mut().set_flags(id, flags).expect("flags");
    }

    fn set(&mut self, key: &str, value: SettingValue) {
        let used = self
            .r
            .apply_settings(&|k| (k == key).then(|| value.clone()));
        assert_eq!(used, [key.to_string()]);
    }

    fn frame(&mut self, views: &[View]) {
        self.r
            .render(&FrameInput { views, time: 0.0 })
            .expect("frame");
    }

    fn image(&self) -> Vec<[f32; 4]> {
        let texture = self.grab.lock().unwrap().expect("grab texture");
        self.read(texture, 0)
    }

    fn read(&self, texture: Texture, layer: u32) -> Vec<[f32; 4]> {
        self.r
            .device()
            .read_texture(texture, 0, layer)
            .expect("read")
            .to_f32()
            .expect("texels")
    }

    /// Every slice of a fog volume, slice-major.
    fn read_volume(&self, texture: Texture, grid: &FroxelGrid) -> Vec<Vec<[f32; 4]>> {
        (0..grid.size[2]).map(|z| self.read(texture, z)).collect()
    }
}

fn camera(position: WorldPos, target: WorldPos) -> View {
    View::perspective(ViewId(0), position, 1.0, SIZE, SIZE).looking_at(target)
}

/// World direction through render pixel `(px, py)` (continuous coordinates).
fn dir_at(view: &View, px: f32, py: f32) -> Vec3 {
    let p = view.projection_matrix();
    let ndc_x = px / SIZE as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - py / SIZE as f32 * 2.0;
    view.rotation
        .rotate(Vec3::new(ndc_x / p.at(0, 0), ndc_y / p.at(1, 1), -1.0))
        .normalize_or_zero()
}

fn forward_axis(view: &View) -> Vec3 {
    view.rotation.rotate(Vec3::new(0.0, 0.0, -1.0))
}

fn close(got: f32, want: f32, rel: f32, floor: f32) -> bool {
    (got - want).abs() <= rel * want.abs().max(floor)
}

/// A camera 3 m up looking along -z, a grid of 64 × 64 / 16 tiles and 16 slices to 200 m.
fn small_grid(rig: &mut Rig) -> FroxelGrid {
    rig.set("r.env.fog_slices", SettingValue::Int(16));
    rig.set("r.env.fog_far_m", SettingValue::Int(200));
    FroxelGrid::for_view(SIZE, SIZE, 16, 200.0)
}

fn test_media() -> FogMedia {
    FogMedia {
        density: 0.02,
        base_y_m: 2.0,
        scale_height_m: 8.0,
        albedo: [0.9, 0.8, 0.7],
        anisotropy: 0.4,
        noise: 0.3,
        noise_cell_m: 6.0,
        noise_offset_m: DVec3::new(3.0, 0.0, 1.0),
    }
}

fn test_volume() -> FogVolume {
    FogVolume {
        centre: at(0.0, 3.0, -35.0),
        shape: FogShape::Box {
            half_extents: Vec3::new(20.0, 10.0, 20.0),
        },
        extinction_per_m: 0.05,
        albedo: [0.2, 0.9, 0.3],
        emission: [0.0, 0.01, 0.02],
        falloff_m: 2.0,
        material: None,
    }
}

/// The forward light the tests light the fog by without a lighting feature.
fn test_light() -> ForwardLight {
    ForwardLight {
        directional: vec![ForwardDirectional {
            direction: Vec3::new(0.3, -0.5, -0.8).normalize_or_zero(),
            color: [400.0, 380.0, 350.0],
        }],
        sky_up: [20.0, 30.0, 50.0],
        sky_down: [5.0, 5.0, 4.0],
    }
}

#[test]
fn the_lit_volume_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    let grid = small_grid(&mut rig);
    let media = test_media();
    let volume = test_volume();
    rig.env.set_fog_media(Some(media));
    rig.env.set_fog_volumes(vec![volume]);
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    let light = test_light();
    *rig.light.lock().unwrap() = Some(light.clone());
    rig.add_box(Vec3::new(0.0, -0.5, -100.0), Vec3::new(400.0, 1.0, 400.0));
    let eye = at(0.0, 3.0, 0.0);
    let view = camera(eye, at(0.2, 2.5, -1.0));
    rig.frame(std::slice::from_ref(&view));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    assert_eq!(out.grid, grid);
    let lit = rig.read_volume(out.lit_media, &grid);
    let integrated = rig.read_volume(out.integrated, &grid);
    let sun = light.directional[0];
    let ambient = [0, 1, 2].map(|i| 0.5 * (light.sky_up[i] + light.sky_down[i]));
    let axis = forward_axis(&view);
    let mut checked = 0;
    let mut in_volume = 0;
    for y in 0..grid.size[1] {
        for x in 0..grid.size[0] {
            let [px, py] = grid.tile_centre(x, y, SIZE, SIZE);
            let dir = dir_at(&view, px, py);
            let cos = dir.dot(axis);
            let mut points = Vec::new();
            let mut steps = Vec::new();
            for z in 0..grid.size[2] {
                let depth = grid.slice_depth(z as f32 + 0.5);
                let p = eye.offset(dir * (depth / cos));
                let medium = medium_at(&media, &[volume], p);
                in_volume += usize::from(volume.weight(p.relative_to(volume.centre)) > 0.0);
                let want = lit_point(
                    &medium,
                    Some((sun.direction, sun.color)),
                    ambient,
                    media.anisotropy,
                    dir * -1.0,
                );
                let got = lit[z as usize][(y * grid.size[0] + x) as usize];
                assert!(
                    close(got[3], want.extinction, 0.01, 1e-4),
                    "extinction at {x},{y},{z}: {} vs {}",
                    got[3],
                    want.extinction
                );
                for c in 0..3 {
                    assert!(
                        close(got[c], want.scattering[c], 0.01, 1e-3),
                        "scattering {c} at {x},{y},{z}: {got:?} vs {want:?}"
                    );
                }
                checked += 1;
                // The integration, from what the GPU lit.
                points.push(FogPoint {
                    scattering: [got[0], got[1], got[2]],
                    extinction: got[3],
                });
                let step = (grid.slice_depth(z as f32 + 1.0) - grid.slice_depth(z as f32)) / cos;
                steps.push(step);
            }
            let column = integrate_column(&points, &steps);
            for (z, (radiance, t)) in column.iter().enumerate() {
                let got = integrated[z][(y * grid.size[0] + x) as usize];
                assert!(
                    close(got[3], *t, 0.005, 0.01),
                    "T at {x},{y},{z}: {got:?} vs {t}"
                );
                for c in 0..3 {
                    assert!(
                        close(got[c], radiance[c], 0.01, 0.01),
                        "in-scatter {c} at {x},{y},{z}: {got:?} vs {radiance:?}"
                    );
                }
            }
        }
    }
    assert_eq!(checked, 4 * 4 * 16);
    assert!(in_volume > 4, "only {in_volume} froxels in the volume");
    // The fog is visible: the far slices let less through than the near.
    let t_far = integrated[15][5][3];
    assert!(t_far < 0.9, "{t_far}");
}

#[test]
fn a_uniform_fog_over_a_wall_is_the_closed_form() {
    let Some(mut rig) = Rig::new(true, false) else {
        return;
    };
    small_grid(&mut rig);
    let sigma = 0.03f32;
    let albedo = [0.9, 0.6, 0.3];
    rig.env.show_sky(false);
    rig.env.set_fog_media(Some(FogMedia {
        density: sigma,
        base_y_m: 1e4,
        albedo,
        ..FogMedia::NONE
    }));
    let ambient = 40.0f32;
    *rig.light.lock().unwrap() = Some(ForwardLight {
        directional: Vec::new(),
        sky_up: [ambient; 3],
        sky_down: [ambient; 3],
    });
    // A wall 40 m ahead filling the view, seen from the origin.
    let wall_m = 40.0f32;
    rig.add_box(
        Vec3::new(0.0, 0.0, -wall_m - 0.5),
        Vec3::new(400.0, 400.0, 1.0),
    );
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0));
    rig.frame(std::slice::from_ref(&view));
    let image = rig.image();
    let mut worst = 0.0f32;
    for py in [8u32, 24, 40, 56] {
        for px in [8u32, 24, 40, 56] {
            let dir = dir_at(&view, px as f32 + 0.5, py as f32 + 0.5);
            let d = wall_m / -dir.z;
            let t = (-sigma * d).exp();
            let got = image[(py * SIZE + px) as usize];
            for c in 0..3 {
                let want = albedo[c] * ambient * (1.0 - t);
                worst = worst.max((got[c] - want).abs() / want);
            }
        }
    }
    assert!(worst < 0.02, "worst relative error {worst}");
    // Timings of warm frames, for the record (lavapipe: not a budget).
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    for (name, ms) in rig.env.pass_timings(rig.r.device()) {
        eprintln!("env pass {name}: {ms:.3} ms");
    }
}

#[test]
fn no_fog_leaves_the_atmosphere_untouched() {
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    rig.env.set_atmosphere(Some(AtmosphereSky {
        star_brightness: 0.0,
        ..AtmosphereSky::default()
    }));
    rig.env.set_sky_inputs(SkyInputs::default());
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    rig.add_box(
        Vec3::new(0.0, 20.0, -3_000.0),
        Vec3::new(2_000.0, 40.0, 10.0),
    );
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.2, -1.0));
    rig.frame(std::slice::from_ref(&view));
    let before = rig.image();
    rig.env.set_fog_media(Some(FogMedia::NONE));
    rig.frame(std::slice::from_ref(&view));
    let after = rig.image();
    assert!(rig.env.fog_outputs(ViewId(0)).is_some());
    assert_eq!(
        before, after,
        "an empty medium changed the atmosphere's image"
    );
    // A thick fog hides the far wall and the sky behind its own light.
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.05,
        base_y_m: 1e4,
        ..FogMedia::NONE
    }));
    rig.frame(std::slice::from_ref(&view));
    let foggy = rig.image();
    assert_ne!(foggy, before);
}

#[test]
fn competitive_play_caps_the_fog() {
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    let grid = small_grid(&mut rig);
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.2,
        base_y_m: 1e4,
        ..FogMedia::NONE
    }));
    rig.add_box(Vec3::new(0.0, -0.5, -100.0), Vec3::new(400.0, 1.0, 400.0));
    let view = camera(at(0.0, 3.0, 0.0), at(0.0, 3.0, -1.0));
    rig.env.set_competitive(true);
    rig.frame(std::slice::from_ref(&view));
    let out = rig.env.fog_outputs(ViewId(0)).expect("outputs");
    let cap = rig.env.settings().competitive_max_extinction;
    for slice in rig.read_volume(out.lit_media, &grid) {
        for froxel in slice {
            assert!(close(froxel[3], cap, 0.002, 1e-4), "{froxel:?} vs {cap}");
        }
    }
    // Fewer slices make a smaller grid.
    rig.set("r.env.fog_slices", SettingValue::Int(32));
    rig.frame(std::slice::from_ref(&view));
    let out = rig.env.fog_outputs(ViewId(0)).expect("outputs");
    assert_eq!(out.grid.size, [4, 4, 32]);
}

/// The sealed room's runs: in-scatter by froxel within `reach` metres of the eye.
fn room_inscatter(sealed: bool) -> Option<f32> {
    let mut rig = Rig::new(false, true)?;
    let lighting = rig.lighting.clone().unwrap();
    rig.set("r.env.fog_slices", SettingValue::Int(64));
    rig.set("r.env.fog_far_m", SettingValue::Int(200));
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.05,
        base_y_m: 1e4,
        albedo: [0.9; 3],
        anisotropy: 0.0,
        ..FogMedia::NONE
    }));
    // The sun overhead, a little tilted, with shadows; a bright sky.
    lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(0.1, -1.0, 0.05), 50_000.0).with_shadows(true),
    );
    lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [3_000.0, 4_000.0, 6_000.0],
        lower_hemisphere_color: [500.0; 3],
    });
    // A floor everywhere; walls and a roof around a 6 × 4 × 6 m room.
    rig.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(200.0, 1.0, 200.0));
    if sealed {
        let (w, h, t) = (6.0f32, 4.0f32, 0.5f32);
        rig.add_box(
            Vec3::new(0.0, h + t * 0.5, 0.0),
            Vec3::new(w + 2.0 * t, t, w + 2.0 * t),
        );
        for s in [-1.0f32, 1.0] {
            rig.add_box(
                Vec3::new(s * (w + t) * 0.5, h * 0.5, 0.0),
                Vec3::new(t, h, w + 2.0 * t),
            );
            rig.add_box(
                Vec3::new(0.0, h * 0.5, s * (w + t) * 0.5),
                Vec3::new(w, h, t),
            );
        }
        // What a probe bake of a sealed room gives: no light inside.
        lighting.set_probes(Some(ProbeVolume::new(at(-3.0, 0.0, -3.0), 2.0, [4, 3, 4])));
    }
    let view = camera(at(0.0, 2.0, 1.0), at(0.0, 2.0, -1.0));
    let shadow = View::shadow(ViewId(1), at(0.0, 20.0, 0.0), 30.0, 60.0, 256);
    for _ in 0..3 {
        rig.frame(&[view.clone(), shadow.clone()]);
    }
    let out = rig.env.fog_outputs(ViewId(0)).expect("outputs");
    let grid = out.grid;
    // Froxels up to 2.5 m away, all inside the room when it is there.
    let reach = (0..grid.size[2])
        .take_while(|&z| grid.slice_depth(z as f32 + 1.0) <= 2.5)
        .count() as u32;
    assert!(reach >= 4, "{reach}");
    let lit = rig.read_volume(out.lit_media, &grid);
    let mut sum = 0.0f32;
    for slice in &lit[..reach as usize] {
        for froxel in slice {
            sum += froxel[0] + froxel[1] + froxel[2];
        }
    }
    Some(sum)
}

#[test]
fn a_sealed_room_does_not_leak() {
    let Some(open) = room_inscatter(false) else {
        return;
    };
    let sealed = room_inscatter(true).unwrap();
    assert!(open > 0.0, "the open air scatters nothing");
    assert!(
        sealed <= 0.01 * open,
        "in-scatter inside {sealed} vs outside {open}: {:.2}%",
        100.0 * sealed / open
    );
}

/// A Volume graph: `density` per metre at and below `base_y` (scene-relative), falling off as
/// `e^(-(y - base_y) / scale)` above it, of `albedo`, with `emission`.
fn layer_graph(
    density: f32,
    base_y: f32,
    scale: f32,
    albedo: [f32; 3],
    emission: [f32; 3],
) -> MaterialGraph {
    let mut g = MaterialGraph::new(MaterialDomain::Volume);
    let p = g.add(NodeOp::WorldPosition);
    let y = g.add(NodeOp::Swizzle { mask: "y".into() });
    g.connect(p, "out", y, "x");
    let base = g.add(NodeOp::Constant {
        value: vec![base_y],
    });
    let above = g.add(NodeOp::Subtract);
    g.connect(y, "out", above, "a");
    g.connect(base, "out", above, "b");
    let zero = g.add(NodeOp::Constant { value: vec![0.0] });
    let clamped = g.add(NodeOp::Max);
    g.connect(above, "out", clamped, "a");
    g.connect(zero, "out", clamped, "b");
    let rate = g.add(NodeOp::Constant {
        value: vec![-1.0 / scale],
    });
    let exponent = g.add(NodeOp::Multiply);
    g.connect(clamped, "out", exponent, "a");
    g.connect(rate, "out", exponent, "b");
    let e = g.add(NodeOp::Constant {
        value: vec![std::f32::consts::E],
    });
    let falloff = g.add(NodeOp::Power);
    g.connect(e, "out", falloff, "a");
    g.connect(exponent, "out", falloff, "b");
    let d = g.add(NodeOp::Constant {
        value: vec![density],
    });
    let sigma = g.add(NodeOp::Multiply);
    g.connect(falloff, "out", sigma, "a");
    g.connect(d, "out", sigma, "b");
    g.connect_output(sigma, "out", "density");
    let color = g.add(NodeOp::Color {
        value: [albedo[0], albedo[1], albedo[2], 1.0],
    });
    g.connect_output(color, "out", "base_color");
    let glow = g.add(NodeOp::Color {
        value: [emission[0], emission[1], emission[2], 1.0],
    });
    g.connect_output(glow, "out", "emissive");
    g
}

/// The twin's check of every lit froxel of `view` against `lit_point` of `medium`.
fn assert_lit_matches(
    rig: &Rig,
    view: &View,
    grid: &FroxelGrid,
    medium: impl Fn(WorldPos) -> Medium,
    anisotropy: f32,
) -> usize {
    let out = rig.env.fog_outputs(view.id).expect("fog outputs");
    assert_eq!(out.grid, *grid);
    let lit = rig.read_volume(out.lit_media, grid);
    let light = test_light();
    let sun = light.directional[0];
    let ambient = [0, 1, 2].map(|i| 0.5 * (light.sky_up[i] + light.sky_down[i]));
    let mut checked = 0;
    for z in 0..grid.size[2] {
        for y in 0..grid.size[1] {
            for x in 0..grid.size[0] {
                let offset = grid.froxel_centre(view, 0.1, [x, y, z]);
                let p = view.position.offset(offset);
                let want = lit_point(
                    &medium(p),
                    Some((sun.direction, sun.color)),
                    ambient,
                    anisotropy,
                    offset.normalize_or_zero() * -1.0,
                );
                let got = lit[z as usize][(y * grid.size[0] + x) as usize];
                assert!(
                    close(got[3], want.extinction, 0.01, 1e-4),
                    "extinction at {x},{y},{z}: {got:?} vs {want:?}"
                );
                for c in 0..3 {
                    assert!(
                        close(got[c], want.scattering[c], 0.01, 1e-3),
                        "scattering {c} at {x},{y},{z}: {got:?} vs {want:?}"
                    );
                }
                checked += 1;
            }
        }
    }
    checked
}

/// A box over the whole view whose material is the height layer, under a fog of no density
/// of its own, lights every froxel as the fog's own height layer does.
#[test]
fn a_volume_material_matches_the_height_layer_it_replaces() {
    let Some(mut rig) = Rig::with_materials() else {
        return;
    };
    let grid = small_grid(&mut rig);
    let media = FogMedia {
        noise: 0.0,
        ..test_media()
    };
    *rig.light.lock().unwrap() = Some(test_light());
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    let eye = at(0.0, 3.0, 0.0);
    let view = camera(eye, at(0.2, 2.5, -1.0));
    let layer = rig.volume_material(
        "test.layer",
        layer_graph(
            media.density,
            media.base_y_m as f32,
            media.scale_height_m,
            media.albedo,
            [0.0; 3],
        ),
    );
    let everywhere = FogVolume::uniform(
        eye,
        FogShape::Box {
            half_extents: Vec3::new(1_000.0, 1_000.0, 1_000.0),
        },
        0.0,
        [0.0; 3],
    )
    .with_material(layer);
    rig.env.set_fog_media(Some(FogMedia {
        density: 0.0,
        ..media
    }));
    rig.env.set_fog_volumes(vec![everywhere]);
    rig.settle(&view);
    let before = rig.env.fog_material_fallbacks();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(rig.env.fog_material_error(), None);
    assert_eq!(
        rig.env.fog_material_fallbacks(),
        before,
        "the material's own pipeline drew"
    );
    assert!(rig.env.fog_material_dispatches() > 0);
    let checked = assert_lit_matches(
        &rig,
        &view,
        &grid,
        |p| medium_at(&media, &[], p),
        media.anisotropy,
    );
    assert_eq!(checked, 4 * 4 * 16);
}

/// A sphere with a falloff whose material is a uniform glowing medium, over a noisy height
/// layer and beside a plain volume: every lit froxel against the twin.
#[test]
fn material_volumes_match_the_cpu_twin() {
    let Some(mut rig) = Rig::with_materials() else {
        return;
    };
    let grid = small_grid(&mut rig);
    let media = test_media();
    *rig.light.lock().unwrap() = Some(test_light());
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    let eye = at(0.0, 3.0, 0.0);
    let view = camera(eye, at(0.2, 2.5, -1.0));
    let albedo = [0.3, 0.6, 0.9];
    let emission = [0.01, 0.0, 0.02];
    let smoke = rig.volume_material(
        "test.smoke",
        layer_graph(0.04, 1.0e6, 1.0, albedo, emission),
    );
    let plain = test_volume();
    let ball = FogVolume {
        falloff_m: 4.0,
        ..FogVolume::uniform(
            at(-3.0, 3.0, -25.0),
            FogShape::Sphere { radius: 12.0 },
            0.5,
            [1.0; 3],
        )
    }
    .with_material(smoke);
    let volumes = [plain, ball];
    rig.env.set_fog_media(Some(media));
    rig.env.set_fog_volumes(volumes.to_vec());
    rig.settle(&view);
    let before = rig.env.fog_material_fallbacks();
    rig.frame(std::slice::from_ref(&view));
    assert_eq!(
        rig.env.fog_material_fallbacks(),
        before,
        "the material's own pipeline drew"
    );
    let material = Medium {
        density: 0.04,
        albedo,
        emission,
    };
    let mut in_ball = 0;
    for z in 0..grid.size[2] {
        for y in 0..grid.size[1] {
            for x in 0..grid.size[0] {
                let p = eye.offset(grid.froxel_centre(&view, 0.1, [x, y, z]));
                in_ball += usize::from(ball.weight(p.relative_to(ball.centre)) > 0.0);
            }
        }
    }
    assert!(in_ball > 8, "only {in_ball} froxels in the sphere");
    assert_lit_matches(
        &rig,
        &view,
        &grid,
        |p| medium_at_with(&media, &volumes, p, |i, _| (i == 1).then_some(material)),
        media.anisotropy,
    );
}

/// With the runtime and its stage, volumes without materials light the froxels bit for bit as
/// without them; and without the runtime a material volume keeps its own medium.
#[test]
fn volumes_without_materials_are_unchanged() {
    let lit_of = |rig: &mut Rig, volumes: Vec<FogVolume>| {
        small_grid(rig);
        *rig.light.lock().unwrap() = Some(test_light());
        rig.env.set_fog_media(Some(test_media()));
        let view = camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0));
        rig.env.set_fog_volumes(volumes);
        rig.settle(&view);
        rig.frame(std::slice::from_ref(&view));
        let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
        rig.read_volume(out.lit_media, &out.grid)
    };
    let Some(mut plain) = Rig::new(false, false) else {
        return;
    };
    let want = lit_of(&mut plain, vec![test_volume()]);
    // Without a runtime, a volume naming a material keeps its own medium.
    let named = test_volume().with_material(MaterialId(77));
    assert_eq!(lit_of(&mut plain, vec![named]), want);

    let Some(mut rig) = Rig::with_materials() else {
        return;
    };
    // The stage is registered by a material volume, which then goes.
    let smoke = rig.volume_material(
        "test.smoke",
        layer_graph(0.04, 0.0, 5.0, [1.0; 3], [0.0; 3]),
    );
    let ball = FogVolume::uniform(
        at(0.0, 3.0, -20.0),
        FogShape::Sphere { radius: 5.0 },
        0.1,
        [1.0; 3],
    )
    .with_material(smoke);
    lit_of(&mut rig, vec![test_volume(), ball]);
    assert!(rig.env.fog_material_dispatches() > 0);
    assert_eq!(lit_of(&mut rig, vec![test_volume()]), want);
}

// ENV-17: temporal fog.

/// `x` rounded to the nearest half, as the history's `Rgba16Float` keeps it (normal range).
fn half(x: f32) -> f32 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let bits = x.to_bits();
    f32::from_bits((bits + 0x0fff + ((bits >> 13) & 1)) & !0x1fff)
}

/// A temporal rig: [`Rig::new`] with `r.env.fog_temporal` on, the small grid, the test
/// medium and light, a floor.
fn temporal_rig(volumes: Vec<FogVolume>) -> Option<(Rig, FroxelGrid)> {
    let mut rig = Rig::new(false, false)?;
    rig.set("r.env.fog_temporal", SettingValue::Bool(true));
    let grid = small_grid(&mut rig);
    rig.env.set_fog_media(Some(test_media()));
    rig.env.set_fog_volumes(volumes);
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    *rig.light.lock().unwrap() = Some(test_light());
    rig.add_box(Vec3::new(0.0, -0.5, -100.0), Vec3::new(400.0, 1.0, 400.0));
    Some((rig, grid))
}

/// The twin's lit froxel `f` of `view` at `jitter`: `lit_point` of the medium there.
fn twin_froxel(
    view: &View,
    grid: &FroxelGrid,
    volumes: &[FogVolume],
    f: [u32; 3],
    jitter: [f32; 3],
) -> [f32; 4] {
    let light = test_light();
    let sun = light.directional[0];
    let ambient = [0, 1, 2].map(|i| 0.5 * (light.sky_up[i] + light.sky_down[i]));
    let local = grid.froxel_point(view, 0.1, f, jitter);
    let medium = medium_at(&test_media(), volumes, view.position.offset(local));
    let lit = lit_point(
        &medium,
        Some((sun.direction, sun.color)),
        ambient,
        test_media().anisotropy,
        local.normalize_or_zero() * -1.0,
    );
    [
        lit.scattering[0],
        lit.scattering[1],
        lit.scattering[2],
        lit.extinction,
    ]
}

/// `volume` (slice-major, as `read_volume` returns it) at continuous froxel coordinates,
/// filtered as `fog_history_at` filters it.
fn trilinear(volume: &[Vec<[f32; 4]>], grid: &FroxelGrid, f: [f32; 3]) -> [f32; 4] {
    let top = grid.size.map(|n| n as f32 - 1.0);
    let c = [0, 1, 2].map(|a| f[a].clamp(0.0, top[a]));
    let i0 = c.map(|v| v.floor() as u32);
    let t = [0, 1, 2].map(|a| c[a] - i0[a] as f32);
    let i1 = [0, 1, 2].map(|a| (i0[a] + 1).min(grid.size[a] - 1));
    let mut out = [0.0f32; 4];
    for corner in 0..8u32 {
        let pick = |a: usize| corner & (1 << a) != 0;
        let i = [0, 1, 2].map(|a| if pick(a) { i1[a] } else { i0[a] });
        let w = (0..3)
            .map(|a| if pick(a) { t[a] } else { 1.0 - t[a] })
            .product::<f32>();
        let v = volume[i[2] as usize][(i[1] * grid.size[0] + i[0]) as usize];
        for k in 0..4 {
            out[k] += w * v[k];
        }
    }
    out
}

fn assert_froxel(got: [f32; 4], want: [f32; 4], what: &str) {
    assert!(
        close(got[3], want[3], 0.01, 1e-4),
        "{what}: extinction {got:?} vs {want:?}"
    );
    for c in 0..3 {
        assert!(
            close(got[c], want[c], 0.01, 1e-3),
            "{what}: scattering {c} {got:?} vs {want:?}"
        );
    }
}

fn froxels(grid: &FroxelGrid) -> impl Iterator<Item = [u32; 3]> + '_ {
    let [nx, ny, nz] = grid.size;
    (0..nz).flat_map(move |z| (0..ny).flat_map(move |y| (0..nx).map(move |x| [x, y, z])))
}

fn lit_at(volume: &[Vec<[f32; 4]>], grid: &FroxelGrid, [x, y, z]: [u32; 3]) -> [f32; 4] {
    volume[z as usize][(y * grid.size[0] + x) as usize]
}

#[test]
fn temporal_off_reads_no_history() {
    let Some((mut rig, grid)) = temporal_rig(vec![test_volume()]) else {
        return;
    };
    rig.set("r.env.fog_temporal", SettingValue::Bool(false));
    let view = camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0));
    let mut volumes = Vec::new();
    for _ in 0..2 {
        rig.frame(std::slice::from_ref(&view));
        let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
        assert_eq!(out.jitter, [0.0; 3]);
        assert!(!out.history);
        volumes.push(rig.read_volume(out.lit_media, &grid));
    }
    // The centres, the same two frames running, and the twin's (ENV-05's test holds the rest).
    let bits = |v: &Vec<Vec<[f32; 4]>>| -> Vec<u32> {
        v.iter().flatten().flatten().map(|f| f.to_bits()).collect()
    };
    assert_eq!(bits(&volumes[0]), bits(&volumes[1]));
    for f in froxels(&grid) {
        let want = twin_froxel(&view, &grid, &[test_volume()], f, [0.0; 3]);
        assert_froxel(lit_at(&volumes[1], &grid, f), want, &format!("{f:?}"));
    }
}

#[test]
fn a_still_scene_converges_to_the_twins_average() {
    let volumes = vec![test_volume()];
    let Some((mut rig, grid)) = temporal_rig(volumes.clone()) else {
        return;
    };
    let view = camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0));
    let mut twin: Vec<Option<[f32; 4]>> = vec![None; grid.froxels() as usize];
    let mut jitters = Vec::new();
    const FRAMES: usize = 40;
    for frame in 0..FRAMES {
        rig.frame(std::slice::from_ref(&view));
        let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
        assert_eq!(out.history, frame > 0, "frame {frame}");
        jitters.push(out.jitter);
        for (k, f) in froxels(&grid).enumerate() {
            let current = twin_froxel(&view, &grid, &volumes, f, out.jitter);
            let history = if out.history { twin[k] } else { None };
            twin[k] = Some(temporal_blend(current, history).map(half));
        }
    }
    // Every frame of the sequence was used, each once a cycle.
    jitters.sort_by(|a, b| a.partial_cmp(b).unwrap());
    jitters.dedup();
    assert_eq!(jitters.len(), FOG_JITTER_FRAMES as usize);
    assert!(jitters.iter().all(|j| *j != [0.0; 3]));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    let lit = rig.read_volume(out.lit_media, &grid);
    let mut moved = 0;
    for (k, f) in froxels(&grid).enumerate() {
        let want = twin[k].expect("twin");
        let got = lit_at(&lit, &grid, f);
        assert_froxel(got, want, &format!("{f:?}"));
        // The history is doing work: the result is not this frame's sample.
        let alone = twin_froxel(&view, &grid, &volumes, f, out.jitter);
        moved += usize::from(!close(got[3], alone[3], 0.01, 1e-4));
    }
    assert!(
        moved > 16,
        "only {moved} froxels differ from one frame's sample"
    );
}

#[test]
fn a_turning_camera_rejects_what_left_the_grid() {
    let volumes = vec![test_volume()];
    let Some((mut rig, grid)) = temporal_rig(volumes.clone()) else {
        return;
    };
    let eye = at(0.0, 3.0, 0.0);
    let before = camera(eye, at(0.0, 2.5, -1.0));
    rig.frame(std::slice::from_ref(&before));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    let history = rig.read_volume(out.lit_media, &grid);
    // A quarter turn of the field of view to the right.
    let after = camera(eye, at(0.3, 2.5, -1.0));
    rig.frame(std::slice::from_ref(&after));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    assert!(out.history);
    let lit = rig.read_volume(out.lit_media, &grid);
    let (mut rejected, mut blended) = (0, 0);
    for f in froxels(&grid) {
        let current = twin_froxel(&after, &grid, &volumes, f, out.jitter);
        let centre = grid.froxel_centre(&after, 0.1, f);
        let got = lit_at(&lit, &grid, f);
        match grid.froxel_coord(&before, centre) {
            None => {
                rejected += 1;
                assert_froxel(got, current, &format!("{f:?} left the grid"));
            }
            Some(c) => {
                let h = trilinear(&history, &grid, c);
                let want = temporal_blend(current, Some(h));
                blended += usize::from(want != current);
                assert_froxel(got, want, &format!("{f:?} from {c:?}"));
            }
        }
    }
    assert!(
        rejected >= 16 && blended >= 16,
        "{rejected} rejected, {blended} blended"
    );
}

#[test]
fn a_camera_cut_drops_the_history() {
    let volumes = vec![test_volume()];
    let Some((mut rig, grid)) = temporal_rig(volumes.clone()) else {
        return;
    };
    let view = camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0));
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    assert!(rig.env.fog_outputs(ViewId(0)).expect("fog outputs").history);
    rig.r.reset_history();
    rig.frame(std::slice::from_ref(&view));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    assert!(!out.history);
    let lit = rig.read_volume(out.lit_media, &grid);
    for f in froxels(&grid) {
        let want = twin_froxel(&view, &grid, &volumes, f, out.jitter);
        assert_froxel(lit_at(&lit, &grid, f), want, &format!("{f:?}"));
    }
    // A new far distance drops it too: the graph's history cannot see it.
    rig.frame(std::slice::from_ref(&view));
    assert!(rig.env.fog_outputs(ViewId(0)).expect("fog outputs").history);
    rig.set("r.env.fog_far_m", SettingValue::Int(300));
    rig.frame(std::slice::from_ref(&view));
    assert!(!rig.env.fog_outputs(ViewId(0)).expect("fog outputs").history);
}

#[test]
fn a_fog_volume_switched_on_is_rejected() {
    let Some((mut rig, grid)) = temporal_rig(Vec::new()) else {
        return;
    };
    let view = camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0));
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    // Fifty times the layer's extinction, far past the reject ratio.
    let dense = FogVolume {
        extinction_per_m: 1.0,
        falloff_m: 0.0,
        emission: [0.0; 3],
        ..test_volume()
    };
    rig.env.set_fog_volumes(vec![dense]);
    rig.frame(std::slice::from_ref(&view));
    let out = rig.env.fog_outputs(ViewId(0)).expect("fog outputs");
    assert!(out.history);
    let lit = rig.read_volume(out.lit_media, &grid);
    let mut inside = 0;
    for f in froxels(&grid) {
        let centre = grid.froxel_centre(&view, 0.1, f);
        let point = grid.froxel_point(&view, 0.1, f, out.jitter);
        let weight = |p: Vec3| dense.weight(view.position.offset(p).relative_to(dense.centre));
        // Inside at both the centre and this frame's point: history held no volume there.
        if weight(centre) > 0.0 && weight(point) > 0.0 {
            inside += 1;
            let want = twin_froxel(&view, &grid, &[dense], f, out.jitter);
            assert_froxel(lit_at(&lit, &grid, f), want, &format!("{f:?}"));
        }
    }
    assert!(inside > 4, "only {inside} froxels in the volume");
}

/// A translucent pane filling the view at one view depth, drawn through the renderer's
/// translucency queue with the fog in front of it (ENV-19): a premultiplied colour, then
/// `fwd_fog_apply` at the point of the pane under each pixel.
struct Pane {
    state: Arc<Mutex<Option<PaneState>>>,
    gpu: Option<PaneGpu>,
}

#[derive(Clone, Copy)]
struct PaneGpu {
    pipeline: PipelineHandle,
    pane_layout: BindGroupLayout,
    fog_layout: BindGroupLayout,
    uniform: euc_rhi::Buffer,
}

#[derive(Clone, Copy)]
struct PaneState {
    /// Premultiplied.
    color: [f32; 4],
    /// The pane's NDC depth (reverse Z).
    ndc_z: f32,
}

impl RenderFeature for Pane {
    fn name(&self) -> &'static str {
        "test.pane"
    }

    fn uses(&self) -> Vec<ResourceUse> {
        vec![ResourceUse::new(
            InsertionPoint::Translucency,
            TRANSLUCENT_QUEUE,
            UseKind::Modify,
        )]
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let fog_layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.pane.fog",
                forward_fog_layout_entries(ShaderStages::FRAGMENT),
            ))?;
        let source = format!(
            "{VIEW_WGSL}{FORWARD_FOG_WGSL}
            struct PaneUniform {{ color: vec4<f32>, depth: vec4<f32> }};
            @group(1) @binding(0) var<uniform> pane: PaneUniform;
            @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
                let p = array(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
                return vec4<f32>(p[i], pane.depth.x, 1.0);
            }}
            @fragment fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {{
                let uv = frag.xy * u_view.viewport.zw;
                let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
                let h = u_view.inv_view_proj * vec4<f32>(ndc, frag.z, 1.0);
                return fwd_fog_apply(pane.color, h.xyz / h.w, frag.xy);
            }}"
        );
        let pane_layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.pane",
                vec![BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::VERTEX_FRAGMENT,
                    BindingType::UniformBuffer,
                )],
            ))?;
        let mut desc = GraphicsPipelineDesc::new("test.pane", ctx.shaders.stage(&source, "vs"));
        desc.fragment = Some(ctx.shaders.stage(&source, "fs"));
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, false));
        desc.color_targets = vec![ColorTarget::blended(
            Format::Rgba16Float,
            BlendMode::Premultiplied,
        )];
        desc.layouts = vec![ctx.view_layout, pane_layout, fog_layout];
        let pipeline = euc_renderer::deferred::create_pipeline(
            ctx.device,
            ctx.shaders,
            PipelineDesc::Graphics(desc),
        )?;
        let uniform = ctx.device.create_buffer(&euc_rhi::BufferDesc::new(
            "test.pane",
            32,
            euc_rhi::BufferUsage::UNIFORM | euc_rhi::BufferUsage::COPY_DST,
        ))?;
        self.gpu = Some(PaneGpu {
            pipeline,
            pane_layout,
            fog_layout,
            uniform,
        });
        Ok(())
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        if let (Some(state), Some(gpu)) = (*self.state.lock().unwrap(), self.gpu) {
            let mut bytes = Vec::new();
            for v in state.color.iter().chain(&[state.ndc_z, 0.0, 0.0, 0.0]) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            ctx.device.write_buffer(gpu.uniform, 0, &bytes)?;
        }
        Ok(())
    }

    fn build(&mut self, view: &View, _graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let (Some(_), Some(gpu)) = (*self.state.lock().unwrap(), self.gpu) else {
            return;
        };
        if view.kind == ViewKind::Shadow {
            return;
        }
        let view_layout = ctx.view_layout;
        let bindings = ctx.scene.forward_bindings();
        let item = TranslucentItem {
            layer: TranslucentLayer::Sorted,
            depth: 0.0,
            tie: 0,
            batch: None,
            payload: 0,
        };
        ctx.translucent.submit(
            "test.pane",
            Box::new(move |pass| {
                let fog = ForwardFogReads::declare(pass);
                Box::new(move |ctx, _span| {
                    let Some(view_uniforms) = ctx.view_uniforms() else {
                        return;
                    };
                    ctx.encoder.set_pipeline(gpu.pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "env.view",
                            view_layout,
                            vec![BindingResource::buffer(view_uniforms)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(
                            "test.pane",
                            gpu.pane_layout,
                            vec![BindingResource::buffer(gpu.uniform)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        2,
                        &BindGroupDesc {
                            label: "test.pane.fog".into(),
                            layout: gpu.fog_layout,
                            entries: fog.entries(ctx, &bindings),
                        },
                    );
                    ctx.encoder.draw(3, 1, 0, 0);
                })
            }),
            vec![item],
        );
    }
}

/// The NDC depth (reverse Z) of a point `depth_m` along the view's axis.
fn ndc_depth(view: &View, depth_m: f32) -> f32 {
    let p = view.projection_matrix();
    let z = p.at(2, 2) * -depth_m + p.at(2, 3);
    let w = p.at(3, 2) * -depth_m + p.at(3, 3);
    z / w
}

/// A rig with the test pane in its queue.
fn pane_rig() -> Option<(Rig, Arc<Mutex<Option<PaneState>>>)> {
    let mut rig = Rig::new(true, false)?;
    let state = Arc::new(Mutex::new(None));
    rig.r
        .add_feature(Box::new(Pane {
            state: state.clone(),
            gpu: None,
        }))
        .expect("pane");
    Some((rig, state))
}

fn close4(got: [f32; 4], want: [f32; 4]) -> bool {
    (0..3).all(|c| (got[c] - want[c]).abs() <= 1e-3 + 3e-3 * want[c].abs())
}

/// ENV-19: a translucent surface takes the fog in front of it from the opaque composite's
/// volume and lookup. A black opaque pane at 20 m over a wall at 40 m shows what a wall at
/// 20 m shows; a coloured one lets the closed form's share of its colour through; a
/// half-transparent one is the `over` of the coloured pane and the fogged wall behind.
#[test]
fn a_translucent_surface_takes_the_fog_an_opaque_one_does() {
    let Some((mut rig, pane)) = pane_rig() else {
        return;
    };
    small_grid(&mut rig);
    let sigma = 0.03f32;
    rig.env.show_sky(false);
    rig.env.set_fog_media(Some(FogMedia {
        density: sigma,
        base_y_m: 1e4,
        albedo: [0.9, 0.6, 0.3],
        ..FogMedia::NONE
    }));
    *rig.light.lock().unwrap() = Some(ForwardLight {
        directional: Vec::new(),
        sky_up: [40.0; 3],
        sky_down: [40.0; 3],
    });
    let near = rig.add_box(Vec3::new(0.0, 0.0, -20.5), Vec3::new(400.0, 400.0, 1.0));
    let far = rig.add_box(Vec3::new(0.0, 0.0, -40.5), Vec3::new(400.0, 400.0, 1.0));
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0));
    let shot = |rig: &mut Rig, near_shown: bool, color: Option<[f32; 4]>| {
        rig.show(near, near_shown);
        rig.show(far, !near_shown);
        *pane.lock().unwrap() = color.map(|color| PaneState {
            color,
            ndc_z: ndc_depth(&view, 20.0),
        });
        rig.frame(std::slice::from_ref(&view));
        rig.frame(std::slice::from_ref(&view));
        rig.image()
    };
    let opaque = shot(&mut rig, true, None);
    let wall = shot(&mut rig, false, None);
    let black = shot(&mut rig, false, Some([0.0, 0.0, 0.0, 1.0]));
    let c = [2.0f32, 4.0, 8.0];
    let coloured = shot(&mut rig, false, Some([c[0], c[1], c[2], 1.0]));
    let half = shot(
        &mut rig,
        false,
        Some([c[0] * 0.5, c[1] * 0.5, c[2] * 0.5, 0.5]),
    );
    let mut worst_t = 0.0f32;
    for py in 0..SIZE {
        for px in 0..SIZE {
            let i = (py * SIZE + px) as usize;
            // The pane in front of the far wall shows what the near wall shows.
            assert!(
                close4(black[i], opaque[i]),
                "({px}, {py}): pane {:?}, wall {:?}",
                black[i],
                opaque[i]
            );
            assert!(opaque[i][0] > 1.0, "({px}, {py}) has fog: {:?}", opaque[i]);
            // What of the pane's colour gets through is the closed form's transmittance, at
            // the tiles' centres, whose rays the froxel columns march.
            if px % 16 == 8 && py % 16 == 8 {
                let dir = dir_at(&view, px as f32 + 0.5, py as f32 + 0.5);
                let t = (-sigma * 20.0 / -dir.z).exp();
                for k in 0..3 {
                    let got = (coloured[i][k] - black[i][k]) / c[k];
                    worst_t = worst_t.max((got - t).abs() / t);
                }
            }
            // Half the pane: the over of the coloured pane on the fogged far wall.
            let want: [f32; 4] = std::array::from_fn(|k| 0.5 * coloured[i][k] + 0.5 * wall[i][k]);
            assert!(
                close4(half[i], want),
                "({px}, {py}): half {:?}, want {want:?}",
                half[i]
            );
        }
    }
    eprintln!("worst transmittance error at tile centres {worst_t}");
    assert!(worst_t < 0.02, "worst transmittance error {worst_t}");
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Without volumetric fog the pane is its own colour, bit for bit: nothing is published and
/// `fwd_fog_apply` returns its input.
#[test]
fn no_fog_leaves_translucent_surfaces_untouched() {
    let Some((mut rig, pane)) = pane_rig() else {
        return;
    };
    rig.env.show_sky(false);
    let view = camera(at(0.0, 0.0, 0.0), at(0.0, 0.0, -1.0));
    let color = [0.25f32, 0.5, 2.0, 1.0];
    *pane.lock().unwrap() = Some(PaneState {
        color,
        ndc_z: ndc_depth(&view, 20.0),
    });
    rig.frame(std::slice::from_ref(&view));
    rig.frame(std::slice::from_ref(&view));
    assert!(rig.env.fog_outputs(ViewId(0)).is_none());
    for (i, got) in rig.image().into_iter().enumerate() {
        assert_eq!(got[..3], color[..3], "pixel {i}");
    }
}

// ENV-18: the media target.

/// A stand-in media writer: at `MaterialResolve`, a ball of smoke `SMOKE_RADIUS` across,
/// `SMOKE_AT` from the eye, of extinction `SMOKE_DENSITY × (1 − (d/r)²)²` and albedo
/// `SMOKE_ALBEDO`, added at every froxel's sample point with the renderer's `media_add`.
struct SmokeWriter {
    gpu: Option<(PipelineHandle, BindGroupLayout)>,
}

const SMOKE_AT: [f32; 3] = [1.0, -0.5, -30.0];
const SMOKE_RADIUS: f32 = 12.0;
const SMOKE_DENSITY: f32 = 0.3;
const SMOKE_ALBEDO: [f32; 3] = [0.3, 0.35, 0.4];

impl RenderFeature for SmokeWriter {
    fn name(&self) -> &'static str {
        "test.smoke_writer"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let layout = ctx
            .device
            .create_bind_group_layout(&BindGroupLayoutDesc::new(
                "test.smoke_writer",
                media_layout_entries(ShaderStages::COMPUTE),
            ))?;
        let [cx, cy, cz] = SMOKE_AT;
        let [ar, ag, ab] = SMOKE_ALBEDO;
        let source = format!(
            "{VIEW_WGSL}{MEDIA_WGSL}
            @group(1) @binding(0) var<uniform> media_grid: MediaGrid;
            @group(1) @binding(1) var<storage, read_write> media_target: array<atomic<u32>>;
            @compute @workgroup_size(4, 4, 4)
            fn cs(@builtin(global_invocation_id) id: vec3<u32>) {{
                let f = media_frame();
                if (any(id >= f.grid.grid.xyz)) {{ return; }}
                let p = media_froxel_point(f, id) - f.eye;
                let d = length(p - vec3<f32>({cx:?}, {cy:?}, {cz:?})) / {SMOKE_RADIUS:?};
                if (d >= 1.0) {{ return; }}
                let w = (1.0 - d * d) * (1.0 - d * d) * {SMOKE_DENSITY:?};
                media_add(media_index(f, id), w, vec3<f32>({ar:?}, {ag:?}, {ab:?}) * w);
            }}"
        );
        let pipeline = create_pipeline(
            ctx.device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.smoke_writer".into(),
                shader: ctx.shaders.stage(&source, "cs"),
                layouts: vec![ctx.view_layout, layout],
                push_constant_bytes: 0,
            }),
        )?;
        self.gpu = Some((pipeline, layout));
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some((pipeline, layout)) = self.gpu else {
            return;
        };
        let view_layout = ctx.view_layout;
        graph.add_pass(
            "test.smoke_writer",
            InsertionPoint::MaterialResolve,
            PassKind::Compute { async_ok: false },
            move |pass| {
                let writes = MediaWrites::declare(pass);
                if !writes.published() {
                    pass.side_effect();
                }
                Box::new(move |ctx| {
                    let (Some((grid, target)), Some(view_uniforms)) =
                        (writes.resolve(ctx), ctx.view_uniforms())
                    else {
                        return;
                    };
                    ctx.encoder
                        .begin_compute_pass(&ComputePassDesc::new("test.smoke_writer"));
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "test.view",
                            view_layout,
                            vec![BindingResource::buffer(view_uniforms)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(
                            "test.smoke_writer",
                            layout,
                            vec![
                                BindingResource::buffer(grid),
                                BindingResource::buffer(target),
                            ],
                        ),
                    );
                    ctx.encoder.dispatch(16, 16, 16);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
    }
}

/// The stand-in writer's words at a froxel whose sample point is `offset` from the eye.
fn smoke_words(offset: Vec3) -> [u32; 4] {
    let at = Vec3::new(SMOKE_AT[0], SMOKE_AT[1], SMOKE_AT[2]);
    let d = (offset - at).length() / SMOKE_RADIUS;
    if d >= 1.0 {
        return [0; 4];
    }
    let w = (1.0 - d * d) * (1.0 - d * d) * SMOKE_DENSITY;
    [
        media_fixed(w),
        media_fixed(SMOKE_ALBEDO[0] * w),
        media_fixed(SMOKE_ALBEDO[1] * w),
        media_fixed(SMOKE_ALBEDO[2] * w),
    ]
}

fn smoke_scene(rig: &mut Rig) -> (View, FroxelGrid) {
    let grid = small_grid(rig);
    *rig.light.lock().unwrap() = Some(test_light());
    rig.env.set_fog_media(Some(test_media()));
    rig.env.set_fog_volumes(vec![test_volume()]);
    rig.env.set_fog(FogSettings {
        enabled: false,
        ..FogSettings::default()
    });
    (camera(at(0.0, 3.0, 0.0), at(0.2, 2.5, -1.0)), grid)
}

fn lit_volume(rig: &mut Rig, view: &View, frames: usize) -> Vec<Vec<[f32; 4]>> {
    for _ in 0..frames {
        rig.frame(std::slice::from_ref(view));
    }
    let out = rig.env.fog_outputs(view.id).expect("fog outputs");
    rig.read_volume(out.lit_media, &out.grid)
}

/// Smoke a writer adds to the target is lit, shadowed and mixed with the fog as the twin's
/// `add_smoke` says, at every froxel, whatever order the features registered in (the writer
/// after the environment here), and the target is cleared each frame (three frames, no
/// build-up).
#[test]
fn smoke_in_the_target_is_lit_like_fog() {
    let Some(mut rig) = Rig::with_writer(Box::new(SmokeWriter { gpu: None })) else {
        return;
    };
    let (view, grid) = smoke_scene(&mut rig);
    let media = test_media();
    let volumes = [test_volume()];
    lit_volume(&mut rig, &view, 3);
    assert!(rig.env.fog_outputs(view.id).expect("outputs").smoke);
    let published = MediaGrid {
        dims: grid.size,
        tile_px: FOG_TILE_PX,
        far_m: grid.far_m,
        near_m: 0.1,
        jitter: [0.0; 3],
    };
    let smoky = std::cell::Cell::new(0usize);
    let checked = assert_lit_matches(
        &rig,
        &view,
        &grid,
        |p| {
            let offset = p.relative_to(view.position);
            let words = smoke_words(offset);
            smoky.set(smoky.get() + usize::from(words[0] != 0));
            add_smoke(medium_at(&media, &volumes, p), words)
        },
        media.anisotropy,
    );
    assert_eq!(checked as u64, grid.froxels());
    let smoky = smoky.get();
    assert!(smoky >= 8, "only {smoky} froxels hold smoke");
    // The renderer's copy of the sample point is the fog's.
    for id in froxels(&grid) {
        let a = published.froxel_point(&view, id);
        let b = grid.froxel_point(&view, 0.1, id, [0.0; 3]);
        assert!(
            (a - b).length() <= 1e-4 * b.length().max(1.0),
            "{id:?}: {a:?} vs {b:?}"
        );
    }
}

/// With `r.env.fog_smoke` on and nothing written the lit volume is the one with it off, bit for
/// bit, and with it off a writer adds nothing.
#[test]
fn fog_smoke_off_is_unchanged() {
    let Some(mut plain) = Rig::new(false, false) else {
        return;
    };
    let (view, _) = smoke_scene(&mut plain);
    plain.set("r.env.fog_smoke", SettingValue::Bool(false));
    let off = lit_volume(&mut plain, &view, 2);
    assert!(!plain.env.fog_outputs(view.id).expect("outputs").smoke);
    plain.set("r.env.fog_smoke", SettingValue::Bool(true));
    assert_eq!(lit_volume(&mut plain, &view, 2), off);

    let Some(mut rig) = Rig::with_writer(Box::new(SmokeWriter { gpu: None })) else {
        return;
    };
    smoke_scene(&mut rig);
    rig.set("r.env.fog_smoke", SettingValue::Bool(false));
    assert_eq!(lit_volume(&mut rig, &view, 2), off);
    rig.set("r.env.fog_smoke", SettingValue::Bool(true));
    assert_ne!(lit_volume(&mut rig, &view, 2), off);
}

/// The device's live textures and buffers once the GPU is idle and destroyed handles are
/// retired.
fn live(rig: &Rig) -> (u32, u32) {
    let device = rig.r.device();
    device.wait_idle().expect("idle");
    device.collect_garbage();
    let m = device.memory_report();
    (m.textures, m.buffers)
}

#[test]
fn fog_off_frees_the_fog_and_an_undrawn_view_keeps_it_through_the_grace() {
    // ENV-29: turning the media off destroys every view's fog volumes and buffers, so toggling
    // never grows the device. REND-50: a view not drawn this frame keeps its fog until the
    // renderer's grace (`VIEW_KEEP_FRAMES`) says it is gone, as its history is kept.
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.0, -10.0));
    let second = View::perspective(ViewId(7), at(0.0, 2.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(at(10.0, 2.0, 0.0));
    let one = std::slice::from_ref(&view);
    // The first toggle makes what stays for the feature's life (the fog's pipelines and
    // volume table); the counts after it are the baseline.
    rig.env.set_fog_media(Some(test_media()));
    rig.frame(one);
    let on = live(&rig);
    rig.env.set_fog_media(None);
    rig.frame(one);
    let off = live(&rig);
    assert!(
        off.0 + 2 <= on.0 && off.1 + 2 <= on.1,
        "fog off destroys the view's volumes and buffers: on {on:?}, off {off:?}"
    );
    assert!(rig.env.fog_outputs(ViewId(0)).is_none());
    for _ in 0..4 {
        rig.env.set_fog_media(Some(test_media()));
        rig.frame(one);
        assert_eq!(live(&rig), on, "on again makes the same");
        rig.env.set_fog_media(None);
        rig.frame(one);
        assert_eq!(live(&rig), off, "off again frees it all");
    }
    // Two views, then one: the undrawn view keeps its fog through the grace, and drawing it
    // again makes nothing.
    rig.env.set_fog_media(Some(test_media()));
    rig.frame(&[view.clone(), second.clone()]);
    let both = live(&rig);
    let kept = rig
        .env
        .fog_outputs(ViewId(7))
        .expect("the second view's fog");
    assert!(both.0 > on.0 && both.1 > on.1, "{both:?} against {on:?}");
    for _ in 0..VIEW_KEEP_FRAMES {
        rig.frame(one);
        assert_eq!(
            live(&rig),
            both,
            "the undrawn view's fog stays through the grace"
        );
    }
    rig.frame(&[view.clone(), second.clone()]);
    assert_eq!(live(&rig), both, "drawing it again makes nothing");
    let again = rig
        .env
        .fog_outputs(ViewId(7))
        .expect("the second view's fog");
    assert_eq!(
        (again.lit_media, again.integrated),
        (kept.lit_media, kept.integrated)
    );
    assert!(rig.env.fog_outputs(ViewId(0)).is_some());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn a_view_drawn_every_eighth_frame_keeps_its_fog() {
    // REND-50: a view drawn round-robin (one cube face a frame, alternating split-screen views)
    // within the renderer's grace keeps its fog volumes and buffers: once settled, drawing it
    // every `VIEW_KEEP_FRAMES` frames creates no texture or buffer and keeps the same handles.
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.0, -10.0));
    let second = View::perspective(ViewId(7), at(0.0, 2.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(at(10.0, 2.0, 0.0));
    let one = std::slice::from_ref(&view);
    rig.env.set_fog_media(Some(test_media()));
    let cycle = |rig: &mut Rig| {
        rig.frame(&[view.clone(), second.clone()]);
        for _ in 1..VIEW_KEEP_FRAMES {
            rig.frame(one);
        }
    };
    for _ in 0..2 {
        cycle(&mut rig);
    }
    let settled = live(&rig);
    let made = created(&rig);
    let kept = rig
        .env
        .fog_outputs(ViewId(7))
        .expect("the second view's fog");
    for round in 0..3 {
        cycle(&mut rig);
        assert_eq!(live(&rig), settled, "round {round}: the same live counts");
        assert_eq!(created(&rig), made, "round {round}: nothing new was made");
        let fog = rig
            .env
            .fog_outputs(ViewId(7))
            .expect("the second view's fog");
        assert_eq!(
            (fog.lit_media, fog.integrated),
            (kept.lit_media, kept.integrated),
            "round {round}: the same fog volumes"
        );
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// Textures and buffers the device has made so far.
fn created(rig: &Rig) -> (u64, u64) {
    let m = rig.r.device().memory_report();
    (m.textures_created, m.buffers_created)
}

#[test]
fn an_undrawn_view_frees_the_renderers_and_the_environments_state() {
    // REND-46: past ENV-29's fog, the view uniform the renderer and the environment keep for a
    // view go once no frame has drawn it for `VIEW_KEEP_FRAMES` frames, with the graph's
    // targets and histories, so two views then one returns the device to its one-view counts.
    let Some(mut rig) = Rig::new(false, false) else {
        return;
    };
    let view = camera(at(0.0, 2.0, 0.0), at(0.0, 2.0, -10.0));
    let second = View::perspective(ViewId(7), at(0.0, 2.0, 0.0), 1.0, SIZE, SIZE)
        .looking_at(at(10.0, 2.0, 0.0));
    let one = std::slice::from_ref(&view);
    rig.env.set_fog_media(Some(test_media()));
    // One view until the graph pool has settled.
    for _ in 0..=VIEW_KEEP_FRAMES + 1 {
        rig.frame(one);
    }
    let alone = live(&rig);
    for _ in 0..3 {
        rig.frame(&[view.clone(), second.clone()]);
        let both = live(&rig);
        assert!(
            both.0 > alone.0 && both.1 > alone.1,
            "{both:?} against {alone:?}"
        );
        // The grace, the frame past it that frees the view's state, and the frame after, when
        // the pool's exported outputs go.
        for _ in 0..VIEW_KEEP_FRAMES + 2 {
            rig.frame(one);
        }
        assert_eq!(live(&rig), alone, "back to the one-view counts");
        assert!(rig.env.fog_outputs(ViewId(7)).is_none());
    }
    assert_eq!(rig.r.device().labelled_bytes("env.view7"), 0);
    assert_eq!(rig.r.device().labelled_bytes("renderer.view7"), 0);
    assert!(rig.env.fog_outputs(ViewId(0)).is_some());
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}
