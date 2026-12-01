//! The lighting volume (LGT-16): what lighting writes into `forward.lighting_volume` against its
//! CPU twin, the sun's and the lamps' shadows in it, the sealed-room gate, the contract's
//! reader against its twin, and that a view nothing reads pays nothing. The GPU tests run on
//! whatever adapter is present (lavapipe in CI) and return early without one. Every check is on
//! numbers; there is no golden.

mod common;

use common::{base_settings, text, with};
use euc_lighting::settings::{
    AREA_SHADING, CONTACT_SHADOWS, EMISSIVE_MESHES, MAX_LOCAL_LIGHTS, REFLECTION_METHOD, VOLUME,
    VOLUME_DETAIL,
};
use euc_lighting::volume::{ambient_l1, volume_cell, ShL1, VolumeData};
use euc_lighting::{
    ClusterConfig, ClusterView, LightDesc, LightingFeature, LightingHandle, LightingSettings,
    ProbeVolume, ShL2, SkyLight, LIT_HDR, VOLUME_PASS,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::forward_light::twin;
use euc_renderer::graph::RenderGraph;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, FORWARD_VOLUME_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_light_layout_entries, forward_volume_layout_entries, BuildContext, ForwardDirectional,
    ForwardLight, ForwardLightReads, ForwardVolumeReads, FrameInput, InsertionPoint, InstanceDesc,
    MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature, Renderer,
    RendererDesc, View, ViewId, FLAG_CAST_SHADOW, FORWARD_LIGHTING_VOLUME,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device,
    PipelineDesc, PipelineHandle, ShaderStages,
};

fn at(x: f32, y: f32, z: f32) -> WorldPos {
    WorldPos(DVec3::new(x as f64, y as f64, z as f64))
}

const W: u32 = 96;
const H: u32 = 64;

/// The settings every test starts from: no local shadow maps unless asked, no contact shadows,
/// point-shaded area lights, the volume on at detail 2.
fn settings(changes: &[(&str, SettingValue)]) -> LightingSettings {
    let mut all = vec![
        (REFLECTION_METHOD, text("probes")),
        (CONTACT_SHADOWS, SettingValue::Bool(false)),
        (MAX_LOCAL_LIGHTS, SettingValue::Int(0)),
        (AREA_SHADING, text("point")),
        (EMISSIVE_MESHES, SettingValue::Bool(false)),
        (VOLUME, SettingValue::Bool(true)),
        (VOLUME_DETAIL, SettingValue::Int(2)),
    ];
    all.extend(changes.iter().cloned());
    with(base_settings(), &all)
}

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    view: View,
}

impl Rig {
    /// A renderer with lighting under `settings`, capturing the lit HDR and, when `capture` is
    /// set, the volume. `None` without an adapter.
    fn new(settings: LightingSettings, view: View, capture: bool) -> Option<Self> {
        Self::with_features(settings, view, capture, Vec::new())
    }

    fn with_features(
        settings: LightingSettings,
        view: View,
        capture: bool,
        extra: Vec<Box<dyn RenderFeature>>,
    ) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting feature");
        for f in extra {
            r.add_feature(f).expect("feature");
        }
        if capture {
            lighting.request_capture(&[LIT_HDR, FORWARD_LIGHTING_VOLUME]);
        } else {
            lighting.request_capture(&[LIT_HDR]);
        }
        lighting.set_settings(settings);
        Some(Self { r, lighting, view })
    }

    /// A box of half extents `half` at `centre` that casts shadows.
    fn add_box(&mut self, centre: Vec3, half: Vec3) {
        let device = self.r.device().clone();
        let scene = self.r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(MaterialParams::default());
        let mut desc = InstanceDesc::new(geometry, at(centre.x, centre.y, centre.z));
        desc.scale = half * 2.0;
        desc.material = material;
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap();
    }

    fn render(&mut self, frames: u32) {
        let views = [self.view.clone()];
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: &views,
                    time: 0.0,
                })
                .expect("frame");
        }
        self.r.device().wait_idle().expect("idle");
    }

    fn volume(&self) -> VolumeData {
        self.lighting
            .read_volume(self.r.device(), self.view.id)
            .expect("volume")
    }

    fn hdr(&self) -> Vec<u8> {
        self.lighting
            .read_capture(self.r.device(), self.view.id, LIT_HDR)
            .expect("capture")
            .bytes
    }

    /// Cell (x, y, z)'s centre relative to the scene origin and its light clamp, as the pass
    /// places them.
    fn centre(&self, data: &VolumeData, x: u32, y: u32, z: u32) -> (Vec3, f32) {
        let origin = self.r.scene().origin();
        let cv = ClusterView::new(&self.view, origin);
        let config = self.lighting.cluster_config();
        let (c, r) = data.grid.cell_centre(&cv, &config, x, y, z);
        let inv = cv.view.inverse().expect("view inverse");
        (inv.transform_point(c), r)
    }
}

