//! The shelter mask cook (TERR-39): each leaf cell's `"shelter"` payload, a
//! [`euc_weather::ShelterMask`] (`SHLT`) of how much of the sky each metre of ground sees and
//! how much water it can pool. The layout is time and weather's; this file only fills it in.
//!
//! **Exposure** looks straight down, as rain falls. A texel is split into 4 by 4 points. A
//! point is under a roof when a triangle of a [`ShelterMesh`] is over it, more than
//! [`SHELTER_CLEARANCE_M`] above the ground, and each tree crown ([`ShelterCanopy`]) over part
//! of a texel lets through what its cover does not stop. 0 is under a roof, 255 open sky.
//!
//! **Puddle capacity** is how level the ground is, one texel out: its steepest fall to a
//! neighbour takes capacity away, all of it at [`SHED_SLOPE`], and at [`ROAD_SHED_SLOPE`] on a
//! road, whose camber is there to drain it. A hollow gives capacity back, one puddle's worth at
//! most ([`HOLLOW_M`]), and a hump takes more, so nothing pools at twice those slopes. On a road the ground is its profile on its banked surface, so a crown sheds
//! and a gutter pools. 255 is the wetness model's own capacity, 0 sheds all water.
//!
//! Only `f64` add, multiply, divide, round and square root are used, and the step sorts its
//! triangles and crowns, so the bytes depend on neither the machine nor the order of the
//! inputs.

use std::collections::{BTreeMap, BTreeSet};

use euc_ddc::{CookCtx, CookStep};
use euc_math::{DAabb, DVec3, WorldPos};
use euc_terrain::{HeightfieldTile, SplineKind};
use euc_weather::{ShelterMask, SHELTER_MAX_SIDE};
use euc_world::{CellId, DataLayerId, GridDesc};

use crate::cache::{decode_cell, decode_roads, Reader, TERRAIN_STEP_VERSION};
use crate::roads::{lerp_station, nearest_grid};
use crate::{RoadCurve, TerrainCookError};

/// A leaf cell's shelter mask, the `"shelter"` payload.
pub const TERRAIN_SHELTER_STEP: &str = "euc.terrain.shelter";
/// A mesh or a crown shelters the ground only from further above it than this: lower things
/// are stood on or beside, not under.
pub const SHELTER_CLEARANCE_M: f64 = 2.0;
/// The fall, in metres a metre, at which open ground with no hollow in it keeps no puddle. In a
/// hollow it is up to twice this.
pub const SHED_SLOPE: f64 = 0.10;
/// The same on a road: the usual camber of a paved road.
pub const ROAD_SHED_SLOPE: f64 = 0.02;
/// The depth of a hollow, 2 m from its middle, that is worth a whole puddle.
pub const HOLLOW_M: f64 = 0.05;

/// Points along a texel's edge that exposure is taken at.
const POINTS: usize = 4;
/// Texels past the cell's edge that capacity reads.
const BORDER: usize = 2;
/// How far past the cell's edge that is, at most: a texel is no more than a metre.
pub(crate) const GROUND_REACH_M: f64 = BORDER as f64;

/// Something placed in the world that rain does not pass: a building, a bridge, an awning. Any
/// closed or open triangle mesh, both faces alike.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterMesh {
    /// Names the mesh for [`ShelterLayer::hides`]; unique among [`ShelterInputs::meshes`].
    pub id: u64,
    pub positions: Vec<WorldPos>,
    /// Three a triangle.
    pub indices: Vec<u32>,
}

/// The crown of one foliage type at scale 1, for the types tall enough to stand under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShelterCanopy {
    /// The type's index in the world's foliage table.
    pub type_index: u16,
    pub radius_m: f32,
    /// From the instance's base to the crown's underside.
    pub underside_m: f32,
    /// The share of the rain one crown stops, 0 to 1. Crowns that overlap stop more.
    pub cover: f32,
}

/// The world as it stands while a data layer is active (a destruction state). Its mask replaces
/// the cell's whole, so it is cooked from everything over the cell: the base meshes but those
/// the layer hides, the layer's own, and the canopy.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterLayer {
    pub layer: DataLayerId,
    /// The [`ShelterMesh::id`]s of the base meshes that are gone.
    pub hides: BTreeSet<u64>,
    /// What stands in their place.
    pub meshes: Vec<ShelterMesh>,
}

