//! WPART-09's gates: proxies stand in for what is not live, one proxy per region, content
//! never leaves before its proxy is on screen, and an aircraft over a slow disk sees no hole.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_world::{
    has_content, is_hlod_kind, payload_kind_hash, ActivationBudget, CellActivator, CellId, CellIo,
    CellState, CellStreamer, GridDesc, HlodAtlas, HlodConfig, HlodDesc, HlodRuntime, IoEvent,
    LoadedPayload, MotionModel, PayloadRecord, PlannerConfig, PlannerSource, ScriptedIo,
    SourcePriority, StepProgress, StreamConfig, StreamingPlanner, WorldError, WorldManifest,
    HLOD_ATLAS_KIND, HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::ManifestBuilder;

const ENTITIES: u64 = payload_kind_hash("entities");

fn pos(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn content_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 1)
}

fn desc_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 2)
}

fn mesh_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 3)
}

fn desc(cell: CellId) -> HlodDesc {
    HlodDesc {
        cell,
        mesh: mesh_asset(cell),
        source_count: 4,
        triangle_count: 12,
        error_m: 0.5,
        bounds_min: [-100.0, 0.0, -100.0],
        bounds_max: [100.0, 30.0, 100.0],
        materials: vec![AssetId::NONE],
        impostors: Vec::new(),
        atlas: AssetId::NONE,
        atlas_px: 0,
        emissive_scale: 0.0,
    }
}

fn payload(kind: u64, asset: AssetId, bytes: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes,
        raw_bytes: bytes,
    }
}

/// A city: content in every leaf cell of a square of `half_cells` either side of the origin,
/// and a proxy on every cell of levels 1 to `top` over it.
fn city(half_cells: u32, top: u8) -> (WorldManifest, ScriptedIo) {
    city_with(half_cells, top, false)
}

fn atlas_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 0x8000_0000_0000_0000_0000_0000_0000_0000)
}

/// A stand-in atlas container of side `px`: four tiny cooked-texture stand-ins.
fn atlas_bytes(px: u16) -> Vec<u8> {
    let blob = b"MTEX stand-in".to_vec();
    HlodAtlas {
        px,
        albedo: &blob,
        normal: &blob,
        orm: &blob,
        emissive: None,
    }
    .encode()
}

/// `desc(cell)` with a 64-texel atlas and no materials (WPART-16).
fn atlas_desc(cell: CellId) -> HlodDesc {
    HlodDesc {
        materials: Vec::new(),
        atlas: atlas_asset(cell),
        atlas_px: 64,
        ..desc(cell)
    }
}

/// [`city`], and with `atlas` every proxy has an atlas payload too.
fn city_with(half_cells: u32, top: u8, atlas: bool) -> (WorldManifest, ScriptedIo) {
    let grid = GridDesc::default();
    let mut builder = ManifestBuilder::new(grid);
    let mut io = ScriptedIo::new(9);
    let centre = grid.cells_per_side(0) / 2;
    for y in centre - half_cells..centre + half_cells {
        for x in centre - half_cells..centre + half_cells {
            let cell = CellId::new(0, x, y, 0).unwrap();
            builder.add_payload(cell, payload(ENTITIES, content_asset(cell), 10_000));
            io.insert(content_asset(cell), 0, [0u8; 4]);
        }
    }
    for level in 1..=top {
        let half = half_cells >> level;
        let mid = centre >> level;
        for y in mid - half..mid + half {
            for x in mid - half..mid + half {
                let cell = CellId::new(level, x, y, 0).unwrap();
                let desc = if atlas { atlas_desc(cell) } else { desc(cell) };
                let bytes = desc.encode().unwrap();
                if atlas {
                    let atlas = atlas_bytes(64);
                    builder.add_payload(
                        cell,
                        payload(HLOD_ATLAS_KIND, atlas_asset(cell), atlas.len() as u32),
                    );
                    io.insert(atlas_asset(cell), 0, atlas);
                }
                builder.add_payload(
                    cell,
                    payload(HLOD_DESC_KIND, desc_asset(cell), bytes.len() as u32),
                );
                builder.add_payload(cell, payload(HLOD_MESH_KIND, mesh_asset(cell), 2_000));
                io.insert(desc_asset(cell), 0, bytes);
                io.insert(mesh_asset(cell), 0, vec![7u8; 16]);
            }
        }
    }
    (WorldManifest::open(builder.finish().unwrap()).unwrap(), io)
}

