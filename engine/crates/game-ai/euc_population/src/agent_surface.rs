//! `pop_*`: a headless session's population, as an agent surface (POP-05), built with the
//! `tools` feature. `euc_engine_mcp` registers it.
//!
//! `pop_setup` gives a session a generated city: districts in square rings around the origin
//! (the engine's own test profiles, or a game's tables passed as RON), spawn capacity per
//! district, a store of virtual agents that wander, and a `population.tick` system in the
//! world's schedule, so the session's own stepping moves them and the tiers. A session whose
//! host installed population itself (`install_population`) takes the same tools without it.
//! The read tools then give what the density field asks for and what is there, per spawn tile
//! (`pop_density`) or as a grid of tiles (`pop_heatmap`, data with an optional PNG), and what
//! the store and the tiers hold (`pop_stats`, `pop_agent`, `pop_agents`). The write tools place
//! the sources tiers are measured from, spawn virtual agents, and pin the density clock.

use std::sync::Arc;

use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Resource, World};
use euc_math::{det, DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_reflect::settings::{Catalogue, Values};
use euc_weather::{Curve24h, WeatherKind};
use euc_world::{CellId, GridDesc};
use serde_json::{json, Value};

use crate::{
    install_population, population_tick, tile_target, ActivityRef, AgentId, AgentKind, ArchetypeId,
    ArchetypeRole, CapacityMap, CellCapacity, DensityCurve, DensityField, DensityInputs,
    DensitySource, DistrictId, DistrictMap, DistrictRaster, DistrictRules, DistrictTable, Errand,
    LiveMembers, MemberPose, NoHooks, NoRouter, PopTier, PopulationConfig, PopulationDriver,
    PopulationProfile, PopulationSources, PopulationStats, PopulationTables, PopulationTiers,
    SpawnTile, TierSource, TileCapacity, TrafficVehicles, ViewCone, VirtualAgent,
    VirtualAgentStore, VirtualFlags, VirtualMotion, VirtualPlanner, VirtualSim, WeatherModifier,
    WeightedArchetype, POPULATION_PROFILE_VERSION,
};

/// The invariants of this namespace (module spec, Invariants).
pub const POP_INVARIANTS: [&str; 6] = [
    "Virtual agents never replicate and never get a Brain.",
    "Spawns happen out of view, past pop.min_spawn_dist_m.",
    "Counts are phase-scoped: P5 (v2) is 1,000 pedestrians and 400 vehicles, P7 (v3) 2,000 and 800.",
    "No allocation on the per-tick density and signal paths.",
    "euc_population forbids unsafe code.",
    "Population does not pathfind; it calls navigation.",
];

/// Leaf cells along a side of the generated city, at most.
pub const MAX_CITY_CELLS: u64 = 64;
/// Agents `pop_setup` makes, at most; the module spec's P7 virtual count.
pub const MAX_SETUP_AGENTS: u64 = 100_000;
/// Spawn tiles one heatmap holds, at most: 128 × 128, 4 km square on 32 m tiles.
pub const MAX_HEATMAP_TILES: u64 = 16_384;

/// The next fixed tick `population.tick` runs: the session's tick when it was set up, one more
/// for every run, so tick numbers are the session's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PopTick(u64);

impl Resource for PopTick {}

/// The world seed agents' seeds come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PopSeed(u64);

impl Resource for PopSeed {}

/// The density inputs `pop_set_clock` pinned; unset parts come from the world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ClockPin {
    hour: Option<f32>,
    weekday: Option<u8>,
    weather: Option<WeatherKind>,
    scale: Option<f32>,
}

impl Resource for ClockPin {}

/// The generated city's bounds on the ground: `[min_x, min_z, max_x, max_z]`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CityBounds([f64; 4]);

impl Resource for CityBounds {}

/// Errands for the generated city: somewhere within 400 m, inside the city, for 30 s to
/// 10 min, doing one of four things.
struct Wander {
    bounds: [f64; 4],
}

impl VirtualPlanner for Wander {
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand {
        let [min_x, min_z, max_x, max_z] = self.bounds;
        let p = agent.pos.0;
        let x = (p.x + (rng.f64() * 2.0 - 1.0) * 400.0).clamp(min_x + 1.0, max_x - 1.0);
        let z = (p.z + (rng.f64() * 2.0 - 1.0) * 400.0).clamp(min_z + 1.0, max_z - 1.0);
        Errand {
            activity: ActivityRef(rng.range_u32(0..4)),
            destination: WorldPos(DVec3::new(x, p.y, z)),
            dwell_s: 30.0 + rng.f32() * 570.0,
        }
    }
}

/// Population tools over a host's headless sessions.
pub struct PopSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl PopSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

fn world_of(session: &mut dyn SessionMut) -> Result<&mut World, ToolError> {
    session.require_mut::<World>("the world", "The host gives every session a world.")
}

fn not_set_up(id: &str) -> ToolError {
    ToolError::not_found(
        format!("population in session `{id}`"),
        "Call pop_setup on the session first.",
    )
}

fn no_tables(id: &str) -> ToolError {
    ToolError::not_found(
        format!("district tables, district map or spawn capacity in session `{id}`"),
        "pop_setup puts them in; a host that installed population itself adds the \
         PopulationTables, DistrictMap and CapacityMap resources.",
    )
}

fn store_of<'a>(world: &'a World, id: &str) -> Result<&'a VirtualAgentStore, ToolError> {
    world
        .resource::<VirtualAgentStore>()
        .ok_or_else(|| not_set_up(id))
}

/// The tick a read is made at: the next one `population.tick` runs, or the session's.
fn now(world: &World, session_tick: u64) -> u64 {
    world.resource::<PopTick>().map_or(session_tick, |t| t.0)
}

fn vec3_schema(description: &str) -> Value {
    json!({
        "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3,
        "description": description
    })
}

fn vec3(value: Option<&Value>, pointer: &str) -> Result<DVec3, ToolError> {
    let Some(Value::Array(parts)) = value else {
        return Err(ToolError::invalid(pointer, "expected [x, y, z] in metres"));
    };
    let numbers: Vec<f64> = parts.iter().filter_map(Value::as_f64).collect();
    if numbers.len() != 3 || parts.len() != 3 || numbers.iter().any(|n| !n.is_finite()) {
        return Err(ToolError::invalid(pointer, "expected three finite numbers"));
    }
    Ok(DVec3::new(numbers[0], numbers[1], numbers[2]))
}

fn position(args: Args<'_>, key: &str) -> Result<WorldPos, ToolError> {
    vec3(args.get(key), &format!("/{key}")).map(WorldPos)
}

fn pos_json(pos: WorldPos) -> Value {
    json!([pos.0.x, pos.0.y, pos.0.z])
}

fn cell_name(cell: CellId) -> String {
    format!("{}/{}/{}/{}", cell.level(), cell.x(), cell.y(), cell.slab())
}

/// A number from the arguments in `range`, or `default`.
fn number_in(
    args: Args<'_>,
    key: &str,
    default: f64,
    range: std::ops::RangeInclusive<f64>,
) -> Result<f64, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && range.contains(&x) => Ok(x),
            _ => Err(ToolError::invalid(
                format!("/{key}"),
                format!("expected {} to {}", range.start(), range.end()),
            )),
        },
    }
}

