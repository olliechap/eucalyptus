//! CHAR-11: a warm garment allocates nothing: not its step, not copying it to its character, not
//! rebuilding its normals, not staging its vertices. Its own test binary without libtest's
//! harness, so nothing else allocates while the counting allocator counts. The upload to the
//! device is not in the count: it is the device's staging ring.

use euc_char_render::{
    CharacterCloth, CharacterClothDesc, CharacterDesc, CharacterFeature, ClothPose, SkinnedVertex,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::{ClothCollider, ClothDesc, ClothMesh, ClothShape};
use euc_renderer::{FrameInput, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const ROUNDS: u32 = 600;

type Rows = [[f32; 12]; 1];

/// The one joint `x` metres aside.
fn row(x: f32) -> Rows {
    [[1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0]]
}

/// Walking at 3 m/s: far enough for the simulation's origin to follow.
fn pose(tick: u32, rows: &Rows) -> ClothPose<'_> {
    ClothPose {
        position: WorldPos(DVec3::new(f64::from(tick) * 0.05, 0.0, 0.0)),
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
        rows,
    }
}

fn main() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
    let feature = CharacterFeature::new();
    let characters = feature.characters();
    r.add_feature(Box::new(feature)).unwrap();

    // A cape of 600 vertices and 1,102 triangles.
    let sheet = ClothMesh::sheet(0.7, 1.1, 20, 30);
    let n = sheet.positions.len();
    let mut mesh = MeshData {
        positions: sheet.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
        uvs: sheet.positions.iter().map(|p| [p.x, -p.y]).collect(),
        tangents: vec![[1.0, 0.0, 0.0, -1.0]; n],
        indices: sheet.triangles.iter().flatten().copied().collect(),
        joints: vec![[0; 4]; n],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; n],
        ..MeshData::default()
    };
    mesh.normals = mesh.computed_normals();
    let id = characters.add_mesh(&device, r.scene_mut(), &mesh).unwrap();
    let part = characters.cloth_part(id, &mesh, 0).unwrap();
    let material = r.scene_mut().add_material(MaterialParams::default());
    let desc = CharacterDesc::new(id, material, WorldPos::ORIGIN);
    let character = characters.spawn(r.scene_mut(), desc).unwrap();
    let instance = characters.instance(character).unwrap();
    let skinning = characters.skinning();

    let desc = CharacterClothDesc {
        anchor: 0,
        pinned: (0..20).collect(),
        cloth: ClothDesc::new(ClothMesh::default(), Vec::new()),
    };
    let start = row(0.0);
    let mut cloth = CharacterCloth::new(part.clone(), &desc, &pose(0, &start)).unwrap();
    let mut colliders = [ClothCollider::new(
        ClothShape::Sphere { radius: 0.2 },
        WorldPos::ORIGIN,
    )];
    let mut out: Vec<SkinnedVertex> = (0..n)
        .map(|i| SkinnedVertex {
            position: mesh.positions[i],
            normal: mesh.normals[i],
            uv: mesh.uvs[i],
            previous: mesh.positions[i],
            tangent: mesh.tangents[i],
        })
        .collect();
    let mut round = |tick: u32| {
        let rows = row((tick % 7) as f32 * 0.01);
        let pose = pose(tick, &rows);
        colliders[0].position = pose.position.offset(Vec3::new(0.0, -0.5, 0.3));
        cloth
            .step(&pose, 1.0 / 60.0, Vec3::new(0.0, 0.0, 3.0), &colliders)
            .unwrap();
        characters
            .set_cloth(character, Some((&cloth, 0.5)))
            .unwrap();
        part.rebuild(part.positions(), tick.is_multiple_of(2), &mut out);
        skinning.set_deformed(instance, 0, &out).unwrap();
    };
    // Warm: one round, a frame that draws the garment, and one round after it.
    let view = View::perspective(ViewId(0), WorldPos(DVec3::new(0.0, -0.5, 3.0)), 1.0, 32, 32)
        .looking_at(WorldPos(DVec3::new(0.0, -0.5, 0.0)));
    round(1);
    r.render(&FrameInput {
        views: &[view],
        time: 0.0,
    })
    .unwrap();
    assert_eq!(characters.cloth_stats().drawn, 1);
    assert_eq!(skinning.stats().deformed, n as u32);
    round(2);

    let before = GLOBAL.report().allocations;
    for tick in 3..3 + ROUNDS {
        round(tick);
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(allocated, 0, "allocations in {ROUNDS} warm rounds");
    println!("cloth_alloc: {ROUNDS} rounds of a 600-vertex garment allocated nothing");
}
