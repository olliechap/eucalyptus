//! The manifest writer: [`ManifestBuilder`] collects a world's layers and each cell's payloads,
//! dependencies, height range and flags, in any order, and [`ManifestBuilder::finish`] writes
//! the one valid encoding of that content (`euc_world::manifest` documents the layout).
//!
//! Nothing is checked until `finish`, and `finish` sorts everything itself, so the bytes depend
//! on what was added and never on the order it was added in: two cooks of the same world, on
//! one machine or eight, give the same file (module invariant 6).
//!
//! Interiors and portals (WPART-15): [`ManifestBuilder::add_interior`] and
//! [`ManifestBuilder::add_portal`] add them, and an interior's content goes in with
//! [`ManifestBuilder::add_interior_payload`] and [`ManifestBuilder::add_interior_dependency`].
//! The cook computes each interior's host cell from its bounds and lists the host in the cell
//! table. Interior content is never an input of HLOD: the HLOD cook takes its objects from the
//! world file's exterior objects, never from the manifest.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::AssetId;
use euc_math::DAabb;
use euc_world::manifest::layout::*;
use euc_world::manifest::{
    layer_kind_to_u8, MANIFEST_MAGIC, MANIFEST_SCHEMA_HASH, MANIFEST_VERSION,
};
use euc_world::{
    portal_shape_ok, CellId, DataLayerId, GridDesc, InteriorId, ManifestLayer, PayloadRecord,
    PortalId, PortalKind, PortalRecord, WorldError, WorldManifest, MAX_LAYERS, PORTAL_FLAGS,
};

/// Why a manifest cannot be written.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ManifestError {
    #[error("bad cell grid: {0}")]
    BadGrid(String),
    #[error("data layer {0:?} was added twice with different values")]
    LayerConflict(DataLayerId),
    #[error("{0} data layers is above the manifest's {MAX_LAYERS}")]
    TooManyLayers(usize),
    #[error("cell {0} is not in the world's grid")]
    CellOutsideGrid(CellId),
    #[error("cell {cell} has a payload in data layer {layer:?}, which was never added")]
    UnknownLayer { cell: CellId, layer: DataLayerId },
    #[error("cell {0} has a payload or a dependency with no asset id")]
    NoAsset(CellId),
    #[error("cell {0} has the same payload twice with different sizes")]
    PayloadConflict(CellId),
    #[error("cell {0} has a height range that is not finite")]
    BadHeight(CellId),
    #[error("cell {0} has more than 65,535 payloads or dependencies")]
    TooManyEntries(CellId),
    #[error("cell {0}'s payloads total 4 GiB or more")]
    CellTooLarge(CellId),
    #[error("the world has more than {0}")]
    TooMany(&'static str),
    /// Two interiors with one id and different bounds (WPART-15).
    #[error("interior {0:?} was added twice with different bounds")]
    DuplicateInterior(InteriorId),
    /// Two portals with one id and different values.
    #[error("portal {0:?} was added twice with different values")]
    DuplicatePortal(PortalId),
    /// An interior that cannot be written: why says what is wrong.
    #[error("interior {interior:?}: {why}")]
    BadInterior {
        interior: InteriorId,
        why: &'static str,
    },
    /// A portal that cannot be written: why says what is wrong.
    #[error("portal {portal:?}: {why}")]
    BadPortal { portal: PortalId, why: &'static str },
    /// A portal that names an interior that was never added.
    #[error("portal {portal:?} joins interior {interior:?}, which was never added")]
    UnknownInterior {
        portal: PortalId,
        interior: InteriorId,
    },
    /// An interior no path of portals joins to the exterior.
    #[error("interior {0:?} cannot be reached from the exterior through portals")]
    UnreachableInterior(InteriorId),
    /// The written bytes did not pass the reader. A bug in the writer, never the caller's.
    #[error("the written manifest does not read back: {0}")]
    Unreadable(String),
}

#[derive(Clone, Debug, Default)]
struct CellEntry {
    flags: u16,
    height: Option<(f32, f32)>,
    bad_height: bool,
    payloads: Vec<PayloadRecord>,
    deps: Vec<AssetId>,
}

/// One interior as the cook is given it (WPART-15): its id and where its content is. The host
/// cell is computed from the bounds.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct InteriorDesc {
    pub id: InteriorId,
    pub bounds: DAabb,
}

