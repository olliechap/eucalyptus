//! LGT-22: bakes from cooked content. A generated world of 16 m leaf cells, written as a cooked
//! world (manifest, `static_meshes` and `static_lighting` payloads, cooked meshes), is baked
//! cell by cell through the cook steps: the scene holds the neighbours within the margin, the
//! bytes are the same on any worker count, and a rebake after an edit traces only the cells
//! the edit touches.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_asset_pipeline::{encode_cooked_mesh, MeshIr};
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_lighting::captures::{CaptureBox, CaptureDesc};
use euc_lighting::components::{AreaLight, AreaShape, LightCommon, PointLight};
use euc_lighting_bake::{
    bake_probe_volume, capture_scene, cell_bake_keys, cell_scene, generate_lightmap_uvs,
    BakeContent, BakeError, BakeMaterial, BakeScene, BakeSun, CellBakeSettings, CellBaker,
    LightmapMesh, LightmapSettings, ProbeBakeSettings, StaticLight, StaticLightShape,
    StaticLighting, TimeKey, UvSettings, STATIC_LIGHTING_KIND,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_world::{
    CellId, GridDesc, PayloadRecord, StaticMesh, StaticMeshes, WorldManifest, STATIC_MESHES_KIND,
};
use euc_world_cook::ManifestBuilder;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc-cell-bake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn runner_at(dir: &Path, workers: usize, verify_pct: u32) -> StepRunner {
    StepRunner::new(Arc::new(DerivedDataCache::open(dir, 1 << 32).unwrap()))
        .with_workers(workers)
        .with_verify_pct(verify_pct)
}

const GROUND: AssetId = AssetId(0x6_0001);
const FLOOR: AssetId = AssetId(0x6_0002);
const BOX: AssetId = AssetId(0x6_0003);
const GREY: AssetId = AssetId(0xA_0001);
const RED: AssetId = AssetId(0xA_0002);
const RED_ALBEDO: [f32; 3] = [0.8, 0.1, 0.1];

/// Cooked content in memory, as a cook leaves it.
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
    fn material(&self, material: AssetId) -> Result<BakeMaterial, String> {
        match material {
            AssetId::NONE | GREY => Ok(BakeMaterial::diffuse([0.5; 3])),
            RED => Ok(BakeMaterial::diffuse(RED_ALBEDO).solid()),
            _ => Err("no such material".into()),
        }
    }
}

fn cooked(positions: Vec<[f32; 3]>, indices: Vec<u32>, uv1: Vec<[f32; 2]>) -> Vec<u8> {
    encode_cooked_mesh(&MeshIr {
        name: "m".into(),
        normals: positions.iter().map(|_| [0.0, 1.0, 0.0]).collect(),
        positions,
        indices,
        uv1,
        ..MeshIr::default()
    })
    .unwrap()
}

/// A unit cube's six faces from (0, 0, 0) to (1, 1, 1), unindexed.
fn unit_box() -> Vec<u8> {
    let mut s = BakeScene::default();
    let m = s.material(BakeMaterial::diffuse([0.5; 3]));
    s.cuboid([0.0; 3], [1.0; 3], m);
    let positions: Vec<[f32; 3]> = s.triangles.iter().flatten().copied().collect();
    let n = positions.len() as u32;
    cooked(positions, (0..n).collect(), Vec::new())
}

fn grid() -> GridDesc {
    GridDesc::new(16.0, 3, 4, 64.0).unwrap()
}

fn leaf(x: u32) -> CellId {
    CellId::new(0, x, 8, 0).unwrap()
}

/// Cells A and B side by side, C four cells further on.
const A: u32 = 8;
const B: u32 = 9;
const C: u32 = 13;

fn corner(cell: CellId) -> WorldPos {
    let b = cell.bounds(&grid());
    WorldPos(DVec3::new(b.min.0.x, 0.0, b.min.0.z))
}

fn at(cell: CellId, x: f32, y: f32, z: f32) -> WorldPos {
    corner(cell).offset(Vec3::new(x, y, z))
}

fn placed(mesh: AssetId, material: AssetId, position: WorldPos, scale: Vec3) -> StaticMesh {
    StaticMesh {
        mesh,
        material,
        position,
        rotation: Quat::IDENTITY,
        scale,
        flags: 0,
    }
}