/// An activator with nothing to do, and the hold the HLOD runtime asks for.
struct Gate<'a> {
    hold: &'a dyn Fn(CellId) -> bool,
}

impl CellActivator for Gate<'_> {
    fn activate(
        &mut self,
        _cell: CellId,
        _payloads: &[LoadedPayload],
        _budget: &mut ActivationBudget,
    ) -> Result<StepProgress, WorldError> {
        Ok(StepProgress::Done)
    }

    fn deactivate(&mut self, _cell: CellId, _budget: &mut ActivationBudget) -> StepProgress {
        StepProgress::Done
    }

    fn may_deactivate(&self, cell: CellId) -> bool {
        !(self.hold)(cell)
    }
}

fn leaf_radius(radius: f32) -> PlannerConfig {
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = radius;
    PlannerConfig {
        load_radius_m,
        lookahead_s: 0.0,
        ..PlannerConfig::default()
    }
}

fn hlod_config(l1: f32, l2: f32) -> HlodConfig {
    let mut radius_m = [-1.0f32; 16];
    radius_m[1] = l1;
    radius_m[2] = l2;
    HlodConfig {
        radius_m,
        min_screen_ratio: 0.0,
        ..HlodConfig::default()
    }
}

struct Rig {
    planner: StreamingPlanner,
    streamer: CellStreamer,
    hlod: HlodRuntime,
    io: ScriptedIo,
    tick: u64,
    /// Every content cell of the world, in manifest order.
    content: Vec<CellId>,
}

impl Rig {
    fn new(half_cells: u32, top: u8, planner: PlannerConfig, hlod: HlodConfig) -> Self {
        Self::with(half_cells, top, false, planner, hlod)
    }

    fn with(
        half_cells: u32,
        top: u8,
        atlas: bool,
        planner: PlannerConfig,
        hlod: HlodConfig,
    ) -> Self {
        let (manifest, io) = city_with(half_cells, top, atlas);
        let content = manifest
            .cells()
            .filter(|record| has_content(&manifest, record))
            .map(|record| record.id)
            .collect();
        Self {
            content,
            planner: StreamingPlanner::new(planner),
            streamer: CellStreamer::new(manifest, StreamConfig::default()),
            hlod: HlodRuntime::new(hlod),
            io,
            tick: 0,
        }
    }

    fn step(&mut self, sources: &[PlannerSource]) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.planner.plan(self.tick, sources, &mut self.streamer);
        self.hlod
            .update(self.tick, sources, &self.streamer, &mut self.io);
        // What the runtime keeps about live cells agrees with a walk below every proxy.
        self.hlod.check_live_counts(&self.streamer).unwrap();
        let hlod = &self.hlod;
        let hold = |cell: CellId| hlod.holds(cell);
        self.streamer
            .update(self.tick, &mut self.io, &mut Gate { hold: &hold });
    }

    fn run(&mut self, sources: &[PlannerSource], ticks: u32) {
        for _ in 0..ticks {
            self.step(sources);
        }
    }

    fn shown(&self) -> BTreeSet<CellId> {
        self.hlod.shown().iter().map(|d| d.cell).collect()
    }

    fn content_cells(&self) -> Vec<CellId> {
        self.content.clone()
    }

    /// Content cells within `radius` of `at` (to their bounds) with nothing on screen: not
    /// active and under no fully faded-in proxy.
    fn holes(&self, at: WorldPos, radius: f64) -> Vec<CellId> {
        let grid = self.streamer.manifest().grid();
        self.content
            .iter()
            .copied()
            .filter(|cell| {
                let b = cell.bounds(grid);
                let dx = (b.min.0.x - at.0.x).max(at.0.x - b.max.0.x).max(0.0);
                let dz = (b.min.0.z - at.0.z).max(at.0.z - b.max.0.z).max(0.0);
                (dx * dx + dz * dz).sqrt() <= radius
                    && !self.hlod.is_represented(*cell, &self.streamer)
            })
            .collect()
    }
}

fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(pos(x, z), SourcePriority::Player)
}

fn ancestor(cell: CellId, level: u8) -> CellId {
    let mut at = cell;
    while at.level() < level {
        at = at.parent().unwrap();
    }
    at
}

#[test]
fn proxy_payloads_are_never_part_of_a_cells_own_load() {
    assert!(is_hlod_kind(HLOD_DESC_KIND) && is_hlod_kind(HLOD_MESH_KIND));
    assert!(!is_hlod_kind(ENTITIES));
    let (manifest, mut io) = city(8, 2);
    let proxy_cell = CellId::new(1, 256, 256, 0).unwrap();
    let record = manifest.find(proxy_cell).unwrap();
    assert!(!has_content(&manifest, &record));
    // A cell with a proxy and nothing else, wanted in full: nothing is read.
    let mut streamer = CellStreamer::new(manifest, StreamConfig::default());
    assert!(streamer.set_wanted(proxy_cell, true, None));
    for tick in 1..=5 {
        io.set_tick(tick);
        streamer.update(tick, &mut io, &mut Gate { hold: &|_| false });
    }
    assert_eq!(streamer.state(proxy_cell), CellState::Active);
    assert!(io.log().is_empty());
}

#[test]
fn a_standing_source_sees_live_cells_near_and_one_proxy_per_region_far() {
    let mut rig = Rig::new(32, 2, leaf_radius(384.0), hlod_config(2_000.0, 5_000.0));
    let source = [player(10.0, 10.0)];
    rig.run(&source, 40);
    let grid = *rig.streamer.manifest().grid();
    let shown = rig.shown();
    assert!(!shown.is_empty());
    // Everything within the proxies' range has something on screen.
    assert!(rig.holes(pos(10.0, 10.0), 3_500.0).is_empty());
    // No proxy is shown under another shown proxy.
    for cell in &shown {
        let mut at = cell.parent();
        while let Some(up) = at {
            assert!(!shown.contains(&up), "{cell} is shown under {up}");
            at = up.parent();
        }
    }
    // A proxy with everything below it live is not shown; one with anything missing, or its
    // level 2 parent, is.
    let live = |cell: CellId| rig.streamer.state(cell) == CellState::Active;
    let mut near_l1 = 0;
    for cell in rig.content_cells() {
        // Within the proxies' range only: the city's far corners are past it.
        let c = cell.bounds(&grid).center();
        if (c.0.x - 10.0).hypot(c.0.z - 10.0) > 3_400.0 {
            continue;
        }
        let l1 = ancestor(cell, 1);
        let l2 = ancestor(cell, 2);
        let all_live = l1.children().all(live);
        if all_live {
            assert!(!shown.contains(&l1), "{l1} is shown over live cells");
            near_l1 += 1;
        } else {
            assert!(
                shown.contains(&l1) || shown.contains(&l2),
                "{cell} has no proxy"
            );
        }
    }
    assert!(near_l1 > 0);
    // Near the source the level 2 proxy has given way to its children's proxies; far off the
    // level 2 proxies stand alone.
    let home = ancestor(CellId::from_world(pos(10.0, 10.0), 0, &grid), 2);
    assert!(!shown.contains(&home));
    assert!(home.children().any(|c| shown.contains(&c)));
    let far = ancestor(CellId::from_world(pos(3_500.0, 3_500.0), 0, &grid), 2);
    assert!(shown.contains(&far));
    assert!(far.children().all(|c| !shown.contains(&c)));
    // Every shown proxy is resident, fully in, and has its descriptor and mesh bytes.
    for draw in rig.hlod.shown() {
        assert_eq!(draw.opacity, 1.0);
        assert!(rig.hlod.is_resident(draw.cell));
        assert_eq!(rig.hlod.desc(draw.cell).unwrap().cell, draw.cell);
        assert_eq!(rig.hlod.mesh_bytes(draw.cell), Some(&[7u8; 16][..]));
        assert_eq!(rig.hlod.opacity(draw.cell), 1.0);
    }
    assert_eq!(rig.hlod.opacity(home), 0.0);
    // Proxies were read by the runtime, each payload once.
    let proxy_reads = rig
        .io
        .log()
        .iter()
        .filter(|e| matches!(e, IoEvent::Requested { cell, .. } if cell.level() > 0))
        .count();
    assert_eq!(proxy_reads as u64, rig.hlod.counters().requests);
    assert_eq!(proxy_reads, rig.hlod.resident_count() * 2);
}