/// One portal as the cook is given it: the record the manifest lists.
pub type PortalDesc = PortalRecord;

/// How far a portal's centre may be outside each interior it joins, in metres.
pub const PORTAL_SLACK_M: f64 = 0.5;

#[derive(Clone, Debug, Default)]
struct InteriorEntry {
    /// Every bounds it was added with; more than one distinct value is a duplicate id.
    bounds: Vec<DAabb>,
    payloads: Vec<PayloadRecord>,
    deps: Vec<AssetId>,
}

/// Collects a world's manifest content and writes it.
#[derive(Clone, Debug)]
pub struct ManifestBuilder {
    grid: GridDesc,
    layers: Vec<ManifestLayer>,
    /// Keyed by the packed id; `finish` reorders by Morton key.
    cells: BTreeMap<CellId, CellEntry>,
    interiors: BTreeMap<InteriorId, InteriorEntry>,
    portals: BTreeMap<PortalId, Vec<PortalRecord>>,
}

impl ManifestBuilder {
    /// A builder for a world on `grid`.
    pub fn new(grid: GridDesc) -> Self {
        Self {
            grid,
            layers: Vec::new(),
            cells: BTreeMap::new(),
            interiors: BTreeMap::new(),
            portals: BTreeMap::new(),
        }
    }

    /// Adds an interior (WPART-15). Adding the same interior again is fine.
    pub fn add_interior(&mut self, desc: InteriorDesc) -> &mut Self {
        self.interiors
            .entry(desc.id)
            .or_default()
            .bounds
            .push(desc.bounds);
        self
    }

    /// Adds a portal. Adding the same portal again is fine.
    pub fn add_portal(&mut self, desc: PortalDesc) -> &mut Self {
        self.portals.entry(desc.id).or_default().push(desc);
        self
    }

    /// Adds a payload to `interior`'s content. Interiors are base content: a payload in a data
    /// layer is refused by `finish`.
    pub fn add_interior_payload(
        &mut self,
        interior: InteriorId,
        payload: PayloadRecord,
    ) -> &mut Self {
        self.interiors
            .entry(interior)
            .or_default()
            .payloads
            .push(payload);
        self
    }

    /// Records that `interior`'s content depends on `asset`.
    pub fn add_interior_dependency(&mut self, interior: InteriorId, asset: AssetId) -> &mut Self {
        self.interiors.entry(interior).or_default().deps.push(asset);
        self
    }

