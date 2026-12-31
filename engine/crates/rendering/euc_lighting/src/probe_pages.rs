//! Many probe volumes at once (LGT-37): a streamed world's cells each keep their own baked
//! volume, placed as a page of the one probe buffer every reader samples and found by position
//! through a table at the buffer's head.
//!
//! The layout (`euc_renderer::forward_light::FORWARD_PROBES` documents it word by word): the
//! first [`PageTable::len`] entries are a table over the ground plane, one entry a leaf cell of
//! the active area naming its page; a page is a three-entry header (the volume's probe
//! (0, 0, 0) relative to the table's corner and its spacing; its dims and flags; what each
//! shadow channel holds) and then the volume's entries as [`ProbeVolume::gpu_coefficients`]
//! gives them. A reader finds the page by position, reads its header and samples its grid; a
//! point within half a spacing of its page's grid on the ground plane blends in the neighbour
//! across the border ([`euc_renderer::forward_light::PROBE_PAGE_SEAMS`]), so cells meet without
//! a seam. A room may have a volume of its own (LGT-67): it is in the list of rooms of each leaf
//! cell it is over, which stand behind the table, and what is in its box reads its page alone, but
//! for a metre behind its openings (LGT-69, [`ProbeOpening`]), where the other side's is blended in.
//! [`PagedProbes`] builds the whole layout at once and reads it on the CPU; the run time
//! (`ProbePages`) keeps it up to date page by page and blends each page's time keys at its
//! offset.

use std::collections::BTreeMap;

use euc_math::{Vec3, WorldPos};
use euc_renderer::forward_light::{
    place_number, twin, ForwardProbeGrid, PROBE_NO_PAGE, PROBE_OPENINGS_PER_ROOM,
    PROBE_OPENING_ENTRIES, PROBE_PAGE_HEADER, PROBE_PAGE_PLACE_SHIFT, PROBE_PAGE_SEAMS,
    PROBE_ROOMS_PER_CELL, ROOM_FRONT_M,
};
use euc_renderer::{InsertionPoint, PassKind, RenderError, RenderGraph};
use euc_rhi::{
    BindGroupLayout, BindingResource, Buffer, BufferDesc, BufferUsage, ComputePassDesc, Device,
    PipelineHandle, ShaderLibrary,
};

use crate::components::LightPlace;
use crate::lightmap_pass;
use crate::lights::LightKey;
use crate::probes::{ProbeVolume, ShL2, SH_COEFFS};
use crate::settings::LightingSettings;
use crate::time_keys::{held_key_blend, KeyBlend};
use crate::timing::GpuTimer;
use crate::LightingError;

/// Most table cells: 256 × 256 leaf cells, 1 MB of table.
pub const MAX_TABLE_CELLS: u32 = 1 << 16;
/// Table entries reserved at least, so a small world's table can grow without moving pages.
const MIN_TABLE_CAPACITY: u32 = 64;
/// How far from its room's box an opening's middle may be, along its normal: half of a wall a metre
/// thick. Farther in, it is the door of a room inside this one.
const OPENING_REACH_M: f64 = 0.5;
/// The pass that blends pages' time keys.
pub(crate) const PAGE_BLEND_PASS: &str = "lighting.probe_page_blend";
const WORKGROUP: u32 = 256;

/// A streamed cell's probes, as placed with [`crate::LightingHandle::set_probe_cell`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeCellDesc {
    /// The cell's footprint on the ground plane (its `y` is ignored). Every cell's is the same
    /// size, square, on one lattice: a world partition grid's leaf cells.
    pub footprint_min: WorldPos,
    pub footprint_max: WorldPos,
    /// Unit directions toward the sun at each key's time (LGT-36); one key is a plain volume.
    pub keys: Vec<Vec3>,
    /// The lights of the volumes' point shadow channels, in order (LGT-23).
    pub points: Vec<LightKey>,
}

/// A room's probes, as placed with [`crate::LightingHandle::set_probe_room`].
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeRoomDesc {
    /// The room with its walls, no farther than their outer faces: what is in here reads the
    /// room's probes and no others.
    pub bounds_min: WorldPos,
    pub bounds_max: WorldPos,
    /// As [`ProbeCellDesc::keys`].
    pub keys: Vec<Vec3>,
    /// As [`ProbeCellDesc::points`].
    pub points: Vec<LightKey>,
}

/// An opening of a room, such as a door, that light goes through (LGT-69), as placed with
/// [`crate::LightingHandle::set_probe_room_openings`]. Behind it, for a metre into the room, the
/// probes of the other side are blended in, so that the light does not step where the room begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeOpening {
    /// The middle of its rectangle. It is moved along the normal to the nearest side of the room's
    /// box; where that is more than half a metre, or the line does not meet the box, the opening is
    /// not in the room's own walls and does nothing.
    pub centre: WorldPos,
    /// Across the opening, either way.
    pub normal: Vec3,
    /// Half its width and its height; the height is as near to straight up as the normal allows.
    /// How an opening in a floor or a ceiling is turned is not said: light takes the square that is
    /// in it whichever way it is.
    pub half_extents: [f32; 2],
    /// The room on the other side; `None` for the outside.
    pub to_room: Option<u64>,
    /// From 0, shut, to 1.
    pub open: f32,
}

/// An opening on its room's box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedOpening {
    centre: WorldPos,
    /// Into the room.
    normal: Vec3,
    /// The unit axis of the width.
    across: Vec3,
    half_extents: [f32; 2],
    to_room: Option<u64>,
    open: f32,
}

/// The openings of a room with this box that are read: the largest, in the order given among equals.
pub(crate) fn place_openings(
    min: WorldPos,
    max: WorldPos,
    openings: &[ProbeOpening],
) -> Result<Vec<PlacedOpening>, String> {
    let mut placed = Vec::with_capacity(openings.len());
    for o in openings {
        let n = o.normal.normalize_or_zero();
        let c = o.centre.0;
        let finite = [c.x, c.y, c.z].iter().all(|v| v.is_finite());
        let sized = o.half_extents.iter().all(|h| h.is_finite() && *h > 0.0);
        if !(finite && sized && o.open.is_finite() && (n.length() - 1.0).abs() < 1e-3) {
            return Err(format!("not an opening: {o:?}"));
        }
        // Where the line along the normal comes into the box and where it leaves it.
        let (mut enters, mut leaves) = (f64::NEG_INFINITY, f64::INFINITY);
        for (at, along, lo, hi) in [
            (c.x, n.x, min.0.x, max.0.x),
            (c.y, n.y, min.0.y, max.0.y),
            (c.z, n.z, min.0.z, max.0.z),
        ] {
            let along = f64::from(along);
            if along.abs() > 1e-6 {
                let (a, b) = ((lo - at) / along, (hi - at) / along);
                enters = enters.max(a.min(b));
                leaves = leaves.min(a.max(b));
            } else if !(lo..=hi).contains(&at) {
                leaves = f64::NEG_INFINITY;
            }
        }
        if enters > leaves {
            continue;
        }
        let (step, normal) = if enters.abs() <= leaves.abs() {
            (enters, n)
        } else {
            (leaves, n * -1.0)
        };
        if step.abs() > OPENING_REACH_M {
            continue;
        }
        let mut centre = o.centre;
        centre.0.x += f64::from(n.x) * step;
        centre.0.y += f64::from(n.y) * step;
        centre.0.z += f64::from(n.z) * step;
        let [width, height] = o.half_extents;
        let (half_extents, towards) = if n.y.abs() > 0.99 {
            let half = width.min(height) * std::f32::consts::FRAC_1_SQRT_2;
            ([half; 2], Vec3::Z)
        } else {
            (o.half_extents, Vec3::Y)
        };
        placed.push(PlacedOpening {
            centre,
            normal,
            across: towards.cross(normal).normalize_or_zero(),
            half_extents,
            to_room: o.to_room,
            open: o.open.clamp(0.0, 1.0),
        });
    }
    let area = |o: &PlacedOpening| o.half_extents[0] * o.half_extents[1];
    placed.sort_by(|a, b| area(b).total_cmp(&area(a)));
    placed.truncate(PROBE_OPENINGS_PER_ROOM as usize);
    Ok(placed)
}

