//! Voxel region state in replay keyframes (REPL-41).
//!
//! A replay keyframe holds every entity, but a field's edits travel as multicast batches, so a
//! seek would show every edited region at its base. The server's keyframe source
//! ([`add_voxel_keyframe_source`]) writes, at each keyframe, every edited region's chunk edits
//! (`MVCE`, the bytes a catch-up sends, V15) at its seq; the client's sink
//! ([`add_voxel_keyframe_sink`]) puts them in [`ReplayRegionSeed`], and the follow loads them as
//! it would a finished catch-up, after it has reset the regions the seek respawned and before it
//! applies the batches after the keyframe.
//!
//! Each keyframe's records start with a `begin` record, written even when no region is edited,
//! so a seek always replaces the seed whole. Then, per region, its pages:
//!
//! ```text
//! begin = 0:u8
//! page  = 1:u8 field:u8 region_x:u16 region_y:u16 seq:u32 page:u16 pages:u16 bytes
//! ```
//!
//! A region whose pages do not fit the source's cap (`repl.replay.keyframe_ext_max_bytes`) is
//! left out whole: a seek shows it at its base, `Unsynced`, as before REPL-41. Degraded, never
//! wrong.

use std::collections::BTreeMap;

use euc_ecs::{Resource, World};
use euc_replication::{
    KeyframeOut, ReplicationClient, ReplicationError, ReplicationServer,
    KEYFRAME_EXT_MAX_BYTES_RANGE, MAX_KEYFRAME_RECORD_BYTES,
};

use crate::{VoxelNetFields, VoxelNetServer};

/// The keyframe source's and sink's name.
pub const VOXEL_KEYFRAME_SOURCE: &str = "voxel_net::Regions";

const BEGIN: u8 = 0;
const PAGE: u8 = 1;
const PAGE_HEADER: usize = 1 + 1 + 2 + 2 + 4 + 2 + 2;
/// The region bytes one page record holds.
const PAGE_BYTES: usize = MAX_KEYFRAME_RECORD_BYTES - PAGE_HEADER;
/// The most region bytes a keyframe carries: the largest cap a source may have.
const MAX_SEED_BYTES: usize = *KEYFRAME_EXT_MAX_BYTES_RANGE.end() as usize;
/// What a seed charges for a region when it first sees it, beside its page table: the map entry
/// and its share of the map's nodes (VOX-16).
const REGION_CHARGE: usize = 128;
/// What a seed charges for each page a region names when it first sees the region: the page
/// table's slot (VOX-16).
const PAGE_SLOT_CHARGE: usize = std::mem::size_of::<Option<Vec<u8>>>();
/// The most a seed holds, its tables and entries charged with its pages' bytes (VOX-16): five
/// times [`MAX_SEED_BYTES`], so a keyframe at the largest cap whose every region is a single
/// chunk edit (28 bytes, 42 with its page header) still fits whole, and a crafted file of tiny
/// or empty pages under new keys is refused at it, before anything is allocated.
pub const MAX_SEED_HELD: usize = 5 * MAX_SEED_BYTES;

/// Adds the voxel keyframe source to a server, before it records. A server with no
/// [`VoxelNetServer`] writes only the `begin` record.
pub fn add_voxel_keyframe_source(core: &mut ReplicationServer) -> Result<(), ReplicationError> {
    core.add_keyframe_source(VOXEL_KEYFRAME_SOURCE, write_regions)
}

/// Adds the voxel keyframe sink to a client that plays replays, before it plays one.
pub fn add_voxel_keyframe_sink(client: &mut ReplicationClient) -> Result<(), ReplicationError> {
    client.add_keyframe_sink(VOXEL_KEYFRAME_SOURCE, read_regions)
}

pub(crate) fn write_regions(world: &World, _tick: u64, out: &mut KeyframeOut) {
    out.push(&[BEGIN]);
    if let (Some(server), Some(fields)) = (
        world.resource::<VoxelNetServer>(),
        world.resource::<VoxelNetFields>(),
    ) {
        server.keyframe_regions(fields, out);
    }
}

