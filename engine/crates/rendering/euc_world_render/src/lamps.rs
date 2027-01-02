//! A streamed world's static lamps at run time (LGT-72).
//!
//! The world file lists the lamps, the world cook puts them in their cells' `static_lighting`
//! payloads ([`StaticLighting`]), and the light bake puts the light they send on from the walls
//! into the probes and lightmaps. [`WorldLamps`] sets the rest, the light that falls straight from
//! each point lamp, with `LightingHandle::set_light`, and takes it away with the lamp's cell. A
//! lamp in a room shines only while the room is active too: without the room's walls it would light
//! the street.
//!
//! A rectangle or a disc is baked whole, its direct light with it, so it is counted and not set.
//!
//! A lamp ends where it gives half a lux, from 1 m to 64 m away; the bake has no end. It comes and
//! goes in one step. Every lamp may cast shadows, and `r.shadow.max_local_lights` picks those that
//! do; one without a map is stopped by what the baked probes know of it, and else by the walls of its room
//! (LGT-73).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use euc_ecs::World;
use euc_lighting::units::point_intensity_cd;
use euc_lighting::{BakedChannelLight, LightDesc, LightKey, LightPlace, LightingHandle};
use euc_math::WorldPos;
use euc_world::{
    room_of, CellId, CellPayloadKind, CellState, DataLayerId, InteriorId, StaticLight,
    StaticLightShape, StaticLighting, WorldError, WorldPartition, STATIC_LIGHTING_NAME,
};

use crate::baked_lighting::{mixed, INTERIOR_KEY};

/// Where a lamp's light is taken to end, in lux.
const END_LUX: f32 = 0.5;
/// The nearest and the farthest a lamp may end, in metres.
const RANGE_M: (f32, f32) = (1.0, 64.0);

/// A listed lamp: its place in its cell's `static_lighting` payload, area lights counted too. It
/// holds until the world is cooked again with other lamps, so do not save it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LampId {
    pub cell: CellId,
    pub index: u32,
}

/// A point lamp of a loaded cell, as of the last [`WorldLamps::sync`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldLamp {
    pub id: LampId,
    pub light: StaticLight,
    /// The room it hangs in.
    pub room: Option<InteriorId>,
    /// Its cell is active, and its room if it has one.
    pub live: bool,
    /// [`WorldLamps::set_scale`]'s.
    pub scale: f32,
}

/// Counters of [`WorldLamps`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldLampCounters {
    /// Cells whose payload is loaded, active or not.
    pub staged: u32,
    /// Point lamps of those cells.
    pub known: u32,
    /// Lamps that lighting has now.
    pub set: u32,
    /// Rectangles and discs of those cells, which the bake holds whole.
    pub area: u32,
}

/// The key lighting has a lamp under ([`LightingHandle::set_light`]): the top bit set and the next
/// clear, so your own light keys should leave the top bit clear.
pub fn world_lamp_key(id: LampId) -> u64 {
    mixed(id.cell.to_bits(), id.index) & !INTERIOR_KEY
}

/// Where a point light of these lumens ends.
fn range_m(lumens: f32) -> f32 {
    let half_a_lux = (point_intensity_cd(lumens) / END_LUX).sqrt();
    half_a_lux.clamp(RANGE_M.0, RANGE_M.1)
}

/// The run-time light of a listed point lamp. Its range does not move with the scale, so a flicker
/// does not make the edge of its light pulse.
fn desc(light: &StaticLight, room: Option<InteriorId>, scale: f32) -> LightDesc {
    let mut desc = LightDesc::point(light.position, light.intensity, range_m(light.intensity))
        .with_shadows(true);
    desc.color = light.color;
    desc.intensity *= scale;
    desc.place = room.map_or(LightPlace::Outside, |id| LightPlace::Room(id.0.into()));
    desc
}

#[derive(Debug)]
struct Lamp {
    index: u32,
    light: StaticLight,
    room: Option<InteriorId>,
    live: bool,
    key: u64,
    /// The scale that lighting has it with, if it has it.
    set: Option<f32>,
}

#[derive(Debug)]
struct Staged {
    lamps: Vec<Lamp>,
    area: u32,
    wanted: bool,
    /// The lamps' rooms are found.
    placed: bool,
}

#[derive(Default)]
struct State {
    staged: BTreeMap<CellId, Staged>,
    /// The keys of unloaded cells' lamps that lighting still has.
    gone: Vec<u64>,
    /// Scales that are not 1.
    scales: BTreeMap<LampId, f32>,
}

impl State {
    fn unload(&mut self, cell: CellId) {
        if let Some(staged) = self.staged.remove(&cell) {
            let set = staged.lamps.iter().filter(|lamp| lamp.set.is_some());
            self.gone.extend(set.map(|lamp| lamp.key));
        }
    }