#[test]
fn a_proxy_fades_in_over_eight_ticks_and_the_cell_waits_for_it() {
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), hlod_config(5_000.0, -1.0));
    // Stand in the middle of a level 1 cell: its four leaves are live, its proxy hidden.
    let grid = *rig.streamer.manifest().grid();
    let here = (128.0, 128.0);
    let l1 = ancestor(CellId::from_world(pos(here.0, here.1), 0, &grid), 1);
    rig.run(&[player(here.0, here.1)], 20);
    assert!(l1
        .children()
        .all(|c| rig.streamer.state(c) == CellState::Active));
    assert_eq!(rig.hlod.opacity(l1), 0.0);
    assert!(rig.hlod.is_resident(l1));
    // Walk away: the planner releases the leaves, and the proxy starts to fade in while the
    // leaves stay.
    let away = [player(2_000.0, 2_000.0)];
    let mut opacities = Vec::new();
    for _ in 0..8 {
        rig.step(&away);
        opacities.push(rig.hlod.opacity(l1));
        if rig.hlod.opacity(l1) < 1.0 {
            for leaf in l1.children() {
                assert_eq!(
                    rig.streamer.state(leaf),
                    CellState::Active,
                    "{leaf} left early"
                );
                assert!(rig.hlod.holds(leaf));
            }
        }
        assert!(rig.holes(pos(here.0, here.1), 300.0).is_empty());
    }
    assert_eq!(
        opacities,
        [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0]
    );
    // Fully in: the leaves may go, and do.
    assert_eq!(rig.hlod.held().len(), 0);
    rig.run(&away, 4);
    assert!(l1
        .children()
        .all(|c| rig.streamer.state(c) == CellState::Unloaded));
    assert_eq!(rig.hlod.opacity(l1), 1.0);
    // Four leaves, held for the seven ticks the proxy was short of fully in.
    assert_eq!(rig.hlod.counters().held_cell_ticks, 4 * 7);
    // Come back: the leaves load, the proxy fades out only once they are all live.
    let back = [player(here.0, here.1)];
    let mut fading = Vec::new();
    for _ in 0..16 {
        rig.step(&back);
        let all_live = l1
            .children()
            .all(|c| rig.streamer.state(c) == CellState::Active);
        if !all_live {
            assert_eq!(rig.hlod.opacity(l1), 1.0);
        } else {
            fading.push(rig.hlod.opacity(l1));
        }
        assert!(rig.holes(pos(here.0, here.1), 300.0).is_empty());
    }
    assert!(fading.windows(2).all(|w| w[1] <= w[0]));
    assert_eq!(fading.last(), Some(&0.0));
    assert!(fading.contains(&0.5));
}

#[test]
fn a_cell_is_held_while_its_proxy_is_still_loading() {
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), hlod_config(600.0, -1.0));
    let grid = *rig.streamer.manifest().grid();
    let here = (128.0, 128.0);
    let l1 = ancestor(CellId::from_world(pos(here.0, here.1), 0, &grid), 1);
    // The proxy's reads never come back.
    rig.io.set_stalled(desc_asset(l1), true);
    rig.run(&[player(here.0, here.1)], 20);
    assert!(!rig.hlod.is_resident(l1));
    // Step aside, still within the proxy's range: the leaves are released but must stay.
    let aside = [player(here.0 + 500.0, here.1)];
    rig.run(&aside, 100);
    for leaf in l1.children() {
        assert_eq!(rig.streamer.state(leaf), CellState::Active);
        assert!(!rig.streamer.is_wanted(leaf));
    }
    assert!(rig.holes(pos(here.0, here.1), 100.0).is_empty());
    // The read comes back: the proxy fades in, then the leaves go.
    rig.io.set_stalled(desc_asset(l1), false);
    rig.run(&aside, 14);
    assert_eq!(rig.hlod.opacity(l1), 1.0);
    assert!(l1
        .children()
        .all(|c| rig.streamer.state(c) == CellState::Unloaded));
    assert!(rig.holes(pos(here.0, here.1), 100.0).is_empty());
}

