//! The CPU side of the HLOD feature: which proxies are drawn, at what opacity, and with which
//! mesh and impostors.
//!
//! [`HlodProxies::sync`] runs once a tick after the partition's update and mirrors
//! [`HlodRuntime::shown`]: a proxy that comes into it has its mesh decoded once and its
//! impostors placed as one group of geometry's [`Impostors`], keyed by the cell's bits. The
//! runtime's fade counts ticks; [`HlodProxies::set_alpha`] runs once a frame and draws each
//! proxy at the opacity between its last two ticks ([`interpolate_opacity`]), the mesh and its
//! impostors alike; a proxy fully in at the last tick is drawn whole ([`drawn_opacity`]). A proxy that leaves `shown()` keeps one more tick at opacity 0, so its fade
//! ends between ticks rather than at one, and is then dropped with its impostor group.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_asset_db::AssetId;
use euc_geometry::{ImpostorId, ImpostorPlacement, ImpostorRange, Impostors};
use euc_math::WorldPos;
use euc_renderer::MaterialParams;
use euc_world::{hlod_origin, CellId, GridDesc, HlodDesc, HlodRuntime};

/// What the HLOD feature needs from a game's assets.
pub trait HlodAssets {
    /// The parameters a proxy submesh of `material` is drawn with. A proxy has no baked
    /// material atlas yet, so a material is constant over the submesh. [`AssetId::NONE`] is the
    /// default material.
    fn material(&self, material: AssetId) -> MaterialParams {
        let _ = material;
        MaterialParams::default()
    }

    /// The registered impostor of `asset`, or `None` while it is not loaded. A proxy asks again
    /// each tick until every impostor it lists is placed.
    fn impostor(&mut self, asset: AssetId) -> Option<ImpostorId> {
        let _ = asset;
        None
    }
}

/// Assets that know nothing: the default material everywhere and no impostor.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHlodAssets;

impl HlodAssets for NoHlodAssets {}

/// The render interpolation of a proxy's opacity: `previous` at the last tick but one,
/// `current` at the last tick, and `alpha` (0 to 1) of the way between them. Not finite or out
/// of range values are clamped, so the result is always 0 to 1.
pub fn interpolate_opacity(previous: f32, current: f32, alpha: f32) -> f32 {
    let unit = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let (a, b, t) = (unit(previous), unit(current), unit(alpha));
    (a + (b - a) * t).clamp(0.0, 1.0)
}

/// The opacity a proxy is drawn at between ticks: [`interpolate_opacity`], except that a
/// proxy fully in at the last tick is drawn whole at once (WPART-31). The runtime releases the
/// cells a proxy stands in for at the tick its opacity reaches 1, so drawing the last step of
/// the fade between ticks would leave a one-tick gap, on screen and in the shadow maps, where
/// neither the content nor the whole proxy is drawn.
pub fn drawn_opacity(previous: f32, current: f32, alpha: f32) -> f32 {
    if current >= 1.0 {
        1.0
    } else {
        interpolate_opacity(previous, current, alpha)
    }
}

/// A range of a proxy mesh's indices and the material it is drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProxySubmesh {
    pub first_index: u32,
    pub index_count: u32,
    pub material: MaterialParams,
}

/// A proxy mesh ready to upload: positions and normals in metres from the cell's HLOD origin.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxyMesh {
    /// Position then normal, per vertex.
    pub vertices: Vec<[f32; 6]>,
    pub indices: Vec<u32>,
    pub submeshes: Vec<ProxySubmesh>,
}

impl ProxyMesh {
    /// The proxy mesh of `desc` from its cooked bytes (`MSH2`), each submesh with the
    /// parameters of its material in `desc.materials`.
    pub fn decode(
        bytes: &[u8],
        desc: &HlodDesc,
        assets: &dyn HlodAssets,
    ) -> Result<ProxyMesh, String> {
        let mesh = euc_asset_pipeline::decode_cooked_mesh(bytes).map_err(|e| e.to_string())?;
        let count = mesh.positions.len();
        if count == 0 || mesh.indices.is_empty() || mesh.indices.len() % 3 != 0 {
            return Err("no triangle".into());
        }
        if mesh.indices.iter().any(|&i| i as usize >= count) {
            return Err("an index past the last vertex".into());
        }
        let vertices = mesh
            .positions
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let n = mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                [p[0], p[1], p[2], n[0], n[1], n[2]]
            })
            .collect();
        let total = mesh.indices.len() as u32;
        let ranges: Vec<(u32, u32, u32)> = if mesh.submeshes.is_empty() {
            vec![(0, total, 0)]
        } else {
            mesh.submeshes
                .iter()
                .map(|s| (s.first_index, s.index_count, s.material.unwrap_or(0)))
                .collect()
        };
        let mut submeshes = Vec::with_capacity(ranges.len());
        for (first, count, material) in ranges {
            if first.checked_add(count).is_none_or(|end| end > total) || count % 3 != 0 {
                return Err("a submesh past the last index".into());
            }
            if count == 0 {
                continue;
            }
            let asset = desc
                .materials
                .get(material as usize)
                .copied()
                .unwrap_or(AssetId::NONE);
            submeshes.push(ProxySubmesh {
                first_index: first,
                index_count: count,
                material: assets.material(asset),
            });
        }
        Ok(ProxyMesh {
            vertices,
            indices: mesh.indices,
            submeshes,
        })
    }
}

