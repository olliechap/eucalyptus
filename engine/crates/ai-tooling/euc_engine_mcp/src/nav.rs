//! `nav_*`: a navmesh baked from a headless session's physics colliders, with path queries, a
//! dump of its tiles and a check of what it holds (NAV-03).
//!
//! `nav_bake` gathers the session's solid colliders through `PhysicsSource`, bakes them with the
//! project's `nav.*` settings and keeps the mesh in the session's world. Path queries go through
//! `PathRequests` with the settings' slice and time budgets, as a game's queries do.

use std::path::{Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Resource, World};
use euc_knowledge::settings::{config_dir, load_catalogue, load_values};
use euc_math::{Aabb, DVec3, Vec3, WorldPos};
use euc_nav::{
    AgentProfile, EdgeNeighbour, NavMesh, NavSettings, PathBudget, PathGoal, PathPoll, PathQuery,
    PathRequests, PathStatus, WaypointKind,
};
use euc_nav_build::{bake_level, BakeStats, NavBuildConfig, NavInput, PhysicsSource};
use euc_physics::PhysicsWorld;
use euc_reflect::settings::{Scope, Values};
use serde_json::{json, Value};

use crate::sessions::{lock, session_arg, SharedSessions};

/// The most update ticks `nav_find_path` runs before it gives up on a query.
const MAX_QUERY_TICKS: u32 = 256;

/// Bakes, queries and checks each session's navmesh.
pub struct NavSurface {
    sessions: SharedSessions,
    root: PathBuf,
}

impl NavSurface {
    pub fn new(root: &Path, sessions: SharedSessions) -> Self {
        Self {
            sessions,
            root: root.to_path_buf(),
        }
    }

    /// The project's `nav.*` settings, or the defaults when there is no settings catalogue.
    fn settings(&self) -> NavSettings {
        let Ok(loaded) = load_catalogue(&self.root) else {
            return NavSettings::default();
        };
        let mut values = Values::new();
        if let Some(dir) = config_dir(Scope::Project, None) {
            values.extend(load_values(&self.root.join(dir), &loaded.catalogue).0);
        }
        NavSettings::from_values(&values)
    }
}

/// A session's baked navmesh and what it was baked with.
struct SessionNav {
    mesh: NavMesh,
    origin: WorldPos,
    stats: BakeStats,
    settings: NavSettings,
}

impl Resource for SessionNav {}

fn vec3() -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 })
}

fn session_only() -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg() },
        "required": ["session"],
        "additionalProperties": false
    })
}

fn triple(args: Args<'_>, key: &str) -> Result<Option<DVec3>, ToolError> {
    let Some(value) = args.get(key) else {
        return Ok(None);
    };
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(value.as_array().into_iter().flatten()) {
        *slot = item
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| ToolError::invalid(format!("/{key}"), "expected finite numbers"))?;
    }
    Ok(Some(DVec3::new(out[0], out[1], out[2])))
}

fn required(args: Args<'_>, key: &str) -> Result<DVec3, ToolError> {
    triple(args, key)?.ok_or_else(|| ToolError::invalid(format!("/{key}"), "required"))
}

fn pos(p: WorldPos) -> Value {
    json!([p.0.x, p.0.y, p.0.z])
}

fn nav(world: &World) -> Result<&SessionNav, ToolError> {
    world.resource::<SessionNav>().ok_or_else(|| {
        ToolError::not_found(
            "navmesh",
            "This session has no navmesh yet; nav_bake bakes one from its colliders.",
        )
    })
}

fn waypoint_kind(kind: &WaypointKind) -> Value {
    match kind {
        WaypointKind::Start => json!("start"),
        WaypointKind::Corner => json!("corner"),
        WaypointKind::LinkStart { link, kind } => {
            json!({ "link_start": link.0, "kind": format!("{kind:?}") })
        }
        WaypointKind::LinkEnd { link, kind } => {
            json!({ "link_end": link.0, "kind": format!("{kind:?}") })
        }
        WaypointKind::Goal => json!("goal"),
    }
}

fn status_name(status: PathStatus) -> String {
    match status {
        PathStatus::Complete => "complete".into(),
        PathStatus::Partial => "partial".into(),
        PathStatus::Failed(why) => format!("failed: {why:?}"),
    }
}

