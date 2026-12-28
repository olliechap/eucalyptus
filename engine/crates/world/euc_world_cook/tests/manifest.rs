//! WPART-02's gates: the manifest round-trips, is bit-identical however the cook orders its
//! work, and the reader survives any damage to a real file.

use euc_asset_db::AssetId;
use euc_math::{Rng, StreamId};
use euc_world::{
    payload_kind_hash, CellId, DataLayerId, DataLayerKind, GridDesc, ManifestLayer, PayloadRecord,
    WorldError, WorldManifest, CELL_FLAG_VERTICAL,
};
use euc_world_cook::{ManifestBuilder, ManifestError};

const ENTITIES: u64 = payload_kind_hash("entities");
const TERRAIN: u64 = payload_kind_hash("terrain");
const NAV: u64 = payload_kind_hash("nav");
const NIGHT: DataLayerId = DataLayerId(7);
const MISSION: DataLayerId = DataLayerId(3);

fn cell(level: u8, x: u32, y: u32) -> CellId {
    CellId::new(level, x, y, 0).unwrap()
}

fn payload(kind: u64, layer: Option<DataLayerId>, asset: u128, stored: u32) -> PayloadRecord {
    PayloadRecord {
        kind,
        layer,
        asset: AssetId(asset),
        level: 0,
        stored_bytes: stored,
        raw_bytes: stored.saturating_mul(3),
    }
}

fn layers() -> [ManifestLayer; 2] {
    [
        ManifestLayer {
            id: NIGHT,
            kind: DataLayerKind::TimeOfDay,
            priority: 10,
            replicated: false,
        },
        ManifestLayer {
            id: MISSION,
            kind: DataLayerKind::Mission,
            priority: -2,
            replicated: true,
        },
    ]
}

/// One step of building a manifest, so a test can replay the steps in any order.
#[derive(Clone, Copy)]
enum Step {
    Layer(ManifestLayer),
    Payload(CellId, PayloadRecord),
    Dep(CellId, AssetId),
    Height(CellId, f32, f32),
    Flags(CellId, u16),
}

fn apply(builder: &mut ManifestBuilder, step: Step) {
    match step {
        Step::Layer(layer) => builder.add_layer(layer),
        Step::Payload(cell, payload) => builder.add_payload(cell, payload),
        Step::Dep(cell, asset) => builder.add_dependency(cell, asset),
        Step::Height(cell, lo, hi) => builder.include_height(cell, lo, hi),
        Step::Flags(cell, flags) => builder.add_flags(cell, flags),
    };
}

fn build(grid: GridDesc, steps: &[Step]) -> Result<Vec<u8>, ManifestError> {
    let mut builder = ManifestBuilder::new(grid);
    for step in steps {
        apply(&mut builder, *step);
    }
    builder.finish()
}

fn small_world() -> Vec<Step> {
    let a = cell(0, 512, 512);
    let b = cell(0, 513, 512);
    let c = cell(2, 100, 90);
    let [night, mission] = layers();
    vec![
        Step::Layer(night),
        Step::Layer(mission),
        Step::Payload(a, payload(ENTITIES, None, 0xA1, 1_000)),
        Step::Payload(a, payload(ENTITIES, Some(NIGHT), 0xA2, 200)),
        Step::Payload(a, payload(TERRAIN, None, 0xA3, 5_000)),
        Step::Dep(a, AssetId(0xD2)),
        Step::Dep(a, AssetId(0xD1)),
        Step::Dep(a, AssetId(0xD1)),
        Step::Height(a, -3.0, 40.0),
        Step::Height(a, 10.0, 55.5),
        Step::Flags(a, CELL_FLAG_VERTICAL),
        Step::Flags(a, 0x0100),
        Step::Payload(b, payload(NAV, None, 0xB1, 700)),
        Step::Payload(c, payload(ENTITIES, Some(MISSION), 0xC1, 90)),
        Step::Payload(c, payload(ENTITIES, Some(NIGHT), 0xC2, 10)),
        Step::Height(c, 100.0, 90.0),
    ]
}

