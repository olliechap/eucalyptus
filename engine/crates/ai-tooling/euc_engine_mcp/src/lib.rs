//! The engine's MCP server: every agent surface, served to any harness over stdio.
//!
//! [`engine_registry`] collects the engine's surfaces for one project into a
//! [`euc_agent_surface::Registry`]. [`McpServer`] serves that registry over the Model
//! Context Protocol, which Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code and other
//! harnesses speak. The `eucalyptus-mcp` binary wires the two together; see
//! `docs/agents.md` for setup.
//!
//! | Namespace | Tools | Needs |
//! |---|---|---|
//! | `surface` | find tools: namespaces, describe, search | `catalogue.read` |
//! | `engine` | status, module list, one module's spec summary | `catalogue.read` |
//! | `asset` | list, inspect, preview (PNG image content) | `asset.read`, `capture` |
//! | `session` | open, step, run until a condition, snapshot, restore, close headless worlds, in this process or a child; read a session's call log | `session.manage`, `world.read` |
//! | `ecs` | spawn, set, despawn, query, schedule inside a session | `world.read`, `world.write` |
//! | `kernel` | a session's kernel: status, job stats, latency markers, plugins; pause, resume, step ticks or frames, tick rate, time scale | `world.read`, `session.manage` |
//! | `physics` | a session's physics: stats, a raycast, a dump of every body; spawn a test body | `world.read`, `world.write` |
//! | `vehicles` | a session's vehicles: list, spawn, hold an input, telemetry, capabilities, a predicted path, fidelity, damage, tune the description of a model; standard manoeuvres of a description in a world of their own; the module's invariants | `world.read`, `world.write` |
//! | `env` | a session's time and weather: set it up, read and set the clock, weather at a point and by region, fronts, overrides, wind and wetness samples, fast-forward to a game time | `world.read`, `world.write`, `session.manage` |
//! | `world` | a session's streamed world: generate one, place and drive streaming sources, pin regions, switch data layers, read cells, streaming stats, the state timeline and pop-ins, run until streaming settles | `world.read`, `world.write`, `session.manage` |
//! | `light` | a session's lights, a tier's shadow and GI settings, lighting pass timings on this machine's GPU | `world.read` |
//! | `mat` | the project's materials and instances, their parameters, graph compiles with errors by node and pin, permutation counts against the budgets; writes change instance files in `content/materials/` | `asset.read`, `asset.write` |
//! | `vfx` | effects and their emitters' bounds, effects admitted in a session against the heap and category budgets, debug-view captures of an effect on this machine's GPU | `asset.read`, `world.read`, `world.write`, `capture` |
//! | `post` | a profile's post stack; post's exposure, pass timings and a stage capture for a built-in scene on this machine's GPU | `world.read`, `capture` |
//! | `gameplay` | check movement params and scenario assets; run a movement scenario headless on the standard course | `asset.read`, `session.manage` |
//! | `narrative` | check missions; play one headless with a bot, read its journal, skip to a checkpoint; raise quest events by hand in debug builds; check races and challenges and run one headless with scripted racers | `asset.read`, `session.manage`, `world.read`, `world.write` |
//! | `audio` | a headless audio engine: load banks, post and stop events, parameters, buses and voices, stats, record the mix to WAV, golden compares | `world.read`, `world.write`, `capture`, `asset.read` |
//! | `script` | compile the project's visual-script graphs, list their errors by node and pin, hot-reload a graph into the server's script host | `asset.read`, `world.write` |
//! | `ui` | the engine's sample menu and HUD: dump the widget tree, focus, press menu keys through the player's input path, read text | `world.read`, `world.write` |
//! | `net` | the transport's conditioner profiles; with endpoints a host attaches, their connections, stats, channel layout and packet logs | `world.read`, `capture` |
//! | `netcode` | with clients, servers and endpoints a host attaches: clock sync, buffers, prediction and reconcile reports, resolved hits, the conditioner, `.mnetcap` captures. The server attaches none; hit-registration scenarios run on scenes of their own | `world.read`, `capture`, `net.simulate` |
//! | `resource` | list results too large to return inline and read them in pages by their `euc://` URIs | `catalogue.read` |
//! | `tasks` | list, get (with a task's review links), create, update the task board | `catalogue.read`, `task.write` |
//! | `settings` | list module settings, read a game's values and broken rules, change live ones | `catalogue.read`, `asset.write` |
//! | `games` | new-game questions, a dry-run plan, and making the game | `catalogue.read`, `asset.write` |
//! | `editor` | a person's open studio: `editor_status`, and while it serves, its commands, history, selection and staged review | `catalogue.read`, `editor.drive` |
//!
//! [`serve_registry`] adds the `editor` namespace, which reaches a running studio through the
//! files of [`studio`]'s mailbox in `.eucalyptus/studio/`. The server opens no port and calls
//! no model. Paths stay inside the project root.
//!
//! A server started for a task (`eucalyptus-mcp serve --task ID`) runs calls only under a
//! capability token: [`token`] issues one with a key made for the run, and the registry checks
//! its scopes, expiry and quotas on every call. A client may also send a token in
//! `initialize`'s `_meta` as `eucalyptus/token`.

