//! The generated city, its cooked proxies and the stream over them, shared by the HLOD tests.

#![allow(dead_code, unused_imports)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::cook::encode_material;
use euc_asset_pipeline::ir::{Submesh, TextureRef};
use euc_asset_pipeline::{
    cook_texture, encode_cooked_mesh, optimize_mesh, Compression, MaterialIr, MeshIr, Pixels,
    TextureIr, TextureUsage,
};
use euc_geometry::{ImpostorFeature, ImpostorId, Impostors};
use euc_geometry_build::impostor::{
    BakeMaterial, BakeMesh, BakeSection, ImpostorBake, ImpostorSettings,
};
use euc_geometry_format::impostor::ImpostorLayout;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    FrameInput, GeometryId, InstanceDesc, InstanceId, MaterialId, MaterialParams, MeshData,
    Renderer, RendererDesc, View, ViewId,
};
use euc_rhi::Device;
use euc_verify::image::{flip, Image, DEFAULT_PPD};
use euc_world::{
    payload_kind_hash, ActivationBudget, CellActivator, CellId, CellState, CellStreamer, GridDesc,
    HlodConfig, HlodRuntime, LoadedPayload, PayloadRecord, PlannerConfig, PlannerSource,
    ScriptedIo, SourcePriority, StepProgress, StreamConfig, StreamingPlanner, WorldError,
    WorldManifest,
};
use euc_world_cook::{
    build_hlod, HlodBuild, HlodCooker, HlodMaterialBytes, HlodSettings, HlodSource, ManifestBuilder,
};
use euc_world_render::{
    interpolate_opacity, HlodAssets, HlodFeature, HlodProxies, NoHlodAssets, HLOD_DRAW,
};

pub const ENTITIES: u64 = payload_kind_hash("entities");
pub const WORLD: AssetId = AssetId(0xC17E);
pub const HOUSE: AssetId = AssetId(101);
pub const TREE: AssetId = AssetId(102);
pub const TREE_IMPOSTOR: AssetId = AssetId(202);
pub const WALLS: AssetId = AssetId(900);
pub const ROOF: AssetId = AssetId(901);
pub const LEAVES: AssetId = AssetId(902);
pub const CHECKER: AssetId = AssetId(903);
/// The default of `world.hlod_atlas_px`.
pub const ATLAS_PX: u16 = euc_world_cook::HLOD_ATLAS_PX_DEFAULT;
/// The side the goldens' 80 atlases are baked at, a quarter of [`ATLAS_PX`]'s texels to keep a
/// debug run short: their 128 x 96 images show an atlas coarser than its texels.
pub const GOLDEN_ATLAS_PX: u16 = 256;
/// A side that holds the 96 charts of a level 1 cell of the city, for the tests that need an
/// atlas and not a picture of one.
pub const SMALL_ATLAS_PX: u16 = 128;
/// A side that holds the 192 charts of a [`crowded_city`]'s proxy only with one texel of padding.
pub const CROWDED_ATLAS_PX: u16 = 64;
pub const BLESS_ENV: &str = "EUC_WORLD_BLESS";

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

pub fn walls() -> MaterialParams {
    MaterialParams {
        base_color: [0.75, 0.7, 0.6, 1.0],
        roughness: 0.8,
        ..MaterialParams::default()
    }
}

pub fn roof() -> MaterialParams {
    MaterialParams {
        base_color: [0.55, 0.2, 0.15, 1.0],
        roughness: 0.7,
        ..MaterialParams::default()
    }
}

pub fn leaves() -> MaterialParams {
    MaterialParams {
        base_color: [0.2, 0.45, 0.15, 1.0],
        roughness: 0.9,
        ..MaterialParams::default()
    }
}

// ----- generated content -----