#[test]
fn a_manifest_reads_back_what_was_written() {
    let bytes = build(GridDesc::default(), &small_world()).unwrap();
    let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
    assert_eq!(*manifest.grid(), GridDesc::default());
    assert_eq!(manifest.cell_count(), 3);
    assert_eq!(manifest.payload_count(), 6);
    assert_eq!(manifest.dependency_count(), 2);

    // Layers ascend by id; a cell's mask uses their positions.
    let listed: Vec<ManifestLayer> = manifest.layers().collect();
    let [night, mission] = layers();
    assert_eq!(listed, [mission, night]);
    assert_eq!(manifest.layer_index(MISSION), Some(0));
    assert_eq!(manifest.layer_index(NIGHT), Some(1));
    assert_eq!(manifest.layer_index(DataLayerId(4)), None);
    assert_eq!(manifest.layer(2), None);
    let mut kinds = vec![ENTITIES, TERRAIN, NAV];
    kinds.sort_unstable();
    assert_eq!(manifest.kinds().collect::<Vec<_>>(), kinds);

    // Cells come in Morton order within a level, levels ascending.
    let ids: Vec<String> = manifest.cells().map(|c| c.id.to_string()).collect();
    assert_eq!(ids, ["L0:512,512", "L0:513,512", "L2:100,90"]);
    assert_eq!(manifest.level_range(0), 0..2);
    assert_eq!(manifest.level_range(1), 2..2);
    assert_eq!(manifest.level_range(2), 2..3);
    assert_eq!(manifest.level_range(3), 3..3);

    let a = manifest.find(cell(0, 512, 512)).unwrap();
    assert_eq!(a.index, 0);
    assert_eq!(a.layers_mask, 0b10);
    assert_eq!(a.flags, CELL_FLAG_VERTICAL | 0x0100);
    assert_eq!((a.min_y, a.max_y), (-3.0, 55.5));
    assert_eq!(a.bytes, 6_200);
    assert_eq!((a.payload_count(), a.dependency_count()), (3, 2));
    let mut expected = vec![
        payload(ENTITIES, None, 0xA1, 1_000),
        payload(ENTITIES, Some(NIGHT), 0xA2, 200),
        payload(TERRAIN, None, 0xA3, 5_000),
    ];
    expected.sort_by_key(|p| (p.kind, p.layer.map_or(0, |l| l.0 + 1)));
    assert_eq!(manifest.payloads(&a).collect::<Vec<_>>(), expected);
    assert_eq!(
        manifest.dependencies(&a).collect::<Vec<_>>(),
        [AssetId(0xD1), AssetId(0xD2)]
    );
    let bounds = a.content_bounds(manifest.grid());
    assert_eq!((bounds.min.0.y, bounds.max.0.y), (-3.0, 55.5));
    assert_eq!(bounds.min.0.x, a.id.loose_bounds(manifest.grid()).min.0.x);

    let c = manifest.find(cell(2, 100, 90)).unwrap();
    assert_eq!(c.layers_mask, 0b11);
    // A reversed height range is put the right way round.
    assert_eq!((c.min_y, c.max_y), (90.0, 100.0));
    // Mission (id 3) sorts before night (id 7).
    let layers_of_c: Vec<Option<DataLayerId>> = manifest.payloads(&c).map(|p| p.layer).collect();
    assert_eq!(layers_of_c, [Some(MISSION), Some(NIGHT)]);

    // A cell with nothing is not in the manifest.
    assert!(manifest.find(cell(0, 514, 512)).is_none());
    assert!(manifest.find(cell(1, 256, 256)).is_none());
    assert!(manifest
        .find(cell(0, 512, 512).with_slab(1).unwrap())
        .is_none());
}

#[test]
fn the_bytes_do_not_depend_on_the_order_of_the_cook() {
    let steps = small_world();
    let expected = build(GridDesc::default(), &steps).unwrap();
    let mut rng = Rng::stream(0x3A41_F357, StreamId(2));
    for _ in 0..200 {
        let mut shuffled = steps.clone();
        for i in (1..shuffled.len()).rev() {
            shuffled.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
        }
        // Repeating steps changes nothing either.
        let repeat = shuffled[rng.range_u32(0..shuffled.len() as u32) as usize];
        shuffled.push(repeat);
        assert_eq!(build(GridDesc::default(), &shuffled).unwrap(), expected);
    }
}

