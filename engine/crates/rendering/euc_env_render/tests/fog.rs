//! GPU tests of the volumetric fog (ENV-05) on whatever adapter is present (lavapipe in CI).
//! The lit froxels and the integrated volume are read back and compared with the CPU twin in
//! `euc_env_render::fog`; the composite with the closed form of a uniform medium; a sealed
//! room with lighting's cascades and probes for leaks. Each test returns early without an
//! adapter.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_env_render::{
    integrate_column, lit_point, medium_at, medium_at_with, AtmosphereSky, EnvironmentFeature,
    EnvironmentHandle, FogMedia, FogPoint, FogSettings, FogShape, FogVolume, FroxelGrid, Medium,
    SkyInputs,
};
use euc_lighting::{LightDesc, LightingFeature, LightingHandle, ProbeVolume, SkyLight};
use euc_materials::{
    Material, MaterialDomain, MaterialFeature, MaterialGraph, MaterialInstance, MaterialRuntime,
    MaterialSettings, NodeOp, SharedRuntime,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, ForwardDirectional, ForwardLight, FrameInput, GeometryId, InsertionPoint,
    InstanceDesc, MaterialId, MaterialParams, MeshData, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, TextureWrite, View, ViewId,
    FLAG_CAST_SHADOW, SCENE_HDR,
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

    fn build(blackout: bool, lighting: bool, materials: bool) -> Option<Self> {
        let device = Device::headless().ok()?;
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
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .expect("mesh");
        let cube = r.scene_mut().meshes_mut().single(mesh).expect("geometry");
        Some(Self {
            r,
            light,
            env: handle,
            lighting: lit,
            grab,
            cube,
            materials: runtime,
        })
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

    fn add_box(&mut self, center: Vec3, size: Vec3) {
        let scene = self.r.scene_mut();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(
            self.cube,
            at(center.x as f64, center.y as f64, center.z as f64),
        );
        desc.scale = size;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).expect("instance");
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