/// What the world holds; `wall_z` moves A's wall, the edit of the rebake test.
struct World {
    wall_z: f32,
    /// A second capture in A whose box reaches C, four cells on (LGT-27).
    far_capture: bool,
    /// A post in C this far along it, the edit of the capture rebake test.
    post_x: Option<f32>,
}

impl World {
    fn at(wall_z: f32) -> Self {
        Self {
            wall_z,
            far_capture: false,
            post_x: None,
        }
    }

    fn build(&self) -> (Vec<u8>, Content) {
        let grid = grid();
        let mut content = Content::default();
        content.meshes.insert(
            GROUND,
            cooked(
                vec![
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                ],
                vec![0, 1, 2, 0, 2, 3],
                Vec::new(),
            ),
        );
        let floor = LightmapMesh::grid([4.0, 4.0], 2);
        let lit = generate_lightmap_uvs(&floor, &UvSettings::default())
            .unwrap()
            .apply(&floor);
        content.meshes.insert(
            FLOOR,
            cooked(
                lit.positions.clone(),
                lit.indices.clone(),
                lit.uvs.clone().unwrap(),
            ),
        );
        content.meshes.insert(BOX, unit_box());

        let mut manifest = ManifestBuilder::new(grid);
        let mut next = 0x10_0000u128;
        let mut add =
            |manifest: &mut ManifestBuilder, content: &mut Content, cell, kind, bytes: Vec<u8>| {
                next += 1;
                let asset = AssetId(next);
                manifest.add_payload(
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
                manifest.include_height(cell, 0.0, 3.0);
                content.payloads.insert(asset, bytes);
            };
        let ground = |cell| {
            placed(
                GROUND,
                GREY,
                at(cell, 0.0, 0.0, 0.0),
                Vec3::new(16.0, 1.0, 16.0),
            )
        };
        for x in [A, B, C] {
            let cell = leaf(x);
            let mut meshes = vec![ground(cell)];
            if let (C, Some(px)) = (x, self.post_x) {
                meshes.push(placed(
                    BOX,
                    GREY,
                    at(cell, px, 0.0, 8.0),
                    Vec3::new(0.5, 2.0, 0.5),
                ));
            }
            if x == A {
                // A lightmapped floor slab, and a red wall that crosses into B.
                meshes.push(placed(
                    FLOOR,
                    GREY,
                    at(cell, 4.0, 0.01, 4.0),
                    Vec3::new(1.0, 1.0, 1.0),
                ));
                meshes.push(placed(
                    BOX,
                    RED,
                    at(cell, 15.0, 0.0, self.wall_z),
                    Vec3::new(1.5, 3.0, 4.0),
                ));
            }
            let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
            add(&mut manifest, &mut content, cell, STATIC_MESHES_KIND, bytes);
        }
        // A box placed at level 1, over A and B.
        let parent = leaf(A).parent().unwrap();
        let bytes = StaticMeshes {
            cell: parent,
            meshes: vec![placed(
                BOX,
                GREY,
                at(leaf(A), 14.0, 0.0, 1.0),
                Vec3::new(4.0, 1.0, 1.0),
            )],
        }
        .encode()
        .unwrap();
        add(
            &mut manifest,
            &mut content,
            parent,
            STATIC_MESHES_KIND,
            bytes,
        );

        // A lamp and a capture in A; a one-sided panel in B.
        let lamp = StaticLight::point(
            at(leaf(A), 6.0, 2.5, 6.0),
            &LightCommon::default(),
            &PointLight::default(),
        );
        let capture = CaptureDesc::new(
            at(leaf(A), 8.0, 1.5, 8.0),
            CaptureBox::axis_aligned(at(leaf(A), 8.0, 1.5, 8.0), Vec3::new(8.0, 1.5, 8.0)),
        )
        .with_face_size(8);
        let mut captures = vec![capture];
        if self.far_capture {
            captures.push(far_capture());
        }
        let lighting = StaticLighting::new(vec![lamp], captures).encode().unwrap();
        add(
            &mut manifest,
            &mut content,
            leaf(A),
            STATIC_LIGHTING_KIND,
            lighting,
        );
        let panel = StaticLight::area(
            at(leaf(B), 8.0, 2.0, 8.0),
            down(),
            &LightCommon::default(),
            &AreaLight::default(),
        );
        let lighting = StaticLighting::new(vec![panel], Vec::new())
            .encode()
            .unwrap();
        add(
            &mut manifest,
            &mut content,
            leaf(B),
            STATIC_LIGHTING_KIND,
            lighting,
        );
        (manifest.finish().unwrap(), content)
    }
}

/// A capture in A whose box runs along the row to C, far past the bake margin.
fn far_capture() -> CaptureDesc {
    CaptureDesc::new(
        at(leaf(A), 8.0, 1.5, 8.0),
        CaptureBox::axis_aligned(at(leaf(A), 46.0, 1.5, 8.0), Vec3::new(38.0, 1.5, 4.0)),
    )
    .with_face_size(8)
}

/// A light turned to shine down (its local −Z to world −Y).
fn down() -> Quat {
    Quat::from_axis_angle(Vec3::new(1.0, 0.0, 0.0), -std::f32::consts::FRAC_PI_2)
}

fn sunny() -> TimeKey {
    TimeKey {
        sun: Some(BakeSun {
            direction: [0.0, 0.8, 0.6],
            illuminance: [10.0; 3],
        }),
        sky_upper: [0.3, 0.4, 0.6],
        sky_lower: [0.05; 3],
    }
}

/// Few rays and samples: the file runs in seconds.
fn quick(keys: Vec<TimeKey>) -> CellBakeSettings {
    let mut s = CellBakeSettings::new(keys);
    s.rays_per_probe = 16;
    s.margin_m = 4.0;
    s.lightmap = Some(LightmapSettings::new().with_density(2.0).with_samples(4));
    s.capture_samples = 1;
    s
}

#[test]
fn the_payload_reads_back_and_refuses_damage() {
    let dim = StaticLight::point(
        WorldPos::ORIGIN,
        &LightCommon::default(),
        &PointLight {
            intensity_lm: 10.0,
            ..PointLight::default()
        },
    );
    let bright = StaticLight::area(
        WorldPos(DVec3::new(1.0e5, 2.0, -3.0e4)),
        down(),
        &LightCommon::default(),
        &AreaLight {
            shape: AreaShape::Disc { radius: 0.5 },
            ..AreaLight::default()
        },
    );
    let lighting = StaticLighting::new(vec![dim, bright], Vec::new());
    // Brightest first, whatever order they came in.
    assert_eq!(lighting.lights[0], bright);
    assert_eq!(StaticLighting::new(vec![bright, dim], Vec::new()), lighting);
    let bytes = lighting.encode().unwrap();
    assert_eq!(StaticLighting::decode(&bytes).unwrap(), lighting);
    for cut in 0..bytes.len() {
        assert!(StaticLighting::decode(&bytes[..cut]).is_err(), "{cut}");
    }
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x80;
        // Every flip is refused or reads as a payload whose one encoding is the flipped
        // bytes (a sign of zero, say); none panics.
        if let Ok(other) = StaticLighting::decode(&bad) {
            assert_eq!(other.encode().unwrap(), bad, "{i}");
        }
    }
    // Out of order is not the payload's encoding.
    let swapped = StaticLighting {
        lights: vec![dim, bright],
        captures: Vec::new(),
    };
    assert!(matches!(swapped.encode(), Err(BakeError::BadScene(_))));
    let mut wrong = bright;
    wrong.shape = StaticLightShape::Rect {
        width: 0.0,
        height: 1.0,
    };
    assert!(StaticLighting::new(vec![wrong], Vec::new())
        .encode()
        .is_err());
}