/// What `ProbePages` did, as of the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProbePageStats {
    /// Cells placed.
    pub cells: u32,
    /// Rooms placed (LGT-67).
    pub rooms: u32,
    /// Rooms with a page that some leaf cell under them has no place for in its list: there the
    /// leaf cell's probes light them.
    pub rooms_left_out: u32,
    /// Cells and rooms with a page in the buffer: at least one key loaded.
    pub pages: u32,
    /// Keys on the CPU, every cell and room.
    pub loaded_keys: u32,
    /// The most keys any cell holds on the GPU for a blend (0 while every page sits on a key).
    pub resident_keys: u32,
    /// Entries of the probe buffer in use and its capacity (16 bytes each).
    pub used_entries: u32,
    pub capacity_entries: u32,
    /// The table's cells.
    pub table_cells: u32,
    /// Since the start: keys written into pages or uploaded for blends, page blends run, and
    /// times every page was written again (the table outgrew its room or the buffer grew).
    pub key_uploads: u64,
    pub blends: u64,
    pub repacks: u64,
}

/// Where a volume belongs. Cells come first, so that rooms do not move their pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ProbePlace {
    Cell(u64),
    Room(u64),
}

/// A cell or a room as the handle holds it. A room's footprint is its box.
pub(crate) struct ProbeCell {
    pub(crate) desc: ProbeCellDesc,
    /// Each key's volume while it is loaded.
    pub(crate) volumes: Vec<Option<ProbeVolume>>,
    /// Changes each time the cell is placed again.
    pub(crate) generation: u64,
    /// A room's openings and when they were set, on the count that `generation` is of.
    pub(crate) openings: Vec<PlacedOpening>,
    pub(crate) openings_set: u64,
}

impl ProbeCell {
    /// The first loaded key's volume: every key has its grid, validity and channels.
    pub(crate) fn template(&self) -> Option<&ProbeVolume> {
        self.volumes.iter().flatten().next()
    }
}

/// Refuses a cell whose footprint is not a square on the ground plane.
pub(crate) fn check_footprint(min: WorldPos, max: WorldPos) -> Result<f64, String> {
    let (sx, sz) = (max.0.x - min.0.x, max.0.z - min.0.z);
    if !(sx.is_finite() && sx > 0.0 && (sx - sz).abs() <= sx * 1e-9) {
        return Err(format!("a footprint of {sx} × {sz} m is not a square"));
    }
    Ok(sx)
}

fn room_size(min: WorldPos, max: WorldPos) -> [f64; 3] {
    let (lo, hi) = (min.0, max.0);
    [hi.x - lo.x, hi.y - lo.y, hi.z - lo.z]
}

/// Refuses a room without an inside.
pub(crate) fn check_room(min: WorldPos, max: WorldPos) -> Result<(), String> {
    let sizes = room_size(min, max);
    if sizes.iter().all(|s| s.is_finite() && *s > 0.0) {
        Ok(())
    } else {
        Err(format!("a room of {sizes:?} m"))
    }
}

/// Refuses a key's volume that does not match the cell's other keys.
pub(crate) fn check_same_grid(a: &ProbeVolume, b: &ProbeVolume) -> Result<(), String> {
    let same = a.origin == b.origin
        && a.spacing_m == b.spacing_m
        && a.dims == b.dims
        && a.valid == b.valid
        && a.shadow_sun == b.shadow_sun
        && a.shadow_points == b.shadow_points
        && a.shadow.len() == b.shadow.len();
    if same {
        Ok(())
    } else {
        Err("the key's volume does not match the cell's grid, validity or shadow channels".into())
    }
}

/// The table over the ground plane: `dims` leaf cells of `cell_m` from `origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageTable {
    pub origin: WorldPos,
    pub cell_m: f64,
    pub dims: [u32; 2],
}

impl PageTable {
    /// The table over footprints (min, max): every one square, the same size and on one
    /// lattice. `None` for none.
    pub fn covering(footprints: &[(WorldPos, WorldPos)]) -> Result<Option<Self>, String> {
        let Some(first) = footprints.first() else {
            return Ok(None);
        };
        let cell_m = check_footprint(first.0, first.1)?;
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for (min, max) in footprints {
            let size = check_footprint(*min, *max)?;
            if (size - cell_m).abs() > cell_m * 1e-9 {
                return Err(format!(
                    "footprints of {size} m and {cell_m} m: cells must be the same size"
                ));
            }
            lo = [lo[0].min(min.0.x), lo[1].min(min.0.z)];
            hi = [hi[0].max(max.0.x), hi[1].max(max.0.z)];
        }
        for (min, _) in footprints {
            for (v, o) in [(min.0.x, lo[0]), (min.0.z, lo[1])] {
                let k = (v - o) / cell_m;
                if (k - k.round()).abs() > 1e-6 {
                    return Err("footprints are not on one lattice".into());
                }
            }
        }
        let dims = [0, 1].map(|i| ((hi[i] - lo[i]) / cell_m).round() as u64);
        if dims[0] * dims[1] > u64::from(MAX_TABLE_CELLS) {
            return Err(format!(
                "the cells span {} × {} leaf cells; at most {MAX_TABLE_CELLS} table cells",
                dims[0], dims[1]
            ));
        }
        let mut origin = first.0;
        origin.0.x = lo[0];
        origin.0.z = lo[1];
        origin.0.y = 0.0;
        Ok(Some(Self {
            origin,
            cell_m,
            dims: [dims[0] as u32, dims[1] as u32],
        }))
    }

    pub fn len(&self) -> usize {
        self.dims[0] as usize * self.dims[1] as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The table entry of the cell whose footprint starts at `min`.
    pub fn slot(&self, min: WorldPos) -> usize {
        let x = ((min.0.x - self.origin.0.x) / self.cell_m).round() as usize;
        let z = ((min.0.z - self.origin.0.z) / self.cell_m).round() as usize;
        z * self.dims[0] as usize + x
    }

    /// What the readers' uniform holds, relative to the scene's origin.
    pub fn grid(&self, scene_origin: WorldPos) -> ForwardProbeGrid {
        ForwardProbeGrid {
            origin: self.origin.relative_to(scene_origin),
            spacing_m: self.cell_m as f32,
            dims: [self.dims[0], 1, self.dims[1]],
            paged: true,
        }
    }
}

/// A room's box: its low and its high corner.
type RoomBox = (WorldPos, WorldPos);

/// A room as its lists hold it.
struct RoomShape<'a> {
    /// The caller's key, by which openings name it.
    room: u64,
    bounds: RoomBox,
    openings: &'a [PlacedOpening],
}

/// The rooms over each leaf cell of a table, the smallest box first, then in the order given; behind
/// them each room's openings.
#[derive(Clone, Debug, Default, PartialEq)]
struct RoomLists {
    /// By table entry, numbers of rooms.
    cells: Vec<Vec<u32>>,
    /// The keys of the rooms that some cell has no place for.
    left_out: Vec<u64>,
    /// How many openings each room has. All have their place, open or not, so that a door that opens
    /// moves nothing.
    openings: Vec<u32>,
}

impl RoomLists {
    fn new(table: &PageTable, rooms: &[RoomShape<'_>]) -> Self {
        let mut cells = vec![Vec::new(); table.len()];
        let mut left_out = Vec::new();
        let volume = |room: &RoomShape<'_>| {
            let (min, max) = room.bounds;
            room_size(min, max).iter().product::<f64>()
        };
        let mut order: Vec<usize> = (0..rooms.len()).collect();
        order.sort_by(|a, b| volume(&rooms[*a]).total_cmp(&volume(&rooms[*b])));
        // A surface just outside of the box may face into it.
        let reach = f64::from(ROOM_FRONT_M);
        for room in order {
            let (min, max) = rooms[room].bounds;
            let span = |lo: f64, hi: f64, n: u32| {
                let first = ((lo - reach) / table.cell_m).floor().max(0.0) as u32;
                let end = ((hi + reach) / table.cell_m).floor() + 1.0;
                first..end.clamp(0.0, f64::from(n)) as u32
            };
            let (o, dims) = (table.origin.0, table.dims);
            let mut is_out = false;
            for z in span(min.0.z - o.z, max.0.z - o.z, dims[1]) {
                for x in span(min.0.x - o.x, max.0.x - o.x, dims[0]) {
                    let list = &mut cells[(z * dims[0] + x) as usize];
                    if list.len() < PROBE_ROOMS_PER_CELL as usize {
                        list.push(room as u32);
                    } else {
                        is_out = true;
                    }
                }
            }
            if is_out {
                left_out.push(rooms[room].room);
            }
        }
        Self {
            cells,
            left_out,
            openings: Self::count_openings(rooms).collect(),
        }
    }