fn bake(world: &mut World, settings: NavSettings, args: Args<'_>) -> Result<Value, ToolError> {
    let physics = world.resource::<PhysicsWorld>().ok_or_else(|| {
        ToolError::not_found(
            "physics world",
            "nav_bake bakes from the session's colliders; physics_spawn_test_body adds some.",
        )
    })?;
    let origin = WorldPos(triple(args, "origin")?.unwrap_or(DVec3::new(0.0, 0.0, 0.0)));
    let lo = required(args, "min")?;
    let hi = required(args, "max")?;
    if !(lo.x < hi.x && lo.y < hi.y && lo.z < hi.z) {
        return Err(ToolError::invalid(
            "/max",
            "expected max above min on every axis",
        ));
    }
    let to_f32 = |v: DVec3| Vec3::new(v.x as f32, v.y as f32, v.z as f32);
    let bounds = Aabb::from_min_max(to_f32(lo), to_f32(hi));
    let query = physics.query();
    let input = NavInput::gather(&[&PhysicsSource::new(&query, origin)], bounds);
    let triangles = input.geometry.triangles.len();
    let config = NavBuildConfig::from_settings(&settings);
    let baked = bake_level(&input, origin, &AgentProfile::default(), &config)
        .map_err(|err| ToolError::failed(err.to_string()))?;
    let stats = baked.stats;
    let mesh = baked
        .into_mesh()
        .map_err(|err| ToolError::failed(err.to_string()))?;
    let value = json!({
        "triangles": triangles,
        "tiles": stats.tiles,
        "polys": stats.polys,
        "verts": stats.verts,
        "detail_tris": stats.detail_tris,
        "regions": stats.regions,
        "dropped_contours": stats.dropped_contours,
        "auto_links": stats.auto_links,
        "tile_size_m": config.tile_size_m,
        "voxel_size_m": config.voxel_size_m,
        "partition": format!("{:?}", config.partition).to_lowercase(),
    });
    world.insert_resource(SessionNav {
        mesh,
        origin,
        stats,
        settings,
    });
    Ok(value)
}

fn find_path(nav: &SessionNav, args: Args<'_>) -> Result<Value, ToolError> {
    let from = WorldPos(required(args, "from")?);
    let to = WorldPos(required(args, "to")?);
    let layer = AgentProfile::default().layer;
    let budget = PathBudget::from_settings(&nav.settings, false);
    let mut requests = PathRequests::new();
    let ticket = requests.request(PathQuery::new(0, layer, from, PathGoal::Point(to)));
    let mut ticks = 0;
    let result = loop {
        if let PathPoll::Done(result) = requests.poll(ticket) {
            break result.clone();
        }
        if ticks == MAX_QUERY_TICKS {
            return Err(ToolError::failed(format!(
                "the query was still running after {MAX_QUERY_TICKS} ticks"
            )));
        }
        requests.update(&nav.mesh, &budget);
        ticks += 1;
    };
    let waypoints: Vec<Value> = result
        .corridor
        .as_ref()
        .map(|c| {
            c.waypoints()
                .iter()
                .map(|w| json!({ "pos": pos(w.pos), "kind": waypoint_kind(&w.kind) }))
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "status": status_name(result.status),
        "cost": result.cost,
        "expanded": result.expanded,
        "ticks": ticks,
        "slice_max_nodes": budget.slice_max_nodes,
        "polys": result.corridor.as_ref().map_or(0, |c| c.polys().len()),
        "waypoints": waypoints,
    }))
}

fn dump_tiles(nav: &SessionNav) -> Value {
    let tiles: Vec<Value> = nav
        .mesh
        .tiles()
        .map(|t| {
            let key = t.key();
            json!({
                "x": key.x,
                "z": key.z,
                "layer": key.layer.0,
                "origin": pos(t.origin()),
                "size_m": t.size_m(),
                "polys": t.poly_count(),
                "verts": t.verts().len(),
                "detail_tris": t.detail_tri_count(),
                "links": t.links().len(),
                "content_hash": format!("{:016x}", t.content_hash()),
            })
        })
        .collect();
    json!({
        "origin": pos(nav.origin),
        "version": nav.mesh.version(),
        "polys": nav.mesh.poly_count(),
        "components": nav.mesh.component_count(AgentProfile::default().layer),
        "bake": { "tiles": nav.stats.tiles, "regions": nav.stats.regions },
        "tiles": tiles,
    })
}