#[test]
fn the_scene_holds_the_neighbours_within_the_margin() {
    let (bytes, content) = World::at(6.0).build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let settings = quick(vec![sunny()]);
    let scene = |x| cell_scene(&manifest, &content, leaf(x), &settings).unwrap();
    let (ca, cb, cc) = (scene(A), scene(B), scene(C));
    let (a, b, c) = (&ca.scene, &cb.scene, &cc.scene);
    let red = |s: &BakeScene| {
        let m = s.materials.iter().position(|m| m.albedo == RED_ALBEDO);
        m.map_or(0, |m| {
            s.triangle_material
                .iter()
                .filter(|t| **t as usize == m)
                .count()
        })
    };
    // A's wall is in A's scene whole and in B's, which it crosses into; not in C's.
    assert_eq!(red(a), 12);
    assert_eq!(red(b), 12);
    assert_eq!(red(c), 0);
    // The level 1 box is in A's and B's scenes (as is the wall, both grey or red boxes).
    let grey = |s: &BakeScene| {
        s.materials
            .iter()
            .position(|m| m.albedo == [0.5; 3])
            .unwrap()
    };
    let grey_tris = |s: &BakeScene| {
        s.triangle_material
            .iter()
            .filter(|t| **t as usize == grey(s))
            .count()
    };
    // A: its ground (2), B's ground (2), the floor slab (8), the level 1 box (12).
    assert_eq!(grey_tris(a), 2 + 2 + 8 + 12);
    // C: its own ground only.
    assert_eq!(c.triangles.len(), 2);
    assert_eq!(cc.own_triangles, 2);
    // A's lamp lights A; B's panel is beyond A's margin, A's lamp beyond B's.
    assert_eq!(a.points.len(), 1);
    assert!(b.points.is_empty());
    let emissive = |s: &BakeScene| {
        s.materials
            .iter()
            .filter(|m| m.emission != [0.0; 3])
            .count()
    };
    assert_eq!(emissive(a), 0);
    assert_eq!(emissive(b), 1);
    // Every scene is placed at its cell's centre, so a far cell keeps its precision.
    let centre = leaf(C).bounds(&grid()).center();
    assert_eq!(c.origin.0.x, centre.0.x);
    assert_eq!(c.origin.0.z, centre.0.z);
    // A cell not in the manifest is refused.
    assert!(cell_scene(&manifest, &content, leaf(3), &settings).is_err());
}