#![forbid(unsafe_code)]

mod engine;
mod games;
mod http;
mod mcp;
mod net_session;
mod net_udp;
mod process;
pub mod profiles;
mod resources;
mod schema_catalogue;
mod sessions;
pub mod studio;
pub mod subscriptions;
mod sync_lane;
mod tasks;
mod terrain_capture;
pub mod token;
mod udp_session;
/// Tests only: `euc_verify_scenes`' key tap, which the shared UDP runtime records each session
/// key the OS gives into (MCP-23, #440 review F3; it moved with the runtime, PR 2 layering
/// addendum L7).
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub use euc_verify_scenes::udp::test_hooks;

use std::path::Path;

use euc_agent_surface::{AuditLog, Grants, Registry, RegistryError};

pub use engine::EngineSurface;
pub use euc_animation::AnimSurface;
pub use euc_asset_pipeline::AssetSurface;
pub use euc_audio::{AudioSurface, AUDIO_CAPTURE_DIR};
pub use euc_behavior::AiSurface;
pub use euc_char_render::CharSurface;
pub use euc_diagnostics::{CaptureSurface, MemorySurface, MAX_LEAK_SITES};
pub use euc_gameplay::{GameplaySurface, GAMEPLAY_CONTENT_DIR};
pub use euc_input::{InputSurface, SessionInput, SANDBOX_ACTIONS};
pub use euc_io::IoSurface;
pub use euc_kernel::KernelSurface;
pub use euc_lighting::LightSurface;
pub use euc_materials::MaterialSurface;
pub use euc_narrative::{NarrativeSurface, NARRATIVE_CONTENT_DIR};
pub use euc_nav_build::NavSurface;
pub use euc_netcode::NetcodeSurface;
pub use euc_package::{PackageSurface, PACKAGE_OUT_DIR};
pub use euc_physics::PhysicsSurface;
pub use euc_population::PopSurface;
pub use euc_post::PostSurface;
pub use euc_procgen_bake::ProcgenSurface;
pub use euc_renderer::RenderSurface;
pub use euc_replication::ReplSurface;
pub use euc_script::ScriptSurface;
pub use euc_settings::SettingsSurface;
pub use euc_terrain_cook::TerrainSurface;
pub use euc_tilemap::TilemapSurface;
pub use euc_transport::NetSurface;
pub use euc_ui::{UiSurface, UI_SCREENS};
pub use euc_vehicles::VehiclesSurface;
pub use euc_vfx::VfxSurface;
pub use euc_voxel_bake::VoxelSurface;
pub use euc_weather::EnvSurface;
pub use euc_world_cook::WorldSurface;
pub use games::{create_game, CreatedGame, GameTarget, GamesSurface, TASK_ORIGIN};
pub use http::{
    check_bind, http_bind, http_session_idle_s, HttpAuth, HttpServer, DEFAULT_SESSION_IDLE_S,
    HTTP_PATH, MAX_SESSIONS_PER_TOKEN,
};
pub use mcp::{McpServer, PROTOCOL_VERSIONS};
pub use net_session::{
    NetSimSurface, MAX_NET_CLIENTS, MAX_NET_SESSIONS, MAX_NET_STEP, NET_CALL_BUDGET_S,
};
pub use net_udp::EXIT_WALL;
pub use process::{
    replay_calls, replay_grants, replay_open, resident_mb, serve_session_child, ChildBudget,
    ProcessConfig, EXIT_MEMORY, MAX_CHILDREN, MAX_POOL_KEYS, MAX_UDP_SESSIONS,
};
pub use resources::{project_resources, ResourceSettings, ResourceSurface};
pub use schema_catalogue::SchemaSurface;
pub use sessions::{
    ComponentType, EcsSurface, Name, Objective, Pawn, RecordedCall, SessionSurface, SessionSystem,
    SessionTick, Sessions, SharedSessions, TickRate, Transform, Velocity, TICK_HZ,
};
pub use studio::{StudioHost, StudioLink, StudioSurface, StudioWatch};
pub use sync_lane::{CallResult, DrainReport, SyncHandle, SyncLane, SyncTicket};
pub use tasks::TaskSurface;
pub use terrain_capture::TerrainGpuCapture;
pub use token::{audit_settings, load_audit_settings, DevIssuer, TokenSettings};