/// What shelters the ground, beside the terrain, roads and foliage the cooker has already.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShelterInputs {
    pub canopies: Vec<ShelterCanopy>,
    pub meshes: Vec<ShelterMesh>,
    pub layers: Vec<ShelterLayer>,
}

/// What a data layer (a destruction state) takes away from the world's base meshes, as a
/// [`crate::TerrainDocument`] keeps it (TERR-43). What stands in their place is the world's own: the
/// objects of that layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelterState {
    pub layer: DataLayerId,
    /// The [`ShelterMesh::id`]s, an object's `EntityGuid`, of the base meshes that are gone.
    pub hides: BTreeSet<u64>,
}

/// A cell whose masks do not add up (TERR-43): with all of `layers` active, the mask the running
/// world makes of theirs is not the one a cook with all of them on gives. Two roofs over one spot,
/// each taken away by its own layer, leave it dry in every mask when both are gone. A layer cooked
/// for both states is the way out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelterConflict {
    pub cell: CellId,
    /// The layers whose states touch the cell, ascending.
    pub layers: Vec<DataLayerId>,
    /// How many of the mask's texels differ, in exposure or in puddle capacity.
    pub texels: u32,
}

impl ShelterInputs {
    /// The inputs of a world: its `canopies`, its layers' `states` and its `meshes`, each base
    /// content or of a data layer. A layer that has meshes and no state hides nothing.
    pub fn of_world(
        canopies: &[ShelterCanopy],
        states: &[ShelterState],
        meshes: impl IntoIterator<Item = (Option<DataLayerId>, ShelterMesh)>,
    ) -> ShelterInputs {
        let layer = |layer, hides| ShelterLayer {
            layer,
            hides,
            meshes: Vec::new(),
        };
        let mut layers: BTreeMap<DataLayerId, ShelterLayer> = states
            .iter()
            .map(|state| (state.layer, layer(state.layer, state.hides.clone())))
            .collect();
        let mut base = Vec::new();
        for (of, mesh) in meshes {
            match of {
                None => base.push(mesh),
                Some(id) => layers
                    .entry(id)
                    .or_insert_with(|| layer(id, BTreeSet::new()))
                    .meshes
                    .push(mesh),
            }
        }
        ShelterInputs {
            canopies: canopies.to_vec(),
            meshes: base,
            layers: layers.into_values().collect(),
        }
    }
}

/// The texels that differ between two masks of one cell.
pub(crate) fn texels_apart(a: &ShelterMask, b: &ShelterMask) -> u32 {
    let exposure = a.exposure.iter().zip(&b.exposure);
    let capacity = a.puddle_capacity.iter().zip(&b.puddle_capacity);
    exposure
        .zip(capacity)
        .filter(|((ea, eb), (ca, cb))| ea != eb || ca != cb)
        .count() as u32
}

fn bad(reason: impl Into<String>) -> TerrainCookError {
    TerrainCookError::Shelter(reason.into())
}

/// One mesh of the plan, with its box on the ground plane.
struct Placed<'a> {
    mesh: &'a ShelterMesh,
    bounds: DAabb,
}

/// The shelter inputs, checked and sorted by the cells they are over.
pub(crate) struct ShelterPlan<'a> {
    grid: GridDesc,
    canopies: BTreeMap<u16, ShelterCanopy>,
    base: Vec<Placed<'a>>,
    base_over: BTreeMap<CellId, Vec<usize>>,
    layers: Vec<LayerPlan<'a>>,
}

struct LayerPlan<'a> {
    layer: DataLayerId,
    hides: &'a BTreeSet<u64>,
    meshes: Vec<Placed<'a>>,
    /// The cells whose mask the layer can change.
    cells: BTreeSet<CellId>,
}