fn cells(data: &VolumeData) -> impl Iterator<Item = (u32, u32, u32)> {
    let [dx, dy, dz] = data.grid.dims;
    (0..dz).flat_map(move |z| (0..dy).flat_map(move |y| (0..dx).map(move |x| (x, y, z))))
}

fn sun(direction: Vec3, lux: f32) -> LightDesc {
    LightDesc::directional(direction, lux)
}

fn front_view() -> View {
    View::perspective(ViewId(0), at(0.0, 1.5, 5.0), 1.0, W, H).looking_at(at(0.0, 1.0, 0.0))
}

fn some_lights() -> Vec<LightDesc> {
    vec![
        LightDesc::point(at(-0.8, 1.2, 2.5), 900.0, 4.0).with_color([1.0, 0.6, 0.3]),
        LightDesc::spot(
            at(1.0, 2.5, 1.5),
            Vec3::new(-0.2, -1.0, 0.1),
            1500.0,
            6.0,
            20f32.to_radians(),
            45f32.to_radians(),
        ),
        LightDesc::rect(
            at(0.0, 0.8, 0.5),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            0.6,
            0.4,
            40.0,
            3.5,
        )
        .with_two_sided(true),
        LightDesc::disc(at(0.5, 0.3, 3.2), Vec3::new(0.0, 1.0, 0.2), 0.25, 60.0, 3.0),
    ]
}

/// Probes over the left half of the view, with a gradient so the blend is visible.
fn left_probes() -> ProbeVolume {
    let mut vol = ProbeVolume::new(at(-4.0, -1.0, -4.0), 1.0, [4, 5, 10]);
    for (i, probe) in vol.probes.iter_mut().enumerate() {
        probe.coeffs[0] = [0.6 + 0.02 * i as f32, 0.5, 0.4];
        probe.coeffs[1] = [0.1, 0.12, 0.2];
        probe.coeffs[3] = [-0.05, 0.0, 0.05];
        probe.coeffs[5] = [0.3, 0.3, 0.3];
    }
    vol
}

/// The largest coefficient of a cell, for a relative tolerance.
fn magnitude(cell: &[[f32; 4]; 4]) -> f32 {
    cell.iter()
        .flat_map(|b| b[..3].iter())
        .fold(0.0f32, |m, v| m.max(v.abs()))
}