    fn count_openings(rooms: &[RoomShape<'_>]) -> impl Iterator<Item = u32> {
        rooms.iter().map(|r| r.openings.len() as u32)
    }

    /// Entries that this many openings of a room take.
    fn block(openings: u32) -> u32 {
        if openings > 0 {
            1 + PROBE_OPENING_ENTRIES * openings
        } else {
            0
        }
    }

    /// Where the rooms' openings begin.
    fn openings_at(&self) -> u32 {
        let rooms: usize = self.cells.iter().map(Vec::len).sum();
        (self.cells.len() + 2 * rooms) as u32
    }

    /// Entries the table takes with the lists and the openings behind it.
    fn entries(&self) -> u32 {
        self.openings_at() + self.openings.iter().map(|n| Self::block(*n)).sum::<u32>()
    }

    /// The openings of the rooms, those that are not shut first in each. `pages` has each room's page.
    fn write_openings(
        &self,
        table: &PageTable,
        rooms: &[RoomShape<'_>],
        pages: &[u32],
    ) -> Vec<[f32; 4]> {
        let others: BTreeMap<u64, (u32, &[PlacedOpening])> = rooms
            .iter()
            .zip(pages)
            .map(|(room, page)| (room.room, (*page, room.openings)))
            .collect();
        let mut out = Vec::new();
        for (room, count) in rooms.iter().zip(&self.openings) {
            let end = out.len() + Self::block(*count) as usize;
            if *count > 0 {
                let open = || room.openings.iter().filter(|o| o.open > 0.0);
                out.push([open().count() as u32, 0, 0, 0].map(f32::from_bits));
                for o in open() {
                    let other = o.to_room.and_then(|to| others.get(&to));
                    // Two rooms that both have the door blend to one half where they meet. A room
                    // around this one has it not, and does not blend.
                    let back = |(_, theirs): &(u32, &[PlacedOpening])| {
                        theirs.iter().any(|o| o.to_room == Some(room.room))
                    };
                    let share = if other.is_some_and(back) { 0.5 } else { 1.0 };
                    let page = f32::from_bits(other.map_or(PROBE_NO_PAGE, |(page, _)| *page));
                    let c = o.centre.relative_to(table.origin);
                    let (n, u, [width, height]) = (o.normal, o.across, o.half_extents);
                    out.push([c.x, c.y, c.z, page]);
                    out.push([n.x, n.y, n.z, width]);
                    out.push([u.x, u.y, u.z, height]);
                    out.push([o.open, share, 0.0, 0.0]);
                }
            }
            out.resize(end, [0.0; 4]);
        }
        out
    }

    /// The table and the lists. `own` has each cell's page and `pages` each room's.
    fn write(
        &self,
        table: &PageTable,
        rooms: &[RoomShape<'_>],
        own: &[u32],
        pages: &[u32],
    ) -> Vec<[f32; 4]> {
        let mut head = Vec::with_capacity(self.entries() as usize);
        let mut at = table.len() as u32;
        for (page, list) in own.iter().zip(&self.cells) {
            let n = list.len() as u32;
            let first = if n > 0 { at } else { 0 };
            head.push([*page, first, n, 0].map(f32::from_bits));
            at += 2 * n;
        }
        let mut next = self.openings_at();
        let openings: Vec<u32> = self
            .openings
            .iter()
            .map(|n| {
                let at = if *n > 0 { next } else { 0 };
                next += Self::block(*n);
                at
            })
            .collect();
        for room in self.cells.iter().flatten() {
            let (min, max) = rooms[*room as usize].bounds;
            let (lo, hi) = (min.relative_to(table.origin), max.relative_to(table.origin));
            head.push([lo.x, lo.y, lo.z, f32::from_bits(pages[*room as usize])]);
            let openings = openings[*room as usize];
            head.push([hi.x, hi.y, hi.z, f32::from_bits(openings)]);
        }
        head.extend(self.write_openings(table, rooms, pages));
        head
    }
}

/// A page's header: the volume's probe (0, 0, 0) relative to the table's corner and its spacing;
/// its dims, flags and place (`room`, or outside); the bits of what each shadow channel holds.
pub fn page_header(
    table: &PageTable,
    volume: &ProbeVolume,
    lights: [u32; 4],
    seams: bool,
    room: Option<u64>,
) -> [[f32; 4]; 3] {
    let o = volume.origin.relative_to(table.origin);
    let seams = if seams { PROBE_PAGE_SEAMS } else { 0 };
    let flags = seams | (place_number(room) << PROBE_PAGE_PLACE_SHIFT);
    let d = volume.dims;
    [
        [o.x, o.y, o.z, volume.spacing_m],
        [d[0], d[1], d[2], flags].map(f32::from_bits),
        lights.map(f32::from_bits),
    ]
}

/// Entries a page of `volume` takes.
pub fn page_entries(volume: &ProbeVolume) -> u32 {
    PROBE_PAGE_HEADER + (volume.len() * SH_COEFFS) as u32
}

/// One cell of a [`PagedProbes`].
#[derive(Clone, Copy, Debug)]
pub struct PagedCell<'a> {
    pub footprint_min: WorldPos,
    pub footprint_max: WorldPos,
    pub volume: &'a ProbeVolume,
    /// What each shadow channel holds (0 none, `u32::MAX` the sun, slot + 1 a local light).
    pub lights: [u32; 4],
}

/// One room of a [`PagedProbes`] (LGT-67).
#[derive(Clone, Copy, Debug)]
pub struct PagedRoom<'a> {
    /// The key by which the other rooms' openings name it.
    pub room: u64,
    pub bounds_min: WorldPos,
    pub bounds_max: WorldPos,
    pub volume: &'a ProbeVolume,
    /// As [`PagedCell::lights`].
    pub lights: [u32; 4],
    /// As for [`crate::LightingHandle::set_probe_room_openings`].
    pub openings: &'a [ProbeOpening],
}

/// A paged probe buffer built at once, packed in the cells' order: what the run time keeps up
/// to date page by page, and the CPU twin of what every reader samples.
#[derive(Clone, Debug, PartialEq)]
pub struct PagedProbes {
    pub table: PageTable,
    pub entries: Vec<[f32; 4]>,
}

impl PagedProbes {
    pub fn build(cells: &[PagedCell<'_>], seams: bool) -> Result<Self, LightingError> {
        Self::build_with_rooms(cells, &[], seams)
    }

    /// [`Self::build`] with rooms over the cells, their pages after the cells'.
    pub fn build_with_rooms(
        cells: &[PagedCell<'_>],
        rooms: &[PagedRoom<'_>],
        seams: bool,
    ) -> Result<Self, LightingError> {
        let footprints: Vec<_> = cells
            .iter()
            .map(|c| (c.footprint_min, c.footprint_max))
            .collect();
        let table = PageTable::covering(&footprints)
            .map_err(LightingError::BadProbeVolume)?
            .ok_or_else(|| LightingError::BadProbeVolume("no cells".into()))?;
        let bad = LightingError::BadProbeVolume;
        let mut openings = Vec::with_capacity(rooms.len());
        for r in rooms {
            check_room(r.bounds_min, r.bounds_max).map_err(bad)?;
            openings.push(place_openings(r.bounds_min, r.bounds_max, r.openings).map_err(bad)?);
        }
        let shapes: Vec<RoomShape> = rooms
            .iter()
            .zip(&openings)
            .map(|(r, openings)| RoomShape {
                room: r.room,
                bounds: (r.bounds_min, r.bounds_max),
                openings,
            })
            .collect();
        let lists = RoomLists::new(&table, &shapes);
        let mut entries = vec![[0.0; 4]; lists.entries() as usize];
        let mut own = vec![PROBE_NO_PAGE; table.len()];
        for cell in cells {
            let slot = table.slot(cell.footprint_min);
            if own[slot] != PROBE_NO_PAGE {
                return Err(LightingError::BadProbeVolume(
                    "two cells in one place".into(),
                ));
            }
            own[slot] = entries.len() as u32;
            entries.extend(page_header(&table, cell.volume, cell.lights, seams, None));
            entries.extend(cell.volume.gpu_coefficients());
        }
        let mut pages = Vec::with_capacity(rooms.len());
        for room in rooms {
            pages.push(entries.len() as u32);
            entries.extend(page_header(
                &table,
                room.volume,
                room.lights,
                false,
                Some(room.room),
            ));
            entries.extend(room.volume.gpu_coefficients());
        }
        let head = lists.write(&table, &shapes, &own, &pages);
        entries[..head.len()].copy_from_slice(&head);
        Ok(Self { table, entries })
    }

    pub fn grid(&self, scene_origin: WorldPos) -> ForwardProbeGrid {
        self.table.grid(scene_origin)
    }

    /// The blended probes at `p` as every reader computes them; `None` where no valid probe
    /// covers it.
    pub fn sample(&self, p: WorldPos) -> Option<ShL2> {
        self.sample_at(p, Vec3::ZERO)
    }

    /// [`Self::sample`] on a surface with this normal, which says on which side of a room's wall
    /// it is; zero for none.
    pub fn sample_at(&self, p: WorldPos, normal: Vec3) -> Option<ShL2> {
        let view = euc_renderer::forward_light::ForwardViewLight {
            probes: Some(self.grid(WorldPos::ORIGIN)),
            ..Default::default()
        };
        let p = p.relative_to(WorldPos::ORIGIN);
        twin::probe_sh_at(&view, &self.entries, p, normal).map(|coeffs| ShL2 { coeffs })
    }

    /// The static visibility at `p` of the light whose channel code is `code`.
    pub fn visibility(&self, p: WorldPos, code: u32) -> f32 {
        twin::paged_visibility(
            &self.grid(WorldPos::ORIGIN),
            &self.entries,
            p.relative_to(WorldPos::ORIGIN),
            code,
        )
    }
}

/// What the resolve asks of the paged probes for a local light: its slot, its place
/// ([`euc_renderer::forward_light::place_number`], 0 for not known) and whether it has a shadow map
/// in the view (LGT-73).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlacedLight {
    pub slot: u32,
    pub place: u32,
    pub mapped: bool,
}

impl PagedProbes {
    /// The share of the light at `p`, on a surface with this normal, that the baked static casters
    /// and the walls of its place let through: the CPU twin of the resolve's `static_visibility`.
    pub fn local_visibility(&self, p: WorldPos, normal: Vec3, light: PlacedLight) -> f32 {
        twin::local_visibility(
            &self.grid(WorldPos::ORIGIN),
            &self.entries,
            p.relative_to(WorldPos::ORIGIN),
            normal,
            (light.slot + 1, light.place, light.mapped),
        )
    }
}

/// A page's blend this frame.
struct PageBlend {
    params: Buffer,
    a: Buffer,
    b: Buffer,
    entries: u32,
}

/// One cell's page in the buffer.
struct Page {
    generation: u64,
    /// Where its header starts and the entries it takes.
    offset: u32,
    len: u32,
    /// The header as last written.
    header: Option<[[u32; 4]; 3]>,
    /// The pair the sun picked last, over the loaded keys.
    held: Option<KeyBlend>,
    /// What the page's probes hold.
    written: Option<KeyBlend>,
    /// The pair's keys on the GPU while it blends two.
    gpu_keys: Vec<(usize, Buffer)>,
    params: Option<Buffer>,
}

impl Page {
    fn free_gpu(&mut self, device: &Device) {
        for (_, b) in self.gpu_keys.drain(..) {
            device.destroy_buffer(b);
        }
        if let Some(p) = self.params.take() {
            device.destroy_buffer(p);
        }
    }
}

/// Grows the probe buffer to a size in bytes: the buffer, and whether it is new (empty).
pub(crate) type GrowBuffer<'a> =
    dyn FnMut(&Device, u64) -> Result<(Buffer, bool), RenderError> + 'a;

/// What the readers' uniform needs from the pages this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PagedFrame {
    pub(crate) table: PageTable,
    /// Some page's channels hold a light whose map leaves baked casters out.
    pub(crate) masked: bool,
    /// Some page's channels hold a lamp for the views where it has no map (LGT-73).
    pub(crate) unmapped: bool,
    /// Some page's first channel is the sun's.
    pub(crate) sun_channel: bool,
}

/// The pages' run time: the allocator over the probe buffer, each page's keys and blends.
#[derive(Default)]
pub(crate) struct ProbePages {
    table: Option<PageTable>,
    /// Entries reserved for the table and the lists of rooms at the buffer's head; pages start
    /// after them.
    table_capacity: u32,
    lists: RoomLists,
    /// When the openings that the buffer holds were set.
    openings_set: u64,
    pages: BTreeMap<ProbePlace, Page>,
    /// Free ranges `(start, len)` between pages, by start.
    free: Vec<(u32, u32)>,
    /// One past the last entry in use.
    end: u32,
    /// The buffer's capacity in entries the last time pages were written into it.
    capacity: u32,
    pending: Vec<PageBlend>,
    pipeline: Option<(PipelineHandle, BindGroupLayout)>,
    pub(crate) stats: ProbePageStats,
}

impl ProbePages {
    /// Where a light that says it hangs in a room is to count as hanging: a room without a page reads
    /// the outdoor one, and one that some leaf cell's list left out, last time, reads now this and
    /// now that (LGT-73).
    pub(crate) fn light_place(
        &self,
        place: LightPlace,
        cells: &BTreeMap<ProbePlace, ProbeCell>,
    ) -> LightPlace {
        let LightPlace::Room(room) = place else {
            return place;
        };
        let probes = cells.get(&ProbePlace::Room(room));
        if probes.and_then(ProbeCell::template).is_none() {
            LightPlace::Outside
        } else if self.lists.left_out.contains(&room) {
            LightPlace::Unknown
        } else {
            place
        }
    }