#[test]
fn a_proxy_out_of_range_or_broken_holds_nothing() {
    // Out of range: the source leaves for far beyond the proxy radius; the leaves go freely
    // and the proxy is dropped.
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), hlod_config(600.0, -1.0));
    let grid = *rig.streamer.manifest().grid();
    let l1 = ancestor(CellId::from_world(pos(128.0, 128.0), 0, &grid), 1);
    rig.run(&[player(128.0, 128.0)], 20);
    assert!(rig.hlod.is_resident(l1));
    rig.run(&[player(30_000.0, 30_000.0)], 12);
    assert!(l1
        .children()
        .all(|c| rig.streamer.state(c) == CellState::Unloaded));
    assert!(!rig.hlod.is_resident(l1));
    assert!(rig.hlod.counters().dropped > 0);
    assert_eq!(rig.hlod.shown().len(), 0);
    assert_eq!(rig.hlod.counters().held_cell_ticks, 0);

    // Broken: a descriptor that does not decode is given up on, and holds nothing.
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), hlod_config(600.0, -1.0));
    rig.io.insert(desc_asset(l1), 0, vec![1u8, 2, 3]);
    rig.run(&[player(128.0, 128.0)], 20);
    assert!(!rig.hlod.is_resident(l1));
    assert_eq!(rig.hlod.counters().failures, 1);
    rig.run(&[player(628.0, 128.0)], 10);
    assert!(l1
        .children()
        .all(|c| rig.streamer.state(c) == CellState::Unloaded));
    // Not asked for again.
    assert_eq!(rig.io.requests_for(desc_asset(l1)), 1);

    // A descriptor for another cell is refused the same way.
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), hlod_config(600.0, -1.0));
    let other = CellId::new(1, 1, 1, 0).unwrap();
    rig.io
        .insert(desc_asset(l1), 0, desc(other).encode().unwrap());
    rig.run(&[player(128.0, 128.0)], 20);
    assert!(!rig.hlod.is_resident(l1));
}

#[test]
fn atlas_payloads_are_never_part_of_a_cells_own_load() {
    assert!(is_hlod_kind(HLOD_ATLAS_KIND));
    let (manifest, mut io) = city_with(8, 2, true);
    let proxy_cell = CellId::new(1, 256, 256, 0).unwrap();
    let record = manifest.find(proxy_cell).unwrap();
    assert!(manifest
        .payloads(&record)
        .any(|p| p.kind == HLOD_ATLAS_KIND));
    assert!(!has_content(&manifest, &record));
    let mut streamer = CellStreamer::new(manifest, StreamConfig::default());
    assert!(streamer.set_wanted(proxy_cell, true, None));
    for tick in 1..=5 {
        io.set_tick(tick);
        streamer.update(tick, &mut io, &mut Gate { hold: &|_| false });
    }
    assert_eq!(streamer.state(proxy_cell), CellState::Active);
    assert!(io.log().is_empty());
}