/// Every cell against `volume_cell` over the GPU's own froxel lists, and the sun's visibility 1
/// everywhere (nothing casts shadows).
fn check_twin(
    rig: &Rig,
    probes: Option<&ProbeVolume>,
    sky_sh: Option<&ShL2>,
    sky: ([f32; 3], [f32; 3]),
) {
    let data = rig.volume();
    let device = rig.r.device();
    let (grid, lists) = rig
        .lighting
        .read_froxels(device, rig.view.id)
        .expect("froxels");
    let packed = rig.lighting.packed_lights();
    let origin = rig.r.scene().origin();
    let mut lit_by_lamps = 0;
    let mut worst = 0.0f32;
    for (x, y, z) in cells(&data) {
        let [fx, fy, fz] = data.grid.froxel_of(x, y, z);
        let slots = &lists[grid.index(fx, fy, fz) as usize];
        let lights: Vec<_> = slots.iter().map(|s| packed[*s as usize]).collect();
        let (p, r) = rig.centre(&data, x, y, z);
        let probe = probes.and_then(|v| v.sample(origin.offset(p)));
        let ambient = ambient_l1(probe.as_ref(), sky_sh, sky);
        let want = volume_cell(&lights, p, r, &ambient).texels(1.0);
        let got = data.cell(x, y, z);
        let scale = magnitude(&want).max(1e-3);
        for b in 0..4 {
            for c in 0..4 {
                let err = (got[b][c] - want[b][c]).abs();
                worst = worst.max(err / scale);
                assert!(
                    err <= 0.01 * scale + 2e-4,
                    "cell {x} {y} {z} block {b} channel {c}: gpu {} cpu {} (scale {scale})",
                    got[b][c],
                    want[b][c]
                );
            }
        }
        let own = volume_cell(&lights, p, r, &ShL1::default());
        if magnitude(&own.texels(0.0)) > 0.05 * magnitude(&want) {
            lit_by_lamps += 1;
        }
    }
    println!(
        "twin: {} cells, {lit_by_lamps} lit by lamps, worst error {worst:.2e} of the cell",
        data.cells.len()
    );
    assert!(
        lit_by_lamps >= 20,
        "the lamps light too few cells: {lit_by_lamps}"
    );
}

#[test]
fn the_volume_matches_the_cpu_twin() {
    let Some(mut rig) = Rig::new(settings(&[]), front_view(), true) else {
        return;
    };
    let sky = ([0.4, 0.5, 0.7], [0.1, 0.08, 0.05]);
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: sky.0,
        lower_hemisphere_color: sky.1,
    });
    rig.lighting
        .set_light(1, sun(Vec3::new(0.3, -1.0, -0.4), 50.0));
    for (i, light) in some_lights().into_iter().enumerate() {
        rig.lighting.set_light(10 + i as u64, light);
    }
    let probes = left_probes();
    rig.lighting.set_probes(Some(probes.clone()));
    rig.render(2);
    check_twin(&rig, Some(&probes), None, sky);

    // With the sky as SH and no probes: the L1 part of the sky's L2.
    let mut sh = ShL2::default();
    sh.coeffs[0] = [1.2, 1.0, 0.9];
    sh.coeffs[1] = [0.4, 0.4, 0.5];
    sh.coeffs[2] = [0.05, 0.0, -0.05];
    sh.coeffs[3] = [-0.1, 0.1, 0.0];
    sh.coeffs[6] = [0.2, 0.2, 0.2];
    rig.lighting.set_probes(None);
    rig.lighting.set_sky_sh(Some(sh));
    rig.render(2);
    check_twin(&rig, None, Some(&sh), sky);
}

#[test]
fn the_sun_visibility_follows_the_cascades() {
    let view =
        View::perspective(ViewId(0), at(0.0, 3.0, 9.0), 1.0, W, H).looking_at(at(0.0, 1.0, 0.0));
    let Some(mut rig) = Rig::new(settings(&[]), view, true) else {
        return;
    };
    // 16-pixel tiles, so at this size enough cells look under the roof.
    rig.lighting.set_cluster_config(ClusterConfig {
        tile_px: 16,
        ..ClusterConfig::default()
    });
    // A roof over x < 0, from z = −4 to 4, 2.5 m up; the sun nearly straight down.
    let (roof_c, roof_h) = (Vec3::new(-3.0, 2.6, 0.0), Vec3::new(3.0, 0.1, 4.0));
    rig.add_box(roof_c, roof_h);
    let dir = Vec3::new(0.05, -1.0, 0.02).normalize_or_zero();
    rig.lighting.set_light(1, sun(dir, 100.0));
    rig.render(2);
    let data = rig.volume();
    let (mut under, mut open) = (0, 0);
    for (x, y, z) in cells(&data) {
        let (p, _) = rig.centre(&data, x, y, z);
        if p.length() > 12.0 || p.y < 0.2 {
            continue;
        }
        // Where the sun's ray up from the centre crosses the roof's plane.
        let t = (roof_c.y - p.y) / -dir.y;
        let q = p - dir * t;
        let inside =
            |m: f32| (q.x - roof_c.x).abs() < roof_h.x - m && (q.z - roof_c.z).abs() < roof_h.z - m;
        let vis = data.cell(x, y, z)[0][3];
        if p.y < roof_c.y - 0.6 && inside(0.6) {
            under += 1;
            assert!(vis < 0.05, "under the roof at {p:?}: {vis}");
        } else if p.y > roof_c.y + 0.6 || (p.y < roof_c.y - 0.6 && !inside(-0.8)) {
            open += 1;
            assert!(vis > 0.95, "in the open at {p:?}: {vis}");
        }
    }
    println!("sun visibility: {under} cells under the roof, {open} in the open");
    assert!(under >= 20 && open >= 20, "{under} under, {open} open");
}