/// Counts since the table was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HlodDrawCounters {
    /// Proxy meshes decoded.
    pub meshes: u64,
    /// Proxy meshes that did not decode; the proxy is drawn as its impostors alone.
    pub mesh_failures: u64,
    /// Impostor placements set, over every proxy.
    pub impostors_placed: u64,
    /// Impostor placements whose asset was not loaded when last asked; asked again each tick.
    pub impostors_waiting: u64,
    /// Proxies dropped after they left `shown()`.
    pub dropped: u64,
}

/// One proxy the feature draws.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub origin: WorldPos,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// The uploaded mesh's id, unique over the table's life; `None` for impostors alone.
    pub mesh: Option<(u64, Arc<ProxyMesh>)>,
    previous: f32,
    current: f32,
    /// This frame's opacity.
    pub drawn: f32,
    /// Placements of the descriptor's impostors still waiting for their asset.
    waiting: u32,
    /// Whether the proxy has an impostor group.
    group: bool,
    /// Left `shown()` at the last tick: dropped at the next.
    leaving: bool,
}

pub(crate) struct Table {
    pub entries: BTreeMap<CellId, Entry>,
    alpha: f32,
    pub enabled: bool,
    /// `world.hlod_shadows`: whether the proxies' impostor groups cast.
    shadows: bool,
    next_mesh: u64,
    counters: HlodDrawCounters,
}

/// The proxies to draw. Cloning shares the table; give one to [`crate::HlodFeature::new`].
#[derive(Clone)]
pub struct HlodProxies {
    table: Arc<Mutex<Table>>,
    impostors: Impostors,
}