/// A box of `half` extents standing on its base, a vertex per face corner; the top face is a
/// second submesh (material 1).
pub fn house_mesh(half: [f32; 3]) -> MeshIr {
    let mut mesh = MeshIr {
        name: "house".into(),
        ..MeshIr::default()
    };
    let faces = [
        (0, 1.0),
        (0, -1.0),
        (2, 1.0),
        (2, -1.0),
        (1, -1.0),
        (1, 1.0),
    ];
    for (axis, sign) in faces {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut normal = [0.0f32; 3];
        normal[axis] = sign;
        let base = mesh.positions.len() as u32;
        for (du, dv) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let mut p = [0.0f32; 3];
            p[axis] = sign * half[axis];
            p[u] = du * half[u];
            p[v] = dv * half[v];
            p[1] += half[1];
            mesh.positions.push(p);
            mesh.normals.push(normal);
            mesh.uv0.push([du * 0.5 + 0.5, dv * 0.5 + 0.5]);
        }
        let quad = if sign > 0.0 {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        mesh.indices.extend(quad.iter().map(|i| base + i));
    }
    mesh.submeshes = vec![
        Submesh {
            first_index: 0,
            index_count: 30,
            material: Some(0),
        },
        Submesh {
            first_index: 30,
            index_count: 6,
            material: Some(1),
        },
    ];
    mesh
}

/// A sphere of `radius` sitting on the ground.
pub fn tree_mesh(radius: f32, rings: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "tree".into(),
        ..MeshIr::default()
    };
    let around = rings * 2;
    for ring in 0..=rings {
        let polar = std::f32::consts::PI * ring as f32 / rings as f32;
        for step in 0..=around {
            let turn = std::f32::consts::TAU * step as f32 / around as f32;
            let n = [
                polar.sin() * turn.cos(),
                polar.cos(),
                polar.sin() * turn.sin(),
            ];
            mesh.positions
                .push([n[0] * radius, n[1] * radius + radius, n[2] * radius]);
            mesh.normals.push(n);
            mesh.uv0
                .push([step as f32 / around as f32, ring as f32 / rings as f32]);
        }
    }
    let at = |ring: u32, step: u32| ring * (around + 1) + step;
    for ring in 0..rings {
        for step in 0..around {
            mesh.indices.extend([
                at(ring, step),
                at(ring + 1, step + 1),
                at(ring, step + 1),
                at(ring, step),
                at(ring + 1, step),
                at(ring + 1, step + 1),
            ]);
        }
    }
    mesh
}

pub fn cooked(mesh: &MeshIr) -> Vec<u8> {
    encode_cooked_mesh(&optimize_mesh(mesh).unwrap().0).unwrap()
}

pub fn to_mesh_data(mesh: &MeshIr) -> MeshData {
    let mut data = MeshData::new(mesh.positions.clone(), mesh.indices.clone());
    data.normals = mesh.normals.clone();
    data
}

/// The impostor of the tree, baked small.
pub fn tree_impostor() -> euc_geometry_format::impostor::Impostor {
    let mesh = tree_mesh(6.0, 12);
    let sections = [BakeSection {
        first_index: 0,
        index_count: mesh.indices.len() as u32,
        material: 0,
    }];
    let bake_mesh = BakeMesh {
        positions: &mesh.positions,
        normals: &mesh.normals,
        indices: &mesh.indices,
        sections: &sections,
        ..BakeMesh::default()
    };
    let l = leaves();
    let material = BakeMaterial {
        base_color: l.base_color,
        roughness: l.roughness,
        ..BakeMaterial::default()
    };
    let settings = ImpostorSettings {
        layout: ImpostorLayout::Hemisphere,
        frames: 8,
        atlas_px: 256,
        ..ImpostorSettings::default()
    };
    let bake = ImpostorBake::new(&bake_mesh, &[material], &settings).unwrap();
    let frames = (0..bake.frame_count())
        .map(|i| bake.render_frame(i))
        .collect();
    bake.assemble(frames).unwrap().0
}

