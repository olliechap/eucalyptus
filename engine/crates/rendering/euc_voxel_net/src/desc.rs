//! A replicated field: its geometry and regions, the per-region base hashes and their fold
//! (R4), and the set of fields one end holds.

use std::collections::BTreeMap;

use euc_ecs::Resource;
use euc_math::{DVec3, WorldPos};
use euc_voxel_data::{VoxelChunks, VoxelEdit};

use crate::{VoxelNetDesc, VoxelNetError, MAX_REGION_CHUNKS, MAX_REGION_PIXELS};

/// A field as both ends name it: its id on the wire, where its pixel (0, 0) corner stands and how
/// large a pixel is. A region's entity stands at its centre, at `origin` plus
/// `(x × voxel_size, 0, y × voxel_size)` for its centre pixel `(x, y)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoxelNetField {
    pub id: u8,
    pub origin: WorldPos,
    /// Metres a pixel; above 0.
    pub voxel_size: f32,
}

/// How a field is cut into regions: its size, its chunks, and the regions' side and count. A
/// region `(rx, ry)` is the pixels from `(rx, ry) × side` to the next region or the field's edge,
/// so the last column and row may be narrower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldGeometry {
    pub width: u32,
    pub height: u32,
    pub chunk_size: u32,
    pub region_chunks: u8,
    pub texels: bool,
    /// Pixels a side of a region: `region_chunks × chunk_size`.
    pub side: u32,
    /// Regions across and down.
    pub cols: u32,
    pub rows: u32,
}

impl FieldGeometry {
    /// The geometry of `chunks` cut into regions of `region_chunks` chunks a side. Refuses a
    /// region side past [`MAX_REGION_CHUNKS`], a region area past [`MAX_REGION_PIXELS`] (M2),
    /// and a field of more regions a side than a `u16` coordinate holds.
    pub fn of(chunks: &VoxelChunks, region_chunks: u8) -> Result<Self, VoxelNetError> {
        let field = chunks.field();
        let (width, height, chunk_size) = (field.width(), field.height(), chunks.chunk_size());
        if region_chunks == 0 || region_chunks > MAX_REGION_CHUNKS {
            return Err(region(format!(
                "a region is 1 to {MAX_REGION_CHUNKS} chunks a side, not {region_chunks}"
            )));
        }
        let side = u64::from(region_chunks) * u64::from(chunk_size);
        if side * side > u64::from(MAX_REGION_PIXELS) {
            return Err(region(format!(
                "a region of {region_chunks} chunks of {chunk_size} pixels is {side} pixels a \
                 side, past {MAX_REGION_PIXELS} pixels"
            )));
        }
        let side = side as u32;
        let (cols, rows) = (width.div_ceil(side), height.div_ceil(side));
        if cols == 0 || rows == 0 || cols > 1 << 16 || rows > 1 << 16 {
            return Err(region(format!(
                "a {width}x{height} field in regions of {side} pixels has {cols}x{rows} regions"
            )));
        }
        Ok(Self {
            width,
            height,
            chunk_size,
            region_chunks,
            texels: chunks.texels().is_some(),
            side,
            cols,
            rows,
        })
    }

    /// How many regions the field has.
    pub fn region_count(&self) -> usize {
        self.cols as usize * self.rows as usize
    }

    /// The row-major index of region `(rx, ry)`, or `None` past the field.
    pub fn index(&self, rx: u16, ry: u16) -> Option<usize> {
        (u32::from(rx) < self.cols && u32::from(ry) < self.rows)
            .then(|| ry as usize * self.cols as usize + rx as usize)
    }

    /// The coordinate of the region at row-major `index`.
    pub fn coord(&self, index: usize) -> [u16; 2] {
        let cols = self.cols as usize;
        [(index % cols) as u16, (index / cols) as u16]
    }

    /// Region `(rx, ry)`'s pixels: x, y, width, height.
    pub fn rect(&self, rx: u16, ry: u16) -> [u32; 4] {
        let (x, y) = (u32::from(rx) * self.side, u32::from(ry) * self.side);
        [
            x,
            y,
            self.side.min(self.width - x),
            self.side.min(self.height - y),
        ]
    }