fn int_in(
    args: Args<'_>,
    key: &str,
    default: u64,
    range: std::ops::RangeInclusive<u64>,
) -> Result<u64, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64() {
            Some(x) if range.contains(&x) => Ok(x),
            _ => Err(ToolError::invalid(
                format!("/{key}"),
                format!("expected an integer {} to {}", range.start(), range.end()),
            )),
        },
    }
}

const KINDS: [AgentKind; 4] = [
    AgentKind::Pedestrian,
    AgentKind::Vehicle,
    AgentKind::Wildlife,
    AgentKind::ServiceUnit,
];
const TIERS: [PopTier; 4] = [
    PopTier::Active,
    PopTier::Reduced,
    PopTier::Minimal,
    PopTier::Virtual,
];

fn names<T: std::fmt::Debug>(all: &[T]) -> Vec<String> {
    all.iter().map(|k| format!("{k:?}")).collect()
}

fn parse_named<T: Copy + std::fmt::Debug>(
    all: &[T],
    name: &str,
    pointer: &str,
) -> Result<T, ToolError> {
    all.iter()
        .copied()
        .find(|k| format!("{k:?}").eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            ToolError::invalid(
                pointer,
                format!("expected one of {}", names(all).join(", ")),
            )
        })
}

fn optional_named<T: Copy + std::fmt::Debug>(
    args: Args<'_>,
    all: &[T],
    key: &str,
) -> Result<Option<T>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => parse_named(all, name, &format!("/{key}")).map(Some),
        Some(_) => Err(ToolError::invalid(format!("/{key}"), "expected a name")),
    }
}

// ---------------------------------------------------------------------------------------------
// The generated city.

/// The engine's four test profiles, densest first: a core, a mixed ring, a residential ring
/// and parkland. Engine test data, not a game's.
fn test_profiles() -> Vec<PopulationProfile> {
    // Quiet at night, a morning and an evening peak.
    let mut day = [1.0f32; 24];
    for (hour, s) in day.iter_mut().enumerate() {
        *s = match hour {
            0..=5 => 0.2,
            6 | 21 => 0.6,
            7 | 8 | 17 | 18 => 1.5,
            22 | 23 => 0.4,
            _ => 1.0,
        };
    }
    let mut daylight = day;
    for (hour, s) in daylight.iter_mut().enumerate() {
        if !(6..=20).contains(&hour) {
            *s = 0.0;
        }
    }
    let make = |name: &str, peds: f32, cars: f32, hourly: [f32; 24]| {
        let mut archetypes = vec![
            WeightedArchetype {
                archetype: ArchetypeId(1),
                role: ArchetypeRole::Pedestrian,
                weight: 3.0,
            },
            WeightedArchetype {
                archetype: ArchetypeId(2),
                role: ArchetypeRole::Pedestrian,
                weight: 1.0,
            },
        ];
        if cars > 0.0 {
            archetypes.push(WeightedArchetype {
                archetype: ArchetypeId(10),
                role: ArchetypeRole::Vehicle,
                weight: 1.0,
            });
            archetypes.push(WeightedArchetype {
                archetype: ArchetypeId(20),
                role: ArchetypeRole::Driver,
                weight: 1.0,
            });
        }
        PopulationProfile {
            version: POPULATION_PROFILE_VERSION,
            name: name.into(),
            archetypes,
            pedestrians: DensityCurve {
                base: peds,
                hourly: Curve24h { samples: hourly },
            },
            vehicles: DensityCurve {
                base: cars,
                hourly: Curve24h { samples: hourly },
            },
            parked: DensityCurve::flat(0.0),
            parked_leave_per_h: 0.0,
            weather: vec![
                WeatherModifier {
                    kind: WeatherKind::Rain,
                    scale: 0.7,
                },
                WeatherModifier {
                    kind: WeatherKind::Storm,
                    scale: 0.4,
                },
            ],
            weekday: [1.0, 1.0, 1.0, 1.0, 1.0, 0.8, 0.7],
        }
    };
    vec![
        make("test_core", 40.0, 30.0, day),
        make("test_mixed", 25.0, 20.0, day),
        make("test_residential", 12.0, 10.0, day),
        make("test_parkland", 6.0, 0.0, daylight),
    ]
}

/// Sidewalk and lane per spawn tile of each test district, densest first.
const TEST_CAPACITY: [TileCapacity; 4] = [
    TileCapacity {
        sidewalk_m2: 600.0,
        lane_m: 256.0,
    },
    TileCapacity {
        sidewalk_m2: 450.0,
        lane_m: 192.0,
    },
    TileCapacity {
        sidewalk_m2: 300.0,
        lane_m: 128.0,
    },
    TileCapacity {
        sidewalk_m2: 150.0,
        lane_m: 0.0,
    },
];

/// Capacity of every tile of a game's tables' districts.
const UNIFORM_CAPACITY: TileCapacity = TileCapacity {
    sidewalk_m2: 400.0,
    lane_m: 128.0,
};

/// The tables, and each district's capacity, from `profiles` and `districts` in the
/// arguments, or the test city's.
fn tables_from(args: Args<'_>) -> Result<(PopulationTables, Vec<TileCapacity>), ToolError> {
    match (args.get("profiles"), args.get("districts")) {
        (None, None) => {
            let profiles = test_profiles();
            let districts = profiles
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    DistrictRules::new(
                        DistrictId(i as u16),
                        p.name.trim_start_matches("test_"),
                        &p.name,
                    )
                })
                .collect();
            let tables = PopulationTables::new(profiles, districts)
                .map_err(|err| ToolError::failed(err.to_string()))?;
            Ok((tables, TEST_CAPACITY.to_vec()))
        }
        (Some(Value::Array(texts)), Some(Value::String(table))) => {
            let mut profiles = Vec::with_capacity(texts.len());
            for (i, text) in texts.iter().enumerate() {
                let text = text.as_str().ok_or_else(|| {
                    ToolError::invalid(format!("/profiles/{i}"), "expected a profile as RON")
                })?;
                profiles.push(
                    PopulationProfile::from_ron(text)
                        .map_err(|err| ToolError::invalid(format!("/profiles/{i}"), err.to_string()))?,
                );
            }
            let table = DistrictTable::from_ron(table)
                .map_err(|err| ToolError::invalid("/districts", err.to_string()))?;
            if table.districts.is_empty() {
                return Err(ToolError::invalid("/districts", "the table has no district"));
            }
            let tables = PopulationTables::new(profiles, table.districts)
                .map_err(|err| ToolError::invalid("/districts", err.to_string()))?;
            let capacity = vec![UNIFORM_CAPACITY; tables.districts().len()];
            Ok((tables, capacity))
        }
        _ => Err(ToolError::invalid(
            "/profiles",
            "give both `profiles` (RON strings) and `districts` (a district table as RON), or neither",
        )),
    }
}