#[test]
fn a_proxy_with_an_atlas_is_resident_only_once_its_atlas_is_in() {
    let mut rig = Rig::with(8, 1, true, leaf_radius(100.0), hlod_config(600.0, -1.0));
    let grid = *rig.streamer.manifest().grid();
    let l1 = ancestor(CellId::from_world(pos(128.0, 128.0), 0, &grid), 1);
    // The atlas's read never comes back: the descriptor and mesh are in, the proxy is not.
    rig.io.set_stalled(atlas_asset(l1), true);
    rig.run(&[player(128.0, 128.0)], 20);
    assert_eq!(rig.io.requests_for(atlas_asset(l1)), 1);
    assert!(!rig.hlod.is_resident(l1));
    assert!(rig.hlod.atlas_bytes(l1).is_none());
    rig.io.set_stalled(atlas_asset(l1), false);
    rig.run(&[player(128.0, 128.0)], 5);
    assert!(rig.hlod.is_resident(l1));
    let atlas = HlodAtlas::parse(rig.hlod.atlas_bytes(l1).unwrap()).unwrap();
    assert_eq!(atlas.px, 64);
    assert_eq!(rig.hlod.desc(l1).unwrap().atlas, atlas_asset(l1));
    assert_eq!(rig.hlod.counters().failures, 0);
    // A proxy without an atlas reads none and has none.
    let mut plain = Rig::new(8, 1, leaf_radius(100.0), hlod_config(600.0, -1.0));
    plain.run(&[player(128.0, 128.0)], 20);
    assert!(plain.hlod.is_resident(l1));
    assert!(plain.hlod.atlas_bytes(l1).is_none());
}

#[test]
fn a_proxy_whose_atlas_disagrees_with_its_descriptor_is_given_up() {
    let grid = GridDesc::default();
    let l1 = ancestor(CellId::from_world(pos(128.0, 128.0), 0, &grid), 1);
    // Another side, bytes that do not parse, and a descriptor that names an atlas the
    // manifest does not list beside it.
    let cases: [&dyn Fn(&mut Rig); 3] = [
        &|rig| {
            rig.io.insert(atlas_asset(l1), 0, atlas_bytes(128));
        },
        &|rig| {
            rig.io.insert(atlas_asset(l1), 0, vec![1u8, 2, 3]);
        },
        &|rig| {
            let other = HlodDesc {
                atlas: AssetId(0x5150),
                ..atlas_desc(l1)
            };
            rig.io.insert(desc_asset(l1), 0, other.encode().unwrap());
        },
    ];
    for (case, spoil) in cases.iter().enumerate() {
        let mut rig = Rig::with(8, 1, true, leaf_radius(100.0), hlod_config(600.0, -1.0));
        spoil(&mut rig);
        rig.run(&[player(128.0, 128.0)], 20);
        assert!(!rig.hlod.is_resident(l1), "case {case}");
        assert_eq!(rig.hlod.counters().failures, 1, "case {case}");
        // Given up like a bad descriptor: not asked for again, and it holds nothing.
        rig.run(&[player(628.0, 128.0)], 10);
        assert_eq!(rig.io.requests_for(desc_asset(l1)), 1, "case {case}");
        assert!(l1
            .children()
            .all(|c| rig.streamer.state(c) == CellState::Unloaded));
    }
    // An atlas payload beside a descriptor that names none is refused too.
    let mut rig = Rig::with(8, 1, true, leaf_radius(100.0), hlod_config(600.0, -1.0));
    rig.io.insert(desc_asset(l1), 0, desc(l1).encode().unwrap());
    rig.run(&[player(128.0, 128.0)], 20);
    assert!(!rig.hlod.is_resident(l1));
}

#[test]
fn a_failed_proxy_read_is_tried_again() {
    let mut config = hlod_config(600.0, -1.0);
    config.retry_ticks = 5;
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), config);
    let grid = *rig.streamer.manifest().grid();
    let l1 = ancestor(CellId::from_world(pos(128.0, 128.0), 0, &grid), 1);
    rig.io.fail_next(mesh_asset(l1), 2);
    rig.run(&[player(128.0, 128.0)], 30);
    assert!(rig.hlod.is_resident(l1));
    assert_eq!(rig.io.requests_for(mesh_asset(l1)), 3);
    assert_eq!(rig.hlod.counters().failures, 2);
    // A failed read gives up the proxy's other read: nothing is left outstanding.
    assert_eq!(rig.io.outstanding(), 0);
}

