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
    LightDesc, LightingFeature, LightingHandle, LightingSettings, PagedCell, PagedProbes,
    ProbeCellDesc, ProbeVolume,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::deferred::create_pipeline;
use euc_renderer::forward_light::{twin, PROBE_CHANNEL_SUN};
use euc_renderer::graph::RenderGraph;
use euc_renderer::shaders::{FORWARD_LIGHT_WGSL, VIEW_WGSL};
use euc_renderer::{
    forward_light_layout_entries, BuildContext, ForwardLightReads, FrameInput, InsertionPoint,
    InstanceDesc, MaterialParams, MeshData, PassKind, PrepareContext, RenderError, RenderFeature,
    Renderer, RendererDesc, View, ViewId, FLAG_CAST_SHADOW,
};
use euc_rhi::{
    BindGroupDesc, BindGroupLayout, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource,
    BindingType, Buffer, BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device,
    PipelineDesc, PipelineHandle, ShaderStages,
};
use std::sync::{Arc, Mutex};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// Results a sample: the nine coefficients, then (sun visibility, 0, 0, 0).
const PER_SAMPLE: usize = 10;

const READER_WGSL: &str = r#"
@group(1) @binding(0) var<storage, read> samples: array<vec4<f32>>;
@group(1) @binding(1) var<storage, read_write> results: array<vec4<f32>>;

@compute @workgroup_size(1)
fn read_pages(@builtin(global_invocation_id) gid: vec3<u32>) {
    let p = samples[gid.x].xyz;
    let sh = fwd_probe_sh(p);
    for (var k = 0u; k < 9u; k = k + 1u) {
        results[gid.x * 10u + k] = sh[k];
    }
    results[gid.x * 10u + 9u] = vec4<f32>(fwd_probe_sun(p), 0.0, 0.0, 0.0);
}
"#;

/// A test feature that runs the forward probe reads at given points, relative to the world
/// origin (the scene origin stays there in these tests).
struct Reader {
    samples: Vec<Vec3>,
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
            .flat_map(|p| [p.x, p.y, p.z, 0.0])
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
    let view = euc_renderer::ForwardViewLight {
        probes: Some(twin_cells.grid(WorldPos::ORIGIN)),
        probe_sun_shadow: true,
        ..Default::default()
    };
    let mut covered = 0;
    for (i, p) in samples().into_iter().enumerate() {
        let got = &results[i * PER_SAMPLE..(i + 1) * PER_SAMPLE];
        let want = twin::probe_sh(&view, &twin_cells.entries, p);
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
        let vis = twin::probe_sun(&view, &twin_cells.entries, p);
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
    let resolve_ms = |paged: bool| -> f64 {
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        r.add_feature(Box::new(feature)).unwrap();
        lighting.set_settings(settings(&[]));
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
        let v = volume(0.0, 0.0, 2.0, 1.0);
        if paged {
            lighting.set_probe_cell(1, desc(0.0, 0.0, 1)).unwrap();
            lighting.set_probe_cell_key(1, 0, Some(v)).unwrap();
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
    let (flat, paged_ms) = (resolve_ms(false), resolve_ms(true));
    println!(
        "measure: lighting.resolve, 256² view, median of 20 frames: flat {flat:.3} ms, paged \
         {paged_ms:.3} ms"
    );
}
