//! The seeds of the `mvce_decode` fuzz target in `engine/fuzz` (VOX-08b). Each is checked
//! against the entry the target calls (`common::mvce_target`, compiled into the target from the
//! same file), and the checked-in files must match what this file writes today.
//! `EUC_FUZZ_BLESS=1` rewrites them; a plain run never writes into the repository.

mod common;

use std::path::Path;

use common::*;
use euc_voxel_data::{encode_chunk_edits, EditOp, EditShape, VoxelEdit};

/// Checks (or, under `EUC_FUZZ_BLESS`, writes) the target's seeds.
fn check_seeds(target: &str, seeds: &[(&str, Vec<u8>)]) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fuzz/seeds")
        .join(target);
    let bless = std::env::var_os("EUC_FUZZ_BLESS").is_some();
    for (name, bytes) in seeds {
        let path = dir.join(name);
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        let on_disk = std::fs::read(&path)
            .unwrap_or_else(|err| panic!("{}: {err}; run with EUC_FUZZ_BLESS=1", path.display()));
        assert!(
            on_disk == *bytes,
            "{} is stale; run with EUC_FUZZ_BLESS=1",
            path.display()
        );
    }
}

/// A seed: the fixture with `edits` applied, encoded for region `index` of [`regions`].
fn seed(texels: bool, index: u8, edits: &[VoxelEdit]) -> Vec<u8> {
    let mut c = chunks(texels);
    c.apply_all(edits);
    let region = c.region(regions()[usize::from(index)]).unwrap();
    let bytes = encode_chunk_edits(&region, &c.region_edits(&region)).unwrap();
    mvce_input(u8::from(texels) | (index << 1), &bytes)
}

/// Heights in the first region; heights and texels in the narrow corner region; an unedited
/// region; and a count its entries do not fill.
#[test]
fn the_mvce_decode_seeds_are_current() {
    let heights = [
        VoxelEdit {
            shape: EditShape::Rect { rect: [1, 1, 9, 3] },
            op: EditOp::Raise(2),
        },
        VoxelEdit::set(7, 7, None),
    ];
    let corner = [
        VoxelEdit {
            shape: EditShape::Disc {
                centre: [20, 11],
                radius: 2,
            },
            op: EditOp::Set(Some(4)),
        },
        VoxelEdit {
            shape: EditShape::Rect {
                rect: [16, 8, 6, 5],
            },
            op: EditOp::Blend([20, 16, 12, 160]),
        },
    ];
    let mut short = seed(false, 0, &heights);
    // The count (after the flags byte, the magic, the version and the chunk size) claims more.
    short[11] = 9;
    let seeds = vec![
        ("heights", seed(false, 0, &heights)),
        ("corner_texels", seed(true, 5, &corner)),
        ("unedited", seed(true, 2, &[])),
        ("count_past_the_entries", short),
    ];
    let decoded: Vec<Option<usize>> = seeds.iter().map(|(_, s)| mvce_target(s)).collect();
    assert_eq!(decoded, [Some(3), Some(4), Some(0), None]);
    check_seeds("mvce_decode", &seeds);
}