/// One light 1 m above the scene's origin, shining down, and nothing else; its probes 1 m
/// below and 1 m above it.
fn panel_probes(two_sided: bool) -> (f32, f32) {
    let grid = grid();
    let cell = leaf(A);
    let light = StaticLight {
        two_sided,
        ..StaticLight::area(
            at(cell, 8.0, 2.5, 8.0),
            down(),
            &LightCommon::default(),
            &AreaLight::default(),
        )
    };
    let bytes = StaticLighting::new(vec![light], Vec::new())
        .encode()
        .unwrap();
    let mut content = Content::default();
    content.payloads.insert(AssetId(1), bytes.clone());
    let mut manifest = ManifestBuilder::new(grid);
    manifest.add_payload(
        cell,
        PayloadRecord {
            kind: STATIC_LIGHTING_KIND,
            layer: None,
            asset: AssetId(1),
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        },
    );
    manifest.include_height(cell, 0.0, 3.0);
    let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    let dark = TimeKey {
        sun: None,
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
    };
    let built = cell_scene(&manifest, &content, cell, &quick(vec![dark])).unwrap();
    let below = at(cell, 8.0, 1.5, 8.0);
    let probes = ProbeBakeSettings::new(below, 2.0, [1, 2, 1]).with_rays(512);
    let volume = bake_probe_volume(&built.scene, &probes).unwrap();
    let up = volume.probes[0].irradiance(Vec3::new(0.0, 1.0, 0.0))[1];
    let down = volume.probes[1].irradiance(Vec3::new(0.0, -1.0, 0.0))[1];
    (up, down)
}

#[test]
fn a_one_sided_area_light_is_dark_behind() {
    let (front, back) = panel_probes(false);
    assert!(front > 10.0, "front {front}");
    assert!(back < front * 1e-3, "back {back} of front {front}");
    let (front2, back2) = panel_probes(true);
    assert!(
        back2 > front2 * 0.5,
        "two-sided: back {back2} of front {front2}"
    );
    // The twin only darkens the back: the front sees the same light within the noise.
    assert!(
        (front2 - front).abs() < front * 0.1,
        "{front2} against {front}"
    );
}

