//! Streamed cells' probes (LGT-37): the paged probe buffer the run time keeps, read on the GPU
//! through the renderer's forward contract (`fwd_probe_sh`, `fwd_probe_sun`), against the CPU
//! twin of the same cells packed at once ([`PagedProbes`]). The resolve's reads of the same
//! pages are held to the forward ones by `forward.rs`. The GPU tests run on whatever adapter is
//! present (lavapipe in CI) and return early without one.

mod common;

use common::{base_settings, text, with};
use euc_asset_format::{CookedTexture, TextureFormat, TextureUsage};
use euc_lighting::lightmap::{Lightmap, LightmapReceiver};
use euc_lighting::settings::{SHADOW_METHOD, TIME_KEY_BLEND};
use euc_lighting::time_keys::blend_probe_entries;
use euc_lighting::{
    GpuLight, LightDesc, LightPlace, LightingFeature, LightingHandle, LightingSettings, PagedCell,
    PagedProbes, PagedRoom, PlacedLight, ProbeCellDesc, ProbeOpening, ProbeRoomDesc, ProbeVolume,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::forward_light::{
    twin, PROBE_CHANNEL_SUN, PROBE_CHANNEL_UNMAPPED, PROBE_NO_PAGE, PROBE_ROOMS_PER_CELL,
};
use euc_renderer::graph::RenderGraph;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_light_layout_entries, BuildContext, ForwardLightReads, FrameInput, InsertionPoint,
    InstanceDesc, MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature,
    Renderer, RendererDesc, View, ViewId, FLAG_CAST_SHADOW,
};
use euc_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindingResource, BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc,
    ComputePipelineDesc, Device, PipelineDesc, PipelineHandle, PipelineStatus, ShaderLibrary,
    ShaderStages,
};
use std::sync::{Arc, Mutex};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Results a sample: the nine coefficients, then (sun visibility, 0, 0, 0).
const PER_SAMPLE: usize = 10;

const READER_WGSL: &str = r#"
// Two entries a sample: the point and the normal.
@group(1) @binding(0) var<storage, read> samples: array<vec4<f32>>;
@group(1) @binding(1) var<storage, read_write> results: array<vec4<f32>>;

@compute @workgroup_size(1)
fn read_pages(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = samples[gid.x * 2u].xyz;
    let n = samples[gid.x * 2u + 1u].xyz;
    // The shaders remember the page of the last read: one with another normal, or of another point,
    // comes before each and must not answer for it.
    if (gid.x % 2u == 0u) {
        fwd_probe_normal = -n;
        results[gid.x * 10u] = fwd_probe_sh(p)[0];
        fwd_probe_normal = n;
    } else {
        fwd_probe_normal = n;
        results[gid.x * 10u] = fwd_probe_sh(p + vec3<f32>(0.0, 50.0, 0.0))[0];
    }
    let sh = fwd_probe_sh(p);
    for (var k = 0u; k < 9u; k = k + 1u) {
        results[gid.x * 10u + k] = sh[k];
    }
    results[gid.x * 10u + 9u] = vec4<f32>(fwd_probe_sun(p), 0.0, 0.0, 0.0);
}
"#;

/// A test feature that runs the forward probe reads at given points, relative to the world
/// origin (the scene origin stays there in these tests), each with its surface's normal or zero.
struct Reader {
    samples: Vec<(Vec3, Vec3)>,
    gpu: Option<(
        PipelineHandle,
        BindGroupLayout,
        BindGroupLayout,
        Buffer,
        Buffer,
    )>,
    out: Arc<Mutex<Option<Buffer>>>,
}