#[test]
fn a_sealed_room_does_not_leak() {
    // The camera stands in a closed 6 × 4 × 6 m room; outside is a bright sun and sky.
    let view =
        View::perspective(ViewId(0), at(0.0, 1.6, 2.0), 1.2, W, H).looking_at(at(0.0, 1.4, -2.0));
    let Some(mut rig) = Rig::new(settings(&[]), view, true) else {
        return;
    };
    let (c, half, wall) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(3.0, 2.0, 3.0), 0.1);
    for axis in 0..3 {
        for side in [-1.0f32, 1.0] {
            let mut centre = c;
            let mut extent = half + Vec3::new(wall, wall, wall);
            match axis {
                0 => {
                    centre.x += side * (half.x + wall);
                    extent.x = wall;
                }
                1 => {
                    centre.y += side * (half.y + wall);
                    extent.y = wall;
                }
                _ => {
                    centre.z += side * (half.z + wall);
                    extent.z = wall;
                }
            }
            rig.add_box(centre, extent);
        }
    }
    let sky = ([3000.0, 3500.0, 4000.0], [500.0, 450.0, 400.0]);
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: sky.0,
        lower_hemisphere_color: sky.1,
    });
    let dir = Vec3::new(0.2, -1.0, 0.1).normalize_or_zero();
    rig.lighting.set_light(1, sun(dir, 100_000.0));
    // A probe grid baked in the dark room: every probe valid and zero.
    let probes = ProbeVolume::new(at(-3.0, 0.0, -3.0), 1.0, [7, 5, 7]);
    rig.lighting.set_probes(Some(probes));
    rig.render(2);
    let data = rig.volume();
    let light = ForwardLight {
        directional: vec![ForwardDirectional {
            direction: dir,
            color: [100_000.0; 3],
        }],
        sky_up: sky.0,
        sky_down: sky.1,
    };
    // The open air's irradiance on the same normals: the sun and the sky, unshadowed.
    let normals = [
        Vec3::X,
        Vec3::X * -1.0,
        Vec3::Y,
        Vec3::Y * -1.0,
        Vec3::Z,
        Vec3::Z * -1.0,
    ];
    let open: f32 = normals
        .iter()
        .map(|n| twin::volume_irradiance_unpublished(&light, None, *n)[1])
        .fold(0.0, f32::max);
    let mut inside = 0;
    let mut worst = 0.0f32;
    for (x, y, z) in cells(&data) {
        let (p, _) = rig.centre(&data, x, y, z);
        if (p - c).length() > 2.0 {
            continue;
        }
        inside += 1;
        let cell = data.cell(x, y, z);
        for n in normals {
            let e = twin::volume_irradiance(&light, &cell, n);
            worst = worst.max(e.iter().fold(0.0f32, |m, v| m.max(*v)) / open);
        }
    }
    println!("sealed room: {inside} cells within 2 m, worst {worst:.2e} of the open air");
    assert!(inside >= 50, "{inside}");
    assert!(worst <= 0.01, "the room leaks {worst} of the open air");
}