/// The `asset_*` surface for the project at `root`, drawing mesh previews with the renderer's
/// CPU preview.
pub fn asset_surface(root: &Path) -> AssetSurface {
    AssetSurface::new(root)
        .with_mesh_preview(mesh_preview, "CPU preview: one point light, no materials")
}

fn mesh_preview(
    positions: &[[f32; 3]],
    indices: &[u32],
    yaw: f32,
    pitch: f32,
    size: u32,
) -> euc_asset_pipeline::PreviewFrame {
    use euc_renderer::{draw_mesh, fit_unit_box, MeshCamera, MeshLight};
    let frame = draw_mesh(
        &fit_unit_box(positions),
        indices,
        MeshCamera::orbit(yaw, pitch),
        MeshLight::in_front_of_unit_box(),
        size,
        size,
    );
    euc_asset_pipeline::PreviewFrame {
        width: frame.width,
        height: frame.height,
        rgba: frame.rgba,
    }
}

/// Every engine surface for the project at `root`. Calls are audited to
/// `<root>/.eucalyptus/audit.jsonl`, in segments sized by the project's `mcp.audit_*` values.
pub fn engine_registry(root: &Path, grants: Grants) -> Result<Registry, RegistryError> {
    let audit = AuditLog::for_project(root).with_settings(load_audit_settings(root));
    let registry = Registry::new(grants).with_audit(audit);
    with_resources(
        with_surfaces(registry, root, Sessions::sandbox(), None)?,
        root,
    )
}

/// [`engine_registry`] with process sessions: `session_open` with `mode: "process"` runs a
/// session in a child started from `processes.exe`.
pub fn process_registry(
    root: &Path,
    grants: Grants,
    processes: ProcessConfig,
) -> Result<Registry, RegistryError> {
    process_registry_at(root, grants, processes, std::time::Instant::now)
}

/// [`process_registry`] that reads the time for wall-time limits from `now`, so a test can move
/// it.
#[doc(hidden)]
pub fn process_registry_at(
    root: &Path,
    grants: Grants,
    processes: ProcessConfig,
    now: fn() -> std::time::Instant,
) -> Result<Registry, RegistryError> {
    let audit = AuditLog::for_project(root).with_settings(load_audit_settings(root));
    let registry = Registry::new(grants).with_audit(audit);
    with_resources(
        with_surfaces_at(registry, root, Sessions::sandbox(), Some(processes), now)?,
        root,
    )
}

/// `mcp.netsim_call_budget_s` from `config/engine-mcp.ron` under `root`, in whole seconds clamped
/// to its declared 0 to 600 s; `None` when the project does not set it, which leaves
/// [`NET_CALL_BUDGET_S`] (MCP-40).
fn net_call_budget_s(root: &Path) -> Option<f64> {
    let text = std::fs::read_to_string(root.join(studio::LinkSettings::CONFIG_PATH)).ok()?;
    let values = euc_reflect::settings::Values::from_ron(&text).ok()?;
    // An `Int` setting: whole seconds, as `ProcessConfig::load` reads its own.
    let seconds = values.get("mcp.netsim_call_budget_s")?.as_f64()?;
    seconds
        .is_finite()
        .then(|| seconds.clamp(0.0, 600.0).trunc())
}