fn setup(session: &mut dyn SessionMut, args: Args<'_>) -> Result<Value, ToolError> {
    let id = session.id().to_string();
    let tick_hz = session.tick_rate().max(1);
    let start = session.tick();
    let cells = int_in(args, "cells_per_side", 8, 1..=MAX_CITY_CELLS)? as u32;
    let agents = int_in(args, "agents", 2_000, 0..=MAX_SETUP_AGENTS)?;
    let vehicle_share = number_in(args, "vehicle_share", 0.25, 0.0..=1.0)?;
    let seed = args.u64("seed").unwrap_or(0);
    let (tables, capacity) = tables_from(args)?;
    let config = PopulationConfig::from_settings(
        &Catalogue::new(Vec::new()).resolve(&Values::new(), None),
        tick_hz,
    )
    .map_err(|err| ToolError::failed(err.to_string()))?;

    let world = world_of(session)?;
    if world.resource::<VirtualAgentStore>().is_some() {
        return Err(ToolError::failed(format!(
            "session `{id}` already has population; use the other pop_* tools on it"
        )));
    }

    let grid = GridDesc::default();
    let leaf = grid.leaf_size_m;
    let side = grid.cells_per_side(0);
    let first = side / 2 - cells / 2;
    let min = -f64::from(cells / 2) * leaf;
    let max = min + f64::from(cells) * leaf;
    let bounds = [min, min, max, max];

    // Districts in square rings around the origin, the table's first district in the middle.
    let rings = tables.districts().len() as u32;
    let half = f64::from(cells) * leaf / 2.0;
    let mut map = DistrictMap::new(grid, DistrictId(u16::MAX));
    let mut caps = CapacityMap::new(grid, TileCapacity::default())
        .map_err(|err| ToolError::failed(err.to_string()))?;
    for cz in 0..cells {
        for cx in 0..cells {
            let cell = CellId::new(0, first + cx, first + cz, 0)
                .ok_or_else(|| ToolError::failed("the city is outside the grid"))?;
            let centre = |i: u32| min + (f64::from(i) + 0.5) * leaf;
            let reach = centre(cx).abs().max(centre(cz).abs()) / half;
            let ring = ((reach * f64::from(rings)) as u32).min(rings - 1) as usize;
            let district = tables.districts()[ring].id;
            map.set_raster(cell, DistrictRaster::filled(district))
                .map_err(|err| ToolError::failed(err.to_string()))?;
            caps.set_cell(cell, CellCapacity::uniform(capacity[ring]))
                .map_err(|err| ToolError::failed(err.to_string()))?;
        }
    }

    install_population(
        world,
        grid,
        config,
        PopulationDriver::new(Wander { bounds }, NoHooks),
    )
    .map_err(|err| ToolError::failed(err.to_string()))?;

    // Agents spread evenly over the city, each starting its first errand within a minute.
    let mut rng = Rng::stream(seed, StreamId::from_name("pop_setup"));
    let mut made = [0u64; 2];
    {
        let store = world
            .resource_mut::<VirtualAgentStore>()
            .ok_or_else(|| not_set_up(&id))?;
        for n in 0..agents {
            let pos = WorldPos(DVec3::new(
                min + rng.f64() * (max - min),
                0.0,
                min + rng.f64() * (max - min),
            ));
            let profile = tables.profile_of(map.district_at(pos));
            let can_drive = profile.is_some_and(|p| p.role_weight(ArchetypeRole::Vehicle) > 0.0);
            let drives = rng.chance(vehicle_share) && can_drive;
            let (kind, role) = if drives {
                (AgentKind::Vehicle, ArchetypeRole::Vehicle)
            } else {
                (AgentKind::Pedestrian, ArchetypeRole::Pedestrian)
            };
            let archetype = profile
                .and_then(|p| p.pick(role, rng.f32()))
                .unwrap_or(ArchetypeId(0));
            let until = start + u64::from(rng.range_u32(0..tick_hz * 60));
            let agent = VirtualAgent::new(
                AgentId(n + 1),
                kind,
                archetype,
                seed,
                pos,
                ActivityRef(0),
                until,
            );
            store
                .insert(agent)
                .map_err(|err| ToolError::failed(err.to_string()))?;
            made[usize::from(drives)] += 1;
        }
    }

    let districts: Vec<Value> = tables
        .districts()
        .iter()
        .enumerate()
        .map(|(ring, d)| {
            json!({
                "id": d.id.0, "name": d.name, "profile": d.profile, "ring": ring,
                "capacity": { "sidewalk_m2": capacity[ring].sidewalk_m2, "lane_m": capacity[ring].lane_m },
            })
        })
        .collect();
    world.insert_resource(tables);
    world.insert_resource(map);
    world.insert_resource(caps);
    world.insert_resource(DensityField::new());
    world.insert_resource(PopTick(start));
    world.insert_resource(PopSeed(seed));
    world.insert_resource(CityBounds(bounds));
    world.add_system("population.tick", |world: &mut World| {
        if let Some(PopTick(tick)) = world.resource::<PopTick>().copied() {
            world.insert_resource(PopTick(tick + 1));
            population_tick(world, tick, &mut NoRouter, None);
        }
    });
    Ok(json!({
        "session": id,
        "bounds": { "min": [min, 0.0, min], "max": [max, 0.0, max] },
        "cells_per_side": cells,
        "leaf_m": leaf,
        "tile_m": SpawnTile::size_m(&grid),
        "districts": districts,
        "agents": { "pedestrians": made[0], "vehicles": made[1] },
        "seed": seed,
        "tick": start,
        "rules": rules_json(world),
    }))
}

// ---------------------------------------------------------------------------------------------
// Reads.

/// Every member's kind, tier and place now: a live one where its entity is, a virtual one
/// along its record's motion.
fn members(
    world: &World,
    store: &VirtualAgentStore,
    tick: u64,
) -> Vec<(AgentId, AgentKind, PopTier, WorldPos)> {
    let live = world.resource::<LiveMembers>();
    store
        .ids()
        .filter_map(|id| {
            let agent = store.get(id)?;
            let pose = live
                .and_then(|l| l.entity(id))
                .and_then(|e| world.get::<MemberPose>(e))
                .map(|p| p.pos);
            let pos = pose.or_else(|| store.position_at(id, tick))?;
            Some((id, agent.kind, agent.tier, pos))
        })
        .collect()
}

fn inputs_json(inputs: &DensityInputs) -> Value {
    json!({
        "hour": inputs.hour,
        "weekday": inputs.weekday,
        "weather": format!("{:?}", inputs.weather),
        "scale": inputs.scale,
    })
}

/// What the density field is evaluated at for a read around `pos`: the pinned values, else the
/// world clock's hour and weekday and the weather at `pos`, else noon on weekday 0, clear,
/// scale 1.
fn density_inputs(world: &World, pos: WorldPos) -> DensityInputs {
    let pin = world.resource::<ClockPin>().copied().unwrap_or_default();
    let inputs = DensityInputs::of_world(world, pos, pin.scale.unwrap_or(1.0));
    DensityInputs {
        hour: pin.hour.unwrap_or(inputs.hour),
        weekday: pin.weekday.unwrap_or(inputs.weekday),
        weather: pin.weather.unwrap_or(inputs.weather),
        ..inputs
    }
}

struct Tables<'a> {
    tables: &'a PopulationTables,
    map: &'a DistrictMap,
    capacity: &'a CapacityMap,
}

fn tables_of<'a>(world: &'a World, id: &str) -> Result<Tables<'a>, ToolError> {
    match (
        world.resource::<PopulationTables>(),
        world.resource::<DistrictMap>(),
        world.resource::<CapacityMap>(),
    ) {
        (Some(tables), Some(map), Some(capacity)) => Ok(Tables {
            tables,
            map,
            capacity,
        }),
        _ => Err(no_tables(id)),
    }
}