/// The keyframe source's encodings, by region (its index over every field): each region's chunk
/// edits at the seq given (REPL-41 R8). It holds only what the last keyframe wrote, so it is
/// bounded by the source's cap: a region left out, back at seq 0 or of a field that is gone
/// leaves no entry.
pub(crate) type KeyframeCache = BTreeMap<u32, (u32, Vec<u8>)>;

/// One edited region a keyframe writes: its index over every field, its field, coord and seq.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedRegion {
    pub index: u32,
    pub field: u8,
    pub coord: [u16; 2],
    pub seq: u32,
}

/// Writes one region into a keyframe through the cache: `last` is what the previous keyframe
/// wrote, taken from as it is reused, and `next` gets the region's encoding only when it was
/// written. `encode` runs only when `last` has no encoding at the region's seq; `None` from it
/// leaves the region out.
pub(crate) fn write_cached_region(
    last: &mut KeyframeCache,
    next: &mut KeyframeCache,
    out: &mut KeyframeOut,
    region: CachedRegion,
    encode: impl FnOnce() -> Option<Vec<u8>>,
) {
    let bytes = match last.remove(&region.index) {
        Some((seq, bytes)) if seq == region.seq => bytes,
        _ => {
            let Some(bytes) = encode() else {
                tracing::warn!(
                    field = region.field,
                    "a voxel region was not encoded for a replay"
                );
                out.leave_out();
                return;
            };
            bytes
        }
    };
    if write_region(out, region.field, region.coord, region.seq, &bytes) {
        next.insert(region.index, (region.seq, bytes));
    }
}

/// Writes one region's pages, or none of them when they do not all fit. `false` when it was
/// left out.
pub(crate) fn write_region(
    out: &mut KeyframeOut,
    field: u8,
    coord: [u16; 2],
    seq: u32,
    bytes: &[u8],
) -> bool {
    // An empty region is not an encoding; the sink refuses an empty page (VOX-16).
    if bytes.is_empty() {
        out.leave_out();
        return false;
    }
    let pages = bytes.len().div_ceil(PAGE_BYTES);
    let Ok(count) = u16::try_from(pages) else {
        out.leave_out();
        return false;
    };
    if bytes.len() + pages * PAGE_HEADER > out.remaining() {
        out.leave_out();
        return false;
    }
    let mut record = Vec::with_capacity(PAGE_HEADER + bytes.len().min(PAGE_BYTES));
    for page in 0..count {
        let at = usize::from(page) * PAGE_BYTES;
        let part = &bytes[at.min(bytes.len())..(at + PAGE_BYTES).min(bytes.len())];
        record.clear();
        record.push(PAGE);
        record.push(field);
        record.extend_from_slice(&coord[0].to_le_bytes());
        record.extend_from_slice(&coord[1].to_le_bytes());
        record.extend_from_slice(&seq.to_le_bytes());
        record.extend_from_slice(&page.to_le_bytes());
        record.extend_from_slice(&count.to_le_bytes());
        record.extend_from_slice(part);
        // It fits: the space was checked for every page above.
        let _ = out.push(&record);
    }
    true
}

/// One region's seeded pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeedRegion {
    pub seq: u32,
    pub pages: Vec<Option<Vec<u8>>>,
}

impl SeedRegion {
    /// The region's bytes, when every page is in.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        for page in &self.pages {
            out.extend_from_slice(page.as_ref()?);
        }
        Some(out)
    }
}

/// The voxel state a replay seek's keyframe held, which the follow loads at its next run and
/// empties (REPL-41). Each keyframe's `begin` record replaces it whole, so two seeks before a
/// follow run leave only the second one's. It holds at most five times the largest keyframe cap, its page
/// tables and map entries counted (VOX-16).
#[derive(Debug, Default)]
pub struct ReplayRegionSeed {
    pub(crate) tick: Option<u64>,
    pub(crate) regions: BTreeMap<(u8, [u16; 2]), SeedRegion>,
    /// What the seed holds: every region's entry and page table, charged when the region is
    /// first seen, and every page's bytes.
    bytes: usize,
}

impl Resource for ReplayRegionSeed {}

impl ReplayRegionSeed {
    /// The keyframe tick the seed is of, and the regions it holds.
    pub fn tick(&self) -> Option<u64> {
        self.tick
    }

    pub fn regions(&self) -> usize {
        self.regions.len()
    }