    /// The regions a clipped box (x0, y0, x1, y1, ends exclusive) touches, row by row: at most
    /// [`crate::MAX_EDIT_REGIONS`] for a box no wider and no taller than a region.
    pub fn regions_of(&self, clipped: [u32; 4]) -> impl Iterator<Item = [u16; 2]> + use<> {
        let [x0, y0, x1, y1] = clipped;
        let side = self.side;
        let (cx0, cx1) = (x0 / side, (x1.max(1) - 1) / side);
        let (cy0, cy1) = (y0 / side, (y1.max(1) - 1) / side);
        (cy0..=cy1).flat_map(move |y| (cx0..=cx1).map(move |x| [x as u16, y as u16]))
    }

    /// An edit's box clipped to the field, or `None` when it misses.
    pub fn clip(&self, edit: &VoxelEdit) -> Option<[u32; 4]> {
        edit.bounds(self.width, self.height)
    }
}

fn region(why: String) -> VoxelNetError {
    VoxelNetError::Region(why)
}

/// The fold of a field's base (R4): FNV-1a-64 over `width` and `height` (little-endian `u32`s),
/// `chunk_size` (a little-endian `u16`), `region_chunks` (a byte), `texels` (a byte, 1 or 0),
/// then each region's base hash as a little-endian `u64`, regions in row-major order (y, then x).
/// The geometry is inside, so the fold alone refuses a wrong field.
pub fn field_fold(
    width: u32,
    height: u32,
    chunk_size: u16,
    region_chunks: u8,
    texels: bool,
    region_hashes: impl IntoIterator<Item = u64>,
) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    eat(&width.to_le_bytes());
    eat(&height.to_le_bytes());
    eat(&chunk_size.to_le_bytes());
    eat(&[region_chunks, u8::from(texels)]);
    for r in region_hashes {
        eat(&r.to_le_bytes());
    }
    h
}

/// One field an end holds.
#[derive(Debug)]
pub(crate) struct FieldEntry {
    pub field: VoxelNetField,
    pub chunks: VoxelChunks,
    pub geom: FieldGeometry,
    /// Each region's base hash, row-major.
    pub region_hashes: Vec<u64>,
    pub fold: u64,
}

// The server and the follow use these; without `unfinished-sync` neither is built.
#[cfg_attr(not(feature = "unfinished-sync"), allow(dead_code))]
impl FieldEntry {
    /// Where region `index`'s entity stands: its centre.
    pub fn centre(&self, index: usize) -> WorldPos {
        let [rx, ry] = self.geom.coord(index);
        let [x, y, w, h] = self.geom.rect(rx, ry);
        let vs = f64::from(self.field.voxel_size);
        let o = self.field.origin.0;
        WorldPos(DVec3::new(
            o.x + (f64::from(x) + f64::from(w) / 2.0) * vs,
            o.y,
            o.z + (f64::from(y) + f64::from(h) / 2.0) * vs,
        ))
    }
}

/// The fields one end replicates, each with its chunks: a world resource on the server and on
/// every client, each built from the same base (the cooked bake, `BakedBase::read`, or code).
/// A client's renderer meshes from [`Self::chunks_mut`]; replicated edits arrive in the same
/// chunks.
#[derive(Debug, Default)]
pub struct VoxelNetFields {
    entries: BTreeMap<u8, FieldEntry>,
}

impl Resource for VoxelNetFields {}

impl VoxelNetFields {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `field` with its `chunks`, cut into regions as `desc` says. Refuses, with
    /// [`VoxelNetError::Region`], a field id already held, a region past [`MAX_REGION_PIXELS`]
    /// (M2), a voxel size that is not a positive number, a region radius below the region's
    /// half-diagonal (`side × voxel_size × √2 / 2`, V17), and regions `ChunkRegion::new`
    /// refuses. Computes every region's base hash and the fold, so this costs a pass over the
    /// field.
    pub fn insert(
        &mut self,
        desc: &VoxelNetDesc,
        field: VoxelNetField,
        chunks: VoxelChunks,
    ) -> Result<(), VoxelNetError> {
        if self.entries.contains_key(&field.id) {
            return Err(region(format!("field {} is already registered", field.id)));
        }
        let entry = entry(desc, field, chunks)?;
        self.entries.insert(field.id, entry);
        Ok(())
    }