fn rules_json(world: &World) -> Value {
    let Some(tiers) = world.resource::<PopulationTiers>() else {
        return Value::Null;
    };
    let r = &tiers.rules;
    let mut out = json!({
        "tier_distances_m": {
            "active": r.distances.active_m,
            "reduced": r.distances.reduced_m,
            "minimal": r.distances.minimal_m,
        },
        "band": r.band,
        "dwell_ticks": r.dwell_ticks,
        "min_spawn_m": r.min_spawn_m,
        "spawns_per_tick": r.spawns_per_tick,
        "despawns_per_tick": r.despawns_per_tick,
    });
    if let Some(sim) = world.resource::<VirtualSim>() {
        let c = sim.config();
        out["virtual"] = json!({
            "tick_hz": c.tick_hz,
            "near_hz": c.near_hz,
            "far_hz": c.far_hz,
            "near_radius_m": c.near_radius_m,
        });
    }
    out
}

fn sources_json(world: &World) -> Value {
    let sources = world
        .resource::<PopulationSources>()
        .map(|s| s.0.as_slice())
        .unwrap_or_default();
    Value::Array(
        sources
            .iter()
            .map(|s| {
                let mut out = json!({ "pos": pos_json(s.pos) });
                if let Some(view) = s.view {
                    out["view"] = json!({
                        "forward": [view.forward.x, view.forward.y, view.forward.z],
                        "half_angle_deg": view.half_angle_rad.to_degrees(),
                        "range_m": view.range_m,
                    });
                }
                out
            })
            .collect(),
    )
}

fn stats(world: &World, id: &str, tick: u64) -> Result<Value, ToolError> {
    let store = store_of(world, id)?;
    let mut by_tier = [0u64; 4];
    let mut by_kind = [0u64; 4];
    let mut notable = 0u64;
    let mut travelling = 0u64;
    for agent in store.ids().filter_map(|a| store.get(a)) {
        by_tier[TIERS.iter().position(|t| *t == agent.tier).unwrap_or(3)] += 1;
        by_kind[KINDS.iter().position(|k| *k == agent.kind).unwrap_or(0)] += 1;
        notable += u64::from(agent.is_notable());
        travelling += u64::from(matches!(agent.motion, VirtualMotion::Travel { .. }));
    }
    let count = |names: &[String], counts: &[u64]| {
        Value::Object(
            names
                .iter()
                .zip(counts)
                .map(|(n, c)| (n.clone(), json!(c)))
                .collect(),
        )
    };
    let s = world
        .resource::<PopulationStats>()
        .copied()
        .unwrap_or_default();
    let v = s.virtual_step;
    let mut out = json!({
        "tick": tick,
        "agents": store.len(),
        "by_tier": count(&names(&TIERS), &by_tier),
        "by_kind": count(&names(&KINDS), &by_kind),
        "spawned": by_tier[..3].iter().sum::<u64>(),
        "notable": notable,
        "travelling": travelling,
        "live_entities": world.resource::<LiveMembers>().map_or(0, LiveMembers::len),
        "routes_cached": store.routes().len(),
        "last_tick": {
            "promoted": s.promoted,
            "retiered": s.retiered,
            "demoted": s.demoted,
            "held_in_view": s.held_in_view,
            "deferred": s.deferred,
            "lost": s.lost,
            "virtual": {
                "stepped_near": v.stepped_near,
                "stepped_far": v.stepped_far,
                "live": v.live,
                "errands": v.errands,
                "arrivals": v.arrivals,
                "routed": v.routed,
                "routes_built": v.routes_built,
                "direct": v.direct,
                "waiting": v.waiting,
            },
        },
        "rules": rules_json(world),
        "sources": sources_json(world),
        "density": Value::Null,
    });
    // The field's totals around the sources, out to the Minimal tier's distance.
    if let (Ok(t), Some(tiers)) = (tables_of(world, id), world.resource::<PopulationTiers>()) {
        let sources: Vec<DensitySource> = world
            .resource::<PopulationSources>()
            .map(|s| s.0.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|s| DensitySource {
                pos: s.pos,
                radius_m: tiers.rules.distances.minimal_m,
            })
            .collect();
        let at = sources.first().map_or(WorldPos::ORIGIN, |s| s.pos);
        let inputs = density_inputs(world, at);
        let mut field = DensityField::new();
        field.update(&sources, &inputs, t.tables, t.map, t.capacity);
        let fs = field.stats();
        out["density"] = json!({
            "inputs": inputs_json(&inputs),
            "radius_m": tiers.rules.distances.minimal_m,
            "tiles": fs.tiles,
            "target_pedestrians": fs.pedestrians,
            "target_vehicles": fs.vehicles,
            "unknown_district_samples": fs.unknown_district_samples,
        });
    }
    Ok(out)
}

fn density(world: &World, id: &str, args: Args<'_>, tick: u64) -> Result<Value, ToolError> {
    let pos = position(args, "pos")?;
    let store = store_of(world, id)?;
    let t = tables_of(world, id)?;
    let grid = t.map.grid();
    let tile = SpawnTile::from_world(pos, grid);
    let inputs = density_inputs(world, pos);
    let target = tile_target(tile, &inputs, t.tables, t.map, t.capacity);
    let mut actual = [0u64; 3];
    for (_, kind, tier, p) in members(world, store, tick) {
        if SpawnTile::from_world(p, grid) != tile {
            continue;
        }
        match kind {
            AgentKind::Pedestrian => actual[0] += 1,
            AgentKind::Vehicle => actual[1] += 1,
            _ => {}
        }
        actual[2] += u64::from(tier != PopTier::Virtual);
    }
    let district = t.map.district_at(tile.center(grid));
    let rules = t.tables.rules(district);
    let cap = t.capacity.tile(tile);
    Ok(json!({
        "tile": { "x": tile.x, "z": tile.z },
        "cell": cell_name(tile.cell()),
        "centre": pos_json(tile.center(grid)),
        "tile_m": SpawnTile::size_m(grid),
        "district": {
            "id": district.0,
            "name": rules.map(|r| r.name.clone()),
            "profile": rules.map(|r| r.profile.clone()),
        },
        "capacity": { "sidewalk_m2": cap.sidewalk_m2, "lane_m": cap.lane_m },
        "inputs": inputs_json(&inputs),
        "target": { "pedestrians": target.pedestrians, "vehicles": target.vehicles },
        "actual": { "pedestrians": actual[0], "vehicles": actual[1], "live": actual[2] },
        "error": {
            "pedestrians": actual[0] as f32 - target.pedestrians,
            "vehicles": actual[1] as f32 - target.vehicles,
        },
        "tick": tick,
    }))
}

/// What a heatmap shows per spawn tile.
const LAYERS: [&str; 11] = [
    "target_pedestrians",
    "target_vehicles",
    "pedestrians",
    "vehicles",
    "agents",
    "live",
    "error_pedestrians",
    "error_vehicles",
    "district",
    "sidewalk_m2",
    "lane_m",
];