fn place(mesh: &ShelterMesh) -> Result<Placed<'_>, TerrainCookError> {
    if !mesh.indices.len().is_multiple_of(3) {
        return Err(bad(format!("mesh {} is not whole triangles", mesh.id)));
    }
    let mut bounds: Option<DAabb> = None;
    for index in &mesh.indices {
        let p = mesh
            .positions
            .get(*index as usize)
            .ok_or_else(|| bad(format!("mesh {} has an index past its positions", mesh.id)))?;
        if !(p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()) {
            return Err(bad(format!("mesh {} has a position not a number", mesh.id)));
        }
        let b = bounds.get_or_insert(DAabb { min: *p, max: *p });
        b.min.0.x = b.min.0.x.min(p.0.x);
        b.min.0.z = b.min.0.z.min(p.0.z);
        b.max.0.x = b.max.0.x.max(p.0.x);
        b.max.0.z = b.max.0.z.max(p.0.z);
    }
    // A mesh with no triangle is over nothing: a box no cell meets.
    let nowhere = WorldPos(DVec3::new(f64::NAN, 0.0, f64::NAN));
    Ok(Placed {
        mesh,
        bounds: bounds.unwrap_or(DAabb {
            min: nowhere,
            max: nowhere,
        }),
    })
}

impl<'a> ShelterPlan<'a> {
    pub(crate) fn new(
        grid: GridDesc,
        inputs: &'a ShelterInputs,
        foliage_types: usize,
    ) -> Result<ShelterPlan<'a>, TerrainCookError> {
        mask_side(&grid).map_err(bad)?;
        let mut canopies = BTreeMap::new();
        for canopy in &inputs.canopies {
            let name = canopy.type_index;
            if usize::from(name) >= foliage_types {
                return Err(bad(format!("canopy {name} is of no foliage type")));
            }
            let size = |v: f32| v.is_finite() && v >= 0.0;
            if !size(canopy.radius_m) || !size(canopy.underside_m) {
                return Err(bad(format!("canopy {name} has a size that is not one")));
            }
            if !(0.0..=1.0).contains(&canopy.cover) {
                return Err(bad(format!("canopy {name} has a cover outside 0 to 1")));
            }
            if canopies.insert(name, *canopy).is_some() {
                return Err(bad(format!("two canopies of foliage type {name}")));
            }
        }
        let mut ids = BTreeMap::new();
        let mut base = Vec::with_capacity(inputs.meshes.len());
        let mut base_over: BTreeMap<CellId, Vec<usize>> = BTreeMap::new();
        for (at, mesh) in inputs.meshes.iter().enumerate() {
            let placed = place(mesh)?;
            if ids.insert(mesh.id, at).is_some() {
                return Err(bad(format!("two meshes have the id {}", mesh.id)));
            }
            for cell in grid.cell_range(0, placed.bounds) {
                base_over.entry(cell).or_default().push(at);
            }
            base.push(placed);
        }
        let mut layers = Vec::with_capacity(inputs.layers.len());
        let mut seen = BTreeSet::new();
        for layer in &inputs.layers {
            let name = layer.layer.0;
            if !seen.insert(layer.layer) {
                return Err(bad(format!("two states for data layer {name}")));
            }
            let mut cells = BTreeSet::new();
            for id in &layer.hides {
                let at = *ids
                    .get(id)
                    .ok_or_else(|| bad(format!("layer {name} hides {id}, which is no mesh")))?;
                cells.extend(grid.cell_range(0, base[at].bounds));
            }
            let meshes = layer
                .meshes
                .iter()
                .map(place)
                .collect::<Result<Vec<_>, _>>()?;
            for placed in &meshes {
                cells.extend(grid.cell_range(0, placed.bounds));
            }
            layers.push(LayerPlan {
                layer: layer.layer,
                hides: &layer.hides,
                meshes,
                cells,
            });
        }
        layers.sort_by_key(|l| l.layer);
        Ok(ShelterPlan {
            grid,
            canopies,
            base,
            base_over,
            layers,
        })
    }

    pub(crate) fn has_canopies(&self) -> bool {
        !self.canopies.is_empty()
    }

    /// How far a crown can reach from its trunk, where the largest instance of each foliage
    /// type is at the scale `largest` gives it.
    pub(crate) fn canopy_reach_m(&self, largest: &[f32]) -> f64 {
        self.canopies
            .values()
            .filter_map(|c| Some((c.radius_m, largest.get(usize::from(c.type_index))?)))
            // A scale is stored to 2.2%, so it can come out a little over what was asked for.
            .map(|(radius, scale)| f64::from(radius) * f64::from(*scale) * 1.03)
            .fold(0.0, f64::max)
    }

    pub(crate) fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub(crate) fn layer(&self, at: usize) -> (DataLayerId, &BTreeSet<CellId>) {
        (self.layers[at].layer, &self.layers[at].cells)
    }

    /// The layers whose states touch each cell two or more touch, by their places.
    pub(crate) fn shared_cells(&self) -> BTreeMap<CellId, Vec<usize>> {
        let mut over: BTreeMap<CellId, Vec<usize>> = BTreeMap::new();
        for (at, layer) in self.layers.iter().enumerate() {
            for cell in &layer.cells {
                over.entry(*cell).or_default().push(at);
            }
        }
        over.retain(|_, layers| layers.len() > 1);
        over
    }

    /// The `roofs` input of `cell`: the corners of every triangle over it, from the cell's
    /// minimum corner, sorted, each once, as they stand while `layers` are active: what none of
    /// them hides, and what each puts there.
    pub(crate) fn roofs(&self, cell: CellId, layers: &[usize]) -> Vec<u8> {
        let bounds = cell.bounds(&self.grid);
        let (min, max) = (bounds.min.0, bounds.max.0);
        let mut over: BTreeSet<[u64; 9]> = BTreeSet::new();
        let standing = self
            .base_over
            .get(&cell)
            .into_iter()
            .flatten()
            .map(|at| &self.base[*at])
            .filter(|p| {
                !layers
                    .iter()
                    .any(|l| self.layers[*l].hides.contains(&p.mesh.id))
            });
        for placed in standing.chain(layers.iter().flat_map(|l| &self.layers[*l].meshes)) {
            for triangle in placed.mesh.indices.as_chunks::<3>().0 {
                let p = triangle.map(|i| placed.mesh.positions[i as usize].0);
                let beside = p.iter().all(|p| p.x < min.x)
                    || p.iter().all(|p| p.x > max.x)
                    || p.iter().all(|p| p.z < min.z)
                    || p.iter().all(|p| p.z > max.z);
                if beside {
                    continue;
                }
                let mut key = [0; 9];
                for (corner, out) in p.iter().zip(key.as_chunks_mut::<3>().0) {
                    *out = [corner.x - min.x, corner.y, corner.z - min.z].map(f64::to_bits);
                }
                over.insert(key);
            }
        }
        words(over.iter().flatten())
    }

    /// The `crowns` input of `cell`: middle from the cell's minimum corner, underside, radius
    /// and cover of every crown over it, sorted. `foliage` are the lists that can reach it.
    pub(crate) fn crowns<'f>(
        &self,
        cell: CellId,
        foliage: impl Iterator<Item = &'f euc_terrain::FoliageCellData>,
    ) -> Vec<u8> {
        let size = self.grid.leaf_size_m;
        let mut crowns: Vec<[u64; 5]> = Vec::new();
        for list in foliage {
            // From one cell's corner to the other's in whole cells, so no world offset is lost.
            let dx = f64::from(list.cell.x()) - f64::from(cell.x()) + 0.5;
            let dz = f64::from(list.cell.y()) - f64::from(cell.y()) + 0.5;
            for instance in &list.instances {
                let Some(canopy) = self.canopies.get(&instance.type_index) else {
                    continue;
                };
                let scale = f64::from(instance.scale());
                let radius = f64::from(canopy.radius_m) * scale;
                let x = dx * size + f64::from(instance.offset[0]);
                let z = dz * size + f64::from(instance.offset[2]);
                let out = |v: f64| v + radius <= 0.0 || v - radius >= size;
                if radius <= 0.0 || canopy.cover <= 0.0 || out(x) || out(z) {
                    continue;
                }
                let y = f64::from(instance.offset[1]) + f64::from(canopy.underside_m) * scale;
                crowns.push([x, z, y, radius, f64::from(canopy.cover)].map(f64::to_bits));
            }
        }
        crowns.sort_unstable();
        words(crowns.iter().flatten())
    }
}