impl RenderFeature for Reader {
    fn name(&self) -> &'static str {
        "test.page_reader"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let device = ctx.device;
        let c = ShaderStages::COMPUTE;
        let io = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.page_reader_io",
            vec![
                BindGroupLayoutEntry::new(0, c, BindingType::STORAGE_READ),
                BindGroupLayoutEntry::new(1, c, BindingType::STORAGE_RW),
            ],
        ))?;
        let forward = device.create_bind_group_layout(&BindGroupLayoutDesc::new(
            "test.page_reader_forward",
            forward_light_layout_entries(c),
        ))?;
        let source = format!("{VIEW_WGSL}{FORWARD_LIGHT_WGSL}{READER_WGSL}");
        let pipeline = create_pipeline(
            device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: "test.page_reader".into(),
                shader: ctx.shaders.stage(&source, "read_pages"),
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
            "test.page_samples",
            bytes.len() as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        ))?;
        device.write_buffer(input, 0, &bytes)?;
        let output = device.create_buffer(&BufferDesc::new(
            "test.page_results",
            (self.samples.len() * PER_SAMPLE * 16) as u64,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))?;
        self.gpu = Some((pipeline, io, forward, input, output));
        *self.out.lock().unwrap() = Some(output);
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
            "test.page_reader",
            InsertionPoint::Translucency,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                let light = ForwardLightReads::declare(pass);
                Box::new(move |ctx| {
                    let Some(view) = ctx.view_uniforms() else {
                        return;
                    };
                    let entries = light.entries(ctx, &bindings);
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: "test.page_reader".into(),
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
                            "test.page_reader_io",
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
                            label: "test.page_reader_forward".into(),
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

struct Rig {
    r: Renderer,
    lighting: LightingHandle,
    out: Arc<Mutex<Option<Buffer>>>,
    count: usize,
}

fn settings(changes: &[(&str, SettingValue)]) -> LightingSettings {
    let mut all = vec![(SHADOW_METHOD, text("baked"))];
    all.extend(changes.iter().cloned());
    with(base_settings(), &all)
}

impl Rig {
    fn new(samples: Vec<Vec3>, settings: LightingSettings) -> Option<Self> {
        let bare = samples.into_iter().map(|p| (p, Vec3::ZERO)).collect();
        Self::with_normals(bare, settings)
    }

    fn with_normals(samples: Vec<(Vec3, Vec3)>, settings: LightingSettings) -> Option<Self> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).expect("lighting");
        let out = Arc::new(Mutex::new(None));
        let count = samples.len();
        r.add_feature(Box::new(Reader {
            samples,
            gpu: None,
            out: out.clone(),
        }))
        .expect("reader");
        lighting.set_settings(settings);
        // A shadowed sun whose map leaves baked casters out: the probes' sun channel is live.
        lighting.set_light(
            1,
            LightDesc::directional(Vec3::new(0.2, -1.0, 0.3).normalize_or_zero(), 10.0)
                .with_shadows(true),
        );
        // A baked caster under an atlas whose mask holds the sun: the sun's map leaves baked
        // casters out, so the probes' sun channel is what forward surfaces read (LGT-23).
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(MaterialParams::default());
        let mut caster = InstanceDesc::new(geometry, at(8.0, -5.0, 8.0));
        caster.material = material;
        caster.flags = FLAG_CAST_SHADOW;
        let instance = scene.spawn(caster).unwrap();
        let texture = |format| CookedTexture {
            name: "t".into(),
            format,
            usage: TextureUsage::Linear,
            width: 8,
            height: 8,
            mips: vec![vec![7; 64]],
        };
        let atlas = lighting
            .add_lightmap(
                Lightmap {
                    width: 8,
                    height: 8,
                    rects: vec![[0, 0, 4]],
                    shadow_sun: true,
                    shadow_points: 0,
                    irradiance: texture(TextureFormat::Bc6h),
                    direction: texture(TextureFormat::Bc7),
                    shadow: texture(TextureFormat::Bc7),
                },
                &[],
            )
            .unwrap();
        lighting.set_receiver(1, LightmapReceiver::caster(instance, atlas));
        Some(Self {
            r,
            lighting,
            out,
            count,
        })
    }

    fn render(&mut self, frames: u32) -> Vec<[f32; 4]> {
        let view = View::perspective(ViewId(0), at(8.0, 6.0, 40.0), 1.0, 32, 32)
            .looking_at(at(8.0, 2.0, 8.0));
        for _ in 0..frames {
            self.r
                .render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
        }
        self.r.device().wait_idle().expect("idle");
        let output = self.out.lock().unwrap().expect("reader registered");
        let bytes = self
            .r
            .device()
            .read_buffer(output, 0, (self.count * PER_SAMPLE * 16) as u64)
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
}

/// A 16 m cell's volume over `[x0, x0 + 16] × [z0, z0 + 16]` and heights 0 to `spacing × 3`,
/// probe centres half a spacing inside as LGT-22 places them, values varying with the probe and
/// `seed`, a sun channel, and probe 3 invalid.
fn volume(x0: f64, z0: f64, spacing: f32, seed: f32) -> ProbeVolume {
    let n = (16.0 / spacing) as u32;
    let half = f64::from(spacing) * 0.5;
    let mut v = ProbeVolume::new(at(x0 + half, half, z0 + half), spacing, [n, 3, n]);
    for (i, p) in v.probes.iter_mut().enumerate() {
        let f = i as f32;
        for (k, c) in p.coeffs.iter_mut().enumerate() {
            let kf = k as f32;
            *c = [
                seed + 0.01 * f + 0.1 * kf,
                0.5 * seed - 0.003 * f + 0.02 * kf,
                0.2 + 0.001 * f * kf,
            ];
        }
    }
    v.valid[3] = false;
    v.shadow_sun = true;
    v.shadow = (0..v.len())
        .map(|i| [((i * 7) % 10) as f32 / 10.0, 0.0, 0.0, 0.0])
        .collect();
    v
}

fn desc(x0: f64, z0: f64, keys: usize) -> ProbeCellDesc {
    ProbeCellDesc {
        footprint_min: at(x0, -1000.0, z0),
        footprint_max: at(x0 + 16.0, 1000.0, z0 + 16.0),
        keys: (0..keys)
            .map(|k| {
                let a = 0.3 + 0.8 * k as f32;
                Vec3::new(a.cos(), 0.6, a.sin()).normalize_or_zero()
            })
            .collect(),
        points: Vec::new(),
    }
}

fn cell_key(x0: f64, z0: f64) -> u64 {
    ((x0 as i64 as u64) << 32) | (z0 as i64 as u64 & 0xffff_ffff)
}

/// Points over the cells, the borders, a corner, the band above the grids and outside them.
fn samples() -> Vec<Vec3> {
    let mut out = Vec::new();
    for x in [
        0.3f32, 4.1, 7.9, 12.6, 15.7, 15.999, 16.0, 16.001, 16.4, 21.0, 31.8, 33.0,
    ] {
        for y in [0.2f32, 2.5, 5.9, 13.0] {
            for z in [0.7f32, 8.3, 15.9, 16.0, 16.2, 25.0, -1.0] {
                out.push(Vec3::new(x, y, z));
            }
        }
    }
    out
}

fn check(results: &[[f32; 4]], twin_cells: &PagedProbes, what: &str) -> usize {
    let bare: Vec<_> = samples().into_iter().map(|p| (p, Vec3::ZERO)).collect();
    check_at(&bare, results, twin_cells, what)
}

fn check_at(
    samples: &[(Vec3, Vec3)],
    results: &[[f32; 4]],
    twin_cells: &PagedProbes,
    what: &str,
) -> usize {
    let view = euc_renderer::ForwardViewLight {
        probes: Some(twin_cells.grid(WorldPos::ORIGIN)),
        probe_sun_shadow: true,
        ..Default::default()
    };
    let mut covered = 0;
    for (i, (p, n)) in samples.iter().copied().enumerate() {
        let got = &results[i * PER_SAMPLE..(i + 1) * PER_SAMPLE];
        let want = twin::probe_sh_at(&view, &twin_cells.entries, p, n);
        match want {
            None => assert!(
                got[0][3] <= 0.0,
                "{what} {p:?}: gpu covers it, the twin does not"
            ),
            Some(w) => {
                covered += 1;
                assert!(
                    got[0][3] > 0.0,
                    "{what} {p:?}: the twin covers it, the gpu does not"
                );
                for (k, c) in w.iter().enumerate() {
                    for ch in 0..3 {
                        let (a, b) = (got[k][ch], c[ch]);
                        assert!(
                            (a - b).abs() <= 1e-4 * b.abs().max(1.0),
                            "{what} {p:?} coefficient {k}.{ch}: gpu {a} twin {b}"
                        );
                    }
                }
            }
        }
        let vis = twin::probe_sun_at(&view, &twin_cells.entries, p, n);
        assert!(
            (got[9][0] - vis).abs() <= 1e-4,
            "{what} {p:?} sun visibility: gpu {} twin {vis}",
            got[9][0]
        );
    }
    covered
}

#[test]
fn the_paged_reader_matches_its_twin() {
    let Some(mut rig) = Rig::new(samples(), settings(&[])) else {
        return;
    };
    // Three cells at three spacings; cell (0, 16) is empty.
    let cells = [
        (0.0, 0.0, 2.0, 1.0),
        (16.0, 0.0, 4.0, 2.0),
        (16.0, 16.0, 8.0, 0.5),
    ];
    let volumes: Vec<ProbeVolume> = cells.iter().map(|c| volume(c.0, c.1, c.2, c.3)).collect();
    for (c, v) in cells.iter().zip(&volumes) {
        rig.lighting
            .set_probe_cell(cell_key(c.0, c.1), desc(c.0, c.1, 1))
            .unwrap();
        rig.lighting
            .set_probe_cell_key(cell_key(c.0, c.1), 0, Some(v.clone()))
            .unwrap();
    }
    let results = rig.render(2);
    let paged = |seams: bool| {
        PagedProbes::build(
            &cells
                .iter()
                .zip(&volumes)
                .map(|(c, v)| PagedCell {
                    footprint_min: at(c.0, 0.0, c.1),
                    footprint_max: at(c.0 + 16.0, 0.0, c.1 + 16.0),
                    volume: v,
                    lights: [PROBE_CHANNEL_SUN, 0, 0, 0],
                })
                .collect::<Vec<_>>(),
            seams,
        )
        .unwrap()
    };
    let covered = check(&results, &paged(true), "seams");
    assert!(covered > 150, "{covered} covered");
    without_rooms(&paged(true), &volumes);
    let stats = rig.lighting.probe_page_stats();
    assert_eq!((stats.cells, stats.pages, stats.table_cells), (3, 3, 4));
    assert_eq!(stats.resident_keys, 0);

    // Off, each cell holds its edge.
    rig.lighting.set_settings(settings(&[(
        euc_lighting::settings::PROBE_PAGE_SEAMS,
        SettingValue::Bool(false),
    )]));
    let results = rig.render(1);
    check(&results, &paged(false), "no seams");
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

/// A buffer without rooms is the table, each cell's page and nothing else, as before LGT-67.
fn without_rooms(paged: &PagedProbes, volumes: &[ProbeVolume]) {
    let bits = |e: &[f32; 4]| e.map(f32::to_bits);
    let mut at = 4;
    let mut table = [PROBE_NO_PAGE; 4];
    for (slot, v) in [0, 1, 3].into_iter().zip(volumes) {
        table[slot] = at as u32;
        let probes = v.gpu_coefficients();
        let from = at + euc_renderer::forward_light::PROBE_PAGE_HEADER as usize;
        at = from + probes.len();
        for (got, want) in paged.entries[from..at].iter().zip(&probes) {
            assert_eq!(bits(got), bits(want));
        }
    }
    assert_eq!(paged.entries.len(), at);
    for (entry, page) in paged.entries.iter().zip(table) {
        assert_eq!(bits(entry), [page, 0, 0, 0]);
    }
}

/// A room's volume in the box: 1 m between probes, all of them inside, one value and seed.
fn room_volume(min: [f64; 3], max: [f64; 3], seed: f32) -> ProbeVolume {
    let n = std::array::from_fn(|a| ((max[a] - min[a]).ceil() as u32).max(1));
    let first = |a: usize| min[a] + 0.5 * (max[a] - min[a] - f64::from(n[a] - 1));
    let mut v = ProbeVolume::new(at(first(0), first(1), first(2)), 1.0, n);
    for (i, p) in v.probes.iter_mut().enumerate() {
        for (k, c) in p.coeffs.iter_mut().enumerate() {
            *c = [seed + 0.01 * i as f32, seed * 0.5 + 0.1 * k as f32, 0.3];
        }
    }
    v.shadow_sun = true;
    v.shadow = (0..v.len())
        .map(|i| [((i * 3) % 7) as f32 / 7.0, 0.0, 0.0, 0.0])
        .collect();
    v
}

type Corners = ([f64; 3], [f64; 3]);

/// A room over two leaf cells, a smaller one in it, one that touches the first, and one over the
/// cell without a page.
const ROOMS: [Corners; 4] = [
    ([12.0, 0.0, 4.0], [20.0, 4.0, 10.0]),
    ([13.0, 0.0, 5.0], [15.0, 3.0, 7.0]),
    ([20.0, 0.0, 4.0], [24.0, 4.0, 10.0]),
    ([2.0, 0.0, 18.0], [8.0, 4.0, 24.0]),
];

fn pos(c: [f64; 3]) -> WorldPos {
    at(c[0], c[1], c[2])
}

fn room_desc((min, max): Corners, keys: usize) -> ProbeRoomDesc {
    ProbeRoomDesc {
        bounds_min: pos(min),
        bounds_max: pos(max),
        keys: desc(0.0, 0.0, keys).keys,
        points: Vec::new(),
    }
}

/// Points about every face of the boxes, a little inside, on it and a little outside, bare and with
/// the normals of a surface there, and each box's middle.
fn room_samples(rooms: &[Corners]) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    for (min, max) in rooms {
        let mid: [f64; 3] = std::array::from_fn(|a| 0.5 * (min[a] + max[a]) + 0.13);
        let point = |c: [f64; 3]| Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32);
        out.push((point(mid), Vec3::ZERO));
        for a in 0..3 {
            for face in [min[a], max[a]] {
                for d in [-0.3, -0.07, -0.03, 0.0, 0.03, 0.07, 0.3] {
                    let mut p = mid;
                    p[a] = face + d;
                    let mut n = [0.0; 3];
                    for side in [0.0, 1.0, -1.0] {
                        n[a] = side;
                        // Twice: the reader does something else before every other one.
                        out.push((point(p), point(n)));
                        out.push((point(p), point(n)));
                    }
                }
            }
        }
    }
    out
}