/// Every problem with the mesh: polygons that are not convex or not counter-clockwise in the
/// crate's `side` convention, internal neighbours that do not point back, and links whose ends
/// do not land on the mesh.
fn validate(nav: &SessionNav) -> Value {
    let mut problems = Vec::new();
    let side = |a: Vec3, b: Vec3, p: Vec3| (b.z - a.z) * (p.x - a.x) - (b.x - a.x) * (p.z - a.z);
    for tile in nav.mesh.tiles() {
        let key = tile.key();
        let at = |i: usize| json!({ "tile": [key.x, key.z], "poly": i });
        for (i, poly) in tile.polys().iter().enumerate() {
            let pts = tile.poly_points(poly);
            let n = pts.len();
            for e in 0..n {
                let (a, b) = (pts[e], pts[(e + 1) % n]);
                let wrong = pts
                    .iter()
                    .enumerate()
                    .filter(|&(k, _)| k != e && k != (e + 1) % n)
                    .any(|(_, &p)| side(a, b, p) < -1e-4);
                if wrong {
                    problems.push(json!({ "at": at(i), "problem": "not convex", "edge": e }));
                    break;
                }
            }
            for e in 0..n {
                if let EdgeNeighbour::Internal(q) = poly.neighbour(e) {
                    let Some(other) = tile.polys().get(usize::from(q)) else {
                        problems.push(
                            json!({ "at": at(i), "problem": "neighbour out of range", "edge": e }),
                        );
                        continue;
                    };
                    let back = (0..usize::from(other.vert_count)).any(|k| {
                        matches!(other.neighbour(k), EdgeNeighbour::Internal(r) if usize::from(r) == i)
                    });
                    if !back {
                        problems.push(json!({ "at": at(i), "problem": "neighbour does not point back", "edge": e, "neighbour": q }));
                    }
                }
            }
        }
    }
    let mut links = 0;
    for (id, link, connected) in nav.mesh.links() {
        links += 1;
        if !connected {
            problems.push(json!({ "link": id.0, "problem": "link ends are off the mesh", "start": pos(link.start), "end": pos(link.end) }));
        }
    }
    json!({
        "ok": problems.is_empty(),
        "tiles": nav.mesh.tiles().count(),
        "polys": nav.mesh.poly_count(),
        "links": links,
        "problems": problems,
    })
}

