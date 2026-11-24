//! VOX-05 on a device: rebuilt chunks swap their geometry and the retired one is freed, so the
//! mesh pool does not grow with edits. Skipped without an adapter.

use euc_math::{DVec3, WorldPos};
use euc_renderer::{InstanceDesc, Renderer, RendererDesc};
use euc_rhi::Device;
use euc_voxel::{ChunkGeometries, HeightField, UvMap, VoxelChunks, VoxelEdit, VoxelParams};

#[test]
fn chunk_geometries_swap_and_free() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let field = HeightField::from_fn(40, 24, |x, y| Some(((x / 3 + y / 2) % 4) as u16));
    let mut chunks = VoxelChunks::new(field, 16).unwrap();
    let (uv, params) = (UvMap::whole(40, 24), VoxelParams::default());
    let mut geometries = ChunkGeometries::new();
    let mut instances = std::collections::BTreeMap::new();

    let frame = |chunks: &mut VoxelChunks,
                 geometries: &mut ChunkGeometries,
                 instances: &mut std::collections::BTreeMap<_, _>,
                 r: &mut Renderer| {
        for (chunk, mesh) in chunks.rebuild(u32::MAX, None, &uv, &params).unwrap() {
            let swap = geometries.replace(r, chunk, &mesh).unwrap();
            let [x, y, _, _] = chunks.chunk_rect(chunk).unwrap();
            match (swap.geometry, instances.get(&chunk).copied()) {
                (Some(g), Some(id)) => r.scene_mut().set_geometry(id, g).unwrap(),
                (Some(g), None) => {
                    let at = WorldPos(DVec3::new(f64::from(x), 0.0, f64::from(y)));
                    let id = r.scene_mut().spawn(InstanceDesc::new(g, at)).unwrap();
                    instances.insert(chunk, id);
                }
                (None, Some(id)) => {
                    r.scene_mut().despawn(id);
                    instances.remove(&chunk);
                }
                (None, None) => {}
            }
            if let Some(old) = swap.retired {
                let id = old.geometry;
                old.remove(r);
                assert!(r.scene().meshes().geometry(id).is_none());
            }
        }
    };

    frame(&mut chunks, &mut geometries, &mut instances, &mut r);
    assert_eq!(geometries.len(), 6);
    let used = r.scene().meshes().usage();
    let original = chunks.field().get(17, 9);
    // Edit and rebuild many times: the pool holds the same amount afterwards.
    for round in 0..20u16 {
        chunks.apply(&VoxelEdit::set(17, 9, Some(round % 3)));
        frame(&mut chunks, &mut geometries, &mut instances, &mut r);
    }
    // Put the pixel back as it was: the same meshes, so the pool holds what it did.
    chunks.apply(&VoxelEdit::set(17, 9, original));
    frame(&mut chunks, &mut geometries, &mut instances, &mut r);
    assert_eq!(r.scene().meshes().usage(), used);
    // A chunk dug out to nothing loses its geometry and its instance.
    chunks.apply(&VoxelEdit {
        shape: euc_voxel::EditShape::Rect {
            rect: [0, 0, 16, 16],
        },
        op: euc_voxel::EditOp::Set(None),
    });
    frame(&mut chunks, &mut geometries, &mut instances, &mut r);
    assert_eq!(geometries.len(), 5);
    assert_eq!(instances.len(), 5);
    for id in std::mem::take(&mut instances).into_values() {
        r.scene_mut().despawn(id);
    }
    geometries.remove_all(&mut r);
    assert!(geometries.is_empty());
    assert_eq!(r.scene().meshes().usage()[0].0, 0);
}