fn leaf_cells(volumes: &[ProbeVolume; 2]) -> [PagedCell<'_>; 2] {
    // (16, 16) makes the table 2 by 2, so (0, 16) is in it and has no page.
    [(0.0, 0.0, &volumes[0]), (16.0, 16.0, &volumes[1])].map(|(x, z, volume)| PagedCell {
        footprint_min: at(x, 0.0, z),
        footprint_max: at(x + 16.0, 0.0, z + 16.0),
        volume,
        lights: [PROBE_CHANNEL_SUN, 0, 0, 0],
    })
}

fn paged_room(room: u64, (min, max): Corners, volume: &ProbeVolume) -> PagedRoom<'_> {
    PagedRoom {
        room,
        bounds_min: pos(min),
        bounds_max: pos(max),
        volume,
        lights: [PROBE_CHANNEL_SUN, 0, 0, 0],
        openings: &[],
    }
}

fn place_leaves(lighting: &LightingHandle, volumes: &[ProbeVolume; 2]) {
    for (x, v) in [0.0, 16.0].into_iter().zip(volumes) {
        let key = cell_key(x, x);
        lighting.set_probe_cell(key, desc(x, x, 1)).unwrap();
        lighting
            .set_probe_cell_key(key, 0, Some(v.clone()))
            .unwrap();
    }
}