    /// Checks the interiors and portals (the D3 rules of WPART-15) and returns them sorted,
    /// each interior with its host, sorted payloads and deps.
    #[allow(clippy::type_complexity)]
    fn check_interiors(
        &self,
    ) -> Result<
        (
            Vec<(InteriorId, CellId, DAabb, InteriorEntry)>,
            Vec<PortalRecord>,
        ),
        ManifestError,
    > {
        let mut interiors = Vec::with_capacity(self.interiors.len());
        for (&id, entry) in &self.interiors {
            let bad = |why| ManifestError::BadInterior { interior: id, why };
            if id.0 == PORTAL_EXTERIOR {
                return Err(bad("the id u32::MAX is reserved for the exterior"));
            }
            let mut bounds = entry.bounds.clone();
            bounds.sort_by(|a, b| {
                let key = |x: &DAabb| {
                    [
                        x.min.0.x, x.min.0.y, x.min.0.z, x.max.0.x, x.max.0.y, x.max.0.z,
                    ]
                    .map(f64::to_bits)
                };
                key(a).cmp(&key(b))
            });
            bounds.dedup();
            let Some(&first) = bounds.first() else {
                return Err(bad("has content but was never added"));
            };
            if bounds.len() > 1 {
                return Err(ManifestError::DuplicateInterior(id));
            }
            let (min, max) = (first.min.0, first.max.0);
            let finite = [min.x, min.y, min.z, max.x, max.y, max.z]
                .iter()
                .all(|v| v.is_finite());
            if !(finite && min.x <= max.x && min.y <= max.y && min.z <= max.z) {
                return Err(bad("its bounds are not finite and ordered"));
            }
            // -0.0 is written as +0.0, the one encoding.
            let bounds = DAabb {
                min: euc_math::WorldPos(euc_math::DVec3::new(
                    min.x + 0.0,
                    min.y + 0.0,
                    min.z + 0.0,
                )),
                max: euc_math::WorldPos(euc_math::DVec3::new(
                    max.x + 0.0,
                    max.y + 0.0,
                    max.z + 0.0,
                )),
            };
            let assigned = self.grid.assign(bounds);
            if !assigned.contained {
                return Err(bad("no cell of the grid can hold its bounds"));
            }
            let mut entry = entry.clone();
            for payload in &entry.payloads {
                if payload.asset == AssetId::NONE {
                    return Err(bad("a payload has no asset id"));
                }
                if payload.layer.is_some() {
                    return Err(bad(
                        "a payload is in a data layer; interiors are base content",
                    ));
                }
            }
            entry
                .payloads
                .sort_by_key(|p| (p.kind, p.asset, p.level, p.stored_bytes, p.raw_bytes));
            entry.payloads.dedup();
            if entry
                .payloads
                .windows(2)
                .any(|w| (w[0].kind, w[0].asset, w[0].level) == (w[1].kind, w[1].asset, w[1].level))
            {
                return Err(bad("has the same payload twice with different sizes"));
            }
            if entry.deps.contains(&AssetId::NONE) {
                return Err(bad("a dependency has no asset id"));
            }
            entry.deps.sort_unstable();
            entry.deps.dedup();
            if entry.payloads.len() > usize::from(u16::MAX)
                || entry.deps.len() > usize::from(u16::MAX)
            {
                return Err(bad("has more than 65,535 payloads or dependencies"));
            }
            interiors.push((id, assigned.cell, bounds, entry));
        }
        let index_of = |id: InteriorId| interiors.binary_search_by_key(&id, |i| i.0).ok();

        let mut portals = Vec::with_capacity(self.portals.len());
        for (&id, added) in &self.portals {
            let mut added = added.clone();
            let first = added[0];
            // Bit for bit, so a NaN is the same as itself and reaches the shape check.
            let bits = |p: &PortalRecord| {
                (
                    p.from,
                    p.to,
                    p.kind == PortalKind::Door,
                    p.flags,
                    p.door,
                    [p.centre.0.x, p.centre.0.y, p.centre.0.z].map(f64::to_bits),
                    p.normal.map(f32::to_bits),
                    p.half_extents.map(f32::to_bits),
                )
            };
            added.retain(|p| bits(p) != bits(&first));
            if !added.is_empty() {
                return Err(ManifestError::DuplicatePortal(id));
            }
            let mut portal = first;
            let bad = |why| ManifestError::BadPortal { portal: id, why };
            if portal.flags & !PORTAL_FLAGS != 0 {
                return Err(bad("has unknown flags"));
            }
            if portal.door.is_some_and(|door| door.0 == 0) {
                return Err(bad("names door guid 0"));
            }
            if !portal_shape_ok(portal.centre.0, portal.normal, portal.half_extents) {
                return Err(bad(
                    "its centre is not finite, or its normal or extents are not unit and finite",
                ));
            }
            // One encoding of -0.0.
            portal.centre.0 = euc_math::DVec3::new(
                portal.centre.0.x + 0.0,
                portal.centre.0.y + 0.0,
                portal.centre.0.z + 0.0,
            );
            portal.normal = portal.normal.map(|v| v + 0.0);
            for side in std::iter::once(portal.from).chain(portal.to) {
                let Some(at) = index_of(side) else {
                    return Err(ManifestError::UnknownInterior {
                        portal: id,
                        interior: side,
                    });
                };
                let b = interiors[at].2;
                let c = portal.centre.0;
                let dx = (b.min.0.x - c.x).max(c.x - b.max.0.x).max(0.0);
                let dy = (b.min.0.y - c.y).max(c.y - b.max.0.y).max(0.0);
                let dz = (b.min.0.z - c.z).max(c.z - b.max.0.z).max(0.0);
                if (dx * dx + dy * dy + dz * dz).sqrt() > PORTAL_SLACK_M {
                    return Err(bad(
                        "its centre is more than 0.5 m outside an interior it joins",
                    ));
                }
            }
            if portal.to == Some(portal.from) {
                return Err(bad("joins an interior to itself"));
            }
            portals.push(portal);
        }

        // Every interior has a portal, and a path of portals to the exterior.
        let mut joined: Vec<Vec<usize>> = vec![Vec::new(); interiors.len()];
        let mut outside: BTreeSet<usize> = BTreeSet::new();
        for portal in &portals {
            let from = index_of(portal.from).unwrap_or(0);
            match portal.to.and_then(index_of) {
                Some(to) => {
                    joined[from].push(to);
                    joined[to].push(from);
                }
                None => {
                    outside.insert(from);
                }
            }
        }
        for (at, (id, ..)) in interiors.iter().enumerate() {
            if joined[at].is_empty() && !outside.contains(&at) {
                return Err(ManifestError::BadInterior {
                    interior: *id,
                    why: "has no portal",
                });
            }
        }
        let mut reached = vec![false; interiors.len()];
        let mut stack: Vec<usize> = outside.iter().copied().collect();
        for &at in &stack {
            reached[at] = true;
        }
        while let Some(at) = stack.pop() {
            for &next in &joined[at] {
                if !reached[next] {
                    reached[next] = true;
                    stack.push(next);
                }
            }
        }
        if let Some(at) = reached.iter().position(|r| !r) {
            return Err(ManifestError::UnreachableInterior(interiors[at].0));
        }
        Ok((interiors, portals))
    }