    /// Field `id`'s chunks.
    pub fn chunks(&self, id: u8) -> Option<&VoxelChunks> {
        self.entries.get(&id).map(|e| &e.chunks)
    }

    /// Field `id`'s chunks, to mesh (a client's renderer) or to clear their dirty set. Editing
    /// them here is not replicated, and on a client it is overwritten by nothing: edit through
    /// requests. On the server it also breaks catch-up (G7): a catch-up encodes these chunks, so
    /// a late joiner would get an edit no live client ever saw, and the two would differ.
    pub fn chunks_mut(&mut self, id: u8) -> Option<&mut VoxelChunks> {
        self.entries.get_mut(&id).map(|e| &mut e.chunks)
    }

    /// Field `id` as it was registered.
    pub fn field(&self, id: u8) -> Option<&VoxelNetField> {
        self.entries.get(&id).map(|e| &e.field)
    }

    /// Field `id`'s geometry.
    pub fn geometry(&self, id: u8) -> Option<&FieldGeometry> {
        self.entries.get(&id).map(|e| &e.geom)
    }

    /// Field `id`'s fold ([`field_fold`]).
    pub fn fold(&self, id: u8) -> Option<u64> {
        self.entries.get(&id).map(|e| e.fold)
    }

    /// Field `id`'s region `(rx, ry)` base hash.
    pub fn region_hash(&self, id: u8, region: [u16; 2]) -> Option<u64> {
        let e = self.entries.get(&id)?;
        let i = e.geom.index(region[0], region[1])?;
        e.region_hashes.get(i).copied()
    }

    /// The ids held, in order.
    pub fn ids(&self) -> impl Iterator<Item = u8> + '_ {
        self.entries.keys().copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg_attr(not(feature = "unfinished-sync"), allow(dead_code))]
impl VoxelNetFields {
    pub(crate) fn entry(&self, id: u8) -> Option<&FieldEntry> {
        self.entries.get(&id)
    }

    pub(crate) fn entry_mut(&mut self, id: u8) -> Option<&mut FieldEntry> {
        self.entries.get_mut(&id)
    }

    pub(crate) fn entries_mut(&mut self) -> impl Iterator<Item = &mut FieldEntry> + '_ {
        self.entries.values_mut()
    }

    pub(crate) fn take_entries(&mut self) -> BTreeMap<u8, FieldEntry> {
        std::mem::take(&mut self.entries)
    }

    pub(crate) fn put_entry(&mut self, entry: FieldEntry) {
        self.entries.insert(entry.field.id, entry);
    }
}

/// Checks `field` and builds its entry.
pub(crate) fn entry(
    desc: &VoxelNetDesc,
    field: VoxelNetField,
    chunks: VoxelChunks,
) -> Result<FieldEntry, VoxelNetError> {
    let geom = FieldGeometry::of(&chunks, desc.region_chunks)?;
    if !(field.voxel_size.is_finite() && field.voxel_size > 0.0) {
        return Err(region(format!(
            "field {}: the voxel size {} is not a positive number",
            field.id, field.voxel_size
        )));
    }
    let half_diagonal = f64::from(geom.side) * f64::from(field.voxel_size) * 0.5_f64.sqrt();
    if f64::from(desc.region_radius_m) < half_diagonal {
        return Err(region(format!(
            "field {}: the region radius {} m is below the region's half-diagonal {half_diagonal:.3} m",
            field.id, desc.region_radius_m
        )));
    }
    let mut region_hashes = Vec::with_capacity(geom.region_count());
    for i in 0..geom.region_count() {
        let [rx, ry] = geom.coord(i);
        let rect = geom.rect(rx, ry);
        chunks.region(rect)?;
        region_hashes.push(chunks.region_base_hash(rect)?);
    }
    let fold = field_fold(
        geom.width,
        geom.height,
        geom.chunk_size as u16,
        geom.region_chunks,
        geom.texels,
        region_hashes.iter().copied(),
    );
    Ok(FieldEntry {
        field,
        chunks,
        geom,
        region_hashes,
        fold,
    })
}