    fn scale(&self, id: LampId) -> f32 {
        self.scales.get(&id).copied().unwrap_or(1.0)
    }
}

/// A streamed world's static lamps. Cloning shares them: the payload kind registered with the
/// partition and the copy the client syncs are one.
///
/// ```ignore
/// let lamps = WorldLamps::new();
/// lamps.register(&mut partition)?;
/// // Each tick, after the partition's update:
/// lamps.sync(&partition, &lighting);
/// ```
#[derive(Clone, Default)]
pub struct WorldLamps {
    state: Arc<Mutex<State>>,
}

impl std::fmt::Debug for WorldLamps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldLamps")
            .field("counters", &self.counters())
            .finish()
    }
}

impl WorldLamps {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The payload kind to register with world partition; it shares this handle's state.
    pub fn payload_kind(&self) -> WorldLampsKind {
        WorldLampsKind {
            lamps: self.clone(),
        }
    }

    /// Registers the `static_lighting` kind. Do it before the partition's first update.
    pub fn register<B: AsRef<[u8]>>(
        &self,
        partition: &mut WorldPartition<B>,
    ) -> Result<(), WorldError> {
        partition.register_payload_kind(Box::new(self.payload_kind()))
    }

    /// Once a tick, after the partition's update: brings lighting to the active cells' and rooms'
    /// lamps. Only what changed is sent, and a lamp that lighting lost (`clear_lights`).
    pub fn sync<B: AsRef<[u8]>>(&self, partition: &WorldPartition<B>, lighting: &LightingHandle) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.staged.values().any(|staged| !staged.placed) {
            find_rooms(&mut state.staged, partition);
        }
        // First: a cell that went and came between two syncs has its lamps under the same keys.
        for key in state.gone.drain(..) {
            lighting.remove_light(key);
        }
        for (&cell, staged) in &mut state.staged {
            for lamp in &mut staged.lamps {
                let there = |room| partition.interior_state(room) == CellState::Active;
                lamp.live = staged.wanted && lamp.room.is_none_or(there);
                let id = LampId {
                    cell,
                    index: lamp.index,
                };
                let scale = match state.scales.is_empty() {
                    true => 1.0,
                    false => state.scales.get(&id).copied().unwrap_or(1.0),
                };
                if lamp.live && scale > 0.0 {
                    if lamp.set != Some(scale) || lighting.light(lamp.key).is_none() {
                        lighting.set_light(lamp.key, desc(&lamp.light, lamp.room, scale));
                        lamp.set = Some(scale);
                    }
                } else if lamp.set.take().is_some() {
                    lighting.remove_light(lamp.key);
                }
            }
        }
    }

    /// The run-time light of a baked shadow channel: what [`crate::WorldBakedLighting::sync`] asks
    /// for. It is right whether the lamp is there yet or not.
    pub fn light_key(light: &BakedChannelLight) -> LightKey {
        LightKey::User(mixed(light.cell, light.index) & !INTERIOR_KEY)
    }

    /// The point lamps of the loaded cells, by id.
    pub fn lamps(&self) -> Vec<WorldLamp> {
        let state = self.lock();
        let of = |(cell, staged): (&CellId, &Staged)| -> Vec<WorldLamp> {
            let lamps = staged.lamps.iter();
            lamps
                .map(|lamp| {
                    let id = LampId {
                        cell: *cell,
                        index: lamp.index,
                    };
                    WorldLamp {
                        id,
                        light: lamp.light,
                        room: lamp.room,
                        live: lamp.live,
                        scale: state.scale(id),
                    }
                })
                .collect()
        };
        state.staged.iter().flat_map(of).collect()
    }

    /// The nearest of them within `max_m`, the lower id among equals.
    pub fn nearest(&self, position: WorldPos, max_m: f32) -> Option<LampId> {
        let state = self.lock();
        let mut best: Option<(f64, LampId)> = None;
        for (cell, staged) in &state.staged {
            for lamp in &staged.lamps {
                let away = lamp.light.position.distance(position);
                if away <= f64::from(max_m) && best.is_none_or(|(least, _)| away < least) {
                    let id = LampId {
                        cell: *cell,
                        index: lamp.index,
                    };
                    best = Some((away, id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    /// How bright a lamp is of what the world file says, from the next sync on: 1 is as listed, 0
    /// is out. It is kept while the cell is away. The bounced light is baked and does not follow.
    /// False, and nothing done, for a scale that is not finite or below 0.
    pub fn set_scale(&self, id: LampId, scale: f32) -> bool {
        if !(scale.is_finite() && scale >= 0.0) {
            return false;
        }
        let mut state = self.lock();
        if scale == 1.0 {
            state.scales.remove(&id);
        } else {
            state.scales.insert(id, scale);
        }
        true
    }

    /// The lamp's scale, 1 unless [`Self::set_scale`] changed it.
    pub fn scale(&self, id: LampId) -> f32 {
        self.lock().scale(id)
    }

    pub fn counters(&self) -> WorldLampCounters {
        let state = self.lock();
        let cells = state.staged.values();
        WorldLampCounters {
            staged: state.staged.len() as u32,
            known: cells.clone().map(|s| s.lamps.len() as u32).sum(),
            set: cells
                .clone()
                .flat_map(|s| &s.lamps)
                .filter(|lamp| lamp.set.is_some())
                .count() as u32,
            area: cells.map(|s| s.area).sum(),
        }
    }
}

/// Finds the room of each lamp of the cells that came, by the cook's own rule: a lamp in any room
/// is in the payload of that room's host.
fn find_rooms<B: AsRef<[u8]>>(
    staged: &mut BTreeMap<CellId, Staged>,
    partition: &WorldPartition<B>,
) {
    let rooms: Vec<_> = partition.manifest().interiors().collect();
    for (cell, staged) in staged {
        if staged.placed {
            continue;
        }
        staged.placed = true;
        for lamp in &mut staged.lamps {
            let hosted = rooms.iter().filter(|room| room.host == *cell);
            lamp.room = room_of(
                lamp.light.position,
                hosted.map(|room| (room.id, room.bounds)),
            );
        }
    }
}

/// The `static_lighting` payload kind of [`WorldLamps`].
pub struct WorldLampsKind {
    lamps: WorldLamps,
}

impl std::fmt::Debug for WorldLampsKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorldLampsKind")
    }
}

impl WorldLampsKind {
    fn want(&self, cell: CellId, wanted: bool) {
        if let Some(staged) = self.lamps.lock().staged.get_mut(&cell) {
            staged.wanted = wanted;
        }
    }
}

impl CellPayloadKind for WorldLampsKind {
    fn name(&self) -> &'static str {
        STATIC_LIGHTING_NAME
    }

    fn server_relevant(&self) -> bool {
        false
    }

    fn on_loaded(
        &mut self,
        cell: CellId,
        layer: Option<DataLayerId>,
        bytes: &[u8],
        _world: &mut World,
    ) -> Result<(), WorldError> {
        if layer.is_some() {
            return Ok(());
        }
        let lighting = StaticLighting::decode(bytes).map_err(|e| WorldError::PayloadDecode {
            cell,
            kind: STATIC_LIGHTING_NAME,
            reason: e.to_string(),
        })?;
        let point = |light: &StaticLight| light.shape == StaticLightShape::Point;
        let all = lighting.lights.len();
        let lamps: Vec<Lamp> = (0u32..)
            .zip(lighting.lights)
            .filter(|(_, light)| point(light))
            .map(|(index, light)| Lamp {
                index,
                light,
                room: None,
                live: false,
                key: world_lamp_key(LampId { cell, index }),
                set: None,
            })
            .collect();
        let mut state = self.lamps.lock();
        state.unload(cell);
        let staged = Staged {
            area: (all - lamps.len()) as u32,
            lamps,
            wanted: false,
            placed: false,
        };
        state.staged.insert(cell, staged);
        Ok(())
    }

    fn on_activate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, true);
    }

    fn on_deactivate(&mut self, cell: CellId, _world: &mut World) {
        self.want(cell, false);
    }

    fn on_unloaded(&mut self, cell: CellId, _world: &mut World) {
        self.lamps.lock().unload(cell);
    }

    fn on_layer_activate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_deactivate(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}

    fn on_layer_unloaded(&mut self, _cell: CellId, _layer: DataLayerId, _world: &mut World) {}
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_range_is_where_half_a_lux_is_left() {
        for (lumens, want) in [(800.0, 11.28), (0.0, 1.0), (1.0, 1.0), (1e6, 64.0)] {
            let got = range_m(lumens);
            assert!((got - want).abs() < 0.01, "{lumens} lm: {got} m");
        }
    }

    #[test]
    fn lamp_keys_are_the_streamers_and_differ() {
        let mut seen = BTreeSet::new();
        for (x, y) in [(3, 4), (4, 3)] {
            let cell = CellId::new(0, x, y, 0).unwrap();
            for index in 0..1000 {
                let id = LampId { cell, index };
                let key = world_lamp_key(id);
                assert_eq!(key >> 62, 0b10);
                assert!(seen.insert(key));
                let channel = BakedChannelLight {
                    cell: cell.to_bits(),
                    index,
                    position: WorldPos::ORIGIN,
                };
                assert_eq!(WorldLamps::light_key(&channel), LightKey::User(key));
            }
        }
    }
}