#[test]
fn a_proxy_too_small_on_screen_is_not_shown_with_hysteresis() {
    let mut config = hlod_config(20_000.0, -1.0);
    // A 256 m cell is shown within 2,560 m.
    config.min_screen_ratio = 0.1;
    config.hysteresis = 0.1;
    let mut rig = Rig::new(8, 1, leaf_radius(100.0), config);
    let grid = *rig.streamer.manifest().grid();
    let l1 = CellId::from_world(pos(128.0, 128.0), 1, &grid);
    let from = |d: f64| [player(256.0 + d, 128.0)];
    rig.run(&from(2_700.0), 20);
    assert!(rig.hlod.is_resident(l1));
    assert_eq!(rig.hlod.opacity(l1), 0.0);
    // Inside the limit it shows.
    rig.run(&from(2_500.0), 10);
    assert_eq!(rig.hlod.opacity(l1), 1.0);
    // Back out past the limit but inside the hysteresis band (2,844 m): it stays.
    rig.run(&from(2_700.0), 20);
    assert_eq!(rig.hlod.opacity(l1), 1.0);
    // Past the band: it goes.
    rig.run(&from(2_900.0), 10);
    assert_eq!(rig.hlod.opacity(l1), 0.0);
    // A hidden proxy holds no cell: nothing was ever held here.
    assert_eq!(rig.hlod.counters().held_cell_ticks, 0);
}

#[test]
fn levels_with_an_infinite_radius_keep_every_proxy_and_a_server_none() {
    let mut config = hlod_config(-1.0, f32::INFINITY);
    config.fade_ticks = 0;
    let mut rig = Rig::new(16, 2, leaf_radius(100.0), config);
    rig.run(&[], 5);
    // No source: every level 2 proxy is resident and shown at once (no fade).
    assert_eq!(rig.hlod.resident_count(), 64);
    assert_eq!(rig.hlod.shown().len(), 64);
    assert!(rig
        .hlod
        .shown()
        .iter()
        .all(|d| d.opacity == 1.0 && d.cell.level() == 2));
    // Level 1 proxies are off.
    assert!(rig.io.log().iter().all(|e| match e {
        IoEvent::Requested { cell, .. } => cell.level() == 2,
        _ => true,
    }));
    // Everything off: nothing is read or shown.
    let mut off = Rig::new(16, 2, leaf_radius(100.0), hlod_config(-1.0, -1.0));
    off.run(&[player(0.0, 0.0)], 20);
    assert_eq!(off.hlod.resident_count(), 0);
    assert!(off.hlod.shown().is_empty());
    assert!(off.io.log().iter().all(|e| match e {
        IoEvent::Requested { cell, .. } => cell.level() == 0,
        _ => true,
    }));
}

/// Flies a straight line at 500 km/h over a disk too slow for full content to keep up, and
/// counts the content cells within `view` of the aircraft with nothing on screen.
fn fly(rig: &mut Rig, view: f64) -> (usize, usize) {
    let speed = 139.0f64;
    let at = |t: f64| (-2_500.0 + speed * t, 60.0);
    let source = |t: f64| PlannerSource {
        velocity_m_s: Vec3::new(speed as f32, 0.0, 0.0),
        motion: MotionModel::Air {
            max_speed_mps: 200.0,
            max_turn_rate_rad_s: 0.05,
        },
        ..PlannerSource::new(pos(at(t).0, at(t).1), SourcePriority::Player)
    };
    let mut holes = 0;
    let mut not_live = 0;
    for i in 0..2_100u32 {
        let t = f64::from(i) / 60.0;
        rig.step(std::slice::from_ref(&source(t)));
        // Measured once the world where the aircraft entered has had time to load.
        if i >= 600 {
            let here = pos(at(t).0, at(t).1);
            holes += rig.holes(here, view).len();
            let grid = rig.streamer.manifest().grid();
            not_live += rig
                .content
                .iter()
                .filter(|cell| {
                    let b = cell.bounds(grid);
                    let dx = (b.min.0.x - here.0.x).max(here.0.x - b.max.0.x).max(0.0);
                    let dz = (b.min.0.z - here.0.z).max(here.0.z - b.max.0.z).max(0.0);
                    (dx * dx + dz * dz).sqrt() <= view
                        && rig.streamer.state(**cell) != CellState::Active
                })
                .count();
        }
    }
    (holes, not_live)
}

