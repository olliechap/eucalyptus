//! The voxel data model on its own, with no renderer linked: what a dedicated server runs
//! (VOX-08a). The encodings' goldens stay in `euc_voxel`'s tests, unchanged by the move.

use euc_reflect::{FromReflect, Reflect};
use euc_voxel_data::{
    decode_edits, encode_edits, ChunkEdits, EditOp, EditShape, HeightField, VoxelChunks, VoxelEdit,
};

/// Saves and cell deltas name `ChunkEdits` by its reflected path, so moving the type into this
/// crate must not change it.
#[test]
fn chunk_edits_reflect_under_the_pinned_path() {
    assert_eq!(ChunkEdits::type_info().path, "euc_voxel::ChunkEdits");
}

/// Edits applied through their encoding on one field, and laid as `ChunkEdits` on another,
/// give the same chunk bytes; clearing the dirty set (a server never meshes) keeps the edits.
#[test]
fn edits_apply_and_persist_without_the_renderer() {
    let ground = || HeightField::from_fn(40, 24, |x, y| Some(((x * 3 + y * 5) % 7) as u16));
    let list = vec![
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [3, 2, 20, 9],
            },
            op: EditOp::Raise(4),
        },
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [30, 15],
                radius: 6,
            },
            op: EditOp::Set(None),
        },
        VoxelEdit::set(39, 23, Some(9)),
    ];
    let decoded = decode_edits(&encode_edits(&list)).unwrap();
    assert_eq!(decoded, list);

    let mut server = VoxelChunks::new(ground(), 16).unwrap();
    server.apply_all(&decoded);
    assert!(server.dirty_count() > 0);
    server.clear_dirty();
    assert_eq!(server.dirty_count(), 0);

    let mut other = VoxelChunks::new(ground(), 16).unwrap();
    for chunk in server.edited_chunks().collect::<Vec<_>>() {
        let edits = server.chunk_edits(chunk);
        let value = edits.to_value();
        let edits = ChunkEdits::from_value(&value).unwrap();
        other.load_chunk_edits(&edits).unwrap();
    }
    for chunk in server.chunks() {
        assert_eq!(
            server.chunk_bytes(chunk),
            other.chunk_bytes(chunk),
            "{chunk:?}"
        );
    }
}