    /// A builder that holds what `manifest` lists, to change it and write it again: untouched, it
    /// gives the same bytes back (TERR-43).
    pub fn from_manifest<B: AsRef<[u8]>>(manifest: &WorldManifest<B>) -> Self {
        let mut builder = Self::new(*manifest.grid());
        builder.layers = manifest.layers().collect();
        for cell in manifest.cells() {
            let entry = CellEntry {
                flags: cell.flags,
                height: Some((cell.min_y, cell.max_y)),
                bad_height: false,
                payloads: manifest.payloads(&cell).collect(),
                deps: manifest.dependencies(&cell).collect(),
            };
            builder.cells.insert(cell.id, entry);
        }
        for interior in manifest.interiors() {
            let entry = InteriorEntry {
                bounds: vec![interior.bounds],
                payloads: manifest.interior_payloads(&interior).collect(),
                deps: manifest.interior_dependencies(&interior).collect(),
            };
            builder.interiors.insert(interior.id, entry);
        }
        for portal in manifest.portals() {
            builder.portals.insert(portal.id, vec![portal]);
        }
        builder
    }

    /// Takes every cell's payloads of `kind` out, base and layers', and the cells that held
    /// nothing else. Returns them.
    pub fn take_payloads(&mut self, kind: u64) -> Vec<(CellId, PayloadRecord)> {
        let mut taken = Vec::new();
        self.cells.retain(|cell, entry| {
            let before = taken.len();
            entry.payloads.retain(|payload| {
                let stays = payload.kind != kind;
                if !stays {
                    taken.push((*cell, *payload));
                }
                stays
            });
            let empty = entry.payloads.is_empty()
                && entry.deps.is_empty()
                && entry.flags == 0
                && entry.height.is_none_or(|height| height == (0.0, 0.0));
            taken.len() == before || !empty
        });
        taken
    }

    /// Takes every interior's payloads of `kind` out. The interiors stay.
    pub fn take_interior_payloads(&mut self, kind: u64) -> Vec<(InteriorId, PayloadRecord)> {
        let mut taken = Vec::new();
        for (id, entry) in &mut self.interiors {
            entry.payloads.retain(|payload| {
                let stays = payload.kind != kind;
                if !stays {
                    taken.push((*id, *payload));
                }
                stays
            });
        }
        taken
    }

    /// Declares a data layer. Adding the same layer again with the same values is fine.
    pub fn add_layer(&mut self, layer: ManifestLayer) -> &mut Self {
        self.layers.push(layer);
        self
    }

