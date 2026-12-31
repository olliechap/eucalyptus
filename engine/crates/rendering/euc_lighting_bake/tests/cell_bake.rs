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
    area_light, bake_probe_volume, baked_interior_payloads, capture_scene, cell_bake_keys,
    cell_scene, generate_lightmap_uvs, interior_scene, point_light, static_capture, BakeContent,
    BakeMaterial, BakeScene, BakeSun, CellBakeSettings, CellBaker, InteriorBake, LightmapMesh,
    LightmapSettings, ProbeBakeSettings, StaticLight, StaticLightShape, StaticLighting, TimeKey,
    UvSettings, STATIC_LIGHTING_KIND,
};
use euc_math::{DAabb, DVec3, Quat, Vec3, WorldPos};
use euc_world::{
    CellId, GridDesc, InteriorId, PayloadRecord, PortalId, PortalKind, PortalRecord, StaticMesh,
    StaticMeshes, WorldManifest, STATIC_MESHES_KIND,
};
use euc_world_cook::{InteriorDesc, ManifestBuilder};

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
const BLACK: AssetId = AssetId(0xA_0003);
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
            BLACK => Ok(BakeMaterial::diffuse([0.0; 3]).solid()),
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
        let lamp = point_light(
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
        let lighting =
            StaticLighting::new(vec![lamp], captures.iter().map(static_capture).collect())
                .encode()
                .unwrap();
        add(
            &mut manifest,
            &mut content,
            leaf(A),
            STATIC_LIGHTING_KIND,
            lighting,
        );
        let panel = area_light(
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
    let dim = point_light(
        WorldPos::ORIGIN,
        &LightCommon::default(),
        &PointLight {
            intensity_lm: 10.0,
            ..PointLight::default()
        },
    );
    let bright = area_light(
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
    assert!(matches!(
        swapped.encode(),
        Err(euc_world::WorldError::BadStaticLighting(_))
    ));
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
    let light = StaticLight {
        two_sided,
        ..area_light(
            at(leaf(A), 8.0, 2.5, 8.0),
            down(),
            &LightCommon::default(),
            &AreaLight::default(),
        )
    };
    light_probes(light, Vec::new())
}

/// The light from above 1 m below `light`, at 2.5 m over the cell's middle, and that from below 1 m
/// above it, with these meshes and nothing else.
fn light_probes(light: StaticLight, meshes: Vec<StaticMesh>) -> (f32, f32) {
    let grid = grid();
    let cell = leaf(A);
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
    if !meshes.is_empty() {
        content.meshes.insert(BOX, unit_box());
        let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
        manifest.add_payload(
            cell,
            PayloadRecord {
                kind: STATIC_MESHES_KIND,
                layer: None,
                asset: AssetId(2),
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        content.payloads.insert(AssetId(2), bytes);
    }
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

/// LGT-68's review: a point light's direct light is left out of the bake, so a game sets it too; a
/// disc is baked whole, so a game must not. In a black room there is no other light.
#[test]
fn only_an_area_lights_direct_light_is_baked() {
    let cell = leaf(A);
    let low = at(cell, 5.0, 0.0, 5.0);
    let slabs = || {
        let slabs = House::slabs().into_iter();
        slabs
            .map(|(corner, size)| placed(BOX, BLACK, low.offset(corner), size))
            .collect()
    };
    let place = at(cell, 8.0, 2.5, 8.0);
    let common = LightCommon::default();
    let point = point_light(place, &common, &PointLight::default());
    assert_eq!(light_probes(point, slabs()), (0.0, 0.0));
    let disc = AreaLight {
        shape: AreaShape::Disc { radius: 0.2 },
        ..AreaLight::default()
    };
    let (below, _) = light_probes(area_light(place, down(), &common, &disc), slabs());
    assert!(below > 1.0, "{below}");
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

/// The room of the interior tests (WPART-46).
const ROOM: InteriorId = InteriorId(7);
/// The room four cells away, in C.
const FAR_ROOM: InteriorId = InteriorId(9);

#[derive(Clone, Copy, PartialEq)]
enum Walls {
    /// The room's meshes are the interior's.
    Interior,
    /// They are base content of the host, and there is no interior.
    Host,
    /// The interior has everything but its six slabs.
    None,
}

/// Cells A, B and C with their ground, and a sealed room in A: 6 m square and 4 m high, of six
/// 0.25 m slabs that overlap at the edges, with a lightmapped floor in it.
#[derive(Clone, Copy)]
struct House {
    walls: Walls,
    /// The height of the room's underside.
    base: f32,
    /// How high the cells' own content reaches.
    content_top: f32,
    /// A small panel 3 m above the middle of the room's lightmapped floor, shining down, and a
    /// point lamp half a metre under it, in A's payload.
    lamp: bool,
    /// The lightmapped floor.
    floor: bool,
    /// What the room is made of.
    material: AssetId,
    /// A crate in the room, this far along it.
    crate_x: Option<f32>,
    /// A cube of this size with its low corner here in the room.
    block: Option<(Vec3, f32)>,
    /// The same room again in C, always with the same crate.
    far_room: bool,
    /// The lamp is in a payload of the interior's own.
    lamp_on_interior: bool,
    /// Point lamps in A's payload: where, from the room's low corner, and their lumens.
    lamps: &'static [([f32; 3], f32)],
}

const HOUSE: House = House {
    walls: Walls::Interior,
    base: 0.0,
    content_top: 4.0,
    lamp: false,
    floor: true,
    material: RED,
    crate_x: None,
    block: None,
    far_room: false,
    lamp_on_interior: false,
    lamps: &[],
};

/// How far the lightmapped floor is above the room's underside: on its floor slab.
const FLOOR_Y: f32 = 0.26;

impl House {
    /// The six slabs, a corner and a size each, from the room's low corner.
    fn slabs() -> [(Vec3, Vec3); 6] {
        let (w, h, t) = (6.0, 4.0, 0.25);
        let v = Vec3::new;
        [
            (v(0.0, 0.0, 0.0), v(w, t, w)),
            (v(0.0, h - t, 0.0), v(w, t, w)),
            (v(0.0, 0.0, 0.0), v(t, h, w)),
            (v(w - t, 0.0, 0.0), v(t, h, w)),
            (v(0.0, 0.0, 0.0), v(w, h, t)),
            (v(0.0, 0.0, w - t), v(w, h, t)),
        ]
    }

    fn low(&self, cell: CellId) -> WorldPos {
        at(cell, 5.0, self.base, 5.0)
    }

    /// The room's meshes in `cell`: the slabs, the crate, then the lightmapped floor.
    fn meshes(&self, cell: CellId, crate_x: Option<f32>) -> Vec<StaticMesh> {
        let low = self.low(cell);
        let mut meshes = Vec::new();
        if self.walls != Walls::None {
            for (corner, size) in Self::slabs() {
                meshes.push(placed(BOX, self.material, low.offset(corner), size));
            }
        }
        if let Some(x) = crate_x {
            let p = low.offset(Vec3::new(x, 0.25, 4.0));
            meshes.push(placed(BOX, self.material, p, Vec3::new(0.5, 0.5, 0.5)));
        }
        if let Some((corner, size)) = self.block {
            let size = Vec3::new(size, size, size);
            meshes.push(placed(BOX, self.material, low.offset(corner), size));
        }
        if self.floor {
            let p = low.offset(Vec3::new(1.0, FLOOR_Y, 1.0));
            meshes.push(placed(FLOOR, self.material, p, Vec3::ONE));
        }
        meshes
    }

    fn build(&self) -> (WorldManifest<Vec<u8>>, Content) {
        let (_, mut content) = World::at(6.0).build();
        content.payloads.clear();
        let mut manifest = ManifestBuilder::new(grid());
        let mut next = 0x20_0000u128;
        let mut put = |content: &mut Content, kind, bytes: Vec<u8>| {
            next += 1;
            let record = PayloadRecord {
                kind,
                layer: None,
                asset: AssetId(next),
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            };
            content.payloads.insert(record.asset, bytes);
            record
        };
        let over_floor = |y| self.low(leaf(A)).offset(Vec3::new(3.0, FLOOR_Y + y, 3.0));
        let lamp = point_light(
            over_floor(2.5),
            &LightCommon::default(),
            &PointLight::default(),
        );
        let panel = AreaLight {
            shape: AreaShape::Disc { radius: 0.1 },
            ..AreaLight::default()
        };
        let panel = area_light(over_floor(3.0), down(), &LightCommon::default(), &panel);
        let lamp = StaticLighting::new(vec![lamp, panel], Vec::new())
            .encode()
            .unwrap();
        for x in [A, B, C] {
            let cell = leaf(x);
            let mut meshes = vec![placed(
                GROUND,
                GREY,
                at(cell, 0.0, 0.0, 0.0),
                Vec3::new(16.0, 1.0, 16.0),
            )];
            if x == A && self.walls == Walls::Host {
                meshes.extend(self.meshes(cell, self.crate_x));
            }
            let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
            let record = put(&mut content, STATIC_MESHES_KIND, bytes);
            manifest.add_payload(cell, record);
            manifest.include_height(cell, 0.0, self.content_top);
        }
        if self.lamp {
            let record = put(&mut content, STATIC_LIGHTING_KIND, lamp.clone());
            manifest.add_payload(leaf(A), record);
        }
        if !self.lamps.is_empty() {
            let lamp = |([x, y, z], intensity_lm): ([f32; 3], f32)| {
                let light = PointLight {
                    intensity_lm,
                    ..PointLight::default()
                };
                let p = self.low(leaf(A)).offset(Vec3::new(x, y, z));
                point_light(p, &LightCommon::default(), &light)
            };
            let lamps = self.lamps.iter().map(|l| lamp(*l)).collect();
            let bytes = StaticLighting::new(lamps, Vec::new()).encode().unwrap();
            let record = put(&mut content, STATIC_LIGHTING_KIND, bytes);
            manifest.add_payload(leaf(A), record);
        }
        let mut rooms = Vec::new();
        if self.walls != Walls::Host {
            rooms.push((ROOM, A, self.crate_x));
        }
        if self.far_room {
            rooms.push((FAR_ROOM, C, Some(2.0)));
        }
        for (id, x, crate_x) in rooms {
            let cell = leaf(x);
            let low = self.low(cell);
            manifest.add_interior(InteriorDesc {
                id,
                bounds: DAabb {
                    min: low,
                    max: low.offset(Vec3::new(6.0, 4.0, 6.0)),
                },
            });
            manifest.add_portal(PortalRecord {
                id: PortalId(id.0),
                from: id,
                to: None,
                kind: PortalKind::Door,
                flags: 0,
                door: None,
                centre: low.offset(Vec3::new(3.0, 1.0, 0.0)),
                normal: [0.0, 0.0, -1.0],
                half_extents: [0.5, 1.0],
            });
            let meshes = self.meshes(cell, crate_x);
            let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
            let record = put(&mut content, STATIC_MESHES_KIND, bytes);
            manifest.add_interior_payload(id, record);
        }
        if self.lamp_on_interior {
            let record = put(&mut content, STATIC_LIGHTING_KIND, lamp);
            manifest.add_interior_payload(ROOM, record);
        }
        let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
        assert_eq!(manifest.interiors().len(), {
            usize::from(self.walls != Walls::Host) + usize::from(self.far_room)
        });
        (manifest, content)
    }
}

/// WPART-46: a cell's scene holds the rooms in its reach as it would the same meshes as base
/// content, and a cell out of their reach has the scene it had.
#[test]
fn a_cells_scene_holds_the_rooms_in_its_reach() {
    let mut settings = quick(vec![sunny()]);
    settings.margin_m = 6.0;
    let scene = |walls, x| {
        let (manifest, content) = House { walls, ..HOUSE }.build();
        cell_scene(&manifest, &content, leaf(x), &settings).unwrap()
    };
    let set = |s: &BakeScene| {
        let mut all: Vec<(Vec<u32>, Vec<u32>)> = s
            .triangles
            .iter()
            .zip(&s.triangle_material)
            .map(|(t, m)| {
                let m = &s.materials[*m as usize];
                let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
                (
                    bits(t.as_flattened()),
                    bits(&[m.albedo, m.emission].concat()),
                )
            })
            .collect();
        all.sort();
        all
    };
    // A hosts the room, which ends 5 m from B: within B's margin.
    for x in [A, B] {
        let (room, base) = (scene(Walls::Interior, x), scene(Walls::Host, x));
        assert_eq!(room.scene.origin, base.scene.origin);
        assert_eq!(set(&room.scene), set(&base.scene), "cell {x}");
        assert_eq!(room.probes, base.probes);
    }
    let count = |walls, x| scene(walls, x).scene.triangles.len();
    assert_eq!(count(Walls::Interior, A), count(Walls::None, A) + 6 * 12);
    assert!(count(Walls::Interior, B) > count(Walls::None, B));
    assert_eq!(scene(Walls::Interior, C), scene(Walls::Host, C));
    assert_eq!(scene(Walls::Interior, C).scene.triangles.len(), 2);
}

/// WPART-46: the lighting spec's "Leaking" row, for a probe in the middle of a sealed room.
#[test]
fn probes_in_a_sealed_room_see_no_sky() {
    let mut settings = quick(vec![sunny()]);
    settings.rays_per_probe = 256;
    let light = |walls| {
        let (manifest, content) = House { walls, ..HOUSE }.build();
        let built = cell_scene(&manifest, &content, leaf(A), &settings).unwrap();
        assert_eq!(built.probes.spacing_m, 2.0);
        let volume = bake_probe_volume(&built.scene, &built.probes).unwrap();
        assert_eq!(volume.position(3, 0, 3), at(leaf(A), 7.0, 1.0, 7.0));
        let [nx, ny, _] = volume.dims.map(|d| d as usize);
        let index = 3 + nx * ny * 3;
        assert!(volume.valid[index]);
        volume.probes[index].coeffs[0]
    };
    let (sealed, open) = (light(Walls::Interior), light(Walls::None));
    for c in 0..3 {
        assert!(open[c] > 0.1, "{open:?}");
        assert!(
            sealed[c].abs() <= open[c] * 0.005,
            "{sealed:?} against {open:?}"
        );
    }
}

/// WPART-46: a cell's probes cover a room under its content, from the room's underside up.
#[test]
fn a_basement_gets_probes() {
    let cellar = House {
        base: -6.0,
        content_top: 3.0,
        ..HOUSE
    };
    let grid_of = |house: House| {
        let (manifest, content) = house.build();
        cell_scene(&manifest, &content, leaf(A), &quick(vec![sunny()]))
            .unwrap()
            .probes
    };
    let with = grid_of(cellar);
    // 9 m from -6 m to 3 m, and a spacing above it, at 2 m: six layers.
    assert_eq!((with.spacing_m, with.dims), (2.0, [8, 6, 8]));
    assert_eq!(with.origin.0.y, -5.0);
    // Without the room, the 3 m of the cell's own content.
    let without = grid_of(House {
        walls: Walls::Host,
        ..cellar
    });
    assert_eq!((without.spacing_m, without.dims), (2.0, [8, 3, 8]));
    assert_eq!(without.origin.0.y, 1.0);
}

#[test]
fn a_rooms_receivers_are_its_own() {
    let settings = quick(vec![sunny()]);
    let (manifest, content) = HOUSE.build();
    let room = interior_scene(&manifest, &content, ROOM, &settings).unwrap();
    assert_eq!((room.interior, room.host), (ROOM, leaf(A)));
    // Six slabs, then the lightmapped floor.
    assert_eq!(room.receiver_instances, vec![6]);
    assert_eq!(room.receivers.instances.len(), 1);
    assert_eq!(room.caster_instances, vec![0, 1, 2, 3, 4, 5]);
    // The scene is round the middle of the room.
    assert_eq!(room.scene.origin, at(leaf(A), 8.0, 2.0, 8.0));
    // The floor is not the host's to light, and the host's own ground is its one caster.
    let host = cell_scene(&manifest, &content, leaf(A), &settings).unwrap();
    assert!(host.receiver_instances.is_empty());
    assert_eq!(host.caster_instances, vec![0]);
    assert!(interior_scene(&manifest, &content, InteriorId(8), &settings).is_err());
}

/// WPART-46: a room far under its host's content still has the lamps its host lists for it, and
/// none of the host's meshes.
#[test]
fn a_deep_room_finds_its_lamps() {
    let deep = House {
        base: -20.0,
        content_top: 3.0,
        lamp: true,
        ..HOUSE
    };
    let settings = quick(vec![sunny()]);
    let scene = |house: House| {
        let (manifest, content) = house.build();
        interior_scene(&manifest, &content, ROOM, &settings).unwrap()
    };
    let lit = scene(deep);
    assert_eq!(lit.point_sources, vec![(leaf(A), 0)]);
    // The highest thing in the scene is the room's own roof.
    let top = lit.scene.origin.0.y as f32 + 2.0;
    let highest = lit.scene.triangles.iter().flatten().map(|p| p[1]);
    let highest = highest.fold(f32::MIN, f32::max) + lit.scene.origin.0.y as f32;
    assert!((highest - top).abs() < 1e-3, "{highest} against {top}");
    // Beside the host's ground the same room does hold it.
    let shallow = scene(House { base: 0.0, ..deep });
    assert_eq!(shallow.scene.triangles.len(), lit.scene.triangles.len() + 2);
}

/// LGT-73: few lamps get a shadow channel, so the owner's own come first, then those that can give
/// its box the most light. The numbers are lumens.
#[test]
fn a_rooms_own_lamps_come_first() {
    let settings = quick(vec![sunny()]);
    let order = |lamps, room: bool| -> Vec<f32> {
        let (manifest, content) = House { lamps, ..HOUSE }.build();
        let points = if room {
            let scene = interior_scene(&manifest, &content, ROOM, &settings);
            scene.unwrap().scene.points
        } else {
            let scene = cell_scene(&manifest, &content, leaf(A), &settings);
            scene.unwrap().scene.points
        };
        let lumens = |cd: f32| (cd * 4.0 * std::f32::consts::PI).round();
        points.iter().map(|p| lumens(p.intensity[1])).collect()
    };
    // Five bright lamps past the room's wall and a dim one in it; the nearer of two almost alike first.
    let lamps: &[([f32; 3], f32)] = &[
        ([8.0, 2.0, 1.0], 3000.0),
        ([8.0, 2.0, 2.0], 5000.0),
        ([9.5, 2.0, 3.0], 5001.0),
        ([8.0, 2.0, 4.0], 4000.0),
        ([9.0, 2.0, 5.0], 2000.0),
        ([3.0, 2.0, 3.0], 100.0),
    ];
    assert_eq!(
        order(lamps, true),
        [100.0, 5000.0, 4000.0, 3000.0, 5001.0, 2000.0]
    );
    // For the cell that room's lamp is the last one, and the rest, all within its box, go by their
    // light alone, as before.
    assert_eq!(
        order(lamps, false),
        [5001.0, 5000.0, 4000.0, 3000.0, 2000.0, 100.0]
    );
    // A street lamp 3.5 m off the cell, a dimmer one 1.5 m off, and a bright one in the room.
    let street: &[([f32; 3], f32)] = &[
        ([14.5, 2.0, 3.0], 3000.0),
        ([12.5, 2.0, 3.0], 1000.0),
        ([3.0, 2.0, 3.0], 9000.0),
    ];
    assert_eq!(order(street, false), [1000.0, 3000.0, 9000.0]);
}

fn bake_room(house: House, settings: &CellBakeSettings, name: &str) -> InteriorBake {
    let (manifest, content) = house.build();
    let dir = scratch(name);
    let runner = runner_at(&dir, 2, 0);
    let baker = CellBaker {
        runner: &runner,
        content: &content,
    };
    let baked = baker.bake_interior(&manifest, ROOM, settings).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    baked
}

/// WPART-46: a room's texels hold its panel's light, and their shadow mask sees its point lamp,
/// both from its host's payload. No daylight is in either. (A texel leaves out a point light's
/// direct light, which the resolve adds through the mask, so a panel stands for the lamp in the
/// irradiance.)
#[test]
fn a_rooms_lightmap_holds_its_lamps_light() {
    let mut settings = quick(vec![sunny()]);
    settings.lightmap = Some(LightmapSettings::new().with_density(4.0).with_samples(64));
    let house = House {
        lamp: true,
        material: BLACK,
        ..HOUSE
    };
    let texels = |bake: &InteriorBake| -> Vec<[f32; 3]> {
        let map = &bake.lightmaps[0].lightmap;
        let halves = map.irradiance.level_rgba16f(0).unwrap();
        let channel = |t: &[u8], c: usize| {
            euc_asset_format::f16_to_f32(u16::from_le_bytes([t[c * 2], t[c * 2 + 1]]))
        };
        halves
            .as_chunks::<8>()
            .0
            .iter()
            .map(|t| [0, 1, 2].map(|c| channel(t, c)))
            .collect()
    };
    let lit = bake_room(house, &settings, "lamp");
    let (manifest, content) = house.build();
    let scene = interior_scene(&manifest, &content, ROOM, &settings).unwrap();
    // The mesh's middle vertex is the lamp's foot.
    let mesh = &scene.receivers.meshes[0];
    let foot = mesh
        .positions
        .iter()
        .position(|p| p[0] == 2.0 && p[2] == 2.0)
        .unwrap();
    let uv = mesh.uvs.as_ref().unwrap()[foot];
    let map = &lit.lightmaps[0].lightmap;
    let so = map.scale_offset(0);
    let texel = |k: usize, size: u32| ((uv[k] * so[k] + so[k + 2]) * size as f32) as usize;
    let at_foot = texel(0, map.width) + texel(1, map.height) * map.width as usize;
    let got = texels(&lit)[at_foot];
    // A panel this small is a point: its intensity straight down over the distance squared.
    let mut intensity = [0.0f32; 3];
    for (t, m) in scene
        .scene
        .triangles
        .iter()
        .zip(&scene.scene.triangle_material)
    {
        let [a, b, c] = t.map(|p| Vec3::new(p[0], p[1], p[2]));
        let area = (b - a).cross(c - a).length() * 0.5;
        for (sum, e) in intensity
            .iter_mut()
            .zip(scene.scene.materials[*m as usize].emission)
        {
            *sum += e * area;
        }
    }
    for c in 0..3 {
        let want = intensity[c] / 9.0;
        assert!(want > 0.0);
        assert!((got[c] - want).abs() <= want * 0.06, "{got:?}: {want}");
    }
    // The mask: the sun's channel, then the lamp's.
    let mask = |bake: &InteriorBake| {
        let shadow = &bake.lightmaps[0].lightmap.shadow;
        shadow.level_rgba8(0).unwrap()[at_foot * 4..][..2].to_vec()
    };
    let seen = mask(&lit);
    assert!(seen[0] <= 2 && seen[1] >= 253, "{seen:?}");
    assert_eq!(lit.channel_lights.len(), 1);
    assert_eq!(lit.channel_lights[0].0, leaf(A));
    let lamp_at = at(leaf(A), 8.0, FLOOR_Y + 2.5, 8.0);
    let off = lit.channel_lights[0].2.relative_to(lamp_at);
    assert!(off.length() < 1e-4, "{off:?}");

    // Without the lamp, in full sun: nothing of what open ground gets.
    let dark = bake_room(
        House {
            lamp: false,
            ..house
        },
        &settings,
        "dark",
    );
    let key = sunny();
    let open: [f32; 3] =
        std::array::from_fn(|c| 10.0 * 0.8 + std::f32::consts::PI * key.sky_upper[c]);
    assert!(mask(&dark)[0] <= 2);
    for t in texels(&dark) {
        assert!((0..3).all(|c| t[c] <= open[c] * 0.005), "{t:?} of {open:?}");
    }
}

/// WPART-46: moving a crate in a room traces again the room and the cells round it, and nothing of
/// a cell or a room out of its reach.
#[test]
fn an_edit_in_a_room_retraces_the_room_and_its_neighbourhood() {
    let dir = scratch("room-edit");
    let runner = runner_at(&dir, 2, 0);
    let settings = quick(vec![sunny()]);
    let bake = |x| {
        let house = House {
            crate_x: Some(x),
            far_room: true,
            ..HOUSE
        };
        let (manifest, content) = house.build();
        let baker = CellBaker {
            runner: &runner,
            content: &content,
        };
        (
            baker.bake_world(&manifest, &settings).unwrap(),
            baker.bake_interiors(&manifest, &settings).unwrap(),
        )
    };
    let (cells, rooms) = bake(1.0);
    assert!(cells.iter().all(|c| c.cache_hits() == 0));
    assert_eq!(
        rooms.iter().map(|r| r.interior).collect::<Vec<_>>(),
        [ROOM, FAR_ROOM]
    );
    assert!(rooms.iter().all(|r| (r.steps(), r.cache_hits()) == (2, 0)));
    let (cells, rooms) = bake(2.0);
    let cell = |x| cells.iter().find(|c| c.cell == leaf(x)).unwrap();
    assert_eq!(cell(A).cache_hits(), 0);
    assert_eq!(cell(C).cache_hits(), cell(C).steps());
    assert_eq!(rooms[0].cache_hits(), 0);
    assert_eq!(rooms[1].cache_hits(), rooms[1].steps());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_rooms_bake_is_the_same_bytes_on_any_worker_count() {
    let settings = quick(vec![sunny()]);
    let (manifest, content) = House {
        lamp: true,
        crate_x: Some(1.0),
        ..HOUSE
    }
    .build();
    let bake = |workers, verify_pct| {
        let dir = scratch(&format!("room-w{workers}"));
        let runner = runner_at(&dir, workers, verify_pct);
        let baker = CellBaker {
            runner: &runner,
            content: &content,
        };
        let baked = baker.bake_interior(&manifest, ROOM, &settings).unwrap();
        // Again, all of it from the cache.
        let again = baker.bake_interior(&manifest, ROOM, &settings).unwrap();
        assert_eq!((again.steps(), again.cache_hits()), (2, 2));
        assert_eq!(again.probes[0].bytes, baked.probes[0].bytes);
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!((baked.cache_hits(), baked.mismatches()), (0, 0));
        let world = AssetId(0xe0c4);
        let payloads = baked_interior_payloads(world, &baked, &[Vec3::Y]).unwrap();
        (baked, payloads)
    };
    let ((one, a), (four, b)) = (bake(1, 0), bake(4, 100));
    assert_eq!(one.lightmaps[0].bytes, four.lightmaps[0].bytes);
    assert_eq!(four.lightmaps[0].verified, Some(true));
    assert_eq!(one.probes[0].bytes, four.probes[0].bytes);
    assert_eq!(four.probes[0].verified, Some(true));
    assert_eq!(a, b);
    // The index, and the one key's probes and atlas.
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|p| p.interior == ROOM));
    let index = euc_lighting::BakedCellLighting::decode(&a[0].bytes).unwrap();
    assert_eq!(index.probes.unwrap().dims, [6, 4, 6]);
    let key = euc_lighting::BakedKeyLighting::decode(&a[1].bytes).unwrap();
    assert_eq!(key.probes.as_ref(), Some(&one.probes[0].volume));
    assert_eq!(index.receivers.len(), 1);
    assert_eq!(index.receivers[0].instance, 7);
    assert_eq!(index.casters.len(), 7);
    assert_eq!(index.channel_lights.len(), 1);
    assert_eq!(index.key_assets, vec![a[1].record.asset.0]);
}

#[test]
fn a_room_without_lightmap_uvs_bakes_its_probes() {
    let house = House {
        floor: false,
        ..HOUSE
    };
    let baked = bake_room(house, &quick(vec![sunny()]), "bare");
    assert_eq!((baked.probes.len(), baked.lightmaps.len()), (1, 0));
    assert_eq!(baked.caster_instances.len(), 6);
    let payloads = baked_interior_payloads(AssetId(1), &baked, &[Vec3::Y]).unwrap();
    assert_eq!(payloads.len(), 2);
    let index = euc_lighting::BakedCellLighting::decode(&payloads[0].bytes).unwrap();
    assert!(index.probes.is_some() && index.lightmap.is_none());
    assert!(index.receivers.is_empty() && index.casters.is_empty());
    assert!(baked_interior_payloads(AssetId(1), &baked, &[Vec3::Y; 2]).is_err());
}

/// LGT-67: a room full of stone has no probes of its own.
#[test]
fn a_room_whose_probes_are_all_buried_bakes_nothing() {
    let house = House {
        walls: Walls::None,
        floor: false,
        block: Some((Vec3::new(-1.0, -1.0, -1.0), 8.0)),
        ..HOUSE
    };
    let baked = bake_room(house, &quick(vec![sunny(); 2]), "stone");
    assert_eq!(baked.steps(), 0);
    let payloads = baked_interior_payloads(AssetId(1), &baked, &[Vec3::Y; 2]).unwrap();
    assert!(payloads.is_empty());
}

/// The light each probe of a room holds.
fn room_light(bake: &InteriorBake) -> Vec<f32> {
    let volume = &bake.probes[0].volume;
    assert!(volume.valid.iter().all(|v| *v));
    let light = |sh: &euc_lighting::probes::ShL2| sh.coeffs[0].iter().sum();
    volume.probes.iter().map(light).collect()
}

/// LGT-67: no daylight is in any of a sealed room's probes, nor in those that stood in a crate and
/// were filled.
#[test]
fn a_sealed_rooms_probes_are_dark() {
    let mut settings = quick(vec![sunny()]);
    settings.rays_per_probe = 256;
    let open = House {
        walls: Walls::None,
        ..HOUSE
    };
    let open = room_light(&bake_room(open, &settings, "open"));
    let least = open.iter().copied().fold(f32::MAX, f32::min);
    assert!(least > 0.1, "{open:?}");
    let block = (Vec3::new(1.0, 0.25, 2.75), 2.0);
    for (block, buried) in [(None, 0), (Some(block), 8)] {
        let house = House { block, ..HOUSE };
        let (manifest, content) = house.build();
        let scene = interior_scene(&manifest, &content, ROOM, &settings).unwrap();
        let raw = bake_probe_volume(&scene.scene, &scene.probes).unwrap();
        assert_eq!(raw.valid.iter().filter(|v| !**v).count(), buried);
        let baked = bake_room(house, &settings, "sealed");
        assert_eq!(baked.probes[0].volume.dims, [6, 4, 6]);
        for light in room_light(&baked) {
            assert!(light.abs() <= least * 0.005, "{light} against {least}");
        }
        let bytes = &baked.probes[0].bytes;
        let read = euc_lighting::ProbeVolume::from_bytes(bytes).unwrap();
        assert_eq!(read, baked.probes[0].volume);
    }
}

/// LGT-67: a room's probes hold the light of its panel, most below it, and see its lamp and not the
/// sun.
#[test]
fn a_lamp_in_the_room_is_in_its_probes() {
    let mut settings = quick(vec![sunny()]);
    settings.rays_per_probe = 256;
    let house = House {
        lamp: true,
        ..HOUSE
    };
    let lit = bake_room(house, &settings, "lit");
    let dark = bake_room(HOUSE, &settings, "unlit");
    let most = |light: &[f32]| light.iter().copied().fold(0.0, f32::max);
    let (light, unlit) = (room_light(&lit), room_light(&dark));
    assert!(most(&light) > 0.01 && most(&light) > 100.0 * most(&unlit));
    assert!(light.iter().all(|l| *l > 0.0), "{light:?}");
    let volume = &lit.probes[0].volume;
    assert_eq!((volume.shadow_sun, volume.shadow_points), (true, 1));
    assert!(volume.shadow.iter().all(|s| (s[0], s[1]) == (0.0, 1.0)));
    let payloads = baked_interior_payloads(AssetId(1), &lit, &[Vec3::Y]).unwrap();
    let index = euc_lighting::BakedCellLighting::decode(&payloads[0].bytes).unwrap();
    assert_eq!(index.channel_lights[0].cell, leaf(A).to_bits());
}

#[test]
fn lights_on_an_interior_are_refused() {
    let (manifest, content) = House {
        lamp_on_interior: true,
        ..HOUSE
    }
    .build();
    let settings = quick(vec![sunny()]);
    let host = format!("host cell {}", leaf(A));
    for why in [
        interior_scene(&manifest, &content, ROOM, &settings).unwrap_err(),
        cell_scene(&manifest, &content, leaf(A), &settings).unwrap_err(),
    ] {
        let why = why.to_string();
        assert!(why.contains("interior 7") && why.contains(&host), "{why}");
    }
    // A cell out of the room's reach still bakes.
    assert!(cell_scene(&manifest, &content, leaf(C), &settings).is_ok());
}

/// LGT-68: a lamp far over its own cell's content is found by the cell beside it, whose content is
/// up there with it.
#[test]
fn a_lamp_high_over_its_cell_lights_its_neighbour() {
    let mut content = Content::default();
    content.meshes.insert(BOX, unit_box());
    let mut manifest = ManifestBuilder::new(grid());
    let mut add = |cell, kind, id, bytes: Vec<u8>| {
        manifest.add_payload(
            cell,
            PayloadRecord {
                kind,
                layer: None,
                asset: AssetId(id),
                level: 0,
                stored_bytes: bytes.len() as u32,
                raw_bytes: bytes.len() as u32,
            },
        );
        content.payloads.insert(AssetId(id), bytes);
    };
    for (x, y, id) in [(A, 0.0, 1), (B, 7.0, 2)] {
        let cell = leaf(x);
        let size = Vec3::new(8.0, 1.0, 8.0);
        let meshes = vec![placed(BOX, GREY, at(cell, 1.0, y, 4.0), size)];
        let bytes = StaticMeshes { cell, meshes }.encode().unwrap();
        add(cell, STATIC_MESHES_KIND, id, bytes);
    }
    let lamp = point_light(
        at(leaf(A), 15.0, 8.0, 8.0),
        &LightCommon::default(),
        &PointLight::default(),
    );
    let lighting = StaticLighting::new(vec![lamp], Vec::new());
    let bytes = lighting.encode().unwrap();
    add(leaf(A), STATIC_LIGHTING_KIND, 3, bytes);
    manifest.include_height(leaf(A), 0.0, 1.0);
    manifest.include_height(leaf(B), 7.0, 9.0);
    let manifest = WorldManifest::open(manifest.finish().unwrap()).unwrap();
    let mut settings = quick(vec![sunny()]);
    settings.margin_m = 2.0;
    let scene = cell_scene(&manifest, &content, leaf(B), &settings).unwrap();
    assert_eq!(scene.point_sources, [(leaf(A), 0)]);
    // A's box is too far under B's to be in the scene.
    assert_eq!(scene.scene.triangles.len(), 12);
    settings.margin_m = 0.5;
    let scene = cell_scene(&manifest, &content, leaf(B), &settings).unwrap();
    assert!(scene.point_sources.is_empty());
}