/// Gives `registry` a store of its own under `root` for results too large to return inline,
/// and the `resource_*` tools over it.
fn with_resources(registry: Registry, root: &Path) -> Result<Registry, RegistryError> {
    let resources = project_resources(root);
    let mut registry = registry.with_resources(resources.clone());
    registry.register(ResourceSurface::new(resources))?;
    Ok(registry)
}

/// The project's `diag.capture_*` settings as saved under `root` (its `config/` values over the
/// defaults), for the capture tools (DIAG-14). With no catalogue, or none of the keys saved,
/// the defaults.
pub(crate) fn capture_settings(
    root: &Path,
    catalogue: Option<&euc_reflect::settings::Catalogue>,
) -> euc_diagnostics::CaptureSettings {
    let Some(catalogue) = catalogue else {
        return euc_diagnostics::CaptureSettings::default();
    };
    let dir = root.join(euc_reflect::settings::files::PROJECT_CONFIG_DIR);
    let (saved, _) = euc_reflect::settings::files::load_values(&dir, catalogue);
    euc_diagnostics::CaptureSettings::from_lookup(&|key| saved.get(key).cloned())
}

/// What a process session's child (`eucalyptus-session`) serves its host: every engine surface over
/// `sessions`, unaudited, since the host audits each call it forwards.
pub fn headless_registry(root: &Path, sessions: SharedSessions) -> Result<Registry, RegistryError> {
    with_surfaces(Registry::new(Grants::all()), root, sessions, None)
}

fn with_surfaces(
    registry: Registry,
    root: &Path,
    sessions: SharedSessions,
    processes: Option<ProcessConfig>,
) -> Result<Registry, RegistryError> {
    with_surfaces_at(registry, root, sessions, processes, std::time::Instant::now)
}