fn words<'w>(words: impl Iterator<Item = &'w u64>) -> Vec<u8> {
    words.flat_map(|w| w.to_le_bytes()).collect()
}

/// Whether `road` is paved: its profile is the surface the rain lands on.
pub(crate) fn is_paved(road: &RoadCurve) -> bool {
    road.road().kind == SplineKind::Road
}

/// The furthest a road's profile reaches from its centre line.
pub(crate) fn profile_reach_m(road: &RoadCurve) -> f64 {
    let half = road.max_half_width_m();
    road.road()
        .profile
        .points
        .iter()
        .map(|p| (f64::from(p.edge) * half).abs() + f64::from(p.offset_m).abs())
        .fold(0.0, f64::max)
}

/// A mask's texels a side: one a metre, or a little less than a metre where the leaf cell is
/// not a whole number of metres.
fn mask_side(grid: &GridDesc) -> Result<u16, String> {
    let side = grid.leaf_size_m.ceil();
    if side >= 1.0 && side <= f64::from(SHELTER_MAX_SIDE) {
        Ok(side as u16)
    } else {
        Err(format!(
            "a leaf cell of {} m is more than {SHELTER_MAX_SIDE} texels of 1 m",
            grid.leaf_size_m
        ))
    }
}

/// The ground around one cell at its texels' middles, [`BORDER`] texels past its edge.
struct Ground {
    /// Points a side.
    n: usize,
    /// `None` where there is no terrain.
    height: Vec<Option<f64>>,
    paved: Vec<bool>,
}