/// A synthetic `grid_test` world: `side × side` leaf cells of props around the origin, their
/// parents with a terrain tile each, and a night layer on every third cell.
fn grid_test(side: u32) -> Vec<Step> {
    let mut steps = vec![Step::Layer(layers()[0])];
    let first = 512 - side / 2;
    for y in 0..side {
        for x in 0..side {
            let id = cell(0, first + x, first + y);
            let n = u128::from(y * side + x);
            steps.push(Step::Payload(
                id,
                payload(ENTITIES, None, 0x1000 + n, 4_000 + (x * 37 + y * 11) % 900),
            ));
            if (x + y) % 3 == 0 {
                steps.push(Step::Payload(
                    id,
                    payload(ENTITIES, Some(NIGHT), 0x2000 + n, 300),
                ));
            }
            steps.push(Step::Dep(id, AssetId(0x9000 + n % 5)));
            steps.push(Step::Height(id, 0.0, 12.0 + (x % 4) as f32));
            let parent = id.parent().unwrap();
            steps.push(Step::Payload(
                parent,
                payload(
                    TERRAIN,
                    None,
                    0x3000 + u128::from(parent.y()) * 4096 + u128::from(parent.x()),
                    60_000,
                ),
            ));
            steps.push(Step::Height(parent, -20.0, 80.0));
        }
    }
    steps
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// The golden: `grid_test`'s manifest is the same bytes on every cook. The hash is checked in,
/// so a change to the format or to the writer's order shows up here and is made on purpose
/// (it invalidates every cooked world).
#[test]
fn grid_test_manifest_is_bit_identical_across_cooks() {
    let steps = grid_test(16);
    let bytes = build(GridDesc::default(), &steps).unwrap();
    let mut reversed = steps.clone();
    reversed.reverse();
    assert_eq!(build(GridDesc::default(), &reversed).unwrap(), bytes);
    let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
    assert_eq!(manifest.cell_count(), 256 + 64);
    assert_eq!(manifest.level_range(0), 0..256);
    assert_eq!(manifest.level_range(1), 256..320);
    assert_eq!(
        bytes.len(),
        72 + 8 + 16 + 320 * 48 + (256 + 86 + 64) * 32 + 256 * 16
    );
    assert_eq!(fnv1a(&bytes), GRID_TEST_HASH, "{:#018X}", fnv1a(&bytes));
}

const GRID_TEST_HASH: u64 = 0x8618_94AD_0F5B_5230;

#[test]
fn find_level_range_and_descendants_match_a_scan() {
    let steps = grid_test(12);
    let bytes = build(GridDesc::default(), &steps).unwrap();
    let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
    let all: Vec<_> = manifest.cells().collect();
    assert!(all
        .windows(2)
        .all(|w| w[0].id.morton_key() < w[1].id.morton_key()));
    for (i, record) in all.iter().enumerate() {
        assert_eq!(record.index as usize, i);
        assert_eq!(manifest.find(record.id), Some(*record));
        assert_eq!(manifest.cell(record.index), Some(*record));
    }
    assert!(manifest.cell(all.len() as u32).is_none());
    // Descendants of every ancestor up to the top, against a scan.
    for level in 0..2u8 {
        for up in level..8u8 {
            let ancestors: std::collections::BTreeSet<CellId> = all
                .iter()
                .filter(|r| r.id.level() == level)
                .map(|r| {
                    let mut id = r.id;
                    for _ in level..up {
                        id = id.parent().unwrap();
                    }
                    id
                })
                .collect();
            for ancestor in ancestors {
                let range = manifest.descendants(ancestor, level);
                let listed: Vec<CellId> = range
                    .clone()
                    .map(|i| manifest.cell(i).unwrap().id)
                    .collect();
                let shift = u32::from(up - level);
                let expected: Vec<CellId> = all
                    .iter()
                    .filter(|r| {
                        r.id.level() == level
                            && r.id.x() >> shift == ancestor.x()
                            && r.id.y() >> shift == ancestor.y()
                    })
                    .map(|r| r.id)
                    .collect();
                assert_eq!(listed, expected, "{ancestor} at level {level}");
                assert!(!expected.is_empty());
            }
        }
    }
    // An ancestor with nothing under it, and a level above the ancestor.
    assert!(manifest.descendants(cell(3, 0, 0), 0).is_empty());
    assert!(manifest.descendants(cell(0, 512, 512), 1).is_empty());
    assert!(manifest
        .descendants(CellId::new(15, 5, 5, 0).unwrap(), 0)
        .is_empty());
}

#[test]
fn bad_content_is_refused_with_the_cell_named() {
    let grid = GridDesc::default();
    let a = cell(0, 5, 5);
    let ok = payload(ENTITIES, None, 0xA1, 10);
    let fails = |steps: &[Step]| build(grid, steps).unwrap_err();

    let [night, _] = layers();
    let other_night = ManifestLayer {
        priority: 11,
        ..night
    };
    assert_eq!(
        fails(&[Step::Layer(night), Step::Layer(other_night)]),
        ManifestError::LayerConflict(NIGHT)
    );
    let many: Vec<Step> = (0..65)
        .map(|i| {
            Step::Layer(ManifestLayer {
                id: DataLayerId(i),
                ..night
            })
        })
        .collect();
    assert_eq!(fails(&many), ManifestError::TooManyLayers(65));
    assert!(build(grid, &many[..64]).is_ok());

    let outside = cell(0, 1_024, 0);
    assert_eq!(
        fails(&[Step::Payload(outside, ok)]),
        ManifestError::CellOutsideGrid(outside)
    );
    let too_high = cell(8, 0, 0);
    assert_eq!(
        fails(&[Step::Flags(too_high, 1)]),
        ManifestError::CellOutsideGrid(too_high)
    );
    assert_eq!(
        fails(&[Step::Payload(a, payload(ENTITIES, Some(NIGHT), 0xA1, 10))]),
        ManifestError::UnknownLayer {
            cell: a,
            layer: NIGHT
        }
    );
    assert_eq!(
        fails(&[Step::Payload(a, payload(ENTITIES, None, 0, 10))]),
        ManifestError::NoAsset(a)
    );
    assert_eq!(
        fails(&[Step::Payload(a, ok), Step::Dep(a, AssetId::NONE)]),
        ManifestError::NoAsset(a)
    );
    assert_eq!(
        fails(&[
            Step::Payload(a, ok),
            Step::Payload(a, payload(ENTITIES, None, 0xA1, 11))
        ]),
        ManifestError::PayloadConflict(a)
    );
    for (lo, hi) in [(f32::NAN, 1.0), (0.0, f32::INFINITY)] {
        assert_eq!(
            fails(&[
                Step::Payload(a, ok),
                Step::Height(a, 0.0, 1.0),
                Step::Height(a, lo, hi)
            ]),
            ManifestError::BadHeight(a)
        );
    }
    assert_eq!(
        fails(&[
            Step::Payload(a, payload(ENTITIES, None, 0xA1, u32::MAX)),
            Step::Payload(a, payload(TERRAIN, None, 0xA2, 1))
        ]),
        ManifestError::CellTooLarge(a)
    );
    assert!(matches!(
        ManifestBuilder::new(GridDesc {
            levels: 0,
            ..GridDesc::default()
        })
        .finish(),
        Err(ManifestError::BadGrid(_))
    ));
    // An empty world is a valid manifest.
    let empty = ManifestBuilder::new(grid).finish().unwrap();
    assert_eq!(empty.len(), 72);
    assert_eq!(WorldManifest::open(empty).unwrap().cell_count(), 0);
}

fn walk(manifest: &WorldManifest<&[u8]>) {
    let _ = manifest.layers().count();
    let _ = manifest.kinds().count();
    for level in 0..17 {
        let _ = manifest.level_range(level);
    }
    for record in manifest.cells() {
        let _ = manifest.payloads(&record).count();
        let _ = manifest.dependencies(&record).count();
        let _ = manifest.find(record.id);
        let _ = record.content_bounds(manifest.grid());
        if let Some(parent) = record.id.parent() {
            let _ = manifest.descendants(parent, record.id.level());
        }
    }
}

/// The robustness gate: damage a real manifest every way a disk or a bad patch can, and the
/// reader refuses it or reads something self-consistent. It never panics.
#[test]
fn a_damaged_manifest_never_panics_the_reader() {
    let good = build(GridDesc::default(), &grid_test(6)).unwrap();
    let mut rng = Rng::stream(0x3A41_F357, StreamId(3));
    let mut refused = 0u32;
    for case in 0..30_000u32 {
        let mut bytes = good.clone();
        match case % 4 {
            // One flipped bit.
            0 => {
                let at = rng.range_u32(0..bytes.len() as u32) as usize;
                bytes[at] ^= 1 << rng.range_u32(0..8);
            }
            // A few random bytes.
            1 => {
                for _ in 0..rng.range_u32(1..8) {
                    let at = rng.range_u32(0..bytes.len() as u32) as usize;
                    bytes[at] = rng.next_u32() as u8;
                }
            }
            // Cut short.
            2 => bytes.truncate(rng.range_u32(0..bytes.len() as u32) as usize),
            // A run of one value, as a zeroed or 0xFF block.
            _ => {
                let at = rng.range_u32(0..bytes.len() as u32) as usize;
                let len = (rng.range_u32(1..64) as usize).min(bytes.len() - at);
                let fill = [0u8, 0xFF][rng.range_u32(0..2) as usize];
                bytes[at..at + len].fill(fill);
            }
        }
        match WorldManifest::open(bytes.as_slice()) {
            Ok(manifest) => walk(&manifest),
            Err(WorldError::BadManifest(why)) => {
                assert!(!why.is_empty());
                refused += 1;
            }
            Err(other) => panic!("case {case}: {other:?}"),
        }
    }
    // Most damage is caught; what opens is a change to a value the format cannot check
    // (a size, an asset id, a height).
    assert!(refused > 15_000, "{refused} refused");
}

#[test]
fn every_single_byte_truncation_is_refused() {
    let good = build(GridDesc::default(), &small_world()).unwrap();
    for len in 0..good.len() {
        assert!(WorldManifest::open(&good[..len]).is_err(), "length {len}");
    }
    let mut longer = good.clone();
    longer.push(0);
    assert!(WorldManifest::open(longer).is_err());
}

/// The fuzz target's seed (`engine/fuzz/seeds/world_manifest/empty`) is what the writer makes
/// today, so the fuzzer starts from a file that opens.
#[test]
fn the_fuzz_seed_is_current() {
    let seed = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fuzz/seeds/world_manifest/empty"
    ))
    .unwrap();
    assert_eq!(
        seed,
        ManifestBuilder::new(GridDesc::default()).finish().unwrap()
    );
}