    /// Frees every page's GPU keys and parameters (REND-55).
    pub(crate) fn destroy(&mut self, device: &Device) {
        for page in self.pages.values_mut() {
            page.free_gpu(device);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Frees every page and its GPU keys.
    pub(crate) fn clear(&mut self, device: &Device) {
        for (_, mut page) in std::mem::take(&mut self.pages) {
            page.free_gpu(device);
        }
        self.table = None;
        self.table_capacity = 0;
        self.lists = RoomLists::default();
        self.free.clear();
        self.end = 0;
        self.pending.clear();
        self.stats = ProbePageStats {
            key_uploads: self.stats.key_uploads,
            blends: self.stats.blends,
            repacks: self.stats.repacks,
            ..ProbePageStats::default()
        };
    }

    fn release(&mut self, device: &Device, cell: ProbePlace) {
        if let Some(mut page) = self.pages.remove(&cell) {
            page.free_gpu(device);
            self.free.push((page.offset, page.len));
            self.free.sort_unstable();
            // Merge neighbours.
            let mut merged: Vec<(u32, u32)> = Vec::with_capacity(self.free.len());
            for (s, l) in self.free.drain(..) {
                match merged.last_mut() {
                    Some((ps, pl)) if *ps + *pl == s => *pl += l,
                    _ => merged.push((s, l)),
                }
            }
            if let Some((s, l)) = merged.last().copied()
                && s + l == self.end
            {
                self.end = s;
                merged.pop();
            }
            self.free = merged;
        }
    }

    fn allocate(&mut self, len: u32) -> u32 {
        if let Some(i) = self.free.iter().position(|(_, l)| *l >= len) {
            let (s, l) = self.free[i];
            if l == len {
                self.free.remove(i);
            } else {
                self.free[i] = (s + len, l - len);
            }
            return s;
        }
        let s = self.end;
        self.end += len;
        s
    }

    /// Lays every page out again, packed in cell order after the room for the table and its lists.
    fn repack(&mut self, head_len: u32) {
        self.table_capacity = head_len.max(MIN_TABLE_CAPACITY).next_power_of_two();
        self.free.clear();
        self.end = self.table_capacity;
        for page in self.pages.values_mut() {
            page.offset = self.end;
            self.end += page.len;
            page.header = None;
            page.written = None;
        }
        self.stats.repacks += 1;
    }

    /// In prepare, under the handle's lock: brings the pages to `cells` for a sun toward
    /// `to_sun`, writing what changed into the probe buffer (`buffer` grows, and every page is
    /// written again, when it must). `lights` gives each cell's channel codes this frame.
    /// Returns what the uniform needs, or `None` with no page.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update(
        &mut self,
        device: &Device,
        cells: &BTreeMap<ProbePlace, ProbeCell>,
        to_sun: Option<Vec3>,
        settings: &LightingSettings,
        lights: &dyn Fn(&ProbeCell, &ProbeVolume) -> [u32; 4],
        buffer: &mut GrowBuffer<'_>,
    ) -> Result<Option<PagedFrame>, RenderError> {
        self.pending.clear();
        // Pages whose cell went, was placed again or has no key loaded go first.
        let gone: Vec<ProbePlace> = self
            .pages
            .iter()
            .filter(|(id, page)| {
                cells
                    .get(id)
                    .is_none_or(|c| c.generation != page.generation || c.template().is_none())
            })
            .map(|(id, _)| *id)
            .collect();
        let removed = !gone.is_empty();
        for id in gone {
            self.release(device, id);
        }
        let live: Vec<(&ProbePlace, &ProbeCell)> = cells
            .iter()
            .filter(|(_, c)| c.template().is_some())
            .collect();
        let is_room = |place: &ProbePlace| matches!(place, ProbePlace::Room(_));
        let mut rooms: Vec<RoomShape> = Vec::new();
        let mut footprints: Vec<RoomBox> = Vec::new();
        for (place, c) in &live {
            let bounds = (c.desc.footprint_min, c.desc.footprint_max);
            match place {
                ProbePlace::Cell(_) => footprints.push(bounds),
                ProbePlace::Room(room) => rooms.push(RoomShape {
                    room: *room,
                    bounds,
                    openings: &c.openings,
                }),
            }
        }
        let placed_rooms = cells.keys().filter(|place| is_room(place)).count() as u32;
        let placed_cells = cells.len() as u32 - placed_rooms;
        // The handle checked each cell; a set that disagrees (cells of two grids) keeps the
        // first lattice's cells.
        let table = PageTable::covering(&footprints).unwrap_or_default();
        let Some(table) = table else {
            self.clear(device);
            self.stats = ProbePageStats {
                cells: placed_cells,
                rooms: placed_rooms,
                ..self.stats
            };
            return Ok(None);
        };
        let table_changed = self.table != Some(table);
        self.table = Some(table);
        let added = live.iter().any(|(id, _)| !self.pages.contains_key(id));
        let openings_set = live.iter().map(|(_, c)| c.openings_set).max().unwrap_or(0);
        let openings_changed = self.openings_set != openings_set;
        self.openings_set = openings_set;
        let recounted = openings_changed
            && !RoomLists::count_openings(&rooms).eq(self.lists.openings.iter().copied());
        let relisted = table_changed || added || removed || recounted;
        if relisted {
            self.lists = RoomLists::new(&table, &rooms);
        }
        let head = self.lists.entries();
        let mut rewrite = self.table_capacity < head;
        for (id, cell) in &live {
            if self.pages.contains_key(id) {
                continue;
            }
            let len = page_entries(cell.template().expect("live"));
            self.pages.insert(
                **id,
                Page {
                    generation: cell.generation,
                    offset: 0,
                    len,
                    header: None,
                    held: None,
                    written: None,
                    gpu_keys: Vec::new(),
                    params: None,
                },
            );
            if !rewrite {
                let at = self.allocate(len);
                self.pages.get_mut(id).expect("inserted").offset = at;
            }
        }
        if rewrite || self.table_capacity == 0 {
            self.repack(head);
            rewrite = true;
        }
        let (gpu, fresh) = buffer(device, u64::from(self.end) * 16)?;
        if fresh && !rewrite {
            // The buffer grew: its contents are gone, and the pages pack again.
            self.repack(head);
            rewrite = true;
            let (_, _) = buffer(device, u64::from(self.end) * 16)?;
        }
        if rewrite {
            for page in self.pages.values_mut() {
                page.header = None;
                page.written = None;
            }
        }

        let mut frame = PagedFrame {
            table,
            masked: false,
            unmapped: false,
            sun_channel: false,
        };
        let mut most_resident = 0;
        let mut loaded = 0;
        for (id, cell) in &live {
            let page = self.pages.get_mut(id).expect("placed above");
            let template = cell.template().expect("live");
            loaded += cell.volumes.iter().flatten().count() as u32;
            // The header: the channels' lights move with the light slots.
            let codes = lights(cell, template);
            frame.masked |= codes.iter().any(|c| lightmap_pass::is_masked(*c));
            frame.unmapped |= codes.iter().any(|c| lightmap_pass::is_unmapped(*c));
            frame.sun_channel |= codes[0] == crate::lightmap_pass::SUN_CHANNEL;
            // A room's page never blends with another.
            let seams = settings.probe_page_seams && !is_room(id);
            let room = match id {
                ProbePlace::Cell(_) => None,
                ProbePlace::Room(room) => Some(*room),
            };
            let header = page_header(&table, template, codes, seams, room);
            let bits = header.map(|e| e.map(f32::to_bits));
            if table_changed || page.header != Some(bits) {
                let bytes: Vec<u8> = header
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                device.write_buffer(gpu, u64::from(page.offset) * 16, &bytes)?;
                page.header = Some(bits);
            }
            // The pair over the loaded keys.
            let present: Vec<bool> = cell.volumes.iter().map(Option::is_some).collect();
            let first = present.iter().position(|p| *p).expect("live");
            let mut pair = held_key_blend(
                page.held,
                &cell.desc.keys,
                &present,
                to_sun.unwrap_or(Vec3::ZERO),
                settings.time_key_hysteresis_deg,
            )
            .unwrap_or(KeyBlend::single(first));
            if !settings.time_key_blend {
                pair = pair.nearest();
            }
            page.held = Some(pair);
            let probes_at = u64::from(page.offset + PROBE_PAGE_HEADER) * 16;
            let reads = pair.reads();
            if let [key] = reads[..] {
                for (_, b) in page.gpu_keys.drain(..) {
                    device.destroy_buffer(b);
                }
                if page.written.map(|w| w.reads()) != Some(vec![key]) {
                    let volume = cell.volumes[key].as_ref().expect("present");
                    device.write_buffer(gpu, probes_at, &entry_bytes(volume))?;
                    page.written = Some(pair);
                    self.stats.key_uploads += 1;
                }
                continue;
            }
            let wanted = pair.keys();
            let (keep, drop): (Vec<_>, Vec<_>) = page
                .gpu_keys
                .drain(..)
                .partition(|(k, _)| wanted.contains(k));
            for (_, b) in drop {
                device.destroy_buffer(b);
            }
            page.gpu_keys = keep;
            for k in wanted {
                if page.gpu_keys.iter().any(|(r, _)| *r == k) {
                    continue;
                }
                let bytes = entry_bytes(cell.volumes[k].as_ref().expect("present"));
                let b = device.create_buffer(&BufferDesc::new(
                    format!("lighting.probe_page_key{k}"),
                    (bytes.len() as u64).max(16),
                    BufferUsage::STORAGE | BufferUsage::COPY_DST,
                ))?;
                device.write_buffer(b, 0, &bytes)?;
                page.gpu_keys.push((k, b));
                self.stats.key_uploads += 1;
            }
            most_resident = most_resident.max(page.gpu_keys.len() as u32);
            let needed = match page.written {
                None => true,
                Some(w) => {
                    w.keys() != pair.keys()
                        || (w.weight - pair.weight).abs() >= settings.probe_blend_step
                }
            };
            if !needed {
                continue;
            }
            let params = match page.params {
                Some(p) => p,
                None => {
                    let p = device.create_buffer(&BufferDesc::new(
                        "lighting.probe_page_blend_params",
                        16,
                        BufferUsage::UNIFORM | BufferUsage::COPY_DST,
                    ))?;
                    page.params = Some(p);
                    p
                }
            };
            let entries = (template.len() * SH_COEFFS) as u32;
            let mut record = Vec::with_capacity(16);
            record.extend(entries.to_le_bytes());
            record.extend(pair.weight.to_le_bytes());
            record.extend((page.offset + PROBE_PAGE_HEADER).to_le_bytes());
            record.extend([0u8; 4]);
            device.write_buffer(params, 0, &record)?;
            let key = |k: usize| page.gpu_keys.iter().find(|(r, _)| *r == k).map(|(_, b)| *b);
            if let (Some(a), Some(b)) = (key(pair.first), key(pair.second)) {
                self.pending.push(PageBlend {
                    params,
                    a,
                    b,
                    entries,
                });
                page.written = Some(pair);
            }
        }
        // The table, the lists of rooms and their openings, whenever they or a page moved; a door that
        // only moves writes the openings.
        let write = |at: u32, entries: Vec<[f32; 4]>| {
            let bytes: Vec<u8> = entries
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            device.write_buffer(gpu, u64::from(at) * 16, &bytes)
        };
        if relisted || rewrite || openings_changed {
            let mut own = vec![PROBE_NO_PAGE; table.len()];
            let mut room_pages = Vec::with_capacity(rooms.len());
            for (id, cell) in &live {
                let page = self.pages[id].offset;
                if is_room(id) {
                    room_pages.push(page);
                } else {
                    own[table.slot(cell.desc.footprint_min)] = page;
                }
            }
            if relisted || rewrite {
                write(0, self.lists.write(&table, &rooms, &own, &room_pages))?;
            } else {
                let openings = self.lists.write_openings(&table, &rooms, &room_pages);
                write(self.lists.openings_at(), openings)?;
            }
        }
        self.capacity = self.end;
        self.stats.cells = placed_cells;
        self.stats.rooms = placed_rooms;
        self.stats.rooms_left_out = self.lists.left_out.len() as u32;
        self.stats.pages = self.pages.len() as u32;
        self.stats.loaded_keys = loaded;
        self.stats.resident_keys = most_resident;
        self.stats.used_entries =
            self.table_capacity + self.pages.values().map(|p| p.len).sum::<u32>();
        self.stats.capacity_entries = self.capacity;
        self.stats.table_cells = table.len() as u32;
        Ok(Some(frame))
    }

    /// Adds the pages' blends, one dispatch a page whose pair or weight moved, writing
    /// `a·(1−w) + b·w` at the page's offset ([`crate::time_keys::blend_probe_entries`] is the
    /// twin).
    pub(crate) fn add_pass(
        &mut self,
        device: &Device,
        shaders: &ShaderLibrary,
        graph: &mut RenderGraph,
        probes: Buffer,
        timer: GpuTimer,
    ) -> Result<(), RenderError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if self.pipeline.is_none() {
            let (pipeline, group, params) = crate::probe_keys::blend_pipeline(device, shaders)?;
            device.destroy_buffer(params);
            self.pipeline = Some((pipeline, group));
        }
        let (pipeline, group) = self.pipeline.expect("made above");
        let blends = std::mem::take(&mut self.pending);
        self.stats.blends += blends.len() as u64;
        graph.add_pass(
            PAGE_BLEND_PASS,
            InsertionPoint::PreDepth,
            PassKind::Compute { async_ok: false },
            move |pass| {
                pass.side_effect();
                Box::new(move |ctx| {
                    ctx.encoder.begin_compute_pass(&ComputePassDesc {
                        label: ctx.pass_name().into(),
                        timestamps: timer.pass(PAGE_BLEND_PASS),
                    });
                    ctx.encoder.set_pipeline(pipeline);
                    for blend in &blends {
                        ctx.bind_sequential(
                            0,
                            PAGE_BLEND_PASS,
                            group,
                            [
                                BindingResource::buffer(blend.params),
                                BindingResource::buffer(blend.a),
                                BindingResource::buffer(blend.b),
                                BindingResource::buffer(probes),
                            ],
                        );
                        ctx.encoder
                            .dispatch(blend.entries.div_ceil(WORKGROUP), 1, 1);
                    }
                    ctx.encoder.end_compute_pass();
                })
            },
        );
        Ok(())
    }
}

fn entry_bytes(volume: &ProbeVolume) -> Vec<u8> {
    volume
        .gpu_coefficients()
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::DVec3;

    fn at(x: f64, y: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, y, z))
    }