    /// Adds a payload to `cell`. Adding the same payload again is fine.
    pub fn add_payload(&mut self, cell: CellId, payload: PayloadRecord) -> &mut Self {
        self.cells.entry(cell).or_default().payloads.push(payload);
        self
    }

    /// Records that `cell`'s content depends on `asset`.
    pub fn add_dependency(&mut self, cell: CellId, asset: AssetId) -> &mut Self {
        self.cells.entry(cell).or_default().deps.push(asset);
        self
    }

    /// Grows `cell`'s height range to include `min_y..=max_y` (metres). A cell nobody gives a
    /// height has the range `0..=0`. A height of -0.0 counts as +0.0: `f32::min` and `f32::max`
    /// may return either zero when both meet, and the manifest has one encoding for every
    /// value, so only +0.0 is ever kept or written.
    pub fn include_height(&mut self, cell: CellId, min_y: f32, max_y: f32) -> &mut Self {
        let entry = self.cells.entry(cell).or_default();
        if !(min_y.is_finite() && max_y.is_finite()) {
            entry.bad_height = true;
            return self;
        }
        let (lo, hi) = (min_y.min(max_y), min_y.max(max_y));
        let (lo, hi) = match entry.height {
            Some((a, b)) => (a.min(lo), b.max(hi)),
            None => (lo, hi),
        };
        // Adding +0.0 turns -0.0 into +0.0 and leaves every other finite value as it is. It comes
        // after the last `min` and `max`: an optimised build drops it before them, since either may
        // return any zero.
        entry.height = Some((lo + 0.0, hi + 0.0));
        self
    }

    /// Sets flag bits on `cell` (`euc_world::CELL_FLAG_VERTICAL` and bits other modules
    /// define). Bits only accumulate.
    pub fn add_flags(&mut self, cell: CellId, flags: u16) -> &mut Self {
        self.cells.entry(cell).or_default().flags |= flags;
        self
    }

    /// Number of cells that have anything.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Checks the content and writes the manifest. When several things are wrong, the error is
    /// the same whatever order they were added in.
    pub fn finish(&self) -> Result<Vec<u8>, ManifestError> {
        if let Err(WorldError::BadGrid(why)) = self.grid.validate() {
            return Err(ManifestError::BadGrid(why));
        }

        // Layers, ascending by id.
        let mut layers = self.layers.clone();
        layers.sort_by_key(|l| (l.id, layer_kind_to_u8(l.kind), l.priority, l.replicated));
        layers.dedup();
        if let Some(pair) = layers.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(ManifestError::LayerConflict(pair[0].id));
        }
        if layers.len() > MAX_LAYERS {
            return Err(ManifestError::TooManyLayers(layers.len()));
        }
        let layer_index = |id: DataLayerId| layers.binary_search_by_key(&id, |l| l.id).ok();