/// LGT-67: rooms are read before their cells, on the GPU as in the twin.
#[test]
fn rooms_match_their_twin() {
    let samples = room_samples(&ROOMS);
    let Some(mut rig) = Rig::with_normals(samples.clone(), settings(&[])) else {
        return;
    };
    let leaves = [volume(0.0, 0.0, 2.0, 1.0), volume(16.0, 16.0, 4.0, 2.0)];
    place_leaves(&rig.lighting, &leaves);
    let without = rig.render(1);
    let bare = PagedProbes::build(&leaf_cells(&leaves), true).unwrap();
    check_at(&samples, &without, &bare, "no rooms");

    let volumes: Vec<ProbeVolume> = (0..4u8)
        .map(|i| room_volume(ROOMS[i as usize].0, ROOMS[i as usize].1, 5.0 + f32::from(i)))
        .collect();
    for (i, v) in volumes.iter().enumerate() {
        rig.lighting
            .set_probe_room(i as u64, room_desc(ROOMS[i], 1))
            .unwrap();
        rig.lighting
            .set_probe_room_key(i as u64, 0, Some(v.clone()))
            .unwrap();
    }
    let rooms: Vec<PagedRoom> = ROOMS
        .into_iter()
        .zip(&volumes)
        .zip(0..)
        .map(|((c, v), i)| paged_room(i, c, v))
        .collect();
    let twin_rooms = PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap();
    let results = rig.render(1);
    let covered = check_at(&samples, &results, &twin_rooms, "rooms");
    assert!(covered > 300, "{covered} covered");
    let stats = rig.lighting.probe_page_stats();
    assert_eq!(
        (stats.cells, stats.rooms, stats.pages, stats.table_cells),
        (2, 4, 6, 4)
    );
    assert_eq!(stats.rooms_left_out, 0);

    // Gone again, every read is what it was, to the bit.
    for i in 0..4 {
        rig.lighting.remove_probe_room(i);
    }
    let bits = |all: &[[f32; 4]]| -> Vec<_> { all.iter().map(|v| v.map(f32::to_bits)).collect() };
    assert_eq!(bits(&rig.render(1)), bits(&without));
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

fn opening(
    centre: [f64; 3],
    normal: [f32; 3],
    half_extents: [f32; 2],
    to_room: Option<u64>,
) -> ProbeOpening {
    ProbeOpening {
        centre: pos(centre),
        normal: Vec3::new(normal[0], normal[1], normal[2]),
        half_extents,
        to_room,
        open: 1.0,
    }
}

/// Doors and hatches of [`ROOMS`]: between two rooms that touch, to the outside where the leaf cell
/// has probes near, where it has none that are valid and where it has no page, out of a room into the
/// one around it, in a ceiling, and in a wall at 30°.
fn room_openings() -> [Vec<ProbeOpening>; 4] {
    let door = [0.5, 1.0];
    let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let mut ajar = opening([13.5, 1.0, 4.1], z, [0.4, 0.9], None);
    ajar.open = 0.6;
    [
        vec![
            opening([20.0, 1.0, 7.0], x, door, Some(2)),
            // In the middle of its wall, and with a normal that is not of unit length.
            opening([12.12, 1.0, 8.0], [-2.0, 0.0, 0.0], [0.6, 1.1], None),
            ajar,
            opening([17.0, 4.0, 7.0], [0.0, 1.0, 0.0], [0.7, 0.6], None),
            // The door of the room inside this one, which is in none of its walls.
            opening([14.0, 1.0, 7.0], z, door, Some(1)),
        ],
        vec![opening([14.0, 1.0, 7.0], z, door, Some(0))],
        vec![
            opening([20.0, 1.0, 7.0], x, door, Some(0)),
            opening([22.0, 1.0, 10.0], [0.5, 0.0, 0.866], door, None),
        ],
        vec![opening([5.0, 1.0, 18.0], z, door, None)],
    ]
}

/// Points behind every opening: in it, on the box's side, and beside it, at several depths.
fn opening_samples(rooms: &[Corners], openings: &[Vec<ProbeOpening>]) -> Vec<(Vec3, Vec3)> {
    let mut out = Vec::new();
    for ((min, max), openings) in rooms.iter().zip(openings) {
        let mid = Vec3::new(
            0.5 * (min[0] + max[0]) as f32,
            0.5 * (min[1] + max[1]) as f32,
            0.5 * (min[2] + max[2]) as f32,
        );
        for o in openings {
            let c = o.centre.relative_to(WorldPos::ORIGIN);
            let n = o.normal.normalize_or_zero();
            let n = if n.dot(mid - c) < 0.0 { n * -1.0 } else { n };
            let up = if n.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
            let across = up.cross(n);
            for d in [-0.2, 0.0, 0.06, 0.13, 0.31, 0.52, 0.77, 0.98, 1.3] {
                for (u, v) in [
                    (0.01, 0.02),
                    (0.45, -0.3),
                    (-0.61, 0.2),
                    (0.74, 0.8),
                    (0.2, 1.15),
                ] {
                    let p = c + n * d + across * u + up * v;
                    // Twice: the reader does something else before every other one.
                    for normal in [Vec3::ZERO, Vec3::ZERO, n, n, up, up] {
                        out.push((p, normal));
                    }
                }
            }
        }
    }
    out
}

/// LGT-69: light that comes in through openings is read on the GPU as in the twin, and a room whose
/// openings are shut, or that has none, reads what it did without, to the bit.
#[test]
fn openings_match_their_twin() {
    let openings = room_openings();
    let mut samples = room_samples(&ROOMS);
    samples.extend(opening_samples(&ROOMS, &openings));
    let Some(mut rig) = Rig::with_normals(samples.clone(), settings(&[])) else {
        return;
    };
    let mut leaves = [volume(0.0, 0.0, 2.0, 1.0), volume(16.0, 16.0, 4.0, 2.0)];
    // No valid probe of the leaf cell is near the door at x = 12.
    for i in 0..leaves[0].len() {
        let [nx, ny, _] = leaves[0].dims;
        let (x, z) = (i as u32 % nx, i as u32 / (nx * ny));
        if (5..=6).contains(&x) && (3..=4).contains(&z) {
            leaves[0].valid[i] = false;
        }
    }
    place_leaves(&rig.lighting, &leaves);
    let mut volumes: Vec<ProbeVolume> = (0..4u8)
        .map(|i| room_volume(ROOMS[i as usize].0, ROOMS[i as usize].1, 5.0 + f32::from(i)))
        .collect();
    // The third room's probes do not hold the sun.
    volumes[2].shadow_sun = false;
    volumes[2].shadow.clear();
    for (i, v) in (0..).zip(&volumes) {
        let desc = room_desc(ROOMS[i as usize], 1);
        rig.lighting.set_probe_room(i, desc).unwrap();
        rig.lighting
            .set_probe_room_key(i, 0, Some(v.clone()))
            .unwrap();
    }
    let twin_of = |openings: &[Vec<ProbeOpening>]| {
        let rooms: Vec<PagedRoom> = (0..4)
            .map(|i| {
                let mut room = paged_room(i as u64, ROOMS[i], &volumes[i]);
                room.openings = &openings[i];
                if i == 2 {
                    room.lights = [0; 4];
                }
                room
            })
            .collect();
        PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap()
    };
    let none = [const { Vec::new() }; 4];
    let without = rig.render(1);
    check_at(&samples, &without, &twin_of(&none), "no openings");

    let set = |rig: &Rig, openings: &[Vec<ProbeOpening>]| {
        for (i, o) in (0..).zip(openings) {
            rig.lighting.set_probe_room_openings(i, o).unwrap();
        }
    };
    set(&rig, &openings);
    let results = rig.render(1);
    check_at(&samples, &results, &twin_of(&openings), "openings");
    let bits = |all: &[[f32; 4]]| -> Vec<_> { all.iter().map(|v| v.map(f32::to_bits)).collect() };
    let (before, after) = (bits(&without), bits(&results));
    let changed = samples.iter().enumerate().filter(|(i, _)| {
        let at = i * PER_SAMPLE..(i + 1) * PER_SAMPLE;
        before[at.clone()] != after[at]
    });
    assert!(changed.count() > 200);

    let shut = openings.map(|mut openings| {
        for o in &mut openings {
            o.open = 0.0;
        }
        openings
    });
    set(&rig, &shut);
    assert_eq!(bits(&rig.render(1)), before);
    set(&rig, &none);
    assert_eq!(bits(&rig.render(1)), before);
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

/// LGT-69: a door opens and shuts, the room behind it goes and comes back, and the pages pack again;
/// the light through it follows. More than four are the largest four, and what is not an opening is
/// refused.
#[test]
fn an_opening_follows_its_door() {
    let openings = room_openings();
    let samples = opening_samples(&ROOMS, &openings);
    let Some(mut rig) = Rig::with_normals(samples.clone(), settings(&[])) else {
        return;
    };
    let leaves = [volume(0.0, 0.0, 2.0, 1.0), volume(16.0, 16.0, 4.0, 2.0)];
    place_leaves(&rig.lighting, &leaves);
    let extra = |i: usize| -> Corners {
        let x = 17.0 + (i % 5) as f64 * 3.0;
        let z = 17.0 + (i / 5) as f64 * 3.0;
        ([x, 0.0, z], [x + 2.0, 3.0, z + 2.0])
    };
    let corners = |i: usize| ROOMS.get(i).copied().unwrap_or_else(|| extra(i - 4));
    let volumes: Vec<ProbeVolume> = (0..16)
        .map(|i| room_volume(corners(i).0, corners(i).1, 5.0 + i as f32))
        .collect();
    let place = |rig: &Rig, i: usize| {
        let desc = room_desc(corners(i), 1);
        rig.lighting.set_probe_room(i as u64, desc).unwrap();
        let v = Some(volumes[i].clone());
        rig.lighting.set_probe_room_key(i as u64, 0, v).unwrap();
    };
    let check_rooms = |rig: &mut Rig, rooms: &[usize], of: &[Vec<ProbeOpening>], what: &str| {
        let results = rig.render(1);
        let rooms: Vec<PagedRoom> = rooms
            .iter()
            .map(|i| {
                let mut room = paged_room(*i as u64, corners(*i), &volumes[*i]);
                room.openings = of.get(*i).map_or(&[], Vec::as_slice);
                room
            })
            .collect();
        let want = PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap();
        check_at(&samples, &results, &want, what);
    };
    for (i, openings) in openings.iter().enumerate() {
        place(&rig, i);
        rig.lighting
            .set_probe_room_openings(i as u64, openings)
            .unwrap();
    }
    let all = [0, 1, 2, 3];
    check_rooms(&mut rig, &all, &openings, "open");
    let packed = rig.lighting.probe_page_stats();
    let mut now = openings.clone();
    for open in [0.6, 0.0, 0.3, 1.0] {
        now[0][0].open = open;
        rig.lighting.set_probe_room_openings(0, &now[0]).unwrap();
        check_rooms(&mut rig, &all, &now, "a door that moves");
    }
    // No page moved for it.
    assert_eq!(rig.lighting.probe_page_stats(), packed);

    // The room behind the door goes: the leaf cell's probes are read through it, until it is back.
    rig.lighting.remove_probe_room(2);
    check_rooms(&mut rig, &[0, 1, 3], &now, "the other room gone");
    place(&rig, 2);
    now[2].clear();
    check_rooms(&mut rig, &all, &now, "back, without its openings");
    now[2] = openings[2].clone();
    rig.lighting.set_probe_room_openings(2, &now[2]).unwrap();
    check_rooms(&mut rig, &all, &now, "back");

    // More rooms, until the pages pack again.
    let mut placed = all.to_vec();
    while rig.lighting.probe_page_stats().repacks == packed.repacks {
        let i = placed.len();
        assert!(i < volumes.len(), "never packed again");
        place(&rig, i);
        placed.push(i);
        check_rooms(&mut rig, &placed, &now, "more rooms");
    }

    // A fifth, larger than the fourth, takes its place; one that is not in the room's walls, none.
    let [mut small, mut large, beside] = [now[0][2], now[0][2], now[0][0]];
    small.half_extents = [0.1, 0.1];
    large.centre = pos([18.0, 1.0, 10.0]);
    now[0].push(large);
    now[0][2] = small;
    let mut given = now[0].clone();
    given.push(ProbeOpening {
        centre: pos([20.0, 9.0, 7.0]),
        half_extents: [3.0, 3.0],
        ..beside
    });
    rig.lighting.set_probe_room_openings(0, &given).unwrap();
    now[0].remove(2);
    check_rooms(&mut rig, &placed, &now, "the largest four");

    let good = now[0][0];
    let nan = f32::NAN;
    for bad in [
        ProbeOpening {
            normal: Vec3::ZERO,
            ..good
        },
        ProbeOpening {
            normal: Vec3::new(nan, 0.0, 0.0),
            ..good
        },
        ProbeOpening {
            half_extents: [0.0, 1.0],
            ..good
        },
        ProbeOpening {
            half_extents: [1.0, nan],
            ..good
        },
        ProbeOpening { open: nan, ..good },
        ProbeOpening {
            centre: pos([f64::NAN, 0.0, 0.0]),
            ..good
        },
    ] {
        assert!(rig.lighting.set_probe_room_openings(0, &[bad]).is_err());
    }
    assert!(rig.lighting.set_probe_room_openings(99, &[good]).is_err());
    // What was refused changed nothing.
    check_rooms(&mut rig, &placed, &now, "refused");
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

/// LGT-67: rooms are added and removed, outgrow the room for their lists, blend their keys, and the
/// largest of 17 waits for a place.
#[test]
fn rooms_come_go_and_blend() {
    let corners = |i: usize| -> Corners {
        let x = 1.0 + (i % 4) as f64 * 3.0;
        let z = 1.0 + (i / 4) as f64 * 3.0;
        // Each a little larger than the one before, the last the largest.
        ([x, 0.0, z], [x + 2.0, 3.0 + 0.01 * i as f64, z + 2.0])
    };
    let most = PROBE_ROOMS_PER_CELL as usize;
    let all: Vec<Corners> = (0..=most).map(corners).collect();
    let samples = room_samples(&all);
    let Some(mut rig) = Rig::with_normals(samples.clone(), settings(&[])) else {
        return;
    };
    let leaves = [volume(0.0, 0.0, 2.0, 1.0), volume(16.0, 16.0, 4.0, 2.0)];
    let volumes: Vec<ProbeVolume> = all
        .iter()
        .enumerate()
        .map(|(i, c)| room_volume(c.0, c.1, 3.0 + i as f32))
        .collect();
    let place = |rig: &Rig, i: usize| {
        let room = i as u64;
        rig.lighting
            .set_probe_room(room, room_desc(all[i], 1))
            .unwrap();
        rig.lighting
            .set_probe_room_key(room, 0, Some(volumes[i].clone()))
            .unwrap();
    };
    let twin_of = |rooms: &[usize]| {
        let rooms: Vec<PagedRoom> = rooms
            .iter()
            .map(|i| paged_room(*i as u64, all[*i], &volumes[*i]))
            .collect();
        PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap()
    };
    // Rooms alone wait for a cell.
    place(&rig, 0);
    let results = rig.render(1);
    assert!(results.chunks(PER_SAMPLE).all(|r| r[0][3] <= 0.0));
    let stats = rig.lighting.probe_page_stats();
    assert_eq!((stats.cells, stats.rooms, stats.pages), (0, 1, 0));
    place_leaves(&rig.lighting, &leaves);
    let results = rig.render(1);
    check_at(&samples, &results, &twin_of(&[0]), "the first room");

    // One by one until the lists outgrow their room: the pages pack again.
    let repacks = rig.lighting.probe_page_stats().repacks;
    for i in 1..most {
        place(&rig, i);
        let results = rig.render(1);
        let placed: Vec<usize> = (0..=i).collect();
        check_at(&samples, &results, &twin_of(&placed), "growing");
    }
    let stats = rig.lighting.probe_page_stats();
    assert!(stats.repacks > repacks, "{stats:?}");
    assert_eq!((stats.rooms, stats.rooms_left_out), (16, 0));

    // The 17th, the largest, has no place; when another goes it has.
    place(&rig, most);
    let results = rig.render(1);
    let every: Vec<usize> = (0..=most).collect();
    check_at(&samples, &results, &twin_of(&every), "17 rooms");
    let without_last = twin_of(&every[..most]);
    check_at(&samples, &results, &without_last, "the 17th left out");
    assert_eq!(rig.lighting.probe_page_stats().rooms_left_out, 1);
    rig.lighting.remove_probe_room(5);
    let results = rig.render(1);
    let left: Vec<usize> = every.iter().copied().filter(|i| *i != 5).collect();
    check_at(&samples, &results, &twin_of(&left), "the 17th in");
    assert_eq!(rig.lighting.probe_page_stats().rooms_left_out, 0);
    place(&rig, 5);
    rig.lighting.remove_probe_room(most as u64);
    let results = rig.render(1);
    check_at(&samples, &results, &without_last, "placed again");

    // Placed again elsewhere with another volume, without going first.
    let moved: Corners = ([1.5, 0.0, 12.5], [6.0, 3.5, 15.0]);
    let other = room_volume(moved.0, moved.1, 40.0);
    rig.lighting.set_probe_room(3, room_desc(moved, 1)).unwrap();
    rig.lighting
        .set_probe_room_key(3, 0, Some(other.clone()))
        .unwrap();
    let results = rig.render(1);
    let mut rooms: Vec<PagedRoom> = (0..most)
        .map(|i| paged_room(i as u64, all[i], &volumes[i]))
        .collect();
    rooms[3] = paged_room(3, moved, &other);
    let want = PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap();
    check_at(&samples, &results, &want, "room 3 elsewhere");

    // Two keys of a room, the sun halfway between them.
    for i in 1..most {
        rig.lighting.remove_probe_room(i as u64);
    }
    let two = room_desc(all[0], 2);
    let mid = (two.keys[0] + two.keys[1]).normalize_or_zero();
    let pair = euc_lighting::time_keys::key_blend(&two.keys, &[true, true], mid).unwrap();
    rig.lighting.set_key_sun(Some(mid));
    rig.lighting.set_probe_room(0, two).unwrap();
    let keys = [&volumes[0], &room_volume(all[0].0, all[0].1, 9.0)].map(Clone::clone);
    for (k, v) in keys.iter().enumerate() {
        rig.lighting
            .set_probe_room_key(0, k, Some(v.clone()))
            .unwrap();
    }
    let results = rig.render(2);
    let mut blend = keys[0].clone();
    let (a, b) = (keys[0].gpu_coefficients(), keys[1].gpu_coefficients());
    let e = blend_probe_entries(&a, &b, pair.weight);
    for (i, p) in blend.probes.iter_mut().enumerate() {
        for (k, c) in p.coeffs.iter_mut().enumerate() {
            *c = [e[i * 9 + k][0], e[i * 9 + k][1], e[i * 9 + k][2]];
        }
        blend.shadow[i][0] = e[i * 9 + 1][3];
    }
    let room = [paged_room(0, all[0], &blend)];
    let want = PagedProbes::build_with_rooms(&leaf_cells(&leaves), &room, true).unwrap();
    check_at(&samples, &results, &want, "two keys");
    assert!(rig.lighting.probe_page_stats().blends > 0);

    // A room without an inside, or a key it does not have, is refused.
    let mut flat = room_desc(all[0], 1);
    flat.bounds_max.0.y = 0.0;
    assert!(rig.lighting.set_probe_room(3, flat).is_err());
    assert!(rig.lighting.set_probe_room_key(0, 2, None).is_err());
    assert!(rig.lighting.set_probe_room_key(99, 0, None).is_err());
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

#[test]
fn cells_come_go_and_blend_their_keys() {
    let Some(mut rig) = Rig::new(samples(), settings(&[])) else {
        return;
    };
    let a = [volume(0.0, 0.0, 4.0, 1.0), volume(0.0, 0.0, 4.0, 3.0)];
    let mut b1 = volume(16.0, 0.0, 2.0, 2.0);
    b1.shadow = b1
        .shadow
        .iter()
        .map(|s| [1.0 - s[0], 0.0, 0.0, 0.0])
        .collect();
    let b = [volume(16.0, 0.0, 2.0, 0.5), b1];
    let (ka, kb) = (cell_key(0.0, 0.0), cell_key(16.0, 0.0));
    let d = desc(0.0, 0.0, 2);
    let keys = d.keys.clone();
    rig.lighting.set_probe_cell(ka, d).unwrap();
    rig.lighting.set_probe_cell(kb, desc(16.0, 0.0, 2)).unwrap();
    let twin_of = |va: Option<&ProbeVolume>, vb: Option<&ProbeVolume>| {
        let mut cells = Vec::new();
        if let Some(v) = va {
            cells.push(PagedCell {
                footprint_min: at(0.0, 0.0, 0.0),
                footprint_max: at(16.0, 0.0, 16.0),
                volume: v,
                lights: [PROBE_CHANNEL_SUN, 0, 0, 0],
            });
        }
        if let Some(v) = vb {
            cells.push(PagedCell {
                footprint_min: at(16.0, 0.0, 0.0),
                footprint_max: at(32.0, 0.0, 16.0),
                volume: v,
                lights: [PROBE_CHANNEL_SUN, 0, 0, 0],
            });
        }
        PagedProbes::build(&cells, true).unwrap()
    };
    // Nothing loaded: no pages, the probes read nothing.
    let results = rig.render(1);
    assert!(results.chunks(PER_SAMPLE).all(|r| r[0][3] <= 0.0));
    assert_eq!(rig.lighting.probe_page_stats().pages, 0);

    // Key 1 of a and key 0 of b loaded: each page reads its one loaded key, whatever the sun.
    rig.lighting.set_key_sun(Some(keys[0]));
    rig.lighting
        .set_probe_cell_key(ka, 1, Some(a[1].clone()))
        .unwrap();
    rig.lighting
        .set_probe_cell_key(kb, 0, Some(b[0].clone()))
        .unwrap();
    let results = rig.render(1);
    check(&results, &twin_of(Some(&a[1]), Some(&b[0])), "one key each");

    // Both keys loaded and the sun halfway between them: the pages blend, as the twin does.
    rig.lighting
        .set_probe_cell_key(ka, 0, Some(a[0].clone()))
        .unwrap();
    rig.lighting
        .set_probe_cell_key(kb, 1, Some(b[1].clone()))
        .unwrap();
    let mid = (keys[0] + keys[1]).normalize_or_zero();
    rig.lighting.set_key_sun(Some(mid));
    let results = rig.render(2);
    let pair = euc_lighting::time_keys::key_blend(&keys, &[true, true], mid).unwrap();
    assert!(pair.weight > 0.3 && pair.weight < 0.7, "{pair:?}");
    let blended = |v: &[ProbeVolume; 2]| {
        let mut out = v[0].clone();
        let e = blend_probe_entries(
            &v[0].gpu_coefficients(),
            &v[1].gpu_coefficients(),
            pair.weight,
        );
        for (i, p) in out.probes.iter_mut().enumerate() {
            for k in 0..9 {
                let c = e[i * 9 + k];
                p.coeffs[k] = [c[0], c[1], c[2]];
            }
            if !out.shadow.is_empty() {
                out.shadow[i][0] = e[i * 9 + 1][3];
            }
        }
        out
    };
    let (ba, bb) = (blended(&a), blended(&b));
    check(&results, &twin_of(Some(&ba), Some(&bb)), "blended");
    let stats = rig.lighting.probe_page_stats();
    assert_eq!(stats.resident_keys, 2);
    assert!(stats.blends >= 2, "{stats:?}");

    // Blending off: the nearest key alone.
    rig.lighting
        .set_settings(settings(&[(TIME_KEY_BLEND, SettingValue::Bool(false))]));
    let results = rig.render(1);
    let near = pair.nearest().first;
    check(
        &results,
        &twin_of(Some(&a[near]), Some(&b[near])),
        "nearest",
    );
    assert_eq!(rig.lighting.probe_page_stats().resident_keys, 0);
    rig.lighting.set_settings(settings(&[]));

    // Cell a goes: its ground reads nothing, b is unchanged.
    rig.lighting.remove_probe_cell(ka);
    let results = rig.render(2);
    check(&results, &twin_of(None, Some(&bb)), "a removed");
    // And comes back with one key, in the freed room.
    rig.lighting.set_probe_cell(ka, desc(0.0, 0.0, 2)).unwrap();
    rig.lighting
        .set_probe_cell_key(ka, 0, Some(a[0].clone()))
        .unwrap();
    let results = rig.render(1);
    check(&results, &twin_of(Some(&a[0]), Some(&bb)), "a back");

    // Many more cells than the table had room for: every page is packed again, and reads the
    // same.
    let far: Vec<(f64, f64)> = (0..12)
        .map(|i| (16.0 * (i % 4) as f64, 32.0 + 16.0 * (i / 4) as f64))
        .collect();
    for (x, z) in &far {
        rig.lighting
            .set_probe_cell(cell_key(*x, *z), desc(*x, *z, 1))
            .unwrap();
        rig.lighting
            .set_probe_cell_key(cell_key(*x, *z), 0, Some(volume(*x, *z, 8.0, 0.1)))
            .unwrap();
    }
    let before = rig.lighting.probe_page_stats().repacks;
    let results = rig.render(1);
    check(&results, &twin_of(Some(&a[0]), Some(&bb)), "after growth");
    let stats = rig.lighting.probe_page_stats();
    assert_eq!(stats.pages, 14);
    assert!(stats.repacks > before || stats.capacity_entries >= stats.used_entries);

    // Every cell gone: the flat volume is back.
    for (x, z) in &far {
        rig.lighting.remove_probe_cell(cell_key(*x, *z));
    }
    rig.lighting.remove_probe_cell(ka);
    rig.lighting.remove_probe_cell(kb);
    let flat = volume(0.0, 0.0, 4.0, 1.5);
    rig.lighting.set_probes(Some(flat.clone()));
    let results = rig.render(1);
    let view = euc_renderer::ForwardViewLight {
        probes: Some(euc_renderer::ForwardProbeGrid {
            origin: flat.origin.relative_to(WorldPos::ORIGIN),
            spacing_m: flat.spacing_m,
            dims: flat.dims,
            paged: false,
        }),
        ..Default::default()
    };
    for (i, p) in samples().into_iter().enumerate() {
        let want = twin::probe_sh(&view, &flat.gpu_coefficients(), p);
        let got = results[i * PER_SAMPLE];
        match want {
            Some(w) => assert!((got[0] - w[0][0]).abs() < 1e-4, "{p:?}"),
            None => assert!(got[3] <= 0.0, "{p:?}"),
        }
    }
    assert_eq!(rig.lighting.probe_page_stats().pages, 0);
    assert_eq!(rig.r.device().take_validation_errors().len(), 0);
}

#[test]
fn a_key_must_match_its_cell() {
    let lighting = LightingFeature::new().handle();
    let k = cell_key(0.0, 0.0);
    lighting.set_probe_cell(k, desc(0.0, 0.0, 2)).unwrap();
    lighting
        .set_probe_cell_key(k, 0, Some(volume(0.0, 0.0, 4.0, 1.0)))
        .unwrap();
    // Another grid, or a key the cell does not have, is refused.
    assert!(lighting
        .set_probe_cell_key(k, 1, Some(volume(0.0, 0.0, 2.0, 1.0)))
        .is_err());
    assert!(lighting.set_probe_cell_key(k, 2, None).is_err());
    assert!(lighting.set_probe_cell_key(7, 0, None).is_err());
    // A footprint that is not a square is refused.
    let mut bad = desc(0.0, 0.0, 1);
    bad.footprint_max = at(16.0, 0.0, 8.0);
    assert!(lighting.set_probe_cell(9, bad).is_err());
    assert_eq!(lighting.probe_cell_keys(k), Some(vec![true, false]));
    lighting.set_probe_cell_key(k, 0, None).unwrap();
    assert_eq!(lighting.probe_cell_keys(k), Some(vec![false, false]));
}

/// The numbers behind LGT-37's storage decision, printed for its Built paragraph: the memory of
/// paged cells against one volume over their union at the finest spacing, and the resolve's
/// GPU time reading one volume flat against the same volume as a page (on lavapipe, a software
/// rasteriser on a shared CPU: a comparison, not a budget figure).
#[test]
#[ignore = "a measurement"]
fn measure_probe_pages() {
    let _alone = euc_verify_harness::bench::exclusive();
    // A 5 × 5 block of 128 m cells, 32 m of content height: the middle nine with geometry at
    // 2 m (LGT-22's budget, 32,768 probes), the rest at 8 m.
    let (side, height) = (128.0f64, 32.0f64);
    let mut volumes = Vec::new();
    for z in 0..5 {
        for x in 0..5 {
            let inner = (1..4).contains(&x) && (1..4).contains(&z);
            let s = if inner { 2.0f32 } else { 8.0 };
            let n = (side / f64::from(s)) as u32;
            let ny = ((height + f64::from(s)) / f64::from(s)).ceil() as u32;
            let (x0, z0) = (side * f64::from(x), side * f64::from(z));
            let half = f64::from(s) * 0.5;
            volumes.push((
                x0,
                z0,
                ProbeVolume::new(at(x0 + half, half, z0 + half), s, [n, ny.min(8), n]),
            ));
        }
    }
    let cells: Vec<PagedCell> = volumes
        .iter()
        .map(|(x0, z0, v)| PagedCell {
            footprint_min: at(*x0, 0.0, *z0),
            footprint_max: at(x0 + side, 0.0, z0 + side),
            volume: v,
            lights: [0; 4],
        })
        .collect();
    let paged = PagedProbes::build(&cells, true).unwrap();
    let paged_mb = paged.entries.len() as f64 * 16.0 / 1e6;
    let union_probes = (5.0 * side / 2.0) * (5.0 * side / 2.0) * ((height + 2.0) / 2.0).ceil();
    let union_mb = union_probes * 144.0 / 1e6;
    println!(
        "measure: 25 cells of 128 m (9 at 2 m, 16 at 8 m): paged {paged_mb:.1} MB \
         ({} entries); one volume over their union at 2 m {union_mb:.1} MB",
        paged.entries.len()
    );

    // The resolve over a 256² view of a lit ground, the probes flat and then paged.
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // `rooms` boxes of 3 m and more over the cell, all apart from the view's ground but in the list,
    // or with `around` about it; with `doors`, four a room, so wide that all of it is behind them.
    // `lamps` point lamps that cast shadows hang over the ground, the first three in the page's
    // channels, and `maps` of them have shadow maps (LGT-73).
    let resolve_ms = |(paged, rooms, around, doors): (bool, u32, bool, bool),
                      (lamps, maps): (u32, u32)|
     -> f64 {
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.set_settings(LightingSettings {
            max_local_lights: maps,
            ..settings(&[])
        });
        for i in 0..lamps {
            let p = at(
                5.0 + 2.0 * f64::from(i % 4),
                2.5,
                6.0 + 4.0 * f64::from(i / 4),
            );
            let lamp = LightDesc::point(p, 100.0, 12.0).with_shadows(true);
            let lamp = lamp.with_place(LightPlace::Outside);
            lighting.set_light(100 + u64::from(i), lamp);
        }
        let scene = r.scene_mut();
        let mesh = scene
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let geometry = scene.meshes_mut().single(mesh).unwrap();
        let material = scene.add_material(MaterialParams::default());
        let mut ground = InstanceDesc::new(geometry, at(8.0, -0.5, 8.0));
        ground.scale = Vec3::new(64.0, 1.0, 64.0);
        ground.material = material;
        scene.spawn(ground).unwrap();
        let mut v = volume(0.0, 0.0, 2.0, 1.0);
        v.shadow_points = lamps.min(3);
        if paged {
            let mut cell = desc(0.0, 0.0, 1);
            cell.points = (0..lamps.min(3))
                .map(|i| euc_lighting::LightKey::User(100 + u64::from(i)))
                .collect();
            lighting.set_probe_cell(1, cell).unwrap();
            lighting.set_probe_cell_key(1, 0, Some(v)).unwrap();
            for i in 0..rooms {
                let x = f64::from(i % 4) * 4.0;
                let z = f64::from(i / 4) * 4.0;
                let y = if around { -1.0 } else { 0.5 };
                let corners = ([x, y, z], [x + 3.0, y + 3.0, z + 3.0]);
                let room = u64::from(i);
                lighting
                    .set_probe_room(room, room_desc(corners, 1))
                    .unwrap();
                let v = room_volume(corners.0, corners.1, 1.0);
                lighting.set_probe_room_key(room, 0, Some(v)).unwrap();
                if doors {
                    let (mx, mz) = (x + 1.5, z + 1.5);
                    let doors = [
                        ([x, 0.5, mz], [1.0, 0.0, 0.0]),
                        ([x + 3.0, 0.5, mz], [1.0, 0.0, 0.0]),
                        ([mx, 0.5, z], [0.0, 0.0, 1.0]),
                        ([mx, 0.5, z + 3.0], [0.0, 0.0, 1.0]),
                    ]
                    .map(|(c, n)| opening(c, n, [1.5, 1.5], None));
                    lighting.set_probe_room_openings(room, &doors).unwrap();
                }
            }
        } else {
            lighting.set_probes(Some(v));
        }
        let view = View::perspective(ViewId(0), at(8.0, 3.0, 20.0), 1.0, 256, 256)
            .looking_at(at(8.0, 0.0, 8.0));
        let mut samples = Vec::new();
        for frame in 0..24 {
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
            r.device().wait_idle().expect("idle");
            if frame >= 4 {
                let t: f64 = lighting
                    .pass_timings(r.device())
                    .iter()
                    .filter(|(n, _)| n.ends_with("lighting.resolve"))
                    .map(|(_, ms)| ms)
                    .sum();
                samples.push(t);
            }
        }
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    let runs = [
        ("flat", (false, 0, false, false), (0, 4)),
        ("paged", (true, 0, false, false), (0, 4)),
        ("1 room apart", (true, 1, false, false), (0, 4)),
        ("4 rooms apart", (true, 4, false, false), (0, 4)),
        ("16 rooms apart", (true, 16, false, false), (0, 4)),
        ("16 with 4 doors each", (true, 16, false, true), (0, 4)),
        ("the ground in 16 rooms", (true, 16, true, false), (0, 4)),
        (
            "the ground in 16 rooms, behind doors",
            (true, 16, true, true),
            (0, 4),
        ),
        ("paged, 4 lamps with maps", (true, 0, false, false), (4, 4)),
        ("paged, 8 lamps without", (true, 0, false, false), (8, 0)),
        (
            "16 rooms behind doors, 8 lamps without maps",
            (true, 16, true, true),
            (8, 0),
        ),
    ];
    let mut times = runs.map(|_| Vec::new());
    for _ in 0..5 {
        for (t, (_, probes, lamps)) in times.iter_mut().zip(runs) {
            t.push(resolve_ms(probes, lamps));
        }
    }
    println!("measure: lighting.resolve, 256² view, medians of 5 runs of 20 frames, in ms:");
    for ((what, ..), mut t) in runs.into_iter().zip(times) {
        t.sort_by(f64::total_cmp);
        println!("measure: {what}: {:.3} ({:.3} to {:.3})", t[2], t[0], t[4]);
    }
}

/// Runs the resolve's rule for a lamp (`static_visibility`) over the paged `probes` for each sample
/// and light: its slot is its place in `lights`, and `slots` says which have a shadow map.
fn resolve_visibility(
    device: &Device,
    probes: &PagedProbes,
    lights: &[LightDesc],
    slots: &[u32],
    samples: &[(Vec3, Vec3)],
) -> Vec<f32> {
    use euc_lighting::shaders::{AMBIENT_WGSL, COMMON_WGSL, SHADOW_LOOKUP_WGSL, VOLUME_WGSL};
    let globals: String = VOLUME_WGSL
        .lines()
        .filter(|l| l.starts_with("@group") && !l.contains("write>"))
        .map(|l| format!("{l}\n"))
        .collect();
    let source = format!(
        "{VIEW_WGSL}{COMMON_WGSL}{AMBIENT_WGSL}{SHADOW_LOOKUP_WGSL}{globals}
@group(3) @binding(0) var<storage, read> samples: array<vec4<f32>>;
@group(3) @binding(1) var<storage, read_write> results: array<f32>;
@compute @workgroup_size(1)
fn lamps(@builtin(global_invocation_id) id: vec3<u32>) {{
    let p = samples[id.x * 2u].xyz;
    probe_normal = samples[id.x * 2u + 1u].xyz;
    let held = static_lights_at(p);
    let mask = probe_shadow(p, held);
    let places = places_at(p);
    let count = arrayLength(&lights);
    for (var slot = 0u; slot < count; slot = slot + 1u) {{
        results[id.x * count + slot] = static_visibility(slot, lights[slot], places, held, mask);
    }}
}}
"
    );
    let binding = |name: &str| -> (u32, u32) {
        let line = globals.lines().find(|l| l.contains(&format!(" {name}:")));
        let line = line.unwrap_or_else(|| panic!("{name} is not bound"));
        let number = |after: &str| {
            let at = line.find(after).unwrap() + after.len();
            line[at..at + line[at..].find(')').unwrap()]
                .parse()
                .unwrap()
        };
        (number("@group("), number("@binding("))
    };
    let buffer = |label: &str, bytes: Vec<u8>, usage: BufferUsage| {
        let usage = usage | BufferUsage::COPY_DST | BufferUsage::COPY_SRC;
        let desc = BufferDesc::new(label.to_string(), bytes.len() as u64, usage);
        device.create_buffer_init(&desc, &bytes).unwrap()
    };
    let floats =
        |v: &[[f32; 4]]| -> Vec<u8> { v.iter().flatten().flat_map(|f| f.to_le_bytes()).collect() };
    let grid = probes.grid(WorldPos::ORIGIN);
    let mut uniform = [[0.0f32; 4]; 54];
    // Local shadows, the probes, their shadows, paged.
    uniform[0][3] = f32::from_bits(16 | 4 | 32768 | 131_072);
    uniform[11] = [grid.origin.x, grid.origin.y, grid.origin.z, grid.spacing_m];
    let [x, y, z] = grid.dims;
    uniform[12] = [x, y, z, x * y * z].map(f32::from_bits);
    let packed: Vec<[f32; 4]> = lights
        .iter()
        .map(|l| GpuLight::pack(l, WorldPos::ORIGIN).unwrap())
        .flat_map(|l| [l.pos_range, l.color, l.dir_kind, l.cone])
        .collect();
    let slot_bytes = slots.iter().flat_map(|s| s.to_le_bytes()).collect();
    let input: Vec<[f32; 4]> = samples
        .iter()
        .flat_map(|(p, n)| [[p.x, p.y, p.z, 0.0], [n.x, n.y, n.z, 0.0]])
        .collect();
    let size = samples.len() * lights.len() * 4;
    let storage = BufferUsage::STORAGE;
    let output = buffer("test.lamp_results", vec![0; size], storage);
    let bound = [
        (
            binding("lighting"),
            BindingType::UniformBuffer,
            buffer("test.lighting", floats(&uniform), BufferUsage::UNIFORM),
        ),
        (
            binding("lights"),
            BindingType::STORAGE_READ,
            buffer("test.lights", floats(&packed), storage),
        ),
        (
            binding("probes"),
            BindingType::STORAGE_READ,
            buffer("test.probes", floats(&probes.entries), storage),
        ),
        (
            binding("shadow_slots"),
            BindingType::STORAGE_READ,
            buffer("test.slots", slot_bytes, storage),
        ),
        (
            (3, 0),
            BindingType::STORAGE_READ,
            buffer("test.lamp_samples", floats(&input), storage),
        ),
        ((3, 1), BindingType::STORAGE_RW, output),
    ];
    let mut layouts = Vec::new();
    let mut groups = Vec::new();
    for group in 0..4 {
        let of = bound.iter().filter(|((g, _), ..)| *g == group);
        let entries = of
            .clone()
            .map(|((_, b), kind, _)| BindGroupLayoutEntry::new(*b, ShaderStages::COMPUTE, *kind));
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc::new("test.lamps", entries.collect()))
            .unwrap();
        let desc = BindGroupDesc {
            label: "test.lamps".into(),
            layout,
            entries: of
                .map(|((_, binding), _, buffer)| BindGroupEntry {
                    binding: *binding,
                    resource: BindingResource::buffer(*buffer),
                })
                .collect(),
        };
        layouts.push(layout);
        groups.push(device.create_bind_group(&desc).unwrap());
    }
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "test.lamps".into(),
            shader: library.stage(&source, "lamps"),
            layouts,
            push_constant_bytes: 0,
        }),
        &library,
    );
    let status = device.pipeline_cache().status(pipeline);
    assert_eq!(status, PipelineStatus::Ready);
    device.submit_with("test.lamps", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("test.lamps"));
        encoder.set_pipeline(pipeline);
        for (i, group) in (0..).zip(&groups) {
            encoder.set_bind_group(i, *group);
        }
        encoder.dispatch(samples.len() as u32, 1, 1);
        encoder.end_compute_pass();
    });
    let bytes = device.read_buffer(output, 0, size as u64).unwrap();
    let words = bytes.as_chunks::<4>().0.iter();
    words.map(|b| f32::from_le_bytes(*b)).collect()
}