fn heatmap(
    world: &World,
    id: &str,
    args: Args<'_>,
    tick: u64,
) -> Result<(Value, Option<Image>), ToolError> {
    let layer = args.required_str("layer")?;
    if !LAYERS.contains(&layer) {
        return Err(ToolError::invalid(
            "/layer",
            format!("expected one of {}", LAYERS.join(", ")),
        ));
    }
    let store = store_of(world, id)?;
    let grid = *store.grid();
    let centre = match args.get("centre") {
        None | Some(Value::Null) => WorldPos::ORIGIN,
        Some(_) => position(args, "centre")?,
    };
    let radius = number_in(args, "radius_m", 512.0, 1.0..=4096.0)?;
    let corner = |d: f64| WorldPos(DVec3::new(centre.0.x + d, 0.0, centre.0.z + d));
    let lo = SpawnTile::from_world(corner(-radius), &grid);
    let hi = SpawnTile::from_world(corner(radius), &grid);
    let (width, height) = (hi.x - lo.x + 1, hi.z - lo.z + 1);
    if u64::from(width) * u64::from(height) > MAX_HEATMAP_TILES {
        return Err(ToolError::invalid(
            "/radius_m",
            format!(
                "{width} by {height} tiles is more than {MAX_HEATMAP_TILES}; give a smaller radius"
            ),
        ));
    }
    let index = |tile: SpawnTile| -> Option<usize> {
        (tile.x >= lo.x && tile.x <= hi.x && tile.z >= lo.z && tile.z <= hi.z)
            .then(|| ((tile.z - lo.z) * width + (tile.x - lo.x)) as usize)
    };
    let tiles = (width * height) as usize;
    let mut values = vec![0f64; tiles];
    let inputs = density_inputs(world, centre);

    let counts = |values: &mut [f64], sign: f64, keep: &dyn Fn(AgentKind, PopTier) -> bool| {
        for (_, kind, tier, p) in members(world, store, tick) {
            if keep(kind, tier)
                && let Some(i) = index(SpawnTile::from_world(p, &grid))
            {
                values[i] += sign;
            }
        }
    };
    let each_tile = |values: &mut [f64], f: &dyn Fn(SpawnTile) -> f64| {
        for z in lo.z..=hi.z {
            for x in lo.x..=hi.x {
                let tile = SpawnTile { z, x };
                if let Some(i) = index(tile) {
                    values[i] += f(tile);
                }
            }
        }
    };
    match layer {
        "pedestrians" => counts(&mut values, 1.0, &|k, _| k == AgentKind::Pedestrian),
        "vehicles" => counts(&mut values, 1.0, &|k, _| k == AgentKind::Vehicle),
        "agents" => counts(&mut values, 1.0, &|_, _| true),
        "live" => counts(&mut values, 1.0, &|_, t| t != PopTier::Virtual),
        _ => {
            let t = tables_of(world, id)?;
            let target = |tile: SpawnTile| tile_target(tile, &inputs, t.tables, t.map, t.capacity);
            match layer {
                "target_pedestrians" => {
                    each_tile(&mut values, &|tile| f64::from(target(tile).pedestrians));
                }
                "target_vehicles" => {
                    each_tile(&mut values, &|tile| f64::from(target(tile).vehicles));
                }
                "error_pedestrians" => {
                    counts(&mut values, 1.0, &|k, _| k == AgentKind::Pedestrian);
                    each_tile(&mut values, &|tile| -f64::from(target(tile).pedestrians));
                }
                "error_vehicles" => {
                    counts(&mut values, 1.0, &|k, _| k == AgentKind::Vehicle);
                    each_tile(&mut values, &|tile| -f64::from(target(tile).vehicles));
                }
                "district" => each_tile(&mut values, &|tile| {
                    f64::from(t.map.district_at(tile.center(&grid)).0)
                }),
                "sidewalk_m2" => {
                    each_tile(&mut values, &|tile| {
                        f64::from(t.capacity.tile(tile).sidewalk_m2)
                    });
                }
                _ => each_tile(&mut values, &|tile| f64::from(t.capacity.tile(tile).lane_m)),
            }
        }
    }
    // Three decimals are plenty for counts per tile, and keep the text short.
    for v in &mut values {
        *v = (*v * 1000.0).round() / 1000.0;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let sum: f64 = values.iter().sum();
    let size = SpawnTile::size_m(&grid);
    let first = lo.center(&grid).0;
    let origin = DVec3::new(first.x - size / 2.0, 0.0, first.z - size / 2.0);
    let image = if args.bool("png").unwrap_or(false) {
        Some(Image::png(grey_png(&values, width, height, min, max)))
    } else {
        None
    };
    let out = json!({
        "layer": layer,
        "tile_m": size,
        "origin": [origin.x, 0.0, origin.z],
        "first_tile": { "x": lo.x, "z": lo.z },
        "width": width,
        "height": height,
        "values": values,
        "min": min,
        "max": max,
        "sum": (sum * 1000.0).round() / 1000.0,
        "nonzero": values.iter().filter(|v| **v != 0.0).count(),
        "inputs": inputs_json(&inputs),
        "tick": tick,
        "png": image.is_some(),
    });
    Ok((out, image))
}

fn motion_json(motion: &VirtualMotion) -> Value {
    match *motion {
        VirtualMotion::Dwell { until_tick } => json!({ "dwell": { "until_tick": until_tick } }),
        VirtualMotion::Travel {
            from,
            to,
            depart_tick,
            arrive_tick,
            dwell_ticks,
            route,
        } => json!({ "travel": {
            "from": pos_json(from),
            "to": pos_json(to),
            "depart_tick": depart_tick,
            "arrive_tick": arrive_tick,
            "dwell_ticks": dwell_ticks,
            "route": route.map(|r| r.0),
        }}),
    }
}

fn agent(world: &World, id: &str, args: Args<'_>, tick: u64) -> Result<Value, ToolError> {
    let store = store_of(world, id)?;
    let agent_id = AgentId(args.required_u64("id")?);
    let agent = store.get(agent_id).ok_or_else(|| {
        ToolError::not_found(
            format!("agent {}", agent_id.0),
            "pop_agents lists the agents near a place; a killed member that was not notable leaves the store.",
        )
    })?;
    let at = match args.get("at_tick") {
        None | Some(Value::Null) => tick,
        Some(_) => args.required_u64("at_tick")?,
    };
    let entity = world
        .resource::<LiveMembers>()
        .and_then(|l| l.entity(agent_id));
    let pose = entity
        .and_then(|e| world.get::<MemberPose>(e))
        .map(|p| p.pos);
    let pos = pose
        .filter(|_| at == tick)
        .or_else(|| store.position_at(agent_id, at))
        .unwrap_or(agent.pos);
    let f = agent.flags;
    let trip = world
        .resource::<TrafficVehicles>()
        .and_then(|traffic| traffic.trip(agent_id))
        .map(|trip| {
            json!({
                "to": pos_json(trip.to),
                "stops": f.contains(VirtualFlags::STOPS),
                "junctions_left": trip.junctions_left,
                "stands": trip.stands,
                "at_kerb": trip.at_kerb,
            })
        });
    let district = world
        .resource::<DistrictMap>()
        .map(|m| m.district_at(pos).0);
    Ok(json!({
        "id": agent.id.0,
        "kind": format!("{:?}", agent.kind),
        "archetype": agent.archetype.0,
        "seed": agent.seed,
        "tier": format!("{:?}", agent.tier),
        "tier_since_tick": store.tier_since(agent_id),
        "flags": {
            "notable": f.contains(VirtualFlags::NOTABLE),
            "on_duty": f.contains(VirtualFlags::ON_DUTY),
            "in_incident": f.contains(VirtualFlags::IN_INCIDENT),
            "parked": f.contains(VirtualFlags::PARKED),
        },
        "pos": pos_json(pos),
        "at_tick": at,
        "record_pos": pos_json(agent.pos),
        "activity": (agent.activity != ActivityRef::NONE).then_some(agent.activity.0),
        "errands": agent.cursor,
        "motion": motion_json(&agent.motion),
        "trip": trip,
        "band": store.band(agent_id).map(|b| format!("{b:?}")),
        "entity": entity.map(|e| e.to_bits()),
        "district": district,
    }))
}

fn agents(world: &World, id: &str, args: Args<'_>, tick: u64) -> Result<Value, ToolError> {
    let store = store_of(world, id)?;
    let centre = match args.get("centre") {
        None | Some(Value::Null) => None,
        Some(_) => Some(position(args, "centre")?),
    };
    let radius = number_in(args, "radius_m", 200.0, 0.0..=1.0e6)?;
    let tier = optional_named(args, &TIERS, "tier")?;
    let kind = optional_named(args, &KINDS, "kind")?;
    let limit = int_in(args, "limit", 100, 1..=1000)? as usize;
    let mut listed = Vec::new();
    let mut total = 0u64;
    for (agent_id, k, t, pos) in members(world, store, tick) {
        if tier.is_some_and(|w| w != t) || kind.is_some_and(|w| w != k) {
            continue;
        }
        let distance = centre.map(|c| {
            let (dx, dz) = (pos.0.x - c.0.x, pos.0.z - c.0.z);
            (dx * dx + dz * dz).sqrt()
        });
        if distance.is_some_and(|d| d > radius) {
            continue;
        }
        total += 1;
        if listed.len() < limit {
            let mut row = json!({
                "id": agent_id.0,
                "kind": format!("{k:?}"),
                "tier": format!("{t:?}"),
                "pos": pos_json(pos),
            });
            if let Some(d) = distance {
                row["distance_m"] = json!(d);
            }
            listed.push(row);
        }
    }
    Ok(json!({
        "agents": listed,
        "total": total,
        "truncated": total > listed.len() as u64,
        "tick": tick,
    }))
}

// ---------------------------------------------------------------------------------------------
// Writes.

fn set_sources(world: &mut World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    store_of(world, id)?;
    let Some(Value::Array(items)) = args.get("sources") else {
        return Err(ToolError::invalid(
            "/sources",
            "expected an array of sources",
        ));
    };
    if items.len() > 64 {
        return Err(ToolError::invalid("/sources", "at most 64 sources"));
    }
    let mut sources = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let at = |key: &str| format!("/sources/{i}/{key}");
        let pos = WorldPos(vec3(item.get("pos"), &at("pos"))?);
        let view = match item.get("forward") {
            None | Some(Value::Null) => None,
            Some(forward) => {
                let f = vec3(Some(forward), &at("forward"))?;
                let length = (f.x * f.x + f.y * f.y + f.z * f.z).sqrt();
                if length <= 1e-9 {
                    return Err(ToolError::invalid(
                        at("forward"),
                        "expected a direction, not zero",
                    ));
                }
                let f = DVec3::new(f.x / length, f.y / length, f.z / length);
                let fov = match item.get("fov_deg").map(Value::as_f64) {
                    None => 90.0,
                    Some(Some(x)) if (1.0..=179.0).contains(&x) => x,
                    _ => return Err(ToolError::invalid(at("fov_deg"), "expected 1 to 179")),
                };
                let range = match item.get("range_m").map(Value::as_f64) {
                    None => 2000.0,
                    Some(Some(x)) if x.is_finite() && x > 0.0 => x,
                    _ => return Err(ToolError::invalid(at("range_m"), "expected more than 0")),
                };
                Some(ViewCone::from_fov(
                    Vec3::new(f.x as f32, f.y as f32, f.z as f32),
                    (fov as f32).to_radians(),
                    range,
                ))
            }
        };
        sources.push(TierSource {
            pos,
            view,
            velocity_mps: Vec3::ZERO,
        });
    }
    world.insert_resource(PopulationSources(sources));
    Ok(json!({ "sources": sources_json(world) }))
}