/// `params` as a cooked material, with the constants the renderer draws the content with.
pub fn cooked_material(params: MaterialParams) -> HlodMaterialBytes {
    let material = MaterialIr {
        name: "constant".into(),
        base_color: params.base_color,
        metallic: params.metallic,
        roughness: params.roughness,
        emissive: params.emissive,
        ..MaterialIr::default()
    };
    HlodMaterialBytes {
        material: encode_material(&material, &[]),
        textures: Vec::new(),
    }
}

/// The city's materials as the atlas bake reads them.
pub fn city_materials() -> BTreeMap<AssetId, HlodMaterialBytes> {
    BTreeMap::from([
        (WALLS, cooked_material(walls())),
        (ROOF, cooked_material(roof())),
        (LEAVES, cooked_material(leaves())),
    ])
}

/// Materials that vary over a proxy: walls in a checker of 4 x 4 two-coloured squares a face,
/// and a rough, partly metallic roof that glows.
pub fn patterned_materials() -> BTreeMap<AssetId, HlodMaterialBytes> {
    let side = 64u32;
    let rgba = (0..side * side)
        .flat_map(|i| {
            let (x, y) = (i % side, i / side);
            if (x / 16 + y / 16) % 2 == 0 {
                [225, 210, 180, 255]
            } else {
                [45, 70, 120, 255]
            }
        })
        .collect();
    let texture = TextureIr {
        name: "checker".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(rgba),
        srgb: true,
    };
    let texture = cook_texture(
        &texture,
        TextureUsage::Color,
        Compression::Uncompressed,
        true,
    )
    .unwrap()
    .encode();
    let material = MaterialIr {
        name: "checker".into(),
        base_color_texture: Some(TextureRef {
            texture: 0,
            uv_set: 0,
        }),
        metallic: 0.0,
        roughness: 0.8,
        ..MaterialIr::default()
    };
    let mut materials = city_materials();
    materials.insert(
        WALLS,
        HlodMaterialBytes {
            material: encode_material(&material, &[CHECKER]),
            textures: vec![(CHECKER, texture)],
        },
    );
    materials.insert(
        ROOF,
        cooked_material(MaterialParams {
            roughness: 0.4,
            metallic: 0.5,
            emissive: [2.0, 1.0, 0.25],
            ..roof()
        }),
    );
    materials
}

/// A generated city: in each leaf cell of a square of `side` leaf cells from the origin toward
/// +X and +Z (inside one cell of every level, as `side` is a power of two), four houses of
/// different heights and, with `trees`, one tree that has an impostor.
pub struct City {
    pub grid: GridDesc,
    pub manifest: Vec<u8>,
    pub build: HlodBuild,
    pub sources: Vec<HlodSource>,
}

pub fn city(side: i32, trees: bool) -> City {
    city_with(side, trees, 0, &BTreeMap::new())
}

/// Where a leaf cell's houses stand.
const HOUSES: [(f64, f64); 4] = [(30.0, 30.0), (90.0, 30.0), (30.0, 90.0), (90.0, 90.0)];

/// A city of 2 x 2 leaf cells with twice the houses in each, and atlases of
/// [`CROWDED_ATLAS_PX`].
pub fn crowded_city(materials: &BTreeMap<AssetId, HlodMaterialBytes>) -> City {
    let more = [(60.0, 30.0), (30.0, 60.0), (90.0, 60.0), (60.0, 90.0)];
    let houses = [HOUSES, more].concat();
    city_of(2, false, &houses, CROWDED_ATLAS_PX, materials)
}

/// [`city`] with each proxy's material atlas `atlas_px` texels a side, baked from `materials`
/// (none with 0).
pub fn city_with(
    side: i32,
    trees: bool,
    atlas_px: u16,
    materials: &BTreeMap<AssetId, HlodMaterialBytes>,
) -> City {
    city_of(side, trees, &HOUSES, atlas_px, materials)
}