impl Ground {
    fn new(
        grid: &GridDesc,
        cell: CellId,
        side: usize,
        tiles: &BTreeMap<CellId, HeightfieldTile>,
        roads: &[RoadCurve],
    ) -> Ground {
        let size = grid.leaf_size_m;
        let texel = size / side as f64;
        let n = side + 2 * BORDER;
        // The cell a point is in, relative to this one, and the point from that cell's corner.
        let split = |k: usize| {
            let v = k as i64 - BORDER as i64;
            let whole = v.div_euclid(side as i64);
            (whole, (v.rem_euclid(side as i64) as f64 + 0.5) * texel)
        };
        let mut height = Vec::with_capacity(n * n);
        for k in 0..n {
            let (cz, z) = split(k);
            for i in 0..n {
                let (cx, x) = split(i);
                let near = u32::try_from(i64::from(cell.x()) + cx)
                    .ok()
                    .zip(u32::try_from(i64::from(cell.y()) + cz).ok())
                    .and_then(|(x, y)| CellId::new(0, x, y, 0));
                height.push(
                    near.and_then(|c| tiles.get(&c))
                        .map(|tile| tile.height_at_local(x, z)),
                );
            }
        }
        let mut paved = vec![false; n * n];
        // As the roads flatten the ground: the greater priority over the lesser, then the id.
        let mut order: Vec<&RoadCurve> = roads.iter().filter(|r| is_paved(r)).collect();
        order.sort_by_key(|r| (r.road().priority, r.road().id));
        let min = cell.bounds(grid).min.0;
        let first = (0.5 - BORDER as f64) * texel;
        for road in order {
            let origin = (min.x + first, min.z + first);
            let nearest = nearest_grid(road, origin, texel, n, profile_reach_m(road));
            for (at, found) in nearest.iter().enumerate() {
                let Some(found) = found.as_ref().filter(|f| f.past_end <= 0.0) else {
                    continue;
                };
                let k = found.k as usize;
                let stations = road.stations();
                let here = lerp_station(&stations[k], &stations[k + 1], found.u);
                if let Some(above) = profile_height(road, here.half_width_m, found.lateral) {
                    height[at] = Some(here.pos.0.y - found.lateral * here.tan_bank + above);
                    paved[at] = true;
                }
            }
        }
        Ground { n, height, paved }
    }