/// A height of -0.0 is written as +0.0. `f32::min` and `f32::max` may return either zero when
/// both meet, so without that the same content could cook to different bytes.
#[test]
fn a_cell_with_both_zeros_cooks_to_the_same_bytes() {
    let c = cell(0, 3, 5);
    let with = |heights: &[(f32, f32)]| {
        let mut steps = vec![Step::Payload(c, payload(ENTITIES, None, 9, 100))];
        steps.extend(heights.iter().map(|&(lo, hi)| Step::Height(c, lo, hi)));
        build(GridDesc::default(), &steps).unwrap()
    };
    let plain = with(&[(0.0, 0.0)]);
    assert_eq!(with(&[]), plain, "a cell nobody gives a height is 0..=0");
    for heights in [
        &[(-0.0, 0.0)][..],
        &[(0.0, -0.0)],
        &[(-0.0, -0.0)],
        &[(-0.0, -0.0), (0.0, 0.0)],
        &[(0.0, 0.0), (-0.0, -0.0)],
        &[(-0.0, 0.0), (0.0, -0.0)],
        &[(0.0, -0.0), (-0.0, 0.0)],
    ] {
        assert_eq!(with(heights), plain, "{heights:?}");
    }
    // The zero is normalised at either end of a range that has another end.
    assert_eq!(with(&[(-0.0, 4.0)]), with(&[(0.0, 4.0)]));
    assert_eq!(with(&[(-4.0, -0.0)]), with(&[(-4.0, 0.0)]));
    assert_eq!(
        with(&[(-4.0, -0.0), (0.0, 4.0)]),
        with(&[(0.0, 4.0), (-4.0, -0.0)])
    );
    let manifest = WorldManifest::open(plain.as_slice()).unwrap();
    assert_eq!(manifest.cell_count(), 1);
}

