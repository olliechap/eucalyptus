//! LGT-27: a generated world's reflection captures, cooked into cell payloads and streamed back.
//! Six 16 m leaf cells in a row (ground tiles and a post in each), each with a capture whose box
//! covers its cell and reaches a little into its neighbours, are baked at three times of day by
//! the cell bake (LGT-22, a scene a capture) through a scratch cache, written by
//! `baked_cell_payloads` into a `ManifestBuilder` world, and streamed through a real
//! `WorldPartition` and `ScriptedIo` into lighting: captures come and go with their cells, no
//! more than `r.gi.capture_slots` are placed (the nearest the view), and a relit capture reads
//! only the sun terms of the keys the sun's pair names. Placement needs no device; the test of
//! the sun's keys renders frames (lavapipe in CI) and returns early without one.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_ecs::{World, WorldDesc};
use euc_lighting::captures::{sun_key_shares, CaptureBox, CaptureDesc};
use euc_lighting::streamed_captures::assemble_capture;
use euc_lighting::{
    CaptureId, LightDesc, LightingFeature, LightingHandle, ReflectionCapture, StreamedCaptures,
    REFLECTION_CAPTURES_NAME, REFLECTION_CAPTURE_NAME,
};
use euc_lighting_bake::{
    baked_cell_payloads, capture_part_asset, static_capture, BakeContent, BakeMaterial, BakeSun,
    CellBake, CellBakeSettings, CellBaker, CellPayload, StaticLighting, TimeKey,
    STATIC_LIGHTING_KIND,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
use euc_world::{
    payload_kind_hash, CellId, CellState, GridDesc, PartitionRole, PayloadRecord, PlannerConfig,
    PlannerSource, ScriptedIo, SourcePriority, StaticMesh, StaticMeshes, StreamConfig,
    WorldManifest, WorldPartition, STATIC_MESHES_KIND,
};
use euc_world_cook::ManifestBuilder;
use euc_world_render::{streamed_capture_id, WorldCaptures};

const GROUND: AssetId = AssetId(0x6_0001);
const POST: AssetId = AssetId(0x6_0002);
const WORLD: AssetId = AssetId(0xe0c4_1158);
const FIRST: u32 = 8;
const CELLS: u32 = 6;

fn grid() -> GridDesc {
    GridDesc::new(16.0, 3, 5, 64.0).unwrap()
}

fn leaf(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

fn corner(cell: CellId) -> WorldPos {
    let b = cell.bounds(&grid());
    WorldPos(DVec3::new(b.min.0.x, 0.0, b.min.0.z))
}

#[derive(Default)]
struct Content {
    payloads: BTreeMap<AssetId, Vec<u8>>,
    meshes: BTreeMap<AssetId, Vec<u8>>,
}

impl BakeContent for Content {
    fn payload(&self, asset: AssetId) -> Result<Vec<u8>, String> {
        self.payloads
            .get(&asset)
            .cloned()
            .ok_or_else(|| "no payload".into())
    }
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.meshes
            .get(&mesh)
            .cloned()
            .ok_or_else(|| "no mesh".into())
    }
    fn material(&self, _material: AssetId) -> Result<BakeMaterial, String> {
        Ok(BakeMaterial::diffuse([0.5; 3]))
    }
}

fn cooked(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> Vec<u8> {
    encode_cooked_mesh(&MeshIr {
        name: "m".into(),
        normals: positions.iter().map(|_| [0.0, 1.0, 0.0]).collect(),
        positions,
        indices,
        ..MeshIr::default()
    })
    .unwrap()
}

fn placed(mesh: AssetId, position: WorldPos, scale: Vec3) -> StaticMesh {
    StaticMesh {
        mesh,
        material: AssetId::NONE,
        position,
        rotation: Quat::IDENTITY,
        scale,
        flags: 0,
    }
}

/// A cell's capture: seen from 1.5 m over its centre, its box over the cell and 2 m beyond.
fn capture_of(cell: CellId) -> CaptureDesc {
    let centre = corner(cell).offset(Vec3::new(8.0, 1.5, 8.0));
    CaptureDesc::new(
        centre,
        CaptureBox::axis_aligned(centre, Vec3::new(10.0, 1.5, 8.0)),
    )
    .with_face_size(8)
    .with_blend(1.0)
}

/// The cooked world before its bake: each cell's ground, a post and its capture.
fn world() -> (ManifestBuilder, Content) {
    let mut content = Content::default();
    let quad = vec![
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ];
    content
        .meshes
        .insert(GROUND, cooked(quad.clone(), vec![0, 1, 2, 0, 2, 3]));
    // A post: a vertical quad facing +Z.
    let post = vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    content
        .meshes
        .insert(POST, cooked(post, vec![0, 1, 2, 0, 2, 3]));
    let mut manifest = ManifestBuilder::new(grid());
    let mut next = 0x10_0000u128;
    let mut add = |m: &mut ManifestBuilder, c: &mut Content, cell, kind, bytes: Vec<u8>| {
        next += 1;
        let asset = AssetId(next);
        m.add_payload(
            cell,
            PayloadRecord {
                kind,
                layer: None,
                asset,
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        m.include_height(cell, 0.0, 3.0);
        c.payloads.insert(asset, bytes);
    };
    for x in FIRST..FIRST + CELLS {
        let cell = leaf(x);
        let meshes = vec![
            placed(GROUND, corner(cell), Vec3::new(16.0, 1.0, 16.0)),
            placed(
                POST,
                corner(cell).offset(Vec3::new(4.0 + x as f32 % 3.0, 0.0, 5.0)),
                Vec3::new(1.0, 2.5, 1.0),
            ),
        ];
        let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
        add(&mut manifest, &mut content, cell, STATIC_MESHES_KIND, bytes);
        let bytes = StaticLighting::new(Vec::new(), vec![static_capture(&capture_of(cell))])
            .encode()
            .unwrap();
        add(
            &mut manifest,
            &mut content,
            cell,
            STATIC_LIGHTING_KIND,
            bytes,
        );
    }
    (manifest, content)
}

/// Three times of day: morning, noon and evening, each named by its sun.
fn key_suns() -> [Vec3; 3] {
    [
        Vec3::new(0.9, 0.3, 0.1).normalize_or_zero(),
        Vec3::new(0.0, 1.0, 0.2).normalize_or_zero(),
        Vec3::new(-0.9, 0.3, 0.1).normalize_or_zero(),
    ]
}

fn settings() -> CellBakeSettings {
    let keys = key_suns()
        .iter()
        .enumerate()
        .map(|(k, d)| TimeKey {
            sun: Some(BakeSun {
                direction: [d.x, d.y, d.z],
                illuminance: [5.0 + k as f32; 3],
            }),
            sky_upper: [0.3, 0.4, 0.6],
            sky_lower: [0.05; 3],
        })
        .collect();
    let mut s = CellBakeSettings::new(keys);
    s.rays_per_probe = 16;
    s.margin_m = 4.0;
    s.min_spacing_m = 8.0;
    s.lightmap = None;
    s.capture_samples = 2;
    s
}

struct Cooked {
    manifest: Vec<u8>,
    payloads: BTreeMap<AssetId, Vec<u8>>,
    bakes: Vec<CellBake>,
    added: Vec<CellPayload>,
}

/// Bakes the world on `workers` workers and adds its streamed payloads to the manifest.
fn cook(workers: usize) -> Cooked {
    let (mut manifest, content) = world();
    let before = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    // A cache folder of this call's own: several tests cook at once (VER-35).
    let dir = euc_verify_harness::scratch_dir(&format!("euc-capture-stream-cache{workers}"));
    let runner = StepRunner::new(Arc::new(DerivedDataCache::open(&dir, 1 << 32).unwrap()))
        .with_workers(workers);
    let bakes = CellBaker {
        runner: &runner,
        content: &content,
    }
    .bake_world(&before, &settings())
    .unwrap();
    let mut added = Vec::new();
    for bake in &bakes {
        added.extend(baked_cell_payloads(WORLD, bake, &key_suns()).unwrap());
    }
    let mut payloads = content.payloads;
    for p in &added {
        manifest.add_payload(p.cell, p.record);
        payloads.insert(p.record.asset, p.bytes.clone());
    }
    drop(runner);
    drop(dir);
    Cooked {
        manifest: manifest.finish().unwrap(),
        payloads,
        bakes,
        added,
    }
}

#[test]
fn the_cook_is_the_same_bytes_on_any_worker_count() {
    let (one, four) = (cook(1), cook(4));
    assert_eq!(one.added, four.added);
    assert_eq!(one.manifest, four.manifest);
    let index_kind = payload_kind_hash(REFLECTION_CAPTURES_NAME);
    let part_kind = payload_kind_hash(REFLECTION_CAPTURE_NAME);
    for bake in &one.bakes {
        let of = |kind| {
            one.added
                .iter()
                .filter(|p| p.cell == bake.cell && p.record.kind == kind)
                .collect::<Vec<_>>()
        };
        let (index, parts) = (of(index_kind), of(part_kind));
        assert_eq!(index.len(), 1);
        // A base and a sun term a key.
        assert_eq!(parts.len(), 1 + 3);
        let index = StreamedCaptures::decode(&index[0].bytes).unwrap();
        assert_eq!(index.sun_keys.len(), 3);
        assert_eq!(index.captures.len(), 1);
        let c = &index.captures[0];
        assert_eq!(c.desc, capture_of(bake.cell));
        assert!(c.relit);
        // The parts put together are the bake's capture, byte for byte.
        let read = |asset: u128| {
            let p = parts
                .iter()
                .find(|p| p.record.asset == AssetId(asset))
                .unwrap();
            ReflectionCapture::from_bytes(&p.bytes).unwrap()
        };
        let keys: Vec<(Vec3, ReflectionCapture)> = (0..3)
            .map(|k| (index.sun_keys[k], read(c.key_assets[k])))
            .collect();
        let whole = assemble_capture(&read(c.base_asset), &keys).unwrap();
        assert_eq!(whole.to_bytes(), bake.captures[0].bytes);
        assert_eq!(
            AssetId(c.base_asset),
            capture_part_asset(WORLD, bake.cell, 0, None)
        );
    }
}

/// A partition and the captures streamed into a lighting handle; frames only with a renderer.
struct Rig {
    renderer: Option<Renderer>,
    lighting: LightingHandle,
    partition: WorldPartition,
    captures: WorldCaptures,
    io: ScriptedIo,
    world: World,
    tick: u64,
    cooked: Cooked,
}

impl Rig {
    fn new(latency: u32, slots: u32, device: Option<Device>) -> Rig {
        let feature = LightingFeature::new();
        let lighting = feature.handle();
        let renderer = device.map(|device| {
            let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
            renderer.add_feature(Box::new(feature)).unwrap();
            renderer
        });
        let mut s = lighting.settings();
        s.capture_slots = slots;
        s.captures_per_view = slots.min(64);
        lighting.set_settings(s);
        let cooked = cook(1);
        let mut io = ScriptedIo::new(5);
        io.set_latency(latency, 0);
        for (asset, bytes) in &cooked.payloads {
            io.insert(*asset, 0, bytes.clone());
        }
        let mut planner = PlannerConfig::default();
        planner.load_radius_m[0] = 4.0;
        planner.keep_margin = 0.0;
        planner.lookahead_s = 0.0;
        let mut partition = WorldPartition::new(
            WorldManifest::open(cooked.manifest.clone()).unwrap(),
            PartitionRole::Client,
            planner,
            StreamConfig::default(),
        );
        let captures = WorldCaptures::new();
        captures.register(&mut partition).unwrap();
        Rig {
            renderer,
            lighting,
            partition,
            captures,
            io,
            world: World::new(WorldDesc::default()),
            tick: 0,
            cooked,
        }
    }

    fn eye(x: f64) -> WorldPos {
        corner(leaf(FIRST)).offset(Vec3::new(x as f32, 1.5, 8.0))
    }

    /// `ticks` ticks with the source and the view at `x` metres along the row, and a frame each
    /// with a renderer.
    fn run(&mut self, x: f64, ticks: u32) {
        let at = Self::eye(x);
        let source = [PlannerSource::new(at, SourcePriority::Player)];
        let view = View::perspective(ViewId(0), at, 1.0, 16, 16)
            .looking_at(at.offset(Vec3::new(1.0, -0.5, 0.0)));
        for _ in 0..ticks {
            self.tick += 1;
            self.io.set_tick(self.tick);
            self.partition
                .update_with_sources(self.tick, &source, &mut self.world, &mut self.io);
            self.captures
                .sync(&self.partition, &mut self.io, &self.lighting, at);
            if let Some(r) = &mut self.renderer {
                r.render(&FrameInput {
                    views: std::slice::from_ref(&view),
                    time: 0.0,
                })
                .expect("frame");
            }
            // Never more placed than the slots, in the streamer or in lighting.
            let slots = self.lighting.settings().capture_slots as usize;
            assert!(self.captures.placed().len() <= slots);
            assert!(self.lighting.reflection_captures().len() <= slots);
        }
    }

    fn active(&self) -> Vec<CellId> {
        (FIRST..FIRST + CELLS)
            .map(leaf)
            .filter(|c| self.partition.cell_state(*c) == CellState::Active)
            .collect()
    }

    fn bake(&self, cell: CellId) -> &CellBake {
        self.cooked.bakes.iter().find(|b| b.cell == cell).unwrap()
    }

    fn id(x: u32) -> CaptureId {
        streamed_capture_id(leaf(x), 0)
    }
}

#[test]
fn cook_to_runtime_round_trip() {
    let mut rig = Rig::new(1, 32, None);
    rig.run(24.0, 12);
    let active = rig.active();
    assert!(
        !active.is_empty() && active.len() < CELLS as usize,
        "{active:?}"
    );
    let mut placed = rig.captures.placed();
    placed.sort();
    let mut expect: Vec<CaptureId> = active.iter().map(|c| streamed_capture_id(*c, 0)).collect();
    expect.sort();
    assert_eq!(placed, expect);
    let mut held = rig.lighting.reflection_captures();
    held.sort();
    assert_eq!(held, expect);
    for cell in &active {
        let id = streamed_capture_id(*cell, 0);
        let got = rig.captures.capture(id).unwrap();
        let bake = &rig.bake(*cell).captures[0].capture;
        // Its own mips are the bake's, bit for bit; with no sun yet, the fixed terms only.
        assert!(got.same_mips(bake));
        assert_eq!(got.desc, capture_of(*cell));
        let terms = got.terms().unwrap();
        assert!(terms.sun_keys.is_empty());
        assert_eq!(terms.terms[..3], bake.terms().unwrap().terms[..3]);
        assert_eq!(terms.bake_light, bake.terms().unwrap().bake_light);
        // Only its base was read, once; no key part.
        assert_eq!(
            rig.io
                .requests_for(capture_part_asset(WORLD, *cell, 0, None)),
            1
        );
        for k in 0..3 {
            let asset = capture_part_asset(WORLD, *cell, 0, Some(k));
            assert_eq!(rig.io.requests_for(asset), 0);
        }
    }
    // No part of an inactive cell was read.
    for x in FIRST..FIRST + CELLS {
        if !active.contains(&leaf(x)) {
            let asset = capture_part_asset(WORLD, leaf(x), 0, None);
            assert_eq!(rig.io.requests_for(asset), 0, "{x}");
        }
    }
    let c = rig.captures.counters();
    assert_eq!((c.read_failed, c.refused), (0, 0));
}

#[test]
fn captures_follow_their_cells() {
    let mut rig = Rig::new(2, 32, None);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..12 {
        let x = 4.0 + 7.5 * f64::from(step);
        rig.run(x, 8);
        let active = rig.active();
        for x in FIRST..FIRST + CELLS {
            let id = Rig::id(x);
            let placed = rig.lighting.reflection_captures().contains(&id);
            if active.contains(&leaf(x)) {
                seen.insert(x);
                assert!(placed, "cell {x}'s capture is placed while it is active");
            } else {
                assert!(!placed, "cell {x}'s capture left with its cell");
                assert!(rig.captures.capture(id).is_none());
            }
        }
    }
    assert_eq!(seen.len(), CELLS as usize);
    let c = rig.captures.counters();
    assert!(c.removals > 0, "{c:?}");
    assert_eq!(c.read_failed, 0);
    assert_eq!(rig.io.outstanding() as u32, c.reading);
}

#[test]
fn a_walk_stays_within_the_slots() {
    let mut rig = Rig::new(1, 2, None);
    // A wide load radius, so more cells are active than there are slots.
    rig.partition = {
        let mut planner = PlannerConfig::default();
        planner.load_radius_m[0] = 40.0;
        planner.keep_margin = 0.0;
        planner.lookahead_s = 0.0;
        let mut p = WorldPartition::new(
            WorldManifest::open(rig.cooked.manifest.clone()).unwrap(),
            PartitionRole::Client,
            planner,
            StreamConfig::default(),
        );
        rig.captures = WorldCaptures::new();
        rig.captures.register(&mut p).unwrap();
        p
    };
    let hysteresis = rig.lighting.settings().capture_stream_hysteresis_m;
    for step in 0..20 {
        let x = 2.0 + 4.6 * f64::from(step);
        rig.run(x, 6);
        let active = rig.active();
        assert!(active.len() > 2, "{active:?}");
        let placed = rig.captures.placed();
        assert_eq!(placed.len(), 2, "at {x}");
        // The placed are the nearest two, within the hysteresis.
        let eye = Rig::eye(x);
        let mut d: Vec<(f32, CaptureId)> = active
            .iter()
            .map(|c| {
                (
                    capture_of(*c).bounds.distance(eye),
                    streamed_capture_id(*c, 0),
                )
            })
            .collect();
        d.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let second = d[1].0;
        for id in &placed {
            let mine = d.iter().find(|e| e.1 == *id).unwrap().0;
            assert!(
                mine <= second + hysteresis + 1e-3,
                "at {x}: {mine} > {second}"
            );
        }
    }
    let c = rig.captures.counters();
    assert_eq!(c.most_placed, 2);
    assert!(c.placements > 2 && c.removals > 0, "{c:?}");
    assert_eq!(c.refused, 0);
}

/// The sun's keys: each placed capture holds the pair's sun terms only, reads each key once
/// during a sweep, swaps its terms in place (no new placement), and never holds more than three
/// keys during a swap.
#[test]
fn only_the_pairs_terms_are_read() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut rig = Rig::new(2, 32, Some(device));
    let suns = key_suns();
    rig.lighting.set_light(
        1,
        LightDesc::directional(Vec3::new(0.0, -1.0, 0.0), 10.0).with_shadows(true),
    );
    rig.lighting.set_key_sun(Some(suns[0]));
    rig.run(24.0, 16);
    let active = rig.active();
    let ids: Vec<CaptureId> = active.iter().map(|c| streamed_capture_id(*c, 0)).collect();
    for id in &ids {
        assert_eq!(rig.captures.held_keys(*id), Some(vec![0]), "{id:?}");
        let c = rig.captures.capture(*id).unwrap();
        assert_eq!(c.terms().unwrap().sun_keys, vec![suns[0]]);
    }
    let before = rig.captures.counters();
    let mut most = 0;
    for i in 0..=60 {
        let t = i as f32 / 60.0;
        let a = std::f32::consts::PI * (0.1 + 0.8 * t);
        let sun = Vec3::new(a.cos(), a.sin(), 0.1).normalize_or_zero();
        rig.lighting.set_key_sun(Some(sun));
        rig.run(24.0, 1);
        for id in &ids {
            most = most.max(rig.captures.loaded_keys(*id).unwrap().len());
        }
    }
    rig.run(24.0, 8);
    assert_eq!(rig.active(), active);
    assert!(most <= 3, "{most} keys held during a swap");
    let after = rig.captures.counters();
    // Keys 1 and 2 read once each a capture; no capture placed again.
    assert_eq!((after.reads - before.reads) as usize, 2 * ids.len());
    assert_eq!(after.placements, before.placements);
    assert!(after.swaps > before.swaps);
    let sun = rig.lighting.time_key_stats().to_sun.unwrap();
    let pair: Vec<usize> = {
        let mut p: Vec<usize> = sun_key_shares(&suns, sun).iter().map(|s| s.0).collect();
        p.sort();
        p
    };
    for id in &ids {
        assert_eq!(rig.captures.held_keys(*id), Some(pair.clone()));
        // Each held sun term is the bake's, so the capture relights as the whole bake does.
        let cell = active[ids.iter().position(|i| i == id).unwrap()];
        let bake = &rig.bake(cell).captures[0].capture;
        let held = rig.captures.capture(*id).unwrap();
        let terms = held.terms().unwrap();
        for (n, k) in pair.iter().enumerate() {
            assert_eq!(terms.sun_keys[n], suns[*k]);
            assert_eq!(terms.terms[3 + n], bake.terms().unwrap().terms[3 + k]);
        }
    }
    let c = rig.captures.counters();
    assert_eq!((c.read_failed, c.refused), (0, 0));
    let r = rig.renderer.as_ref().unwrap();
    assert!(r.device().take_validation_errors().is_empty());
}