#[test]
fn local_shadows_darken_the_volume() {
    // A lamp at 2 m with a wall 1 m to its +x side; with its shadow map the cells behind the
    // wall go dark, without it they are lit.
    let view =
        View::perspective(ViewId(0), at(1.5, 2.0, 7.0), 1.0, W, H).looking_at(at(1.5, 1.5, 0.0));
    let lamp = Vec3::new(0.0, 2.0, 0.0);
    let (wall_c, wall_h) = (Vec3::new(1.1, 2.0, 0.0), Vec3::new(0.1, 2.0, 3.0));
    let run = |shadows: bool| {
        let mut rig = Rig::new(
            settings(&[(MAX_LOCAL_LIGHTS, SettingValue::Int(1))]),
            view.clone(),
            true,
        )?;
        rig.add_box(wall_c, wall_h);
        rig.lighting.set_light(
            1,
            LightDesc::point(at(lamp.x, lamp.y, lamp.z), 4000.0, 8.0).with_shadows(shadows),
        );
        rig.render(2);
        let data = rig.volume();
        let centres: Vec<Vec3> = cells(&data)
            .map(|(x, y, z)| rig.centre(&data, x, y, z).0)
            .collect();
        Some((data, centres))
    };
    let Some((shadowed, centres)) = run(true) else {
        return;
    };
    let (unshadowed, _) = run(false).expect("second rig");
    // Where the segment from the lamp to p crosses the wall's plane, x = 1.
    let crosses = |p: Vec3, margin: f32| {
        if p.x < wall_c.x + wall_h.x + margin {
            return false;
        }
        let t = (wall_c.x - wall_h.x - lamp.x) / (p.x - lamp.x);
        let q = lamp + (p - lamp) * t;
        (q.y - wall_c.y).abs() < wall_h.y - margin && (q.z - wall_c.z).abs() < wall_h.z - margin
    };
    let (mut behind, mut clear) = (0, 0);
    for (i, p) in centres.iter().enumerate() {
        let (a, b) = (shadowed.cells[i][0][1], unshadowed.cells[i][0][1]);
        if (*p - lamp).length() > 7.0 || b < 1e-2 {
            continue;
        }
        if crosses(*p, 0.4) {
            behind += 1;
            assert!(a < 0.1 * b, "behind the wall at {p:?}: {a} of {b}");
        } else if p.x < wall_c.x - wall_h.x - 0.4 {
            clear += 1;
            assert!(
                (a - b).abs() <= 0.05 * b,
                "on the lamp's side at {p:?}: {a} against {b}"
            );
        }
    }
    println!("local shadows: {behind} cells behind the wall, {clear} on the lamp's side");
    assert!(
        behind >= 10 && clear >= 10,
        "{behind} behind, {clear} clear"
    );
}

// ---------- The reader ----------

/// A test feature that runs `fwd_volume_irradiance` and `fwd_volume_isotropic` at given points
/// through the renderer's contract, as a forward pass would.
struct Reader {
    samples: Vec<(Vec3, Vec3)>,
    gpu: Option<(
        PipelineHandle,
        BindGroupLayout,
        BindGroupLayout,
        Buffer,
        Buffer,
    )>,
}

const READER_WGSL: &str = r#"
struct Sample { p: vec4<f32>, n: vec4<f32> };
@group(1) @binding(0) var<storage, read> samples: array<Sample>;
@group(1) @binding(1) var<storage, read_write> results: array<vec4<f32>>;

@compute @workgroup_size(1)
fn read_volume(@builtin(global_invocation_id) gid: vec3<u32>) {
    let s = samples[gid.x];
    let px = fwd_pixel_of(s.p.xyz);
    let coord = fwd_volume_coord(s.p.xyz, px);
    results[gid.x * 3u] = vec4<f32>(fwd_volume_irradiance(s.p.xyz, s.n.xyz, px), 0.0);
    results[gid.x * 3u + 1u] = vec4<f32>(fwd_volume_isotropic(s.p.xyz, px), 0.0);
    results[gid.x * 3u + 2u] = vec4<f32>(coord, fwd_view_distance(s.p.xyz));
}
"#;