fn spawn(world: &mut World, id: &str, args: Args<'_>, tick: u64) -> Result<Value, ToolError> {
    let centre = position(args, "pos")?;
    let count = int_in(args, "count", 1, 1..=10_000)?;
    let radius = number_in(args, "radius_m", 0.0, 0.0..=2000.0)?;
    let kind = optional_named(args, &KINDS, "kind")?.unwrap_or(AgentKind::Pedestrian);
    let archetype = match args.get("archetype") {
        None | Some(Value::Null) => None,
        Some(v) => Some(ArchetypeId(
            v.as_u64()
                .and_then(|a| u32::try_from(a).ok())
                .ok_or_else(|| ToolError::invalid("/archetype", "expected a 32-bit id"))?,
        )),
    };
    let notable = args.bool("notable").unwrap_or(false);
    let dwell_s = number_in(args, "dwell_s", 0.0, 0.0..=f64::from(crate::MAX_DWELL_S))?;
    let tick_hz = world
        .resource::<VirtualSim>()
        .map_or(60, |s| s.config().tick_hz);
    let seed = world.resource::<PopSeed>().map_or(0, |s| s.0);
    let role = match kind {
        AgentKind::Vehicle => ArchetypeRole::Vehicle,
        AgentKind::Wildlife => ArchetypeRole::Wildlife,
        _ => ArchetypeRole::Pedestrian,
    };
    let store = store_of(world, id)?;
    let first = store.ids().map(|a| a.0).max().unwrap_or(0) + 1;
    let mut rng = Rng::stream(seed ^ first, StreamId::from_name("pop_spawn"));
    let mut made = Vec::with_capacity(count as usize);
    for n in 0..count {
        // Uniform over the disc: the square root of a uniform radius.
        let r = radius * rng.f64().sqrt();
        let a = rng.f64() * std::f64::consts::TAU;
        // `det::soft` in every mode, so a session spawns the same places on every platform
        // (POP-12).
        let pos = WorldPos(DVec3::new(
            centre.0.x + r * det::soft::cos64(a),
            centre.0.y,
            centre.0.z + r * det::soft::sin64(a),
        ));
        let pick = rng.f32();
        let archetype = archetype
            .or_else(|| {
                let map = world.resource::<DistrictMap>()?;
                let tables = world.resource::<PopulationTables>()?;
                tables.profile_of(map.district_at(pos))?.pick(role, pick)
            })
            .unwrap_or(ArchetypeId(0));
        let until = tick + (dwell_s * f64::from(tick_hz)).round() as u64;
        let mut agent = VirtualAgent::new(
            AgentId(first + n),
            kind,
            archetype,
            seed,
            pos,
            ActivityRef(0),
            until,
        );
        if notable {
            agent.flags = agent.flags.with(VirtualFlags::NOTABLE);
        }
        made.push(agent);
    }
    let store = world
        .resource_mut::<VirtualAgentStore>()
        .ok_or_else(|| not_set_up(id))?;
    for agent in made {
        store
            .insert(agent)
            .map_err(|err| ToolError::failed(err.to_string()))?;
    }
    Ok(json!({
        "first_id": first,
        "last_id": first + count - 1,
        "count": count,
        "agents": store.len(),
    }))
}