#[test]
fn probe_spacing_adapts_to_the_budget() {
    let (bytes, content) = World::at(6.0).build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let mut settings = quick(vec![sunny()]);
    let probes = |s: &CellBakeSettings| cell_scene(&manifest, &content, leaf(A), s).unwrap().probes;
    // 16 m at 2 m: 8 across; 3 m tall and a spacing above it: 3 high.
    let fine = probes(&settings);
    assert_eq!((fine.spacing_m, fine.dims), (2.0, [8, 3, 8]));
    // A smaller budget doubles the spacing until it fits.
    settings.max_probes = 100;
    let coarse = probes(&settings);
    assert_eq!((coarse.spacing_m, coarse.dims), (4.0, [4, 2, 4]));
    settings.max_probes = 8;
    let widest = probes(&settings);
    assert_eq!((widest.spacing_m, widest.dims), (8.0, [2, 2, 2]));
    settings.max_probes = 2;
    assert!(cell_scene(&manifest, &content, leaf(A), &settings).is_err());
    // Probes are centred in their grid cells.
    let origin = fine.origin.0;
    let c = corner(leaf(A)).0;
    assert_eq!((origin.x - c.x, origin.y, origin.z - c.z), (1.0, 1.0, 1.0));

    // A cell without geometry of its own takes the widest spacing.
    let grid = grid();
    let mut empty = ManifestBuilder::new(grid);
    let bytes = StaticLighting::new(Vec::new(), Vec::new())
        .encode()
        .unwrap();
    let mut content = Content::default();
    content.payloads.insert(AssetId(7), bytes.clone());
    empty.add_payload(
        leaf(A),
        PayloadRecord {
            kind: STATIC_LIGHTING_KIND,
            layer: None,
            asset: AssetId(7),
            level: 0,
            stored_bytes: bytes.len() as u32,
            raw_bytes: bytes.len() as u32,
        },
    );
    let empty = WorldManifest::open(empty.finish().unwrap()).unwrap();
    let built = cell_scene(&empty, &content, leaf(A), &quick(vec![sunny()])).unwrap();
    assert_eq!(built.probes.spacing_m, 8.0);
}

#[test]
fn receivers_are_the_cells_lightmapped_instances() {
    let (bytes, content) = World::at(6.0).build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let settings = quick(vec![sunny()]);
    let a = cell_scene(&manifest, &content, leaf(A), &settings).unwrap();
    // The floor slab, the second of A's static meshes; the ground and the wall have no uv1.
    assert_eq!(a.receiver_instances, vec![1]);
    assert_eq!(a.receivers.meshes.len(), 1);
    assert_eq!(a.receivers.instances.len(), 1);
    assert!(a.receivers.meshes[0].uvs.is_some());
    // B has none of its own, and A's floor is not B's to light.
    let b = cell_scene(&manifest, &content, leaf(B), &settings).unwrap();
    assert!(b.receiver_instances.is_empty());
    assert_eq!(a.captures.len(), 1);
    assert!(b.captures.is_empty());
}

#[test]
fn a_world_bake_is_the_same_bytes_on_any_worker_count() {
    let (bytes, content) = World::at(6.0).build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let settings = quick(vec![sunny()]);
    let (d4, d1) = (scratch("w4"), scratch("w1"));
    let (four, one) = (runner_at(&d4, 4, 100), runner_at(&d1, 1, 0));
    let bake = |runner: &StepRunner| {
        CellBaker {
            runner,
            content: &content,
        }
        .bake_world(&manifest, &settings)
        .unwrap()
    };
    let (x, y) = (bake(&four), bake(&one));
    // The three leaf cells, in manifest order; the level 1 cell bakes nothing of its own.
    assert_eq!(x.iter().map(|c| c.cell).collect::<Vec<_>>().len(), 3);
    for (p, q) in x.iter().zip(&y) {
        assert_eq!(p.cell, q.cell);
        assert_eq!(p.mismatches(), 0);
        assert!(p.probes.iter().all(|c| c.verified == Some(true)));
        let bytes = |c: &euc_lighting_bake::CellBake| {
            let mut all: Vec<&Vec<u8>> = c.probes.iter().map(|p| &p.bytes).collect();
            all.extend(c.lightmaps.iter().map(|l| &l.bytes));
            all.extend(c.captures.iter().map(|l| &l.bytes));
            all.into_iter().cloned().collect::<Vec<_>>()
        };
        assert_eq!(bytes(p), bytes(q), "cell {}", p.cell);
    }
    let a = &x[x.iter().position(|c| c.cell == leaf(A)).unwrap()];
    assert_eq!(
        (a.probes.len(), a.lightmaps.len(), a.captures.len()),
        (1, 1, 1)
    );
    assert_eq!(a.lightmaps[0].lightmap.rects.len(), 1);
    let _ = (std::fs::remove_dir_all(d4), std::fs::remove_dir_all(d1));
}