    /// LGT-73: the number of a page's place and the seams' bit do not touch each other.
    #[test]
    fn a_header_holds_its_place_and_its_seams() {
        let v = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let table = PageTable::covering(&[(at(0.0, 0.0, 0.0), at(16.0, 0.0, 16.0))]);
        let table = table.unwrap().unwrap();
        for room in std::iter::once(None).chain((0..10_000).map(Some)) {
            for seams in [false, true] {
                let word = page_header(&table, &v, [0; 4], seams, room)[1][3].to_bits();
                assert_eq!(word & PROBE_PAGE_SEAMS != 0, seams);
                assert_eq!(
                    word >> PROBE_PAGE_PLACE_SHIFT,
                    place_number(room),
                    "{room:?}"
                );
            }
        }
    }

    /// LGT-67: the smallest of nested rooms is read, whatever the order they are given in, and with
    /// one room too many the largest gives way.
    #[test]
    fn the_smallest_room_comes_first() {
        let leaf = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let cell = [PagedCell {
            footprint_min: at(0.0, 0.0, 0.0),
            footprint_max: at(16.0, 0.0, 16.0),
            volume: &leaf,
            lights: [0; 4],
        }];
        let one = |value: f32| {
            let mut v = ProbeVolume::new(at(8.0, 2.0, 8.0), 64.0, [1; 3]);
            v.probes[0].coeffs[0] = [value; 3];
            v
        };
        let n = PROBE_ROOMS_PER_CELL as usize + 1;
        let values: Vec<ProbeVolume> = (0..n).map(|i| one(10.0 + i as f32)).collect();
        // Room i reaches 1 + 0.25 i m to each side of the middle.
        let room = |i: usize| {
            let r = 1.0 + 0.25 * i as f64;
            PagedRoom {
                room: i as u64,
                bounds_min: at(8.0 - r, 0.0, 8.0 - r),
                bounds_max: at(8.0 + r, 4.0, 8.0 + r),
                volume: &values[i],
                lights: [0; 4],
                openings: &[],
            }
        };
        let read = |rooms: &[PagedRoom<'_>], p: WorldPos| {
            let paged = PagedProbes::build_with_rooms(&cell, rooms, true).unwrap();
            paged.sample(p).unwrap().coeffs[0][0]
        };
        let small_first: Vec<_> = (0..n).map(room).collect();
        let large_first: Vec<_> = (0..n).rev().map(room).collect();
        for rooms in [small_first, large_first] {
            assert_eq!(read(&rooms, at(8.0, 2.0, 8.0)), 10.0);
            assert_eq!(read(&rooms, at(9.1, 2.0, 8.0)), 11.0);
            // In the largest alone: left out, so the cell's probes light it.
            let edge = at(8.0 + 1.0 + 0.25 * (n - 1) as f64 - 0.1, 2.0, 8.0);
            assert_eq!(read(&rooms, edge), 1.0);
            let largest = room(n - 1);
            assert_eq!(read(&[largest], edge), 10.0 + (n - 1) as f32);
        }
    }