fn with_surfaces_at(
    registry: Registry,
    root: &Path,
    sessions: SharedSessions,
    processes: Option<ProcessConfig>,
    now: fn() -> std::time::Instant,
) -> Result<Registry, RegistryError> {
    if !sessions.has_catalogue() {
        // Session settings are checked against the project's catalogue (MCP-22). A root with no
        // module specs (a game's own repository) takes the engine's settings built into this
        // server, from the commit it was built at (MCP-20). Files that do not read are said
        // once, here, as the catalogue is set.
        let catalogue = if root
            .join(euc_reflect::settings::files::MODULES_DIR)
            .is_dir()
        {
            match euc_knowledge::settings::load_catalogue(root) {
                Ok(loaded) => {
                    for problem in &loaded.problems {
                        eprintln!(
                            "eucalyptus-mcp: settings: {}: {}",
                            problem.module, problem.message
                        );
                    }
                    loaded.catalogue
                }
                Err(err) => {
                    eprintln!("eucalyptus-mcp: settings: the module settings files: {err}");
                    euc_reflect::settings::Catalogue::new(Vec::new())
                }
            }
        } else {
            euc_settings::engine_catalogue::engine_catalogue()
        };
        sessions.set_catalogue(catalogue);
    }
    // Sessions in this process and in a child (which reads the same root) share the project's
    // budget for a live networked stepping call (MCP-40).
    if let Some(budget_s) = net_call_budget_s(root) {
        sessions.set_net_call_budget_s(budget_s);
    }
    let mut registry = registry.with_router(process::SessionRouter::new(
        sessions.clone(),
        processes,
        now,
    ));
    registry.register(EngineSurface::new(root))?;
    registry.register(asset_surface(root))?;
    registry.register(IoSurface::new(root).with_sessions(sessions.clone()))?;
    registry.register(PackageSurface::new(root))?;
    registry.register(SessionSurface(sessions.clone()))?;
    registry.register(EcsSurface(sessions.clone()))?;
    registry.register(KernelSurface::new(sessions.clone()))?;
    registry.register(MemorySurface)?;
    // Captures of this process, in `<root>/.eucalyptus/captures` unless `EUC_DIAG_CAPTURE_DIR`
    // names another folder (DIAG-11), bounded and kept by the project's `diag.capture_*`
    // settings (DIAG-14).
    let capture = capture_settings(root, sessions.settings_catalogue().as_deref());
    registry.register(
        CaptureSurface::new(euc_diagnostics::capture_root(&root.join(".eucalyptus")))
            .with_settings(capture),
    )?;
    registry.register(PhysicsSurface::new(sessions.clone()))?;
    registry.register(EnvSurface::new(sessions.clone()))?;
    registry.register(PopSurface::new(sessions.clone()))?;
    registry.register(WorldSurface::new(sessions.clone()))?;
    registry.register(
        TerrainSurface::new(sessions.clone()).with_capture(std::sync::Arc::new(TerrainGpuCapture)),
    )?;
    registry.register(NavSurface::new(root, sessions.clone()))?;
    registry.register(AiSurface::new(sessions.clone()))?;
    registry.register(InputSurface::new(sessions.clone()))?;
    registry.register(AnimSurface::new(sessions.clone()))?;
    registry.register(VehiclesSurface::new(sessions.clone()))?;
    // `light_bake` (LGT-35) bakes the project's cooked worlds through its cook cache.
    registry.register(
        LightSurface::new(sessions.clone()).with_baker(std::sync::Arc::new(
            euc_lighting_bake::ProjectBaker::new(root),
        )),
    )?;
    registry.register(RenderSurface::new(sessions.clone()))?;
    registry.register(CharSurface::new(sessions.clone()))?;
    registry.register(VfxSurface::new(root, sessions.clone()))?;
    registry.register(VoxelSurface::new(root))?;
    registry.register(TilemapSurface::new(root))?;
    registry.register(ProcgenSurface::new(
        root,
        std::sync::Arc::new(procgen_nodes()),
    ))?;
    // The shading models the client registers (`euc_client`), so graphs naming them compile.
    registry.register(MaterialSurface::new(root).with_shading_models(client_shading_models()))?;
    registry.register(GameplaySurface::new(root))?;
    // The challenge tools too (NARR-18): a project with no `.mchal` files sees them check none.
    registry.register(NarrativeSurface::new(root).with_challenge_tools())?;
    registry.register(AudioSurface::new(root))?;
    // `script_call` (SCRIPT-19) calls the engine's script API in a session, or the registry a
    // game's session holds as a part.
    registry.register(ScriptSurface::new(root).with_emit_tool().with_call_tool(
        sessions.clone(),
        std::sync::Arc::new(euc_script_engine_api::engine_registry()),
    ))?;
    // The engine's script API and type schemas (MCP-35).
    registry.register(SchemaSurface::engine())?;
    registry.register(UiSurface::new())?;
    registry.register(PostSurface)?;
    registry.register(NetSurface::new())?;
    registry.register(NetSimSurface(sessions.clone()))?;
    registry.register(
        NetcodeSurface::new()
            .with_hitreg(Box::new(euc_gameplay_net::hitreg::HitregScenarios::new())),
    )?;
    registry.register(ReplSurface::new())?;
    registry.register(TaskSurface::new(root))?;
    registry.register(SettingsSurface::new(root))?;
    registry.register(GamesSurface::new(root))?;
    Ok(registry)
}

/// Every shading model the client registers besides the standard one: the characters' and
/// `euc_materials`' leaves.
fn client_shading_models() -> std::collections::BTreeSet<euc_materials::ShadingModelId> {
    euc_char_render::shading_models()
        .iter()
        .map(|model| model.id)
        .chain([euc_materials::LEAF_MODEL_ID])
        .map(euc_materials::ShadingModelId)
        .collect()
}

/// Every node type a procgen tool may run: the built-in and the offline nodes (PROC-12).
fn procgen_nodes() -> euc_procgen::NodeRegistry {
    let mut nodes = euc_procgen::NodeRegistry::new();
    // Both sets are fixed and their names distinct (euc_procgen_bake's tests register them the
    // same way), so registering cannot fail.
    euc_procgen::nodes::register(&mut nodes).expect("the built-in procgen nodes register");
    euc_procgen_nodes_offline::register(&mut nodes).expect("the offline procgen nodes register");
    nodes
}