impl HlodProxies {
    /// Proxies whose impostors are placed in `impostors`, the table an
    /// [`euc_geometry::ImpostorFeature`] draws. Its group keys are the cells' bits
    /// ([`CellId::to_bits`]); another caller of the same table keeps clear of them.
    pub fn new(impostors: Impostors) -> Self {
        Self {
            table: Arc::new(Mutex::new(Table {
                entries: BTreeMap::new(),
                alpha: 0.0,
                enabled: true,
                shadows: true,
                next_mesh: 1,
                counters: HlodDrawCounters::default(),
            })),
            impostors,
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The impostor table the proxies' impostors are placed in.
    pub fn impostors(&self) -> &Impostors {
        &self.impostors
    }

    /// Once a tick, after the partition's update: mirrors `runtime.shown()`. New proxies decode
    /// their mesh and place their impostors; each proxy's opacity steps a tick.
    pub fn sync(&self, runtime: &HlodRuntime, grid: &GridDesc, assets: &mut dyn HlodAssets) {
        let mut table = self.lock();
        let table = &mut *table;
        // Proxies no longer shown: one tick at 0, then dropped.
        let shown = runtime.shown();
        let mut gone = Vec::new();
        for (&cell, entry) in table.entries.iter_mut() {
            if shown.binary_search_by_key(&cell, |d| d.cell).is_ok() {
                continue;
            }
            if entry.leaving {
                gone.push(cell);
            } else {
                entry.previous = entry.current;
                entry.current = 0.0;
                entry.leaving = true;
            }
        }
        for cell in gone {
            if let Some(entry) = table.entries.remove(&cell)
                && entry.group
            {
                self.impostors.remove_group(cell.to_bits());
            }
            table.counters.dropped += 1;
        }
        table.counters.impostors_waiting = 0;
        for draw in shown {
            let Some(desc) = runtime.desc(draw.cell) else {
                continue;
            };
            let entry = match table.entries.get_mut(&draw.cell) {
                Some(entry) => entry,
                None => {
                    let mesh = match runtime.mesh_bytes(draw.cell) {
                        Some(bytes) => match ProxyMesh::decode(bytes, desc, assets) {
                            Ok(mesh) => {
                                table.counters.meshes += 1;
                                let id = table.next_mesh;
                                table.next_mesh += 1;
                                Some((id, Arc::new(mesh)))
                            }
                            Err(_) => {
                                table.counters.mesh_failures += 1;
                                None
                            }
                        },
                        None => None,
                    };
                    table.entries.entry(draw.cell).or_insert(Entry {
                        origin: hlod_origin(draw.cell, grid),
                        bounds_min: desc.bounds_min,
                        bounds_max: desc.bounds_max,
                        mesh,
                        previous: 0.0,
                        current: 0.0,
                        drawn: 0.0,
                        waiting: desc.impostors.len() as u32,
                        group: false,
                        leaving: false,
                    })
                }
            };
            // A proxy that was leaving and is shown again starts from its 0.
            entry.previous = entry.current;
            entry.current = draw.opacity;
            entry.leaving = false;
            if entry.waiting > 0 {
                let mut placements = Vec::with_capacity(desc.impostors.len());
                for i in &desc.impostors {
                    if let Some(id) = assets.impostor(i.asset) {
                        placements.push(ImpostorPlacement::from_parts(
                            id,
                            entry.origin,
                            i.position,
                            i.rotation,
                            i.scale,
                        ));
                    }
                }
                let waiting = (desc.impostors.len() - placements.len()) as u32;
                // Set again only when more of them are in than last time.
                if waiting < entry.waiting || !entry.group {
                    let count = placements.len() as u64;
                    if !placements.is_empty()
                        && self
                            .impostors
                            .set_group(draw.cell.to_bits(), placements)
                            .is_ok()
                    {
                        if !entry.group && !table.shadows {
                            let _ = self
                                .impostors
                                .set_range(draw.cell.to_bits(), Self::range(false));
                        }
                        entry.group = true;
                        table.counters.impostors_placed += count;
                        entry.waiting = waiting;
                    }
                }
                table.counters.impostors_waiting += u64::from(entry.waiting);
            }
        }
        let alpha = table.alpha;
        Self::apply(table, &self.impostors, alpha);
    }

    /// Once a frame, before render: `alpha` (0 to 1) of the way from the last tick but one to
    /// the last tick, as `euc_kernel`'s `Time::alpha`. Sets every proxy's drawn opacity and
    /// its impostor group's.
    pub fn set_alpha(&self, alpha: f32) {
        let mut table = self.lock();
        let alpha = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            0.0
        };
        table.alpha = alpha;
        Self::apply(&mut table, &self.impostors, alpha);
    }

    fn apply(table: &mut Table, impostors: &Impostors, alpha: f32) {
        let enabled = table.enabled;
        for (cell, entry) in table.entries.iter_mut() {
            entry.drawn = drawn_opacity(entry.previous, entry.current, alpha);
            if entry.group {
                impostors.set_opacity(cell.to_bits(), if enabled { entry.drawn } else { 0.0 });
            }
        }
    }

    /// The range a proxy's impostor group has: every distance, casting or not.
    fn range(shadows: bool) -> ImpostorRange {
        ImpostorRange {
            shadows,
            ..ImpostorRange::ALL
        }
    }

    /// `world.hlod_shadows`: whether the proxies' impostor groups cast (WPART-31).
    pub(crate) fn set_shadows(&self, shadows: bool) {
        let mut table = self.lock();
        table.shadows = shadows;
        for (cell, entry) in &table.entries {
            if entry.group {
                let _ = self
                    .impostors
                    .set_range(cell.to_bits(), Self::range(shadows));
            }
        }
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        let mut table = self.lock();
        table.enabled = enabled;
        let alpha = table.alpha;
        Self::apply(&mut table, &self.impostors, alpha);
    }

    /// The opacity `cell`'s proxy is drawn at this frame; 0 when it is not drawn.
    pub fn drawn_opacity(&self, cell: CellId) -> f32 {
        self.lock().entries.get(&cell).map_or(0.0, |e| e.drawn)
    }

    /// Proxies in the table, including one fading out between its last two ticks.
    pub fn proxy_count(&self) -> usize {
        self.lock().entries.len()
    }

    /// The cells in the table, ascending.
    pub fn cells(&self) -> Vec<CellId> {
        self.lock().entries.keys().copied().collect()
    }

    /// Whether `cell`'s proxy has a mesh to draw.
    pub fn has_mesh(&self, cell: CellId) -> bool {
        self.lock()
            .entries
            .get(&cell)
            .is_some_and(|e| e.mesh.is_some())
    }

    pub fn counters(&self) -> HlodDrawCounters {
        self.lock().counters
    }
}