fn city_of(
    side: i32,
    trees: bool,
    houses: &[(f64, f64)],
    atlas_px: u16,
    materials: &BTreeMap<AssetId, HlodMaterialBytes>,
) -> City {
    let hashes = |ids: &[AssetId]| -> Vec<ContentHash> {
        ids.iter()
            .filter_map(|id| materials.get(id))
            .map(HlodMaterialBytes::content_hash)
            .collect()
    };
    // With atlases, no level the tests do not show: a proxy's bake takes seconds in a debug
    // build.
    let grid = if atlas_px == 0 {
        GridDesc::default()
    } else {
        GridDesc::new(128.0, if side > 4 { 3 } else { 2 }, 6, 64.0).unwrap()
    };
    let lib = BTreeMap::from([
        (HOUSE, cooked(&house_mesh([6.0, 5.0, 6.0]))),
        (TREE, cooked(&tree_mesh(6.0, 12))),
    ]);
    let leaf = grid.leaf_size_m;
    let mut sources = Vec::new();
    let mut guid = 0u64;
    for cz in 0..side {
        for cx in 0..side {
            let (x0, z0) = (f64::from(cx) * leaf, f64::from(cz) * leaf);
            for (k, (dx, dz)) in houses.iter().enumerate() {
                guid += 1;
                let position = at(x0 + dx, 0.0, z0 + dz);
                // Heights from 0.6 to 3 times the base house, the same for the same place.
                let h = 0.6 + ((cx * 7 + cz * 13 + k as i32 * 5).rem_euclid(9) as f32) * 0.3;
                sources.push(HlodSource {
                    guid,
                    cell: CellId::from_world(position, 0, &grid),
                    mesh: HOUSE,
                    mesh_hash: ContentHash::of(&lib[&HOUSE]),
                    position,
                    rotation: Quat::from_axis_angle(Vec3::Y, (k as f32) * 0.3),
                    scale: Vec3::new(1.0, h, 1.0),
                    materials: vec![WALLS, ROOF],
                    material_hashes: hashes(&[WALLS, ROOF]),
                    impostor: None,
                });
            }
            if trees {
                guid += 1;
                let position = at(x0 + 60.0, 0.0, z0 + 60.0);
                sources.push(HlodSource {
                    guid,
                    cell: CellId::from_world(position, 0, &grid),
                    mesh: TREE,
                    mesh_hash: ContentHash::of(&lib[&TREE]),
                    position,
                    rotation: Quat::IDENTITY,
                    scale: Vec3::ONE,
                    materials: vec![LEAVES],
                    material_hashes: hashes(&[LEAVES]),
                    impostor: Some(TREE_IMPOSTOR),
                });
            }
        }
    }
    let settings = HlodSettings {
        atlas_px,
        ..HlodSettings::default()
    };
    let build = if atlas_px == 0 {
        build_hlod(&grid, WORLD, &sources, &lib, materials, &settings).unwrap()
    } else {
        // The same proxies on every core, through a scratch cache.
        let dir = euc_verify_harness::scratch_dir("euc-hlod-city");
        let ddc = euc_ddc::DerivedDataCache::open(dir.path(), 1 << 30).unwrap();
        HlodCooker {
            grid: &grid,
            world: WORLD,
            meshes: &lib,
            materials,
            settings,
            runner: &euc_ddc::StepRunner::new(std::sync::Arc::new(ddc)),
            workers: std::thread::available_parallelism().map_or(1, usize::from),
        }
        .cook(&sources)
        .unwrap()
        .build
    };
    let mut builder = ManifestBuilder::new(grid);
    for cell in sources.iter().map(|s| s.cell).collect::<BTreeSet<_>>() {
        builder.add_payload(cell, payload(ENTITIES, content_asset(cell), 4));
    }
    build.add_to_manifest(&mut builder);
    City {
        grid,
        manifest: builder.finish().unwrap(),
        build,
        sources,
    }
}

pub fn content_asset(cell: CellId) -> AssetId {
    AssetId((u128::from(cell.to_bits()) << 2) | 1)
}

pub fn payload(kind: u64, asset: AssetId, bytes: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer: None,
        asset,
        level: 0,
        stored_bytes: bytes,
        raw_bytes: bytes,
    }
}