        // Interiors and portals (WPART-15); each interior's host is listed as a cell.
        let (interiors, portals) = self.check_interiors()?;
        let mut all_cells = self.cells.clone();
        for (_, host, _, _) in &interiors {
            all_cells.entry(*host).or_default();
        }
        // Cells in manifest order, each with its payloads and dependencies in theirs.
        let mut cells: Vec<(CellId, CellEntry)> = all_cells.into_iter().collect();
        cells.sort_by_key(|(id, _)| id.morton_key());
        let mut kinds: Vec<u64> = Vec::new();
        for (id, entry) in &mut cells {
            let id = *id;
            if !self.grid.contains_cell(id) {
                return Err(ManifestError::CellOutsideGrid(id));
            }
            if entry.bad_height {
                return Err(ManifestError::BadHeight(id));
            }
            for payload in &entry.payloads {
                if payload.asset == AssetId::NONE {
                    return Err(ManifestError::NoAsset(id));
                }
                if let Some(layer) = payload.layer
                    && layer_index(layer).is_none()
                {
                    return Err(ManifestError::UnknownLayer { cell: id, layer });
                }
                kinds.push(payload.kind);
            }
            // The reader's order: kind, base content before layers, layer, asset, level.
            entry.payloads.sort_by_key(|p| {
                (
                    p.kind,
                    p.layer.map_or(0, |l| u64::from(l.0) + 1),
                    p.asset,
                    p.level,
                    p.stored_bytes,
                    p.raw_bytes,
                )
            });
            entry.payloads.dedup();
            let same_slot = |a: &PayloadRecord, b: &PayloadRecord| {
                (a.kind, a.layer, a.asset, a.level) == (b.kind, b.layer, b.asset, b.level)
            };
            if entry.payloads.windows(2).any(|w| same_slot(&w[0], &w[1])) {
                return Err(ManifestError::PayloadConflict(id));
            }
            if entry.deps.contains(&AssetId::NONE) {
                return Err(ManifestError::NoAsset(id));
            }
            entry.deps.sort_unstable();
            entry.deps.dedup();
            if entry.payloads.len() > usize::from(u16::MAX)
                || entry.deps.len() > usize::from(u16::MAX)
            {
                return Err(ManifestError::TooManyEntries(id));
            }
        }
        for (_, _, _, entry) in &interiors {
            kinds.extend(entry.payloads.iter().map(|p| p.kind));
        }
        kinds.sort_unstable();
        kinds.dedup();
        if kinds.len() > usize::from(u16::MAX) {
            return Err(ManifestError::TooMany("65,535 payload kinds"));
        }
        let cell_payloads: usize = cells.iter().map(|(_, e)| e.payloads.len()).sum();
        let cell_deps: usize = cells.iter().map(|(_, e)| e.deps.len()).sum();
        let payload_total =
            cell_payloads + interiors.iter().map(|i| i.3.payloads.len()).sum::<usize>();
        let dep_total = cell_deps + interiors.iter().map(|i| i.3.deps.len()).sum::<usize>();
        let (
            Ok(cell_count),
            Ok(payload_count),
            Ok(dep_count),
            Ok(interior_count),
            Ok(portal_count),
        ) = (
            u32::try_from(cells.len()),
            u32::try_from(payload_total),
            u32::try_from(dep_total),
            u32::try_from(interiors.len()),
            u32::try_from(portals.len()),
        )
        else {
            return Err(ManifestError::TooMany(
                "4,294,967,295 cells, payloads, dependencies, interiors or portals",
            ));
        };