    /// The puddle capacity at point `(i, k)`, from its neighbours.
    fn capacity(&self, i: usize, k: usize, texel: f64) -> u8 {
        let at = k * self.n + i;
        let Some(here) = self.height[at] else {
            return 255;
        };
        let near = |di: i64, dk: i64| {
            let i = (i as i64 + di) as usize;
            let k = (k as i64 + dk) as usize;
            self.height[k * self.n + i]
        };
        // The steepest way down: none in a pit, either side on a crown.
        let diagonal = std::f64::consts::SQRT_2;
        let mut fall = 0.0f64;
        for (di, dk, run) in [
            (-1, 0, 1.0),
            (1, 0, 1.0),
            (0, -1, 1.0),
            (0, 1, 1.0),
            (-1, -1, diagonal),
            (1, -1, diagonal),
            (-1, 1, diagonal),
            (1, 1, diagonal),
        ] {
            if let Some(h) = near(di, dk) {
                fall = fall.max((here - h) / (run * texel));
            }
        }
        // How far the ground is below the middle of what is either side of it.
        let (mut hollow, mut pairs) = (0.0, 0.0);
        for (a, b) in [(near(-2, 0), near(2, 0)), (near(0, -2), near(0, 2))] {
            if let (Some(a), Some(b)) = (a, b) {
                hollow += (a + b) * 0.5 - here;
                pairs += 1.0;
            }
        }
        if pairs > 0.0 {
            hollow /= pairs;
        }
        let shed = if self.paved[at] {
            ROAD_SHED_SLOPE
        } else {
            SHED_SLOPE
        };
        // A hollow is worth one puddle at most, so ground steeper than twice `shed` holds none.
        to_byte(1.0 - fall / shed + (hollow / HOLLOW_M).min(1.0))
    }
}

/// The height of `road`'s profile over its surface, `lateral` metres right of its centre, where
/// it is `half` wide each side; `None` past the profile's ends. At a hard edge, the higher.
fn profile_height(road: &RoadCurve, half: f64, lateral: f64) -> Option<f64> {
    let points = &road.road().profile.points;
    let mut best: Option<f64> = None;
    for pair in points.windows(2) {
        let across =
            |p: &euc_terrain::ProfilePoint| f64::from(p.edge) * half + f64::from(p.offset_m);
        let (a, b) = (across(&pair[0]), across(&pair[1]));
        if !(a.min(b) <= lateral && lateral <= a.max(b)) {
            continue;
        }
        let (ha, hb) = (f64::from(pair[0].height_m), f64::from(pair[1].height_m));
        let h = if a == b {
            ha.max(hb)
        } else {
            ha + (hb - ha) * ((lateral - a) / (b - a))
        };
        best = Some(best.map_or(h, |old| old.max(h)));
    }
    best
}

fn to_byte(share: f64) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Twice the area of `a`, `b` and `p` on the ground plane, with the sign of the way round. It is
/// worked out from the lesser corner whichever way the edge is given, so two triangles that
/// share an edge agree on which side of it a point is and leave no gap.
fn side_of(a: [f64; 3], b: [f64; 3], p: [f64; 2]) -> f64 {
    let area =
        |a: [f64; 3], b: [f64; 3]| (b[0] - a[0]) * (p[1] - a[2]) - (b[2] - a[2]) * (p[0] - a[0]);
    if (a[0], a[2]) <= (b[0], b[2]) {
        area(a, b)
    } else {
        -area(b, a)
    }
}

/// The index range of the points at `(k + 0.5) × step`, for `k` below `count`, in `low..=high`.
fn points_in(low: f64, high: f64, step: f64, count: usize) -> std::ops::Range<usize> {
    // `as` saturates and maps what is below 0 to 0. A point more each side costs a test.
    let first = (low / step - 1.5).floor() as usize;
    let last = (high / step + 1.5).floor() as usize;
    first.min(count)..last.min(count)
}