impl RenderFeature for Reader {
    fn name(&self) -> &'static str {
        "test.volume_reader"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let c = ShaderStages::COMPUTE;
        let io = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.reader_io",
            vec![
                BindGroupLayoutEntry::new(0, c, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, c, BindingType::STORAGE_RW),
            ],
        ))?;
        let mut entries = forward_light_layout_entries(c);
        entries.extend(forward_volume_layout_entries(c));
        let forward = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("test.reader_forward", entries))?;
        let source = format!("{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{FORWARD_VOLUME_WGSL}{READER_WGSL}");
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.reader".into(),
                shader: ctx.shaders.stage(&source, "read_volume"),
                layouts: vec![ctx.view_layout, io, forward],
                push_constant_bytes: 0,
            }),
        )?;
        let bytes: Vec<u8> = self
            .samples
            .iter()
            .flat_map(|(p, n)| [p.x, p.y, p.z, 0.0, n.x, n.y, n.z, 0.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        let input = device.create_buffer(&BufferDesc::new(
            "test.reader_samples",
            bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?;
        device.write_buffer(input, 0, &bytes)?;
        let output = device.create_buffer(&BufferDesc::new(
            "test.reader_results",
            self.samples.len() as u64 * 48,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))?;
        self.gpu = Some((pipeline, io, forward, input, output));
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        let Some((pipeline, io, forward, input, output)) = self.gpu else {
            return;
        };
        let view_layout = ctx.view_layout;
        let bindings = ctx.scene.forward_bindings();
        let count = self.samples.len() as u32;
        graph.add_pass(
            "test.reader",
            InsertionPoint::Translucency,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                let light = ForwardLightReads::declare(pass);
                let volume = ForwardVolumeReads::declare(pass);
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    let mut entries = light.entries(ctx, &bindings);
                    entries.extend(volume.entries(ctx, &bindings));
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "test.reader".into(),
                        timestamps: None,
                    });
                    ctx.encoder.set_pipeline(pipeline);
                    ctx.encoder.bind_transient(
                        0,
                        &BindGroupDesc::sequential(
                            "test.view",
                            view_layout,
                            vec![BindingResource::buffer(view)],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        1,
                        &BindGroupDesc::sequential(
                            "test.reader_io",
                            io,
                            vec![
                                BindingResource::buffer(input),
                                BindingResource::buffer(output),
                            ],
                        ),
                    );
                    ctx.encoder.bind_transient(
                        2,
                        &BindGroupDesc {
                            label: "test.reader_forward".into(),
                            layout: forward,
                            entries,
                        },
                    );
                    ctx.encoder.dispatch(count, 1, 1);
                    ctx.encoder.end_compute_pass();
                })
            },
        );
    }
}

fn reader_samples() -> Vec<(Vec3, Vec3)> {
    let normals = [
        Vec3::Y,
        Vec3::X * -1.0,
        Vec3::new(0.3, 0.5, 0.81).normalize_or_zero(),
        Vec3::Z,
    ];
    let mut out = Vec::new();
    for (i, x) in [-1.6f32, -0.7, 0.1, 0.9, 1.5].into_iter().enumerate() {
        for (j, y) in [0.2f32, 0.9, 1.7].into_iter().enumerate() {
            for (k, z) in [3.6f32, 2.1, 0.4, -2.5].into_iter().enumerate() {
                out.push((Vec3::new(x, y, z), normals[(i + j + k) % 4]));
            }
        }
    }
    out
}

fn read_results(rig: &Rig, count: usize, output: Buffer) -> Vec<[f32; 4]> {
    let bytes = rig
        .r
        .device()
        .read_buffer(output, 0, count as u64 * 48)
        .expect("results");
    bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            std::array::from_fn(|i| f32::from_le_bytes(c[4 * i..4 * i + 4].try_into().unwrap()))
        })
        .collect()
}