    /// LGT-69: where openings come to lie, from which side the light comes in and how much of it: all of
    /// the leaf cell's, half of another room's, and all of the leaf cell's while that room is gone.
    #[test]
    fn openings_are_placed_on_the_box() {
        let one = |value: f32| {
            let mut v = ProbeVolume::new(at(8.0, 2.0, 8.0), 64.0, [1; 3]);
            v.probes[0].coeffs[0] = [value; 3];
            v
        };
        let (leaf, mine, next) = (volume(0.0, 0.0, 4.0, 1.0, 0.0), one(10.0), one(20.0));
        let cell = [cell(0.0, 0.0, &leaf, [0; 4])];
        let read = |rooms: &[PagedRoom<'_>], p: WorldPos| {
            let paged = PagedProbes::build_with_rooms(&cell, rooms, true).unwrap();
            paged.sample_at(p, Vec3::Y).unwrap().coeffs[0][0]
        };
        fn room<'a>(
            room: u64,
            [lo, hi]: [f64; 2],
            volume: &'a ProbeVolume,
            openings: &'a [ProbeOpening],
        ) -> PagedRoom<'a> {
            PagedRoom {
                room,
                bounds_min: at(lo, 0.0, 4.0),
                bounds_max: at(hi, 4.0, 10.0),
                volume,
                lights: [0; 4],
                openings,
            }
        }
        let door = |x: f64, normal: Vec3, to_room| ProbeOpening {
            centre: at(x, 1.0, 7.0),
            normal,
            half_extents: [0.5, 1.0],
            to_room,
            open: 1.0,
        };
        // In the middle of a wall of 25 cm, in it from either side, and with either normal.
        for x in [1.875, 2.0, 2.125] {
            for normal in [Vec3::X, Vec3::X * -3.0] {
                let openings = [door(x, normal, None)];
                let rooms = [room(1, [2.0, 8.0], &mine, &openings)];
                assert_eq!(read(&rooms, at(2.0, 1.0, 7.0)), 1.0, "{x} {normal:?}");
                assert_eq!(read(&rooms, at(2.5, 1.0, 7.0)), 5.5, "{x} {normal:?}");
                assert_eq!(read(&rooms, at(8.0, 1.0, 7.0)), 10.0, "{x} {normal:?}");
            }
        }
        // To another room, there and gone, whose own side of the door is the other half.
        let (there, back) = ([door(8.0, Vec3::X, Some(2))], [door(8.0, Vec3::X, Some(1))]);
        let first = room(1, [2.0, 8.0], &mine, &there);
        let both = [first, room(2, [8.0, 12.0], &next, &back)];
        assert_eq!(read(&both, at(7.5, 1.0, 7.0)), 12.5);
        assert_eq!(read(&both, at(7.999, 1.0, 7.0)).round(), 15.0);
        assert_eq!(read(&both, at(8.001, 1.0, 7.0)).round(), 15.0);
        assert_eq!(read(&[first], at(7.5, 1.0, 7.0)), 5.5);
        // A room inside the first, and the door that both have: it is in no wall of the first, so it
        // lights nothing there, and the inner room blends the whole way.
        let (theirs, own) = ([door(6.0, Vec3::X, Some(3))], [door(6.0, Vec3::X, Some(1))]);
        let mut inner = room(3, [4.0, 6.0], &next, &own);
        (inner.bounds_min, inner.bounds_max) = (at(4.0, 0.0, 6.0), at(6.0, 3.0, 8.0));
        let nested = [room(1, [2.0, 8.0], &mine, &theirs), inner];
        assert_eq!(read(&nested, at(7.5, 1.0, 7.0)), 10.0);
        assert_eq!(read(&nested, at(2.5, 1.0, 7.0)), 10.0);
        assert_eq!(read(&nested, at(5.999, 1.0, 7.0)).round(), 10.0);

        // A line along the normal that does not meet the box is not of this room.
        let (min, max) = (at(2.0, 0.0, 4.0), at(8.0, 4.0, 10.0));
        let place = |openings: &[ProbeOpening]| place_openings(min, max, openings).unwrap();
        let mut beside = door(2.0, Vec3::X, None);
        beside.centre.0.z = 11.0;
        assert_eq!(place(&[beside]), []);
        // At 30° to the wall the centre moves along the normal, to the box's side.
        let slanted = Vec3::new(0.75f32.sqrt(), 0.0, 0.5);
        let placed = place(&[door(1.9, slanted, None)]);
        let c = placed[0].centre.0;
        assert!(
            (c.x - 2.0).abs() < 1e-6 && (c.z - 7.057_735).abs() < 1e-5,
            "{c:?}"
        );
        // The square in a hatch, whichever way it is turned.
        let mut hatch = door(5.0, Vec3::Y, None);
        hatch.centre.0.y = 4.1;
        let placed = place(&[hatch])[0];
        assert_eq!((placed.centre.0.y, placed.normal), (4.0, Vec3::Y * -1.0));
        assert_eq!(placed.half_extents, [0.5f32 / 2.0f32.sqrt(); 2]);
    }

    /// The resolve chooses a room as the forward shaders do: the same constants and the same text.
    #[test]
    fn the_shaders_choose_a_room_alike() {
        let resolve = [crate::shaders::COMMON_WGSL, crate::shaders::AMBIENT_WGSL].concat();
        let forward = euc_renderer::shaders::FORWARD_LIGHT_WGSL
            .replace("fwd_view_light", "lighting")
            .replace("fwd_", "")
            .replace("FWD_", "")
            .replace("Fwd", "");
        for start in [
            "const ROOMS_PER_CELL",
            "const ROOM_INSET_M",
            "const ROOM_FRONT_M",
            "const PROBE_REACH",
            "const OPENINGS_PER_ROOM",
            "const OPENING_ENTRIES",
            "const ROOM_BLEND_M",
            "const OPENING_SPREAD",
            "fn opening_weight",
            "fn through_openings",
            "fn find_own_page",
            "fn own_page",
            "fn pages_sh",
            "fn paged_sh",
            "fn pages_visibility",
            "fn paged_visibility",
        ] {
            let part = |text: &str| -> String {
                let at = text.find(start).expect(start);
                let end = if start.starts_with("fn") {
                    "\n}\n"
                } else {
                    "\n"
                };
                let len = text[at..].find(end).expect(start);
                text[at..at + len].to_string()
            };
            assert_eq!(part(&resolve), part(&forward));
        }
    }

    /// A volume over the footprint `[x0, x0 + 16] × [z0, z0 + 16]`, centres half a spacing
    /// inside as LGT-22 places them, whose probe values ramp along x by `ramp` a metre.
    fn volume(x0: f64, z0: f64, spacing: f32, base: f32, ramp: f32) -> ProbeVolume {
        let n = (16.0 / spacing) as u32;
        let half = f64::from(spacing) * 0.5;
        let mut v = ProbeVolume::new(at(x0 + half, half, z0 + half), spacing, [n, 2, n]);
        for z in 0..n {
            for y in 0..2 {
                for x in 0..n {
                    let i = v.index(x, y, z);
                    let px = v.position(x, y, z).0.x as f32;
                    v.probes[i].coeffs[0] = [base + ramp * px, 0.5, 0.25];
                    v.probes[i].coeffs[1] = [0.1, 0.0, 0.0];
                }
            }
        }
        v
    }

    fn cell<'a>(x0: f64, z0: f64, v: &'a ProbeVolume, lights: [u32; 4]) -> PagedCell<'a> {
        PagedCell {
            footprint_min: at(x0, -100.0, z0),
            footprint_max: at(x0 + 16.0, 100.0, z0 + 16.0),
            volume: v,
            lights,
        }
    }

    #[test]
    fn table_finds_each_cells_page() {
        let a = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let b = volume(16.0, 0.0, 2.0, 2.0, 0.0);
        let c = volume(16.0, 32.0, 8.0, 3.0, 0.0);
        let paged = PagedProbes::build(
            &[
                cell(0.0, 0.0, &a, [0; 4]),
                cell(16.0, 0.0, &b, [0; 4]),
                cell(16.0, 32.0, &c, [0; 4]),
            ],
            false,
        )
        .unwrap();
        assert_eq!(paged.table.dims, [2, 3]);
        assert_eq!(paged.table.len(), 6);
        // Cell (0, 1) is empty; a point there and outside the table read nothing.
        assert!(paged.sample(at(8.0, 4.0, 24.0)).is_none());
        assert!(paged.sample(at(-1.0, 4.0, 8.0)).is_none());
        for (x, z, want) in [(8.0, 8.0, 1.0), (24.0, 8.0, 2.0), (24.0, 40.0, 3.0)] {
            let got = paged.sample(at(x, 3.0, z)).unwrap();
            assert!((got.coeffs[0][0] - want).abs() < 1e-6, "{x},{z}: {got:?}");
        }
        // Cells must share one lattice and one size.
        let off = volume(3.0, 0.0, 4.0, 1.0, 0.0);
        assert!(PagedProbes::build(
            &[cell(0.0, 0.0, &a, [0; 4]), cell(3.0, 16.0, &off, [0; 4])],
            false
        )
        .is_err());
        let big = PagedCell {
            footprint_max: at(32.0, 0.0, 32.0),
            ..cell(0.0, 0.0, &a, [0; 4])
        };
        assert!(PagedProbes::build(&[big, cell(32.0, 0.0, &b, [0; 4])], false).is_err());
    }

    #[test]
    fn a_single_page_samples_as_its_volume() {
        let mut v = volume(0.0, 0.0, 4.0, 1.0, 0.05);
        v.valid[5] = false;
        for (i, p) in v.probes.iter_mut().enumerate() {
            p.coeffs[4] = [0.01 * i as f32, -0.02, 0.03];
        }
        let paged = PagedProbes::build(&[cell(0.0, 0.0, &v, [0; 4])], true).unwrap();
        let mut inside = 0;
        for i in 0..200 {
            let t = |k: u32| ((i * 37 + k * 11) % 97) as f64 / 96.0;
            // Inside the probe grid: the page reads exactly as the volume.
            let p = at(2.0 + 12.0 * t(1), 2.0 + 4.0 * t(2), 2.0 + 12.0 * t(3));
            let (Some(got), Some(want)) = (paged.sample(p), v.sample(p)) else {
                continue;
            };
            inside += 1;
            for k in 0..9 {
                for c in 0..3 {
                    assert!(
                        (got.coeffs[k][c] - want.coeffs[k][c]).abs() < 1e-5,
                        "{p:?} {k} {c}"
                    );
                }
            }
        }
        assert!(inside > 150);
        // In the border band the page holds its edge probes (the volume has none there).
        let edge = paged.sample(at(0.5, 2.0, 8.0)).unwrap();
        assert!(v.sample(at(0.5, 2.0, 8.0)).is_none());
        assert!((edge.coeffs[0][0] - (1.0 + 0.05 * 2.0)).abs() < 1e-5);
        // Beyond half a spacing above the grid: nothing.
        assert!(paged.sample(at(8.0, 9.0, 8.0)).is_none());
        // The ground is half a spacing under it, and rounding may take a point a little lower
        // (LGT-70); 0.6 of one is outside.
        let ground = paged.sample(at(8.0, 0.0, 8.0));
        assert!(ground.is_some());
        assert_eq!(
            paged.sample(at(8.0, -0.04 * f64::from(v.spacing_m), 8.0)),
            ground
        );
        assert!(paged
            .sample(at(8.0, -0.1 * f64::from(v.spacing_m), 8.0))
            .is_none());
    }

    /// The step across the border between two cells baked at different spacings, with and
    /// without the band blend: with it the two sides agree at the border.
    #[test]
    fn the_border_is_continuous() {
        let a = volume(0.0, 0.0, 4.0, 1.0, 0.05);
        let b = volume(16.0, 0.0, 2.0, 1.3, 0.05);
        let cells = [cell(0.0, 0.0, &a, [0; 4]), cell(16.0, 0.0, &b, [0; 4])];
        let seams = PagedProbes::build(&cells, true).unwrap();
        let plain = PagedProbes::build(&cells, false).unwrap();
        let read = |p: &PagedProbes, x: f64| p.sample(at(x, 2.0, 8.0)).unwrap().coeffs[0][0];
        let eps = 1e-4;
        let step = |p: &PagedProbes| (read(p, 16.0 + eps) - read(p, 16.0 - eps)).abs();
        assert!(step(&seams) < 1e-4, "{}", step(&seams));
        assert!(step(&plain) > 0.2, "{}", step(&plain));
        // Inside both grids, the blend changes nothing.
        assert_eq!(read(&seams, 8.0), read(&plain, 8.0));
        assert_eq!(read(&seams, 20.0), read(&plain, 20.0));
        // Along the border band the value moves monotonically from one edge to the other.
        let mut last = read(&seams, 13.9);
        for i in 1..=20 {
            let v = read(&seams, 14.0 + 0.15 * f64::from(i));
            assert!(v >= last - 1e-6, "{i}: {v} < {last}");
            last = v;
        }
        // A corner where four cells meet is continuous too.
        let c = volume(0.0, 16.0, 8.0, 0.7, 0.0);
        let d = volume(16.0, 16.0, 4.0, 1.9, 0.0);
        let four = PagedProbes::build(
            &[
                cells[0],
                cells[1],
                cell(0.0, 16.0, &c, [0; 4]),
                cell(16.0, 16.0, &d, [0; 4]),
            ],
            true,
        )
        .unwrap();
        let r = |x: f64, z: f64| four.sample(at(x, 2.0, z)).unwrap().coeffs[0][0];
        let centre = [
            r(16.0 - eps, 16.0 - eps),
            r(16.0 + eps, 16.0 - eps),
            r(16.0 - eps, 16.0 + eps),
            r(16.0 + eps, 16.0 + eps),
        ];
        for v in centre {
            assert!((v - centre[0]).abs() < 1e-4, "{centre:?}");
        }
    }

    #[test]
    fn shadow_channels_follow_the_pages_lights() {
        let mut a = volume(0.0, 0.0, 4.0, 1.0, 0.0);
        let mut b = volume(16.0, 0.0, 4.0, 1.0, 0.0);
        for v in [&mut a, &mut b] {
            v.shadow_sun = true;
            v.shadow_points = 1;
        }
        // Cell a: channel 0 the sun at 0.25, channel 1 light slot 3 at 0.5.
        a.shadow = vec![[0.25, 0.5, 0.0, 0.0]; a.len()];
        // Cell b holds the same lights the other way round, and the sun at 0.75.
        b.shadow = vec![[0.0, 0.75, 0.0, 0.0]; b.len()];
        let sun = crate::lightmap_pass::SUN_CHANNEL;
        let paged = PagedProbes::build(
            &[
                cell(0.0, 0.0, &a, [sun, 4, 0, 0]),
                cell(16.0, 0.0, &b, [4, sun, 0, 0]),
            ],
            true,
        )
        .unwrap();
        let p = |x: f64| at(x, 2.0, 8.0);
        assert!((paged.visibility(p(8.0), sun) - 0.25).abs() < 1e-6);
        assert!((paged.visibility(p(8.0), 4) - 0.5).abs() < 1e-6);
        assert!((paged.visibility(p(24.0), sun) - 0.75).abs() < 1e-6);
        assert!((paged.visibility(p(24.0), 4) - 0.0).abs() < 1e-6);
        // At the border, each light's visibility is the mean of its two cells'.
        assert!((paged.visibility(p(16.0 - 1e-4), sun) - 0.5).abs() < 1e-3);
        // A light no channel holds is unshadowed.
        assert_eq!(paged.visibility(p(8.0), 9), 1.0);
    }

    #[test]
    fn pages_pack_and_free() {
        let mut pages = ProbePages::default();
        pages.repack(3);
        assert_eq!(pages.table_capacity, MIN_TABLE_CAPACITY);
        let a = pages.allocate(100);
        let b = pages.allocate(50);
        let c = pages.allocate(70);
        assert_eq!((a, b, c), (64, 164, 214));
        for (id, (offset, len)) in [(1, (a, 100)), (2, (b, 50)), (3, (c, 70))] {
            pages.pages.insert(
                ProbePlace::Cell(id),
                Page {
                    generation: 0,
                    offset,
                    len,
                    header: None,
                    held: None,
                    written: None,
                    gpu_keys: Vec::new(),
                    params: None,
                },
            );
        }
        // Freeing the middle leaves a hole the next small page takes.
        let freed = pages.pages.remove(&ProbePlace::Cell(2)).unwrap();
        pages.free.push((freed.offset, freed.len));
        assert_eq!(pages.allocate(40), 164);
        assert_eq!(pages.free, vec![(204, 10)]);
        // A page too big for the hole goes at the end.
        assert_eq!(pages.allocate(30), 284);
        pages.repack(300);
        assert_eq!(pages.table_capacity, 512);
        assert_eq!(pages.pages[&ProbePlace::Cell(1)].offset, 512);
        assert_eq!(pages.pages[&ProbePlace::Cell(3)].offset, 612);
        assert_eq!(pages.end, 682);
    }
}