/// TERR-43: a manifest read back into a builder gives the same bytes, and one kind can be taken
/// out of it with the cells that held nothing else.
#[test]
fn a_manifest_reads_back_into_its_builder() {
    let bytes = build(GridDesc::default(), &small_world()).unwrap();
    let manifest = WorldManifest::open(bytes.as_slice()).unwrap();
    let mut builder = ManifestBuilder::from_manifest(&manifest);
    assert_eq!(builder.finish().unwrap(), bytes);

    // `b` holds nothing but its nav payload; `a` holds more than its terrain.
    assert_eq!(
        builder.take_payloads(NAV),
        [(cell(0, 513, 512), payload(NAV, None, 0xB1, 700))]
    );
    assert_eq!(builder.take_payloads(TERRAIN).len(), 1);
    assert_eq!(builder.take_payloads(NAV), []);
    let fewer: Vec<Step> = small_world()
        .into_iter()
        .filter(|step| !matches!(step, Step::Payload(_, p) if p.kind == NAV || p.kind == TERRAIN))
        .collect();
    assert_eq!(
        builder.finish().unwrap(),
        build(GridDesc::default(), &fewer).unwrap()
    );
}

/// LGT-66: a cook takes its own payloads out of the rooms too, and leaves the rest.
#[test]
fn interior_payloads_of_a_kind_are_taken_out() {
    use euc_math::{DAabb, DVec3, Vec3, WorldPos};
    use euc_world::{InteriorId, PortalId, PortalKind};
    use euc_world_cook::{InteriorDesc, PortalDesc};

    let mut builder = ManifestBuilder::new(GridDesc::default());
    for id in [1, 2] {
        let low = WorldPos(DVec3::new(10.0 * f64::from(id), 0.0, 10.0));
        builder.add_interior(InteriorDesc {
            id: InteriorId(id),
            bounds: DAabb {
                min: low,
                max: low.offset(Vec3::new(4.0, 3.0, 4.0)),
            },
        });
        builder.add_portal(PortalDesc {
            id: PortalId(id),
            from: InteriorId(id),
            to: None,
            kind: PortalKind::Door,
            flags: 0,
            door: None,
            centre: low.offset(Vec3::new(2.0, 1.0, 0.0)),
            normal: [0.0, 0.0, -1.0],
            half_extents: [0.5, 1.0],
        });
        let asset = u128::from(id) * 0x100;
        builder.add_interior_payload(InteriorId(id), payload(TERRAIN, None, asset, 10));
        builder.add_interior_dependency(InteriorId(id), AssetId(asset + 9));
    }
    let nav = payload(NAV, None, 0x1ff, 20);
    builder.add_interior_payload(InteriorId(1), nav);
    // The same kind in a cell is not an interior's.
    let outside = payload(NAV, None, 0x2ff, 30);
    builder.add_payload(cell(0, 512, 512), outside);
    let before = builder.finish().unwrap();

    assert_eq!(builder.take_interior_payloads(NAV), [(InteriorId(1), nav)]);
    assert_eq!(builder.take_interior_payloads(NAV), []);
    let bytes = builder.finish().unwrap();
    let manifest = WorldManifest::open(&bytes[..]).unwrap();
    for id in [1, 2] {
        let room = manifest.find_interior(InteriorId(id)).unwrap();
        let asset = u128::from(id) * 0x100;
        assert_eq!(
            manifest.interior_payloads(&room).collect::<Vec<_>>(),
            [payload(TERRAIN, None, asset, 10)]
        );
        assert_eq!(
            manifest.interior_dependencies(&room).collect::<Vec<_>>(),
            [AssetId(asset + 9)]
        );
    }
    assert_eq!(builder.take_payloads(NAV), [(cell(0, 512, 512), outside)]);
    builder.add_payload(cell(0, 512, 512), outside);
    builder.add_interior_payload(InteriorId(1), nav);
    assert_eq!(builder.finish().unwrap(), before);
}