        let len = HEADER_LEN
            + layers.len() * LAYER_LEN
            + kinds.len() * KIND_LEN
            + cells.len() * CELL_LEN
            + payload_total * PAYLOAD_LEN
            + dep_total * DEP_LEN
            + interiors.len() * INTERIOR_LEN
            + portals.len() * PORTAL_LEN;
        let mut out = vec![0u8; len];
        fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
            out[at..at + bytes.len()].copy_from_slice(bytes);
        }

        put(&mut out, H_MAGIC, &MANIFEST_MAGIC);
        put(&mut out, H_VERSION, &MANIFEST_VERSION.to_le_bytes());
        put(&mut out, H_HEADER_LEN, &(HEADER_LEN as u16).to_le_bytes());
        put(&mut out, H_SCHEMA_HASH, &MANIFEST_SCHEMA_HASH.to_le_bytes());
        put(&mut out, H_LEAF_SIZE, &self.grid.leaf_size_m.to_le_bytes());
        put(
            &mut out,
            H_HALF_EXTENT,
            &self.grid.world_half_extent_m.to_le_bytes(),
        );
        put(
            &mut out,
            H_SLAB_HEIGHT,
            &self.grid.slab_height_m.to_le_bytes(),
        );
        out[H_LEVELS] = self.grid.levels;
        put(&mut out, H_CELL_COUNT, &cell_count.to_le_bytes());
        put(
            &mut out,
            H_LAYER_COUNT,
            &(layers.len() as u16).to_le_bytes(),
        );
        put(&mut out, H_KIND_COUNT, &(kinds.len() as u16).to_le_bytes());
        put(&mut out, H_PAYLOAD_COUNT, &payload_count.to_le_bytes());
        put(&mut out, H_DEP_COUNT, &dep_count.to_le_bytes());
        put(&mut out, H_INTERIOR_COUNT, &interior_count.to_le_bytes());
        put(&mut out, H_PORTAL_COUNT, &portal_count.to_le_bytes());

        let mut at = HEADER_LEN;
        for layer in &layers {
            put(&mut out, at + L_ID, &layer.id.0.to_le_bytes());
            put(&mut out, at + L_PRIORITY, &layer.priority.to_le_bytes());
            out[at + L_KIND] = layer_kind_to_u8(layer.kind);
            out[at + L_FLAGS] = if layer.replicated {
                LAYER_REPLICATED
            } else {
                0
            };
            at += LAYER_LEN;
        }
        for kind in &kinds {
            put(&mut out, at, &kind.to_le_bytes());
            at += KIND_LEN;
        }
        let cells_at = at;
        let payloads_at = cells_at + cells.len() * CELL_LEN;
        let deps_at = payloads_at + payload_total * PAYLOAD_LEN;
        let (mut payload_next, mut dep_next) = (0u32, 0u32);
        for (i, (id, entry)) in cells.iter().enumerate() {
            let at = cells_at + i * CELL_LEN;
            let mut mask = 0u64;
            let mut bytes = 0u64;
            for (j, payload) in entry.payloads.iter().enumerate() {
                let at = payloads_at + (payload_next as usize + j) * PAYLOAD_LEN;
                // Both lookups succeeded above.
                let kind = kinds.binary_search(&payload.kind).unwrap_or(0) as u16;
                let layer = match payload.layer.and_then(layer_index) {
                    Some(index) => {
                        mask |= 1 << index;
                        index as u16
                    }
                    None => LAYER_NONE,
                };
                put(&mut out, at + P_ASSET, &payload.asset.0.to_le_bytes());
                put(
                    &mut out,
                    at + P_STORED_BYTES,
                    &payload.stored_bytes.to_le_bytes(),
                );
                put(&mut out, at + P_RAW_BYTES, &payload.raw_bytes.to_le_bytes());
                put(&mut out, at + P_KIND, &kind.to_le_bytes());
                put(&mut out, at + P_LAYER, &layer.to_le_bytes());
                out[at + P_LEVEL] = payload.level;
                bytes += u64::from(payload.stored_bytes);
            }
            let Ok(bytes) = u32::try_from(bytes) else {
                return Err(ManifestError::CellTooLarge(*id));
            };
            for (j, dep) in entry.deps.iter().enumerate() {
                let at = deps_at + (dep_next as usize + j) * DEP_LEN;
                put(&mut out, at, &dep.0.to_le_bytes());
            }
            let (min_y, max_y) = entry.height.unwrap_or((0.0, 0.0));
            put(&mut out, at + C_ID, &id.to_bits().to_le_bytes());
            put(&mut out, at + C_LAYERS_MASK, &mask.to_le_bytes());
            put(&mut out, at + C_PAYLOAD_FIRST, &payload_next.to_le_bytes());
            put(
                &mut out,
                at + C_PAYLOAD_COUNT,
                &(entry.payloads.len() as u16).to_le_bytes(),
            );
            put(&mut out, at + C_FLAGS, &entry.flags.to_le_bytes());
            put(&mut out, at + C_DEP_FIRST, &dep_next.to_le_bytes());
            put(
                &mut out,
                at + C_DEP_COUNT,
                &(entry.deps.len() as u16).to_le_bytes(),
            );
            put(&mut out, at + C_MIN_Y, &min_y.to_le_bytes());
            put(&mut out, at + C_MAX_Y, &max_y.to_le_bytes());
            put(&mut out, at + C_BYTES, &bytes.to_le_bytes());
            payload_next += entry.payloads.len() as u32;
            dep_next += entry.deps.len() as u32;
        }

        // Interiors, by id, owning the payload and dependency groups after the cells'.
        let interiors_at = deps_at + dep_total * DEP_LEN;
        let kind_index = |kind: u64| kinds.binary_search(&kind).unwrap_or(0) as u16;
        for (i, (id, host, bounds, entry)) in interiors.iter().enumerate() {
            let at = interiors_at + i * INTERIOR_LEN;
            let mut bytes = 0u64;
            for (j, payload) in entry.payloads.iter().enumerate() {
                let pat = payloads_at + (payload_next as usize + j) * PAYLOAD_LEN;
                put(&mut out, pat + P_ASSET, &payload.asset.0.to_le_bytes());
                put(
                    &mut out,
                    pat + P_STORED_BYTES,
                    &payload.stored_bytes.to_le_bytes(),
                );
                put(
                    &mut out,
                    pat + P_RAW_BYTES,
                    &payload.raw_bytes.to_le_bytes(),
                );
                put(
                    &mut out,
                    pat + P_KIND,
                    &kind_index(payload.kind).to_le_bytes(),
                );
                put(&mut out, pat + P_LAYER, &LAYER_NONE.to_le_bytes());
                out[pat + P_LEVEL] = payload.level;
                bytes += u64::from(payload.stored_bytes);
            }
            let Ok(bytes) = u32::try_from(bytes) else {
                return Err(ManifestError::BadInterior {
                    interior: *id,
                    why: "its payloads total 4 GiB or more",
                });
            };
            for (j, dep) in entry.deps.iter().enumerate() {
                put(
                    &mut out,
                    deps_at + (dep_next as usize + j) * DEP_LEN,
                    &dep.0.to_le_bytes(),
                );
            }
            put(&mut out, at + I_ID, &id.0.to_le_bytes());
            put(
                &mut out,
                at + I_PAYLOAD_COUNT,
                &(entry.payloads.len() as u16).to_le_bytes(),
            );
            put(
                &mut out,
                at + I_DEP_COUNT,
                &(entry.deps.len() as u16).to_le_bytes(),
            );
            put(&mut out, at + I_HOST, &host.to_bits().to_le_bytes());
            for (k, v) in [bounds.min.0.x, bounds.min.0.y, bounds.min.0.z]
                .iter()
                .enumerate()
            {
                put(&mut out, at + I_MIN + k * 8, &v.to_le_bytes());
            }
            for (k, v) in [bounds.max.0.x, bounds.max.0.y, bounds.max.0.z]
                .iter()
                .enumerate()
            {
                put(&mut out, at + I_MAX + k * 8, &v.to_le_bytes());
            }
            put(&mut out, at + I_PAYLOAD_FIRST, &payload_next.to_le_bytes());
            put(&mut out, at + I_DEP_FIRST, &dep_next.to_le_bytes());
            put(&mut out, at + I_BYTES, &bytes.to_le_bytes());
            payload_next += entry.payloads.len() as u32;
            dep_next += entry.deps.len() as u32;
        }
        let portals_at = interiors_at + interiors.len() * INTERIOR_LEN;
        for (i, portal) in portals.iter().enumerate() {
            let at = portals_at + i * PORTAL_LEN;
            put(&mut out, at + R_ID, &portal.id.0.to_le_bytes());
            put(&mut out, at + R_FROM, &portal.from.0.to_le_bytes());
            let to = portal.to.map_or(PORTAL_EXTERIOR, |to| to.0);
            put(&mut out, at + R_TO, &to.to_le_bytes());
            out[at + R_KIND] = match portal.kind {
                PortalKind::Door => PORTAL_DOOR,
                PortalKind::Opening => PORTAL_OPENING,
            };
            put(&mut out, at + R_FLAGS, &portal.flags.to_le_bytes());
            put(
                &mut out,
                at + R_DOOR,
                &portal.door.map_or(0, |d| d.0).to_le_bytes(),
            );
            let c = portal.centre.0;
            for (k, v) in [c.x, c.y, c.z].iter().enumerate() {
                put(&mut out, at + R_CENTRE + k * 8, &v.to_le_bytes());
            }
            for (k, v) in portal.normal.iter().enumerate() {
                put(&mut out, at + R_NORMAL + k * 4, &v.to_le_bytes());
            }
            for (k, v) in portal.half_extents.iter().enumerate() {
                put(&mut out, at + R_HALF + k * 4, &v.to_le_bytes());
            }
        }

        // The writer and the reader must agree: nothing leaves the cook that does not open.
        if let Err(err) = WorldManifest::open(out.as_slice()) {
            return Err(ManifestError::Unreadable(err.to_string()));
        }
        Ok(out)
    }
}