/// The gate (module spec: `fly_500`, HLOD gaps 0). Full content takes 4 to 6 seconds a read
/// here and look-ahead is off, so cells are missing all along the flight; a proxy covers
/// every one of them.
#[test]
fn fly_500_over_a_slow_disk_has_no_hole() {
    let mut rig = Rig::new(48, 2, leaf_radius(384.0), hlod_config(3_000.0, 8_000.0));
    rig.io.set_latency(240, 120);
    // Proxies are small and come back fast.
    let (holes, not_live) = fly(&mut rig, 1_500.0);
    assert_eq!(holes, 0);
    // The proxies were doing real work: most of what was in view was not live.
    assert!(not_live > 100_000, "{not_live}");
    // One proxy per region throughout: checked at the end as a sample.
    let shown = rig.shown();
    for cell in &shown {
        let mut up = cell.parent();
        while let Some(a) = up {
            assert!(!shown.contains(&a));
            up = a.parent();
        }
    }
}

#[test]
fn without_proxies_the_same_flight_is_full_of_holes() {
    let mut rig = Rig::new(48, 2, leaf_radius(384.0), hlod_config(-1.0, -1.0));
    rig.io.set_latency(240, 120);
    let (holes, not_live) = fly(&mut rig, 1_500.0);
    assert_eq!(holes, not_live);
    assert!(holes > 100_000, "{holes}");
}

#[test]
fn the_same_run_gives_the_same_proxies() {
    let run = || {
        let mut rig = Rig::new(16, 2, leaf_radius(384.0), hlod_config(2_000.0, 5_000.0));
        rig.io.set_latency(2, 9);
        let mut seen: BTreeMap<u64, Vec<(CellId, u32)>> = BTreeMap::new();
        for i in 0..200u32 {
            let x = -1_500.0 + f64::from(i) * 15.0;
            rig.step(&[player(x, 40.0)]);
            seen.insert(
                rig.tick,
                rig.hlod
                    .shown()
                    .iter()
                    .map(|d| (d.cell, (d.opacity * 8.0) as u32))
                    .collect(),
            );
        }
        seen
    };
    let first = run();
    assert_eq!(first, run());
    // The list is in cell order every tick.
    for list in first.values() {
        assert!(list.windows(2).all(|w| w[0].0 < w[1].0));
    }
}

/// A `CellIo` that counts requests, to show a world without proxies costs no IO.
#[test]
fn a_world_without_proxies_asks_for_nothing() {
    let (manifest, mut io) = city(8, 0);
    let streamer: CellStreamer = CellStreamer::new(manifest, StreamConfig::default());
    let mut hlod = HlodRuntime::new(HlodConfig::default());
    for tick in 1..=10 {
        hlod.update(
            tick,
            &[player(0.0, 0.0)],
            &streamer,
            &mut io as &mut dyn CellIo,
        );
    }
    assert!(io.log().is_empty());
    assert_eq!(hlod.counters(), Default::default());
    assert_eq!(*hlod.config(), HlodConfig::default());
}

/// WPART-32: once nothing changes state, a tick reads nothing of the manifest below the
/// proxies; the runtime's cost follows the cells that change, not the proxies in view.
#[test]
fn a_tick_with_no_state_change_reads_nothing_below_the_proxies() {
    let mut rig = Rig::new(32, 2, leaf_radius(384.0), hlod_config(2_000.0, 5_000.0));
    let source = [player(10.0, 10.0)];
    rig.run(&source, 60);
    assert!(!rig.shown().is_empty());
    let before = rig.hlod.below_lookups();
    assert!(before > 0);
    let shown = rig.hlod.shown().to_vec();
    rig.run(&source, 20);
    assert_eq!(rig.hlod.below_lookups(), before);
    assert_eq!(rig.hlod.shown(), &shown[..]);
    // Moving on brings new cells live and new proxies into view, and those are read once.
    rig.run(&[player(900.0, 10.0)], 40);
    let moved = rig.hlod.below_lookups();
    assert!(moved > before);
    rig.run(&[player(900.0, 10.0)], 20);
    assert_eq!(rig.hlod.below_lookups(), moved);
}