fn set_clock(world: &mut World, id: &str, args: Args<'_>) -> Result<Value, ToolError> {
    store_of(world, id)?;
    let mut pin = if args.bool("clear").unwrap_or(false) {
        ClockPin::default()
    } else {
        world.resource::<ClockPin>().copied().unwrap_or_default()
    };
    if args.get("hour").is_some() {
        pin.hour = Some(number_in(args, "hour", 0.0, 0.0..=24.0)? as f32 % 24.0);
    }
    if args.get("weekday").is_some() {
        pin.weekday = Some(int_in(args, "weekday", 0, 0..=6)? as u8);
    }
    if let Some(kind) = optional_named(args, &WeatherKind::ALL, "weather")? {
        pin.weather = Some(kind);
    }
    if args.get("scale").is_some() {
        pin.scale = Some(number_in(args, "scale", 1.0, 0.0..=4.0)? as f32);
    }
    world.insert_resource(pin);
    let inputs = density_inputs(world, WorldPos::ORIGIN);
    Ok(json!({
        "inputs": inputs_json(&inputs),
        "pinned": {
            "hour": pin.hour.is_some(),
            "weekday": pin.weekday.is_some(),
            "weather": pin.weather.is_some(),
            "scale": pin.scale.is_some(),
        },
    }))
}