/// LGT-73: what stops a lamp that has no shadow map: its channel in the page, else the walls of its
/// place, blended at a door as the light is. The resolve does as its twin.
#[test]
fn lamps_without_a_map_match_their_twin() {
    let openings = room_openings();
    let mut samples = room_samples(&ROOMS);
    samples.extend(opening_samples(&ROOMS, &openings));
    let mid = |i: usize| {
        let (lo, hi) = ROOMS[i];
        pos([0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a])))
    };
    let lamp = |at: WorldPos, place| {
        LightDesc::point(at, 800.0, 40.0)
            .with_shadows(true)
            .with_place(place)
    };
    // In the first room's page and in its neighbour's; in no page; not listed; outside; with a map;
    // one whose maps leave casters out; too far away; one that casts none.
    let mut short = lamp(at(0.0, 0.0, 0.0), LightPlace::Outside);
    short.range_m = 0.5;
    let lights = [
        lamp(mid(0), LightPlace::Room(0)),
        lamp(mid(2), LightPlace::Room(2)),
        lamp(mid(0), LightPlace::Unknown),
        lamp(at(8.0, 3.0, 2.0), LightPlace::Outside),
        lamp(mid(0), LightPlace::Room(0)),
        lamp(mid(0), LightPlace::Room(0)),
        short,
        lamp(mid(2), LightPlace::Room(2)).with_shadows(false),
        lamp(mid(1), LightPlace::Unknown),
    ];
    let slots = [0, 0, 0, 0, 1, 0, 0, 0, 0];
    let bare = |slot: u32| (slot + 1) | PROBE_CHANNEL_UNMAPPED;
    let leaves = [volume(0.0, 0.0, 2.0, 1.0), volume(16.0, 16.0, 4.0, 2.0)];
    let volumes: Vec<ProbeVolume> = (0..4u8)
        .map(|i| {
            let mut v = room_volume(ROOMS[i as usize].0, ROOMS[i as usize].1, 5.0 + f32::from(i));
            for (k, s) in v.shadow.iter_mut().enumerate() {
                *s = [0, 1, 2, 3].map(|c| ((k * (c + 3) + i as usize) % 8) as f32 / 8.0);
            }
            v
        })
        .collect();
    let rooms: Vec<PagedRoom> = (0..4)
        .map(|i| {
            let mut room = paged_room(i as u64, ROOMS[i], &volumes[i]);
            room.openings = &openings[i];
            room.lights = match i {
                0 => [PROBE_CHANNEL_SUN, bare(0), bare(4), 5 + 1],
                1 => [bare(8), 0, 0, 0],
                2 => [PROBE_CHANNEL_SUN, bare(0), bare(6), 0],
                _ => [0; 4],
            };
            room
        })
        .collect();
    let probes = PagedProbes::build_with_rooms(&leaf_cells(&leaves), &rooms, true).unwrap();
    let place = |l: &LightDesc| GpuLight::pack(l, WorldPos::ORIGIN).unwrap().dir_kind[0] as u32;
    let twin_of = |(p, n): (Vec3, Vec3), slot: usize| {
        let light = PlacedLight {
            slot: slot as u32,
            place: place(&lights[slot]),
            mapped: slots[slot] != 0,
        };
        probes.local_visibility(at(p.x.into(), p.y.into(), p.z.into()), n, light)
    };
    // Its room's own light and its neighbour's, by the walls alone.
    let inside = |i: usize| {
        let c = mid(i).relative_to(WorldPos::ORIGIN);
        (c + Vec3::new(0.0, 0.0, 1.9), Vec3::ZERO)
    };
    assert_eq!(twin_of(inside(2), 1), 1.0);
    assert_eq!(twin_of(inside(3), 1), 0.0);
    assert_eq!(twin_of(inside(3), 3), 0.0);
    assert_eq!((twin_of(inside(3), 2), twin_of(inside(3), 7)), (1.0, 1.0));
    assert_eq!(twin_of(inside(0), 4), 1.0);

    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let got = resolve_visibility(&device, &probes, &lights, &slots, &samples);
    let (mut part, mut none) = (0, 0);
    for (i, sample) in samples.iter().enumerate() {
        for slot in 0..lights.len() {
            // One that does not reach the point adds no light, whatever is said of it.
            if slot == 6 {
                continue;
            }
            let (got, want) = (got[i * lights.len() + slot], twin_of(*sample, slot));
            assert!(
                (got - want).abs() < 1e-3,
                "{sample:?}, light {slot}: {got} for {want}"
            );
            part += usize::from(want > 0.0 && want < 1.0);
            none += usize::from(want == 0.0);
        }
    }
    assert!(part > 500 && none > 500, "{part} in part, {none} dark");
}