/// The mask of `cell` from the ground of its neighbourhood, its roofs and its crowns.
fn cook_mask(
    cell: CellId,
    side: u16,
    size: f64,
    ground: &Ground,
    roofs: &[[f64; 9]],
    crowns: &[[f64; 5]],
) -> ShelterMask {
    let n = usize::from(side);
    let texel = size / f64::from(side);
    let step = texel / POINTS as f64;
    let fine = n * POINTS;
    let at_point = |k: usize| (k as f64 + 0.5) * step;
    // What a roof has to be above, a texel. No roof is over what has no ground.
    let clear: Vec<f64> = (0..n * n)
        .map(|at| {
            let point = (at / n + BORDER) * ground.n + at % n + BORDER;
            ground.height[point].map_or(f64::INFINITY, |h| h + SHELTER_CLEARANCE_M)
        })
        .collect();

    let mut under = vec![0u16; n * n];
    for r in roofs {
        let [a, b, c] = [[r[0], r[1], r[2]], [r[3], r[4], r[5]], [r[6], r[7], r[8]]];
        let span = |axis: usize| {
            points_in(
                a[axis].min(b[axis]).min(c[axis]),
                a[axis].max(b[axis]).max(c[axis]),
                step,
                fine,
            )
        };
        let xs = span(0);
        for pz in span(2) {
            for px in xs.clone() {
                let texel_at = pz / POINTS * n + px / POINTS;
                let bit = 1u16 << (pz % POINTS * POINTS + px % POINTS);
                if under[texel_at] & bit != 0 {
                    continue;
                }
                let p = [at_point(px), at_point(pz)];
                let (wa, wb, wc) = (side_of(b, c, p), side_of(c, a, p), side_of(a, b, p));
                let inside =
                    (wa >= 0.0 && wb >= 0.0 && wc >= 0.0) || (wa <= 0.0 && wb <= 0.0 && wc <= 0.0);
                let area = wa + wb + wc;
                // A wall has no area from above.
                if !inside || area == 0.0 {
                    continue;
                }
                let y = (wa * a[1] + wb * b[1] + wc * c[1]) / area;
                if y > clear[texel_at] {
                    under[texel_at] |= bit;
                }
            }
        }
    }

    let mut through = vec![1.0f64; n * n];
    for &[x, z, y, radius, cover] in crowns {
        let xs = points_in(x - radius, x + radius, texel, n);
        for tz in points_in(z - radius, z + radius, texel, n) {
            for tx in xs.clone() {
                let at = tz * n + tx;
                if y <= clear[at] {
                    continue;
                }
                let mut hit = 0u32;
                for pz in tz * POINTS..(tz + 1) * POINTS {
                    for px in tx * POINTS..(tx + 1) * POINTS {
                        let (dx, dz) = (at_point(px) - x, at_point(pz) - z);
                        hit += u32::from(dx * dx + dz * dz <= radius * radius);
                    }
                }
                through[at] *= 1.0 - cover * f64::from(hit) / (POINTS * POINTS) as f64;
            }
        }
    }

    let all = (POINTS * POINTS) as f64;
    let exposure = under
        .iter()
        .zip(&through)
        .map(|(under, through)| to_byte((1.0 - f64::from(under.count_ones()) / all) * through))
        .collect();
    let puddle_capacity = (0..n * n)
        .map(|at| ground.capacity(at % n + BORDER, at / n + BORDER, texel))
        .collect();
    ShelterMask {
        cell,
        resolution_m: texel as f32,
        side,
        exposure,
        puddle_capacity,
    }
}

fn read_floats<const N: usize>(bytes: &[u8]) -> Result<Vec<[f64; N]>, String> {
    if !bytes.len().is_multiple_of(8 * N) {
        return Err("a shelter input is not whole entries".into());
    }
    let mut r = Reader { bytes, at: 0 };
    let mut out = Vec::with_capacity(bytes.len() / (8 * N));
    while r.at < bytes.len() {
        let mut entry = [0.0; N];
        for v in &mut entry {
            *v = f64::from_bits(r.u64()?);
        }
        out.push(entry);
    }
    Ok(out)
}

/// One cell's shelter mask. Everything it reads is in its inputs.
pub(crate) struct ShelterStep;

impl CookStep for ShelterStep {
    fn name(&self) -> &'static str {
        TERRAIN_SHELTER_STEP
    }

    fn version(&self) -> u32 {
        TERRAIN_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let (grid, cell) = decode_cell(ctx.input("cell")?)?;
        let side = mask_side(&grid)?;
        let mut tiles = BTreeMap::new();
        let bytes = ctx.input("ground")?;
        let mut r = Reader { bytes, at: 0 };
        while r.at < bytes.len() {
            let _cell = r.u64()?;
            let len = r.u32()? as usize;
            let tile = HeightfieldTile::decode(r.take(len)?).map_err(|err| err.to_string())?;
            tiles.insert(tile.cell(), tile);
        }
        let roads = decode_roads(ctx.input("roads")?)?;
        let ground = Ground::new(&grid, cell, usize::from(side), &tiles, &roads);
        let mask = cook_mask(
            cell,
            side,
            grid.leaf_size_m,
            &ground,
            &read_floats(ctx.input("roofs")?)?,
            &read_floats(ctx.input("crowns")?)?,
        );
        Ok(mask.encode())
    }
}