/// The catalogue of [`engine_registry`]'s tools as JSON ([`Registry::export_catalogue`]), with
/// the engine's version as its build.
pub fn export_catalogue(root: &Path) -> Result<serde_json::Value, RegistryError> {
    let registry = engine_registry(root, Grants::all())?;
    Ok(registry.export_catalogue(env!("CARGO_PKG_VERSION")))
}

/// What `eucalyptus-mcp` serves: every engine surface, and the `editor` and `collab` namespaces
/// that reach a person's running studio. The studio's own playground uses [`engine_registry`], so the studio
/// never calls itself through its mailbox.
pub fn serve_registry(root: &Path, grants: Grants) -> Result<Registry, RegistryError> {
    serve_registry_with(root, grants, ProcessConfig::for_server(root))
}

/// [`serve_registry`] with process sessions from `processes`, when there are any. Every
/// registry made from one config (or its clones) shares its [`ChildBudget`], so `serve --http`
/// passes the same one to each MCP session's registry (MCP-30).
pub fn serve_registry_with(
    root: &Path,
    grants: Grants,
    processes: Option<ProcessConfig>,
) -> Result<Registry, RegistryError> {
    let mut registry = match processes {
        Some(processes) => process_registry(root, grants.clone(), processes)?,
        None => engine_registry(root, grants.clone())?,
    };
    registry.register(StudioSurface::new(root, grants.clone()))?;
    registry.register(StudioSurface::collab(root, grants))?;
    registry.refresh();
    // The built-in tool profiles and the project's own (MCP-12); a client picks one.
    let (profiles, problems) = profiles::load_profiles(root);
    for problem in problems {
        eprintln!("eucalyptus-mcp: tool profiles: {problem}");
    }
    registry.with_profiles(profiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::settings::{SettingValue, Values};

    /// DIAG-14: the capture tools are registered with the project's saved `diag.capture_*`
    /// values, not the defaults: a project that keeps 2 captures keeps 2.
    /// MCP-12: every pattern of every built-in profile names a tool the server serves, so a
    /// renamed tool cannot leave a profile quietly empty. The studio's `editor_*` and `collab_*`
    /// tools come and go with a studio, so their patterns are not checked here.
    #[test]
    fn every_built_in_profile_names_served_tools() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let registry = serve_registry_with(&root, Grants::all(), None).unwrap();
        let names: Vec<&str> = registry.tools().iter().map(|t| t.name).collect();
        assert_eq!(registry.profiles().len(), 7);
        for profile in registry.profiles() {
            let unmatched: Vec<&str> = profile
                .unmatched(&names)
                .into_iter()
                .filter(|p| !p.starts_with("editor_") && !p.starts_with("collab_"))
                .collect();
            assert!(unmatched.is_empty(), "{}: {unmatched:?}", profile.id);
            let count = names.iter().filter(|n| profile.includes(n)).count();
            assert!(count >= 5, "{} holds {count} tools", profile.id);
        }
    }

    /// CHAR-44: the material tools compile a graph that names any model a game's client has: skin,
    /// eye, teeth, leaf and cloth.
    #[test]
    fn the_material_tools_know_the_client_s_shading_models() {
        let ids: Vec<u8> = client_shading_models().iter().map(|id| id.0).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_capture_tools_take_the_project_s_capture_settings() {
        let root = std::env::temp_dir().join(format!("euc-mcp-capture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let catalogue = euc_settings::engine_catalogue::engine_catalogue();
        let defaults = capture_settings(&root, Some(&catalogue));
        assert_eq!(defaults, euc_diagnostics::CaptureSettings::default());
        assert_eq!(defaults.keep, 20);
        let dir = root.join(euc_reflect::settings::files::PROJECT_CONFIG_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        let mut values = Values::new();
        values.set(euc_diagnostics::CAPTURE_KEEP_KEY, SettingValue::Int(2));
        values.set(euc_diagnostics::CAPTURE_MAX_MB_KEY, SettingValue::Int(8));
        std::fs::write(dir.join("diagnostics.ron"), values.to_ron("")).unwrap();
        let saved = capture_settings(&root, Some(&catalogue));
        assert_eq!(saved.keep, 2);
        assert_eq!(saved.max_bytes, 8 << 20);
        assert_eq!(
            capture_settings(&root, None),
            euc_diagnostics::CaptureSettings::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