impl City {
    pub fn io(&self) -> ScriptedIo {
        let mut io = ScriptedIo::new(5);
        for s in &self.sources {
            io.insert(content_asset(s.cell), 0, [0u8; 4]);
        }
        for proxy in &self.build.proxies {
            if !proxy.mesh.is_empty() {
                io.insert(proxy.mesh_id, 0, proxy.mesh.clone());
            }
            io.insert(proxy.desc_id, 0, proxy.desc_bytes.clone());
            if !proxy.atlas.is_empty() {
                io.insert(proxy.atlas_id, 0, proxy.atlas.clone());
            }
        }
        io
    }
}

// ----- streaming -----

/// An activator with nothing to do, and the hold the HLOD runtime asks for.
pub struct Gate<'a> {
    pub hold: &'a dyn Fn(CellId) -> bool,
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

/// Proxies of each `(level, radius)` kept within the radius, shown whatever their size;
/// content loads within `leaf_m` of a source.
pub fn configs(leaf_m: f32, levels: &[(u8, f32)]) -> (PlannerConfig, HlodConfig) {
    let mut load_radius_m = [-1.0f32; 16];
    load_radius_m[0] = leaf_m;
    let mut radius_m = [-1.0f32; 16];
    for &(level, radius) in levels {
        radius_m[usize::from(level)] = radius;
    }
    (
        PlannerConfig {
            load_radius_m,
            lookahead_s: 0.0,
            ..PlannerConfig::default()
        },
        HlodConfig {
            radius_m,
            min_screen_ratio: 0.0,
            ..HlodConfig::default()
        },
    )
}

pub struct Stream {
    pub planner: StreamingPlanner,
    pub streamer: CellStreamer,
    pub hlod: HlodRuntime,
    pub io: ScriptedIo,
    pub tick: u64,
    pub grid: GridDesc,
}

impl Stream {
    pub fn new(city: &City, leaf_m: f32, levels: &[(u8, f32)]) -> Self {
        let (planner, hlod) = configs(leaf_m, levels);
        Self {
            planner: StreamingPlanner::new(planner),
            streamer: CellStreamer::new(
                WorldManifest::open(city.manifest.clone()).unwrap(),
                StreamConfig::default(),
            ),
            hlod: HlodRuntime::new(hlod),
            io: city.io(),
            tick: 0,
            grid: city.grid,
        }
    }

    pub fn step(&mut self, sources: &[PlannerSource]) {
        self.tick += 1;
        self.io.set_tick(self.tick);
        self.planner.plan(self.tick, sources, &mut self.streamer);
        self.hlod
            .update(self.tick, sources, &self.streamer, &mut self.io);
        let hlod = &self.hlod;
        let hold = |cell: CellId| hlod.holds(cell);
        self.streamer
            .update(self.tick, &mut self.io, &mut Gate { hold: &hold });
    }

    pub fn opacities(&self) -> BTreeMap<CellId, f32> {
        self.hlod
            .shown()
            .iter()
            .map(|d| (d.cell, d.opacity))
            .collect()
    }
}

pub fn player(x: f64, z: f64) -> PlannerSource {
    PlannerSource::new(at(x, 0.0, z), SourcePriority::Player)
}

/// Assets with the city's materials and, once `ready`, the tree's impostor.
pub struct CityAssets {
    pub tree: Option<ImpostorId>,
    pub ready: bool,
    pub asked: u32,
}

impl HlodAssets for CityAssets {
    fn material(&self, material: AssetId) -> MaterialParams {
        match material {
            WALLS => walls(),
            ROOF => roof(),
            LEAVES => leaves(),
            _ => MaterialParams::default(),
        }
    }

    fn impostor(&mut self, asset: AssetId) -> Option<ImpostorId> {
        self.asked += 1;
        (asset == TREE_IMPOSTOR && self.ready)
            .then_some(self.tree)
            .flatten()
    }
}