// ---------------------------------------------------------------------------------------------
// A grey PNG, stored without compression: no image crate for a debug picture.

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// An 8-bit grey PNG of `values` (row-major, `width` by `height`), black at `min` and white at
/// `max`, each tile a square of pixels; row 0 is the map's least z (north).
fn grey_png(values: &[f64], width: u32, height: u32, min: f64, max: f64) -> Vec<u8> {
    let scale = (512 / width.max(height)).clamp(1, 8);
    let (w, h) = (width * scale, height * scale);
    let span = if max > min { max - min } else { 1.0 };
    let mut raw = Vec::with_capacity(((w + 1) * h) as usize);
    for y in 0..h {
        raw.push(0); // filter: none
        let row = (y / scale) * width;
        for x in 0..w {
            let v = values[(row + x / scale) as usize];
            raw.push((((v - min) / span) * 255.0).round().clamp(0.0, 255.0) as u8);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        zlib.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&w.to_be_bytes());
    header.extend_from_slice(&h.to_be_bytes());
    header.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    png
}

// ---------------------------------------------------------------------------------------------

impl AgentSurface for PopSurface {
    fn namespace(&self) -> &'static str {
        "pop"
    }

    fn summary(&self) -> &'static str {
        "A session's population: a generated city of districts and virtual agents, the density field's targets against what is there per spawn tile and as heatmaps, the store and its tiers, sources, spawns and a pinned density clock."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session_only = json!({
            "type": "object",
            "properties": { "session": session_arg() },
            "required": ["session"],
            "additionalProperties": false
        });
        let pos = || vec3_schema("A world position [x, y, z] in metres. North is -z, east is +x.");
        vec![
            ToolDesc::new(
                "pop_setup",
                "Give a session a population",
                "Generates a city in a session's world and puts population on it: a square of 128 m leaf cells centred on the origin, painted with districts in square rings (the first district in the middle), spawn capacity per district, a store of virtual agents spread over it that wander from errand to errand, and a system that runs population (the virtual simulation, then tiers) on every tick the session steps. With no tables it uses the engine's four test districts (core, mixed, residential, parkland); give `profiles` and `districts` to paint a game's own. Nothing comes alive until a source is placed (pop_set_sources). Call it once per session. Returns the bounds, the districts and the agents made.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"agents": {"type": "object", "properties": {"pedestrians": {"type": "integer"}, "vehicles": {"type": "integer"}}}, "bounds": {"type": "object", "properties": {"max": {"type": "array", "items": {"type": "number"}}, "min": {"type": "array", "items": {"type": "number"}}}}, "cells_per_side": {"type": "integer"}, "districts": {"type": "array", "items": {"type": "object", "properties": {"capacity": {"type": "object", "properties": {"lane_m": {"type": "number"}, "sidewalk_m2": {"type": "number"}}}, "id": {"type": "integer"}, "name": {"type": "string"}, "profile": {"type": "string"}, "ring": {"type": "integer"}}}}, "leaf_m": {"type": "number"}, "rules": {"type": "object", "properties": {"band": {"type": "number"}, "despawns_per_tick": {"type": "integer"}, "dwell_ticks": {"type": "integer"}, "min_spawn_m": {"type": "number"}, "spawns_per_tick": {"type": "integer"}, "tier_distances_m": {"type": "object", "properties": {"active": {"type": "number"}, "minimal": {"type": "number"}, "reduced": {"type": "number"}}}, "virtual": {"type": "object", "properties": {"far_hz": {"type": "number"}, "near_hz": {"type": "number"}, "near_radius_m": {"type": "number"}, "tick_hz": {"type": "integer"}}}}}, "seed": {"type": "integer"}, "session": {"type": "string"}, "tick": {"type": "integer"}, "tile_m": {"type": "number"}}, "required": ["agents", "bounds", "cells_per_side", "districts", "leaf_m", "rules", "seed", "session", "tick", "tile_m"]}))
            .example("The test city, 1 km square, 2,000 agents", json!({ "session": "s1" }))
            .example("A 2 km city of 10,000 agents, half of them driving", json!({ "session": "s1", "cells_per_side": 16, "agents": 10000, "vehicle_share": 0.5, "seed": 7 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "cells_per_side": { "type": "integer", "minimum": 1, "maximum": MAX_CITY_CELLS, "description": "Leaf cells along a side. Default 8 (1 km)." },
                    "agents": { "type": "integer", "minimum": 0, "maximum": MAX_SETUP_AGENTS, "description": "Virtual agents to make. Default 2,000." },
                    "vehicle_share": { "type": "number", "minimum": 0, "maximum": 1, "description": "The share of agents that drive, where the district's profile has vehicles. Default 0.25." },
                    "seed": { "type": "integer", "minimum": 0, "description": "The world seed: places, kinds and every agent's seed. Default 0." },
                    "profiles": { "type": "array", "items": { "type": "string" }, "description": "Population profiles, each as RON (PopulationProfile). Give with `districts`." },
                    "districts": { "type": "string", "description": "A district table as RON (DistrictTable). Its districts are painted in rings by ascending id." }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_stats",
                "Read population's numbers",
                "Returns the store's agents by tier and kind, how many are spawned (live), what the last tick did (promotions, tier changes, demotions, those held in view or deferred by the caps, and the virtual step's counts), the tier rules and virtual rates in use, the sources, and the density field's target totals out to the Minimal distance around them.",
                Permission::WorldRead,
            )
            .example("Population in s1", json!({ "session": "s1" }))
            .input(session_only),
            ToolDesc::new(
                "pop_density",
                "Read one spawn tile's density",
                "Returns the spawn tile (32 m on the default grid) at a position: its district and capacity, the density field's target pedestrians and vehicles there now, the members actually in it (virtual and live), and the error, actual minus target. The target is evaluated at the clock pinned with pop_set_clock, else the session's world clock and the weather at the position.",
                Permission::WorldRead,
            )
            .example("The tile at the origin", json!({ "session": "s1", "pos": [0, 0, 0] }))
            .input(json!({
                "type": "object",
                "properties": { "session": session_arg(), "pos": pos() },
                "required": ["session", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_heatmap",
                "Map a layer over spawn tiles",
                "Returns a grid of spawn tiles around a centre with one value per tile, row-major from the least x and z (row 0 is the north edge): target_pedestrians or target_vehicles (the density field's targets), pedestrians, vehicles, agents or live (members there now), error_pedestrians or error_vehicles (actual minus target), district (its id), sidewalk_m2 or lane_m (capacity). With png it also returns the map as a grey picture, black at the least value and white at the most. At most 16,384 tiles.",
                Permission::WorldRead,
            )
            .example("Pedestrian targets over the middle kilometre", json!({ "session": "s1", "layer": "target_pedestrians" }))
            .example("Where pedestrians are short, as a picture", json!({ "session": "s1", "layer": "error_pedestrians", "centre": [0, 0, 0], "radius_m": 1024, "png": true }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "layer": { "enum": LAYERS },
                    "centre": pos(),
                    "radius_m": { "type": "number", "minimum": 1, "maximum": 4096, "description": "Half the side of the square mapped. Default 512." },
                    "png": { "type": "boolean", "description": "Also return a grey PNG of the map. Default false." }
                },
                "required": ["session", "layer"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_agent",
                "Read one agent",
                "Returns a member by id: kind, archetype, seed, tier and the tick it last changed, flags, where it is (a live member's entity pose, else along its record's dwell or trip), its activity, errand count, motion, virtual band, entity and district; and for a car of the traffic that is driving somewhere its trip: the place, whether it stops there, the junctions left on the way planned so far (null while it waits for a plan), whether it stands there, and whether it has a place at the kerb (at_kerb: it pulls in, stands there or waits to pull out). With at_tick it gives where the record puts it at that tick.",
                Permission::WorldRead,
            )
            .example("Agent 1", json!({ "session": "s1", "id": 1 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "id": { "type": "integer", "minimum": 0 },
                    "at_tick": { "type": "integer", "minimum": 0, "description": "Default: now." }
                },
                "required": ["session", "id"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_agents",
                "List agents",
                "Lists members by ascending id with their kind, tier and place now, filtered by distance on the ground from a centre, tier and kind. Returns the total that match and whether the list was cut at the limit.",
                Permission::WorldRead,
            )
            .example("Live agents within 300 m of the origin", json!({ "session": "s1", "centre": [0, 0, 0], "radius_m": 300, "tier": "Minimal" }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "centre": pos(),
                    "radius_m": { "type": "number", "minimum": 0, "description": "With centre. Default 200." },
                    "tier": { "enum": names(&TIERS) },
                    "kind": { "enum": names(&KINDS) },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "description": "Default 100." }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_set_sources",
                "Place the sources",
                "Replaces the places population is measured from (players, cameras; a server's player clusters). From the next tick, virtual agents near a source and out of its view come alive at the tier their distance gives, and live ones far from every source go back to virtual, with the 20 % band and 2 s dwell. A source with forward has a view: agents in it are held one tier higher and never despawned. An empty list removes them all.",
                Permission::WorldWrite,
            )
            .example("A camera at the origin looking north", json!({ "session": "s1", "sources": [{ "pos": [0, 0, 0], "forward": [0, 0, -1], "fov_deg": 90 }] }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "sources": {
                        "type": "array",
                        "maxItems": 64,
                        "items": {
                            "type": "object",
                            "properties": {
                                "pos": pos(),
                                "forward": vec3_schema("The view direction. Default: no view."),
                                "fov_deg": { "type": "number", "minimum": 1, "maximum": 179, "description": "Horizontal field of view. Default 90." },
                                "range_m": { "type": "number", "exclusiveMinimum": 0, "description": "How far the view reaches. Default 2000." }
                            },
                            "required": ["pos"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["session", "sources"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_spawn",
                "Spawn virtual agents",
                "Adds virtual agents around a position, spread evenly over a disc, with ids after the highest in the store. Their archetype is the one given, else one the district's profile picks. They dwell for dwell_s, then the session's planner gives them errands; they come alive only through tiers, near a source and out of view. Returns the ids made.",
                Permission::WorldWrite,
            )
            .example("Fifty pedestrians in a 100 m disc", json!({ "session": "s1", "pos": [100, 0, 100], "count": 50, "radius_m": 100 }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "pos": pos(),
                    "count": { "type": "integer", "minimum": 1, "maximum": 10000, "description": "Default 1." },
                    "radius_m": { "type": "number", "minimum": 0, "maximum": 2000, "description": "Default 0: all at pos." },
                    "kind": { "enum": names(&KINDS) },
                    "archetype": { "type": "integer", "minimum": 0 },
                    "notable": { "type": "boolean", "description": "Kept when killed, and never dropped. Default false." },
                    "dwell_s": { "type": "number", "minimum": 0, "description": "Game seconds before the first errand. Default 0." }
                },
                "required": ["session", "pos"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "pop_set_clock",
                "Pin the density clock",
                "Test only: pins the hour, weekday, weather or scale the density reads (pop_density, pop_heatmap, pop_stats) are evaluated at, in place of the world clock and weather. Parts not given stay as they were; clear first unpins everything. It changes no agent.",
                Permission::WorldWrite,
            )
            .example("Rush hour on a rainy Monday", json!({ "session": "s1", "hour": 8, "weekday": 0, "weather": "Rain" }))
            .example("Back to the world clock", json!({ "session": "s1", "clear": true }))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "hour": { "type": "number", "minimum": 0, "maximum": 24 },
                    "weekday": { "type": "integer", "minimum": 0, "maximum": 6 },
                    "weather": { "enum": names(&WeatherKind::ALL) },
                    "scale": { "type": "number", "minimum": 0, "maximum": 4, "description": "Multiplies every target, as pop.density_scale does." },
                    "clear": { "type": "boolean", "description": "Unpin everything before the parts given. Default false." }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let id = args.required_str("session")?;
        let (value, image) = self.sessions.with_session(id, |session| {
            if tool == "pop_setup" {
                return setup(session, args).map(|v| (v, None));
            }
            let session_tick = session.tick();
            let world = world_of(session)?;
            let tick = now(world, session_tick);
            let value = match tool {
                "pop_stats" => stats(world, id, tick)?,
                "pop_density" => density(world, id, args, tick)?,
                "pop_heatmap" => return heatmap(world, id, args, tick),
                "pop_agent" => agent(world, id, args, tick)?,
                "pop_agents" => agents(world, id, args, tick)?,
                "pop_set_sources" => set_sources(world, id, args)?,
                "pop_spawn" => spawn(world, id, args, tick)?,
                "pop_set_clock" => set_clock(world, id, args)?,
                _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
            };
            Ok((value, None))
        })?;
        let mut out = ToolOutput::new(value);
        if let Some(image) = image {
            out = out.with_image(image);
        }
        Ok(out)
    }
}