/// LGT-73: a lamp in a room that its leaf cell's full list left out lights its floor without a map, and
/// still does when another room has gone and the room is in the list.
#[test]
fn a_lamp_lights_a_room_that_has_no_place() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let feature = LightingFeature::new();
    let lighting = feature.handle();
    r.add_feature(Box::new(feature)).unwrap();
    lighting.set_settings(LightingSettings {
        max_local_lights: 0,
        ..settings(&[])
    });
    let scene = r.scene_mut();
    let mesh = MeshData::cube(0.5);
    let mesh = scene.meshes_mut().upload(&device, &mesh).unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let mut ground = InstanceDesc::new(geometry, at(8.0, -0.5, 8.0));
    ground.scale = Vec3::new(64.0, 1.0, 64.0);
    ground.material = scene.add_material(MaterialParams::default());
    scene.spawn(ground).unwrap();
    lighting.set_probe_cell(1, desc(0.0, 0.0, 1)).unwrap();
    let leaf = volume(0.0, 0.0, 2.0, 0.0);
    lighting.set_probe_cell_key(1, 0, Some(leaf)).unwrap();
    let last = PROBE_ROOMS_PER_CELL as usize;
    for i in 0..=last {
        let (x, z) = ((i % 4) as f64 * 3.0, (i / 4) as f64 * 3.0);
        let high = 3.0 + 0.01 * i as f64;
        let corners = ([x, 0.0, z], [x + 2.0, high, z + 2.0]);
        let room = i as u64;
        lighting
            .set_probe_room(room, room_desc(corners, 1))
            .unwrap();
        let v = room_volume(corners.0, corners.1, 0.0);
        lighting.set_probe_room_key(room, 0, Some(v)).unwrap();
    }
    // The floor of the last room, by the lamp in it, that is said to hang at `place`.
    let mut floor = |place: LightPlace| {
        let lamp = LightDesc::point(at(1.0, 2.0, 13.0), 800.0, 12.0).with_shadows(true);
        lighting.set_light(7, lamp.with_place(place));
        let view = View::perspective(ViewId(0), at(1.0, 2.5, 13.01), 0.2, 16, 16)
            .looking_at(at(1.0, 0.0, 13.0));
        lighting.request_capture(&[euc_lighting::LIT_HDR]);
        for _ in 0..3 {
            r.render(&FrameInput {
                views: std::slice::from_ref(&view),
                time: 0.0,
            })
            .expect("frame");
        }
        let texels = lighting.read_capture(r.device(), view.id, euc_lighting::LIT_HDR);
        let texels = texels.expect("capture").to_f32().expect("texels");
        texels.iter().map(|t| t[1]).sum::<f32>() / texels.len() as f32
    };
    let room = LightPlace::Room(last as u64);
    let elsewhere = LightPlace::Room(0);
    for left_out in [1, 0] {
        let (free, own) = (floor(LightPlace::Unknown), floor(room));
        assert_eq!(lighting.probe_page_stats().rooms_left_out, left_out);
        assert!((own / free - 1.0).abs() < 0.01, "{own} for {free}");
        // The lamp is what lights it: another room's does not.
        assert!(floor(elsewhere) < 0.5 * own);
        lighting.remove_probe_room(5);
    }
}