impl AgentSurface for NavSurface {
    fn namespace(&self) -> &'static str {
        "nav"
    }

    fn summary(&self) -> &'static str {
        "Each headless session's navmesh: bake it from the session's colliders, find paths, dump its tiles and validate it."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            ToolDesc::new(
                "nav_bake",
                "Bake the navmesh",
                "Bakes a navmesh for the default human agent from the session's solid physics colliders inside min..max (metres from `origin`, default the world origin), with the project's nav.* settings. Replaces the session's navmesh and returns the bake's counts.",
                Permission::WorldWrite,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "min": vec3(),
                    "max": vec3(),
                    "origin": vec3()
                },
                "required": ["session", "min", "max"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "nav_find_path",
                "Find a path",
                "Queues a path query on the session's navmesh and runs it under the nav.slice_max_nodes and nav.query_budget_ms budgets until it finishes. Returns its status, cost, A* expansions, ticks and the string-pulled waypoints.",
                Permission::WorldRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "from": vec3(),
                    "to": vec3()
                },
                "required": ["session", "from", "to"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "nav_dump_tiles",
                "Dump the navmesh tiles",
                "Every tile of the session's navmesh in key order: grid position, layer, origin, polygon, vertex, detail triangle and link counts and a content hash. Equal hashes mean identical tiles.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "nav_validate",
                "Validate the navmesh",
                "Checks the session's navmesh: every polygon convex, every internal neighbour pointing back, every off-mesh link landing on the mesh. `ok` is true when no problem is found.",
                Permission::WorldRead,
            )
            .input(session_only()),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let settings = self.settings();
        let mut sessions = lock(&self.sessions);
        let id = args.required_str("session")?;
        let session = sessions.session(id)?;
        let world = &mut session.world;
        let mut value = match tool {
            "nav_bake" => bake(world, settings, args)?,
            "nav_find_path" => find_path(nav(world)?, args)?,
            "nav_dump_tiles" => dump_tiles(nav(world)?),
            "nav_validate" => validate(nav(world)?),
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        value["session"] = json!(id);
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSurface, Sessions};
    use euc_agent_surface::{Grants, Registry};
    use euc_knowledge::settings::save_value;
    use euc_knowledge::MODULES_DIR;
    use euc_physics::PhysicsSurface;
    use euc_reflect::settings::SettingValue;

    /// A project holding navigation's settings catalogue, with `values` saved in its config.
    fn project(name: &str, values: &[(&str, SettingValue)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_nav_mcp_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let modules = root.join(MODULES_DIR).join("game-ai");
        std::fs::create_dir_all(&modules).unwrap();
        let spec = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../..")
            .join(MODULES_DIR)
            .join("game-ai/navigation.settings.ron");
        std::fs::copy(spec, modules.join("navigation.settings.ron")).unwrap();
        let catalogue = load_catalogue(&root).unwrap().catalogue;
        let config = root.join(config_dir(Scope::Project, None).unwrap());
        for (key, value) in values {
            save_value(&config, &catalogue, key, Some(value.clone())).unwrap();
        }
        root
    }

    fn registry(root: &Path) -> Registry {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry
            .register(PhysicsSurface::new(sessions.clone()))
            .unwrap();
        registry.register(NavSurface::new(root, sessions)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    /// A 40 by 20 m floor with a wall across its middle that leaves a gap at the north end.
    fn level(registry: &mut Registry) {
        for (size, at) in [
            ([20.0, 0.5, 10.0], [20.0, -0.5, 10.0]),
            ([0.5, 2.0, 7.0], [20.0, 2.0, 7.0]),
        ] {
            call(
                registry,
                "physics_spawn_test_body",
                json!({ "session": "s1", "shape": "box", "size": size, "at": at, "kind": "static" }),
            )
            .unwrap();
        }
        call(
            registry,
            "session_step",
            json!({ "session": "s1", "ticks": 1 }),
        )
        .unwrap();
    }

    #[test]
    fn bake_then_path_around_a_wall() {
        let root = project("path", &[]);
        let mut registry = registry(&root);
        call(&mut registry, "session_open", json!({})).unwrap();
        level(&mut registry);
        let err = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap_err();
        assert!(err.to_string().contains("nav_bake"), "{err}");

        let baked = call(
            &mut registry,
            "nav_bake",
            json!({ "session": "s1", "min": [-1.0, -2.0, -1.0], "max": [41.0, 6.0, 21.0] }),
        )
        .unwrap();
        assert_eq!(baked["triangles"], 24, "two boxes of twelve triangles");
        assert!(baked["polys"].as_u64().unwrap() > 0, "{baked}");
        assert_eq!(
            baked["partition"], "watershed",
            "bakes use the cook partition"
        );
        assert_eq!(baked["tile_size_m"], 32.0);

        let checked = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap();
        assert_eq!(checked["ok"], true, "{checked}");
        assert_eq!(checked["polys"], baked["polys"]);

        let tiles = call(&mut registry, "nav_dump_tiles", json!({ "session": "s1" })).unwrap();
        assert_eq!(
            tiles["tiles"].as_array().unwrap().len() as u64,
            baked["tiles"]
        );
        assert!(tiles["components"].as_u64().unwrap() >= 1, "{tiles}");

        let path = call(
            &mut registry,
            "nav_find_path",
            json!({ "session": "s1", "from": [5.0, 0.0, 5.0], "to": [35.0, 0.0, 5.0] }),
        )
        .unwrap();
        assert_eq!(path["status"], "complete", "{path}");
        assert_eq!(
            path["slice_max_nodes"],
            NavSettings::default().slice_max_nodes
        );
        let waypoints = path["waypoints"].as_array().unwrap();
        assert!(waypoints.len() >= 3, "the path turns at the wall: {path}");
        let north = waypoints
            .iter()
            .any(|w| w["pos"][2].as_f64().unwrap() > 13.5);
        assert!(
            north,
            "the path goes through the gap at the north end: {path}"
        );
        assert!(path["cost"].as_f64().unwrap() > 30.0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn project_settings_reach_the_bake_and_the_queries() {
        let root = project(
            "settings",
            &[
                ("nav.tile_size_m", SettingValue::Int(16)),
                ("nav.slice_max_nodes", SettingValue::Int(64)),
            ],
        );
        let mut registry = registry(&root);
        call(&mut registry, "session_open", json!({})).unwrap();
        level(&mut registry);
        let baked = call(
            &mut registry,
            "nav_bake",
            json!({ "session": "s1", "min": [-1.0, -2.0, -1.0], "max": [41.0, 6.0, 21.0] }),
        )
        .unwrap();
        assert_eq!(baked["tile_size_m"], 16.0);
        assert!(baked["tiles"].as_u64().unwrap() >= 6, "{baked}");
        let checked = call(&mut registry, "nav_validate", json!({ "session": "s1" })).unwrap();
        assert_eq!(checked["ok"], true, "tile borders stitch: {checked}");
        let path = call(
            &mut registry,
            "nav_find_path",
            json!({ "session": "s1", "from": [5.0, 0.0, 5.0], "to": [35.0, 0.0, 5.0] }),
        )
        .unwrap();
        assert_eq!(path["status"], "complete", "{path}");
        assert_eq!(path["slice_max_nodes"], 64);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bake_needs_physics_and_valid_bounds() {
        let mut registry = registry(Path::new("/nonexistent"));
        call(&mut registry, "session_open", json!({})).unwrap();
        let args = json!({ "session": "s1", "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] });
        let err = call(&mut registry, "nav_bake", args).unwrap_err();
        assert!(err.to_string().contains("physics_spawn_test_body"), "{err}");
        level(&mut registry);
        let err = call(
            &mut registry,
            "nav_bake",
            json!({ "session": "s1", "min": [5.0, 0.0, 0.0], "max": [1.0, 1.0, 1.0] }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("max above min"), "{err}");
    }
}