    pub(crate) fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

pub(crate) fn read_regions(world: &mut World, tick: u64, record: &[u8]) -> Result<(), String> {
    if world.resource::<ReplayRegionSeed>().is_none() {
        world.insert_resource(ReplayRegionSeed::default());
    }
    let Some(seed) = world.resource_mut::<ReplayRegionSeed>() else {
        return Err("no seed".into());
    };
    match record.first() {
        Some(&BEGIN) if record.len() == 1 => {
            *seed = ReplayRegionSeed {
                tick: Some(tick),
                ..ReplayRegionSeed::default()
            };
            Ok(())
        }
        Some(&PAGE) if record.len() >= PAGE_HEADER => {
            if seed.tick != Some(tick) {
                return Err("a region page before its keyframe's begin".into());
            }
            let u16_at = |at: usize| u16::from_le_bytes([record[at], record[at + 1]]);
            let field = record[1];
            let coord = [u16_at(2), u16_at(4)];
            let seq = u32::from_le_bytes([record[6], record[7], record[8], record[9]]);
            let (page, pages) = (usize::from(u16_at(10)), usize::from(u16_at(12)));
            let bytes = &record[PAGE_HEADER..];
            if pages == 0 || page >= pages || pages > MAX_SEED_BYTES.div_ceil(PAGE_BYTES) {
                return Err(format!("a region page {page} of {pages}"));
            }
            // The source writes every page full but the last, and no page empty (VOX-16).
            let last = page + 1 == pages;
            if bytes.is_empty() || bytes.len() > PAGE_BYTES || (!last && bytes.len() < PAGE_BYTES) {
                return Err(format!(
                    "a region page {page} of {pages} of {} bytes",
                    bytes.len()
                ));
            }
            let key = (field, coord);
            // A new region's entry and page table are charged before they are allocated.
            let table = match seed.regions.get(&key) {
                Some(_) => 0,
                None => REGION_CHARGE + pages * PAGE_SLOT_CHARGE,
            };
            if seed.bytes + table + bytes.len() > MAX_SEED_HELD {
                return Err("region pages past the seed's bound".into());
            }
            if let Some(region) = seed.regions.get(&key)
                && (region.seq != seq
                    || region.pages.len() != pages
                    || region.pages[page].is_some())
            {
                return Err("pages of one region that disagree".into());
            }
            let region = seed.regions.entry(key).or_insert_with(|| SeedRegion {
                seq,
                pages: vec![None; pages],
            });
            region.pages[page] = Some(bytes.to_vec());
            seed.bytes += table + bytes.len();
            Ok(())
        }
        _ => Err("a record that is neither a begin nor a region page".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded(records: &[Vec<u8>], tick: u64) -> Result<World, String> {
        let mut world = World::new(euc_ecs::WorldDesc::default());
        for r in records {
            read_regions(&mut world, tick, r)?;
        }
        Ok(world)
    }

    fn records(cap: usize, regions: &[(u8, [u16; 2], u32, usize)]) -> (Vec<Vec<u8>>, u32) {
        let mut out = KeyframeOut::for_tests(cap);
        out.push(&[BEGIN]);
        for &(field, coord, seq, len) in regions {
            let bytes: Vec<u8> = (0..len).map(|k| k as u8).collect();
            write_region(&mut out, field, coord, seq, &bytes);
        }
        out.written_for_tests()
    }

    #[test]
    fn a_region_is_paged_whole_and_read_back() {
        let big = PAGE_BYTES * 2 + 5;
        let (recs, refused) = records(4 << 20, &[(3, [1, 2], 9, 10), (3, [4, 0], 2, big)]);
        assert_eq!(refused, 0);
        assert_eq!(recs.len(), 1 + 1 + 3);
        let world = seeded(&recs, 41).unwrap();
        let seed = world.resource::<ReplayRegionSeed>().unwrap();
        assert_eq!(seed.tick(), Some(41));
        assert_eq!(seed.regions(), 2);
        let small = &seed.regions[&(3, [1, 2])];
        assert_eq!(small.seq, 9);
        assert_eq!(
            small.bytes().unwrap(),
            (0..10).map(|k| k as u8).collect::<Vec<_>>()
        );
        let large = &seed.regions[&(3, [4, 0])];
        assert_eq!(large.bytes().unwrap().len(), big);
    }

    #[test]
    fn a_region_past_the_cap_is_left_out_whole_and_a_smaller_one_still_fits() {
        let cap = 64 << 10;
        let (recs, refused) = records(cap, &[(1, [0, 0], 1, 100 << 10), (1, [1, 0], 1, 1000)]);
        assert_eq!(refused, 1, "the large region was left out");
        let world = seeded(&recs, 1).unwrap();
        let seed = world.resource::<ReplayRegionSeed>().unwrap();
        assert_eq!(seed.regions(), 1);
        assert!(seed.regions.contains_key(&(1, [1, 0])));
    }

    /// D2 (REPL-41 draft review): the cache keeps only what a keyframe wrote, so a region left
    /// out, or no longer edited, leaves no entry and the cache stays within the source's cap.
    #[test]
    fn the_encoding_cache_keeps_only_what_a_keyframe_wrote() {
        let cap = 64 << 10;
        let region = |index: u32, seq: u32| CachedRegion {
            index,
            field: 1,
            coord: [index as u16, 0],
            seq,
        };
        let bytes = |len: usize| (0..len).map(|k| k as u8).collect::<Vec<u8>>();
        let encodes = std::cell::Cell::new(0);
        let keyframe = |cache: &mut KeyframeCache, regions: &[(u32, u32, usize)]| {
            let mut out = KeyframeOut::for_tests(cap);
            out.push(&[BEGIN]);
            let mut last = std::mem::take(cache);
            for &(index, seq, len) in regions {
                write_cached_region(&mut last, cache, &mut out, region(index, seq), || {
                    encodes.set(encodes.get() + 1);
                    Some(bytes(len))
                });
            }
            out.written_for_tests().1
        };
        let held = |cache: &KeyframeCache| cache.values().map(|(_, b)| b.len()).sum::<usize>();

        let mut cache = KeyframeCache::new();
        // Region 1 does not fit: it is left out and not cached.
        let refused = keyframe(&mut cache, &[(0, 1, 1000), (1, 1, 100 << 10), (2, 1, 2000)]);
        assert_eq!(refused, 1);
        assert_eq!(cache.keys().copied().collect::<Vec<_>>(), [0, 2]);
        assert!(held(&cache) <= cap);
        assert_eq!(encodes.get(), 3);

        // Unchanged regions are reused; a new seq encodes again; a region no longer edited
        // (region 0 here, its seq back at 0 or its field gone) is evicted.
        let refused = keyframe(&mut cache, &[(2, 1, 2000), (3, 4, 500)]);
        assert_eq!(refused, 0);
        assert_eq!(encodes.get(), 4, "region 2 was reused");
        assert_eq!(cache.keys().copied().collect::<Vec<_>>(), [2, 3]);
        let refused = keyframe(&mut cache, &[(2, 2, 3000), (3, 4, 500)]);
        assert_eq!((refused, encodes.get()), (0, 5));
        assert_eq!(cache[&2], (2, bytes(3000)));
        assert!(held(&cache) <= cap);

        // A failed encoding leaves the region out and uncached.
        let mut out = KeyframeOut::for_tests(cap);
        let mut last = std::mem::take(&mut cache);
        write_cached_region(&mut last, &mut cache, &mut out, region(5, 1), || None);
        assert_eq!(out.written_for_tests().1, 1);
        assert!(cache.is_empty());
    }

    /// A page record: `pages` pages of a region at `coord`, this one `page`, of `len` bytes.
    fn page_record(coord: [u16; 2], page: u16, pages: u16, len: usize) -> Vec<u8> {
        let mut r = vec![PAGE, 1];
        r.extend_from_slice(&coord[0].to_le_bytes());
        r.extend_from_slice(&coord[1].to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        r.extend_from_slice(&page.to_le_bytes());
        r.extend_from_slice(&pages.to_le_bytes());
        r.resize(PAGE_HEADER + len, 7);
        r
    }

    fn coord(k: usize) -> [u16; 2] {
        [k as u16, (k >> 16) as u16]
    }

    /// VOX-16 (batch 54 S1): an empty page, a page over a page's bytes, and a page short of a
    /// page's bytes that is not its region's last are refused; and tiny pages under new keys,
    /// each charging its region's entry and page table, are refused at the seed's bound, which
    /// covers what the seed holds and not only its payload.
    #[test]
    fn empty_and_short_pages_under_new_keys_are_refused_at_the_charged_bound() {
        let mut world = seeded(&[vec![BEGIN]], 5).unwrap();
        for k in 0..1000 {
            assert!(read_regions(&mut world, 5, &page_record(coord(k), 0, 1, 0)).is_err());
        }
        assert_eq!(world.resource::<ReplayRegionSeed>().unwrap().regions(), 0);
        let over = page_record([0, 0], 0, 1, PAGE_BYTES + 1);
        assert!(read_regions(&mut world, 5, &over).is_err());
        let short = page_record([0, 0], 0, 2, PAGE_BYTES - 1);
        assert!(read_regions(&mut world, 5, &short).is_err(), "not the last");
        read_regions(&mut world, 5, &page_record([0, 0], 1, 2, 1)).unwrap();
        read_regions(&mut world, 5, &page_record([0, 0], 0, 2, PAGE_BYTES)).unwrap();

        let mut world = seeded(&[vec![BEGIN]], 5).unwrap();
        let per_region = REGION_CHARGE + PAGE_SLOT_CHARGE + 1;
        let fits = MAX_SEED_HELD / per_region;
        let mut accepted = 0;
        for k in 0..fits + 10 {
            if read_regions(&mut world, 5, &page_record(coord(k), 0, 1, 1)).is_err() {
                break;
            }
            accepted += 1;
        }
        assert_eq!(accepted, fits, "refused at the bound, not before");
        let seed = world.resource::<ReplayRegionSeed>().unwrap();
        assert_eq!(seed.regions(), fits);
        assert!(seed.bytes <= MAX_SEED_HELD);
        // A region that names many pages charges its whole table before its first page.
        let pages = MAX_SEED_BYTES.div_ceil(PAGE_BYTES) as u16;
        let wide = page_record(coord(fits + 20), pages - 1, pages, 1);
        assert!(read_regions(&mut world, 5, &wide).is_err());
    }

    /// VOX-16: the source's output still fits the sink whole: a keyframe at the largest cap
    /// whose every region is the smallest encoding a region has (one chunk edit of one column,
    /// 28 bytes).
    #[test]
    fn a_keyframe_of_the_smallest_regions_at_the_largest_cap_is_read_whole() {
        let len = 28;
        let regions = MAX_SEED_BYTES / (PAGE_HEADER + len);
        let mut out = KeyframeOut::for_tests(MAX_SEED_BYTES);
        let bytes = vec![3u8; len];
        for k in 0..regions {
            assert!(write_region(&mut out, 1, coord(k), 1, &bytes));
        }
        let (recs, refused) = out.written_for_tests();
        assert_eq!((recs.len(), refused), (regions, 0));
        let mut world = seeded(&[vec![BEGIN]], 9).unwrap();
        for r in &recs {
            read_regions(&mut world, 9, r).unwrap();
        }
        assert_eq!(
            world.resource::<ReplayRegionSeed>().unwrap().regions(),
            regions
        );
    }

    #[test]
    fn a_begin_replaces_the_seed_and_bad_pages_are_refused() {
        let (recs, _) = records(4 << 20, &[(1, [0, 0], 1, 10)]);
        let mut world = seeded(&recs, 1).unwrap();
        read_regions(&mut world, 21, &[BEGIN]).unwrap();
        let seed = world.resource::<ReplayRegionSeed>().unwrap();
        assert_eq!(
            (seed.tick(), seed.regions()),
            (Some(21), 0),
            "replaced whole"
        );

        let page = &recs[1];
        assert!(
            read_regions(&mut world, 22, page).is_err(),
            "no begin for 22"
        );
        read_regions(&mut world, 21, page).unwrap();
        assert!(
            read_regions(&mut world, 21, page).is_err(),
            "the same page twice"
        );
        let mut past = page.clone();
        past[10] = 1; // page 1 of 1
        assert!(read_regions(&mut world, 21, &past).is_err());
        assert!(read_regions(&mut world, 21, &[9]).is_err());
        assert!(read_regions(&mut world, 21, &page[..5]).is_err());
    }
}