#[test]
fn a_rebake_after_an_edit_traces_only_the_cells_it_touches() {
    let dir = scratch("edit");
    let runner = runner_at(&dir, 2, 0);
    let settings = quick(vec![sunny()]);
    let bake = |world: &World| {
        let (bytes, content) = world.build();
        let manifest = WorldManifest::open(bytes).unwrap();
        CellBaker {
            runner: &runner,
            content: &content,
        }
        .bake_world(&manifest, &settings)
        .unwrap()
    };
    let first = bake(&World::at(6.0));
    assert!(first.iter().all(|c| c.cache_hits() == 0));
    // The same world again: every step from the cache.
    let again = bake(&World::at(6.0));
    assert!(again.iter().all(|c| c.cache_hits() == c.steps()));
    // Move the wall: A and B, whose scenes hold it, bake again; C reads every step.
    let moved = bake(&World::at(7.0));
    let cell = |x| moved.iter().find(|c| c.cell == leaf(x)).unwrap();
    assert_eq!(cell(A).cache_hits(), 0);
    assert_eq!(cell(B).cache_hits(), 0);
    assert_eq!(cell(C).cache_hits(), cell(C).steps());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn each_time_key_bakes_its_own_volume() {
    let (bytes, content) = World::at(6.0).build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let night = TimeKey {
        sun: None,
        sky_upper: [0.01, 0.01, 0.03],
        sky_lower: [0.0; 3],
    };
    let mut settings = quick(vec![sunny(), night]);
    settings.capture_samples = 0;
    let dir = scratch("keys");
    let runner = runner_at(&dir, 2, 0);
    let baked = CellBaker {
        runner: &runner,
        content: &content,
    }
    .bake_cell(&manifest, leaf(A), &settings)
    .unwrap();
    assert_eq!(baked.probes.len(), 2);
    assert_eq!(baked.lightmaps.len(), 2);
    assert!(baked.captures.is_empty());
    assert_ne!(baked.probes[0].bytes, baked.probes[1].bytes);
    // Day is brighter than night everywhere the probes see.
    let lum = |v: &euc_lighting::ProbeVolume| -> f32 {
        v.probes
            .iter()
            .map(|p| p.irradiance(Vec3::new(0.0, 1.0, 0.0))[1])
            .sum()
    };
    assert!(lum(&baked.probes[0].volume) > lum(&baked.probes[1].volume) * 10.0);
    // Leaves only; more than eight keys, or none, are refused.
    let runner_ref = &runner;
    let baker = CellBaker {
        runner: runner_ref,
        content: &content,
    };
    assert!(baker
        .bake_cell(&manifest, leaf(A).parent().unwrap(), &settings)
        .is_err());
    settings.keys = vec![sunny(); 9];
    assert!(baker.bake_cell(&manifest, leaf(A), &settings).is_err());
    settings.keys.clear();
    assert!(baker.bake_cell(&manifest, leaf(A), &settings).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn settings_read_from_the_project() {
    let project = scratch("settings");
    let keys = vec![sunny()];
    // No file: the defaults.
    assert_eq!(
        CellBakeSettings::load(keys.clone(), &project).unwrap(),
        CellBakeSettings::new(keys.clone())
    );
    let path = project.join("config/lighting-gi.ron");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!(
            "{{\n    \"{}\": 1.0,\n    \"{}\": 4.0,\n    \"{}\": 5000,\n    \"{}\": 256,\n    \
             \"{}\": 1000.0,\n    \"{}\": 8.0,\n    \"{}\": 1024,\n}}\n",
            cell_bake_keys::PROBE_MIN_SPACING_M,
            cell_bake_keys::PROBE_MAX_SPACING_M,
            cell_bake_keys::MAX_PROBES_PER_CELL,
            cell_bake_keys::RAYS_PER_PROBE,
            cell_bake_keys::MARGIN_M,
            cell_bake_keys::LIGHTMAP_TEXELS_PER_M,
            cell_bake_keys::LIGHTMAP_MAX_SIZE,
        ),
    )
    .unwrap();
    let s = CellBakeSettings::load(keys, &project).unwrap();
    assert_eq!((s.min_spacing_m, s.max_spacing_m), (1.0, 4.0));
    assert_eq!((s.max_probes, s.rays_per_probe), (5000, 256));
    // Clamped to its declared range.
    assert_eq!(s.margin_m, 256.0);
    let lightmap = s.lightmap.unwrap();
    assert_eq!((lightmap.texels_per_m, lightmap.max_size), (8.0, 1024));
    let _ = std::fs::remove_dir_all(project);
}

/// LGT-27: a capture's scene is the content its box reaches, from any cell: the far capture's
/// holds C's ground (four cells on, past the margin), which A's cell scene does not, and its
/// origin is the capture's position.
#[test]
fn a_capture_sees_the_neighbours_its_box_reaches() {
    let world = World {
        far_capture: true,
        ..World::at(6.0)
    };
    let (bytes, content) = world.build();
    let manifest = WorldManifest::open(bytes).unwrap();
    let settings = quick(vec![sunny()]);
    let cell = cell_scene(&manifest, &content, leaf(A), &settings).unwrap();
    assert_eq!(cell.captures.len(), 2);
    let far = capture_scene(&manifest, &content, &far_capture(), &settings).unwrap();
    let near = capture_scene(&manifest, &content, &cell.captures[0], &settings).unwrap();
    // Only C's ground lies wholly past C's near edge, 80 m along A.
    let reaches_c = |s: &BakeScene| {
        let x0 = corner(leaf(C)).relative_to(s.origin).x;
        s.triangles
            .iter()
            .any(|t| t.iter().all(|p| p[0] >= x0 - 1e-3))
    };
    assert!(reaches_c(&far), "the far capture's scene holds C");
    assert!(!reaches_c(&near));
    assert!(!reaches_c(&cell.scene));
    assert_eq!(far.origin, far_capture().position);
    // The far scene holds A's lamp (within its reach) as the cell's does.
    assert_eq!(far.points.len(), 1);
    // A capture's scene is the same bytes each time.
    let again = capture_scene(&manifest, &content, &far_capture(), &settings).unwrap();
    assert_eq!(far, again);
}

/// LGT-27: an edit traces again only the captures whose scene it reaches. A post put in C is in
/// the far capture's reach only: A's probes, lightmap and near capture come from the cache, the
/// far capture is baked again (and C, whose own scene it is in).
#[test]
fn a_rebake_traces_only_the_captures_an_edit_reaches() {
    let dir = scratch("capture-edit");
    let runner = runner_at(&dir, 2, 0);
    let settings = quick(vec![sunny()]);
    let bake = |world: &World| {
        let (bytes, content) = world.build();
        let manifest = WorldManifest::open(bytes).unwrap();
        CellBaker {
            runner: &runner,
            content: &content,
        }
        .bake_cell(&manifest, leaf(A), &settings)
        .unwrap()
    };
    let world = |post_x| World {
        far_capture: true,
        post_x,
        ..World::at(6.0)
    };
    let first = bake(&world(None));
    assert_eq!(first.captures.len(), 2);
    assert!(first.captures.iter().all(|c| !c.cache_hit));
    let moved = bake(&world(Some(4.0)));
    assert!(moved.probes.iter().all(|p| p.cache_hit));
    assert!(moved.lightmaps.iter().all(|l| l.cache_hit));
    assert!(
        moved.captures[0].cache_hit,
        "the near capture is not reached"
    );
    assert!(
        !moved.captures[1].cache_hit,
        "the far capture sees the post"
    );
    assert!(moved.captures[1].key != first.captures[1].key);
    let _ = std::fs::remove_dir_all(dir);
}