/// The lit scene the reader tests share, the reader added; returns the rig, the ForwardLight
/// lighting publishes for it and the results buffer.
fn reader_rig(volume: bool) -> Option<(Rig, ForwardLight, Buffer, usize)> {
    let samples = reader_samples();
    let count = samples.len();
    let reader = Reader { samples, gpu: None };
    let sky = ([0.4, 0.5, 0.7], [0.1, 0.08, 0.05]);
    let dir = Vec3::new(0.3, -1.0, -0.4).normalize_or_zero();
    let light = ForwardLight {
        directional: vec![ForwardDirectional {
            direction: dir,
            color: [50.0; 3],
        }],
        sky_up: sky.0,
        sky_down: sky.1,
    };
    // The feature moves into the renderer: it hands its results buffer back when it registers.
    let output = std::sync::Arc::new(std::sync::Mutex::new(None));
    struct Shared(Reader, std::sync::Arc<std::sync::Mutex<Option<Buffer>>>);
    impl RenderFeature for Shared {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
            self.0.register(ctx)?;
            *self.1.lock().unwrap() = self.0.gpu.map(|g| g.4);
            Ok(())
        }
        fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
            self.0.build(view, graph, ctx);
        }
    }
    let mut rig = Rig::with_features(
        settings(&[(VOLUME, SettingValue::Bool(volume))]),
        front_view(),
        volume,
        vec![Box::new(Shared(reader, output.clone()))],
    )?;
    rig.lighting.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: sky.0,
        lower_hemisphere_color: sky.1,
    });
    rig.lighting.set_light(1, sun(dir, 50.0));
    for (i, l) in some_lights().into_iter().enumerate() {
        rig.lighting.set_light(10 + i as u64, l);
    }
    rig.render(2);
    let buffer = output.lock().unwrap().expect("reader registered");
    Some((rig, light, buffer, count))
}

#[test]
fn the_reader_matches_its_twin() {
    let Some((rig, light, output, count)) = reader_rig(true) else {
        return;
    };
    let data = rig.volume();
    let results = read_results(&rig, count, output);
    let origin = rig.r.scene().origin();
    let view_m = rig.view.view_matrix(origin);
    let mut checked = 0;
    for (i, (p, n)) in reader_samples().into_iter().enumerate() {
        let (e, iso, coord) = (results[3 * i], results[3 * i + 1], results[3 * i + 2]);
        // The coordinate is the slice mapping of the point's own distance.
        let depth = -view_m.transform_point(p).z;
        assert!(
            (coord[3] - depth).abs() < 1e-3 * depth.max(1.0),
            "{p:?}: {} {depth}",
            coord[3]
        );
        let want_z = twin::volume_coord(&data.forward, [0.0, 0.0], depth, true)[2];
        assert!(
            (coord[2] - want_z).abs() < 1e-3,
            "{p:?}: {} {want_z}",
            coord[2]
        );
        let cell = twin::volume_sample(&data.forward, &data.texels, [coord[0], coord[1], coord[2]]);
        let want = twin::volume_irradiance(&light, &cell, n);
        let want_iso = twin::volume_isotropic(&light, &cell);
        let scale = want
            .iter()
            .chain(&want_iso)
            .fold(1e-3f32, |m, v| m.max(v.abs()));
        for c in 0..3 {
            assert!(
                (e[c] - want[c]).abs() <= 0.01 * scale + 1e-3,
                "irradiance at {p:?} along {n:?}: gpu {e:?} twin {want:?}"
            );
            assert!(
                (iso[c] - want_iso[c]).abs() <= 0.01 * scale + 1e-3,
                "isotropic at {p:?}: gpu {iso:?} twin {want_iso:?}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, count);
}

#[test]
fn a_reader_without_a_volume_falls_back() {
    let Some((rig, light, output, count)) = reader_rig(false) else {
        return;
    };
    assert!(rig.lighting.volume_grid(rig.view.id).is_none());
    assert!(rig
        .lighting
        .read_volume(rig.r.device(), rig.view.id)
        .is_err());
    let results = read_results(&rig, count, output);
    for (i, (p, n)) in reader_samples().into_iter().enumerate() {
        let want = twin::volume_irradiance_unpublished(&light, None, n);
        let want_iso = twin::volume_isotropic_unpublished(&light, None);
        for c in 0..3 {
            assert!(
                (results[3 * i][c] - want[c]).abs() <= 1e-4 * want[c].max(1.0),
                "{p:?}"
            );
            assert!((results[3 * i + 1][c] - want_iso[c]).abs() <= 1e-4 * want_iso[c].max(1.0));
        }
    }
}

// ---------- Cost and settings ----------

#[test]
fn the_volume_is_culled_unless_read() {
    let shoot = |volume: bool| {
        let mut rig = Rig::new(
            settings(&[(VOLUME, SettingValue::Bool(volume))]),
            front_view(),
            false,
        )?;
        rig.add_box(Vec3::new(0.0, -0.1, 0.0), Vec3::new(5.0, 0.1, 5.0));
        rig.add_box(Vec3::new(0.3, 0.5, 0.0), Vec3::new(0.5, 0.5, 0.5));
        rig.lighting
            .set_light(1, sun(Vec3::new(0.3, -1.0, -0.4), 50.0));
        for (i, l) in some_lights().into_iter().enumerate() {
            rig.lighting.set_light(10 + i as u64, l);
        }
        rig.render(3);
        let report = rig.r.last_report().clone();
        Some((rig.hdr(), report))
    };
    let Some((on, report)) = shoot(true) else {
        return;
    };
    let (off, off_report) = shoot(false).expect("second rig");
    assert!(
        report.culled.iter().any(|p| p.ends_with(VOLUME_PASS)),
        "culled: {:?}",
        report.culled
    );
    assert!(!report.passes.iter().any(|p| p.ends_with(VOLUME_PASS)));
    assert!(!off_report.culled.iter().any(|p| p.ends_with(VOLUME_PASS)));
    assert!(
        on == off,
        "the frame changed with the volume on and nothing reading it"
    );
}

#[test]
fn volume_settings_resize_and_switch_it_off() {
    let Some(mut rig) = Rig::new(
        settings(&[(VOLUME_DETAIL, SettingValue::Int(1))]),
        front_view(),
        true,
    ) else {
        return;
    };
    rig.render(1);
    let config = ClusterConfig::default();
    let grid = euc_lighting::ClusterGrid::for_view(&config, W, H);
    let (g, forward) = rig.lighting.volume_grid(rig.view.id).expect("volume");
    assert_eq!(g.dims, [grid.x, grid.y, grid.z]);
    assert_eq!(rig.volume().cells.len() as u32, grid.len());
    assert!(rig
        .r
        .last_report()
        .passes
        .iter()
        .any(|p| p.ends_with(VOLUME_PASS)));
    assert_eq!(forward.cell_px, config.tile_px as f32);

    rig.lighting
        .set_settings(settings(&[(VOLUME_DETAIL, SettingValue::Int(3))]));
    rig.render(1);
    let (g, _) = rig.lighting.volume_grid(rig.view.id).expect("volume");
    assert_eq!(g.dims, [grid.x * 3, grid.y * 3, grid.z * 3]);
    assert_eq!(rig.volume().cells.len() as u32, grid.len() * 27);
    let timings = rig.lighting.pass_timings(rig.r.device());
    if let Some((_, ms)) = timings.iter().find(|(n, _)| n.ends_with(VOLUME_PASS)) {
        println!("{VOLUME_PASS} at detail 3, {W} × {H}: {ms:.3} ms (not a budget)");
    }

    rig.lighting
        .set_settings(settings(&[(VOLUME, SettingValue::Bool(false))]));
    rig.render(1);
    assert!(rig.lighting.volume_grid(rig.view.id).is_none());
    assert!(!rig
        .r
        .last_report()
        .passes
        .iter()
        .any(|p| p.ends_with(VOLUME_PASS)));
}
