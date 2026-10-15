//! Every module in the engine overview, with the downward edges named in the module specs.
//!
//! Progress on each node is what this tree has actually built. `phase1_plan` is the maturity
//! from the Phase 1 roadmap table, shown in the detail pane.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Foundation,
    Data,
    Services,
    World,
    Gameplay,
    Product,
    Tooling,
}

impl Layer {
    pub fn top_to_bottom() -> [Layer; 7] {
        [
            Layer::Tooling,
            Layer::Product,
            Layer::Gameplay,
            Layer::World,
            Layer::Services,
            Layer::Data,
            Layer::Foundation,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Layer::Foundation => "L0  Foundation",
            Layer::Data => "L1  Data",
            Layer::Services => "L2  Engine services",
            Layer::World => "L3  World and systems",
            Layer::Gameplay => "L4  Gameplay",
            Layer::Product => "L5  Product and services",
            Layer::Tooling => "L6  Tooling",
        }
    }

    pub fn rank(self) -> u8 {
        match self {
            Layer::Foundation => 0,
            Layer::Data => 1,
            Layer::Services => 2,
            Layer::World => 3,
            Layer::Gameplay => 4,
            Layer::Product => 5,
            Layer::Tooling => 6,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    NotStarted,
    Stub,
    V1,
}

impl Progress {
    pub fn label(self) -> &'static str {
        match self {
            Progress::NotStarted => "Not started",
            Progress::Stub => "Stub",
            Progress::V1 => "v1",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Module {
    pub id: &'static str,
    pub name: &'static str,
    pub crate_name: &'static str,
    pub summary: &'static str,
    pub layer: Layer,
    pub status: Progress,
    pub phase1_plan: Option<Progress>,
    pub depends_note: Option<&'static str>,
}

const MODULES: &[Module] = &[
    Module { id: "runtime-kernel", name: "Kernel", crate_name: "mer_kernel", summary: "Job system, frame and tick loop, plugins, time.", layer: Layer::Foundation, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "memory", name: "Memory", crate_name: "mer_memory", summary: "Allocators, arenas, pools, tagged budgets.", layer: Layer::Foundation, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "math", name: "Math", crate_name: "mer_math", summary: "Vectors, transforms, bounds, world positions, RNG streams.", layer: Layer::Foundation, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "ecs", name: "ECS", crate_name: "mer_ecs", summary: "Entities, components, resources, schedules.", layer: Layer::Foundation, status: Progress::Stub, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "platform", name: "Platform", crate_name: "mer_platform", summary: "Windows, raw input, files, dynamic libraries, timers.", layer: Layer::Foundation, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "reflection", name: "Reflection", crate_name: "mer_reflect", summary: "Runtime type info, serialisation, schemas, cvars.", layer: Layer::Foundation, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "diagnostics", name: "Diagnostics", crate_name: "mer_diagnostics", summary: "Logging, metrics, budget monitors, debug draw.", layer: Layer::Foundation, status: Progress::Stub, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "asset-pipeline", name: "Asset pipeline", crate_name: "mer_asset_pipeline", summary: "Import, cook, derived-data cache, hot reload.", layer: Layer::Data, status: Progress::Stub, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "io-streaming", name: "IO", crate_name: "mer_io", summary: "Async IO, packages, compression, residency.", layer: Layer::Data, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "asset-database", name: "Asset database", crate_name: "mer_asset_db", summary: "Asset identity, metadata, dependencies, provenance.", layer: Layer::Data, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "rhi", name: "RHI", crate_name: "mer_rhi", summary: "GPU abstraction. This tree clears a wgpu swapchain.", layer: Layer::Services, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "physics", name: "Physics", crate_name: "mer_physics", summary: "Rigid bodies, scene queries, determinism, rewind.", layer: Layer::Services, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "audio-engine", name: "Audio", crate_name: "mer_audio", summary: "Mixer, spatial audio, acoustics, adaptive music.", layer: Layer::Services, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "transport", name: "Transport", crate_name: "mer_net_transport", summary: "UDP and QUIC channels, encryption, bit packing.", layer: Layer::Services, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "input", name: "Input", crate_name: "mer_input", summary: "Action mapping, timestamped frames, replay.", layer: Layer::Services, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "world-partition", name: "World", crate_name: "mer_world", summary: "Cells, streaming sources, HLOD, origin shifting.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "terrain-foliage", name: "Terrain", crate_name: "mer_terrain", summary: "Heightfield terrain, layers, roads, scatter.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "procedural-generation", name: "Procgen", crate_name: "mer_procgen", summary: "Node-graph generators for terrain, cities, buildings.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "time-weather", name: "Weather", crate_name: "mer_environment_sim", summary: "World clock, weather fronts, wind, wetness.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "renderer", name: "Renderer", crate_name: "mer_renderer", summary: "Render graph, views, GPU scene, virtual texturing.", layer: Layer::World, status: Progress::Stub, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "geometry", name: "Geometry", crate_name: "mer_geometry", summary: "Virtualised geometry, GPU-driven culling, instancing.", layer: Layer::World, status: Progress::V1, phase1_plan: None, depends_note: None },
    Module { id: "materials-shaders", name: "Materials", crate_name: "mer_materials", summary: "Shader toolchain, material graphs, PSO caching.", layer: Layer::World, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "character-rendering", name: "Characters", crate_name: "mer_char_render", summary: "Skin, hair, eyes, crowds.", layer: Layer::World, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "lighting-gi", name: "Lighting", crate_name: "mer_lighting", summary: "Many lights, virtual shadow maps, real-time GI.", layer: Layer::World, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "environment", name: "Environment", crate_name: "mer_env_render", summary: "Sky, clouds, fog, water.", layer: Layer::World, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "post-upscaling", name: "Post", crate_name: "mer_post", summary: "TAA, upscalers, HDR, dynamic resolution.", layer: Layer::World, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "vfx", name: "VFX", crate_name: "mer_vfx", summary: "GPU particles, decals, impacts.", layer: Layer::World, status: Progress::Stub, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "vehicles", name: "Vehicles", crate_name: "mer_vehicles", summary: "Cars, bikes, boats, aircraft, damage.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "destruction", name: "Destruction", crate_name: "mer_destruction", summary: "Fracture, structural collapse, networked destruction.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "animation", name: "Animation", crate_name: "mer_animation", summary: "Animation graphs, motion matching, IK.", layer: Layer::World, status: Progress::V1, phase1_plan: None, depends_note: None },
    Module { id: "navigation", name: "Navigation", crate_name: "mer_nav", summary: "Navmesh, pathfinding, crowds, lane graphs.", layer: Layer::World, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "behavior", name: "Behavior", crate_name: "mer_behavior", summary: "NPC brains, perception, tactics.", layer: Layer::World, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "population", name: "Population", crate_name: "mer_population", summary: "Pedestrians, traffic, services, schedules.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "replication", name: "Replication", crate_name: "mer_replication", summary: "ECS replication, interest management, deltas.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "prediction-lag-compensation", name: "Netcode", crate_name: "mer_netcode", summary: "Prediction, reconciliation, interpolation, rewind.", layer: Layer::World, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "gameplay-framework", name: "Gameplay", crate_name: "mer_gameplay", summary: "Game modes, characters, abilities, inventory, saves.", layer: Layer::Gameplay, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "scripting", name: "Scripting", crate_name: "mer_script", summary: "Rust hot reload, WASM sandbox, visual scripting.", layer: Layer::Gameplay, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "ui-runtime", name: "UI runtime", crate_name: "mer_ui", summary: "In-game UI, HUD, localisation, accessibility.", layer: Layer::Gameplay, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "narrative-cinematics", name: "Narrative", crate_name: "mer_narrative", summary: "Missions, dialogue, sequencer.", layer: Layer::Gameplay, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "anti-cheat", name: "Anti-cheat", crate_name: "mer_anticheat", summary: "Server validation, detection, integrity.", layer: Layer::Gameplay, status: Progress::NotStarted, phase1_plan: None, depends_note: None },
    Module { id: "online-services", name: "Online", crate_name: "mer_online", summary: "Fleet, matchmaking, accounts, persistence.", layer: Layer::Product, status: Progress::NotStarted, phase1_plan: None, depends_note: Some("The spec names gameplay as a data contract only, with no crate edge, so that link is not drawn.") },
    Module { id: "build-system", name: "Build", crate_name: "mer_build", summary: "Workspace, CI, dependency policy.", layer: Layer::Product, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: Some("No runtime crate dependencies. The tools feature shells out to the asset pipeline and reads reflection schemas. It does not link tooling.") },
    Module { id: "packaging-deployment", name: "Package", crate_name: "mer_package", summary: "Platform packages, patching, mods, server images.", layer: Layer::Product, status: Progress::NotStarted, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "telemetry-liveops", name: "Telemetry", crate_name: "mer_telemetry", summary: "Crash reports, perf and gameplay telemetry, remote config.", layer: Layer::Product, status: Progress::Stub, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "editor-shell", name: "Editor", crate_name: "mer_editor", summary: "Studio window, docking, inspector, undo, the intent pane.", layer: Layer::Tooling, status: Progress::Stub, phase1_plan: Some(Progress::Stub), depends_note: Some("The shell may use any L0–L5 module as needed. Only the peers named in its dependency line are drawn.") },
    Module { id: "world-editor", name: "World editor", crate_name: "mer_editor_world", summary: "Viewports, gizmos, outliner, placement tools.", layer: Layer::Tooling, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "graph-tools", name: "Graphs", crate_name: "mer_editor_graph", summary: "Shared node-graph editor for graph assets.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: None, depends_note: None },
    Module { id: "collaboration", name: "Collab", crate_name: "mer_collab", summary: "Multi-user editing, version control, presence.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: Some(Progress::Stub), depends_note: None },
    Module { id: "agent-orchestration", name: "Agents", crate_name: "mer_agents", summary: "Task intake, planner, sandboxes, approval gates. This tree records them and does not call a model.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "engine-mcp", name: "Engine MCP", crate_name: "mer_engine_mcp", summary: "Machine interface to every module's agent surface.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: Some("Also reaches every runtime module through its registered agent surface. Those links are not drawn one by one.") },
    Module { id: "knowledge-index", name: "Knowledge", crate_name: "mer_knowledge", summary: "Spec and symbol index, context packs, freshness.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
    Module { id: "generative-content", name: "Generative", crate_name: "mer_genai", summary: "Generated meshes, textures, animation, and audio.", layer: Layer::Tooling, status: Progress::Stub, phase1_plan: None, depends_note: None },
    Module { id: "verification", name: "Verification", crate_name: "mer_verify", summary: "Gates for tests, goldens, determinism, and perf.", layer: Layer::Tooling, status: Progress::V1, phase1_plan: Some(Progress::V1), depends_note: None },
];

pub fn modules() -> &'static [Module] {
    MODULES
}

pub fn module(id: &str) -> Option<&'static Module> {
    MODULES.iter().find(|module| module.id == id)
}

const CORE: &[&str] = &[
    "runtime-kernel",
    "memory",
    "math",
    "ecs",
    "platform",
    "reflection",
    "diagnostics",
];

const ASSETS: &[&str] = &["asset-pipeline", "io-streaming", "asset-database"];

pub fn edges() -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();

    push(
        &mut out,
        "runtime-kernel",
        &["memory", "platform", "math", "reflection"],
    );
    push(&mut out, "platform", &["memory", "math"]);
    push(&mut out, "reflection", &["memory", "math"]);
    push(
        &mut out,
        "diagnostics",
        &["runtime-kernel", "memory", "math", "platform", "reflection"],
    );
    push(
        &mut out,
        "ecs",
        &["runtime-kernel", "memory", "reflection", "diagnostics"],
    );

    push(
        &mut out,
        "asset-database",
        &[
            "memory",
            "math",
            "reflection",
            "platform",
            "runtime-kernel",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "io-streaming",
        &[
            "memory",
            "platform",
            "runtime-kernel",
            "math",
            "reflection",
            "diagnostics",
            "asset-database",
        ],
    );
    push(
        &mut out,
        "asset-pipeline",
        &[
            "memory",
            "math",
            "reflection",
            "platform",
            "runtime-kernel",
            "diagnostics",
            "ecs",
            "asset-database",
            "io-streaming",
        ],
    );

    push(
        &mut out,
        "rhi",
        &[
            "runtime-kernel",
            "memory",
            "math",
            "platform",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "physics",
        &[
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "audio-engine",
        &concat(CORE, &concat(ASSETS, &["physics", "world-partition"])),
    );
    push(
        &mut out,
        "transport",
        &[
            "runtime-kernel",
            "memory",
            "math",
            "platform",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "input",
        &[
            "platform",
            "ecs",
            "runtime-kernel",
            "math",
            "reflection",
            "memory",
            "diagnostics",
            "asset-database",
        ],
    );

    push(&mut out, "world-partition", &concat(CORE, ASSETS));
    push(
        &mut out,
        "terrain-foliage",
        &concat(
            CORE,
            &concat(ASSETS, &["world-partition", "renderer", "physics"]),
        ),
    );
    push(
        &mut out,
        "procedural-generation",
        &concat(
            CORE,
            &concat(ASSETS, &["world-partition", "terrain-foliage"]),
        ),
    );
    push(
        &mut out,
        "time-weather",
        &concat(CORE, &["world-partition"]),
    );

    push(
        &mut out,
        "renderer",
        &[
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
            "platform",
            "asset-database",
            "io-streaming",
            "asset-pipeline",
            "rhi",
        ],
    );
    push(
        &mut out,
        "geometry",
        &[
            "renderer",
            "rhi",
            "asset-pipeline",
            "io-streaming",
            "asset-database",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "materials-shaders",
        &[
            "renderer",
            "rhi",
            "asset-pipeline",
            "asset-database",
            "io-streaming",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
            "platform",
        ],
    );
    push(
        &mut out,
        "character-rendering",
        &[
            "renderer",
            "geometry",
            "materials-shaders",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
            "asset-pipeline",
            "asset-database",
            "io-streaming",
        ],
    );
    push(
        &mut out,
        "lighting-gi",
        &concat(&["renderer", "geometry", "materials-shaders", "rhi"], CORE),
    );
    push(
        &mut out,
        "environment",
        &concat(
            &[
                "renderer",
                "lighting-gi",
                "materials-shaders",
                "time-weather",
            ],
            CORE,
        ),
    );
    push(
        &mut out,
        "post-upscaling",
        &concat(&["renderer", "rhi"], CORE),
    );
    push(
        &mut out,
        "vfx",
        &concat(
            &["renderer", "materials-shaders", "physics"],
            &concat(CORE, ASSETS),
        ),
    );

    push(
        &mut out,
        "vehicles",
        &[
            "physics",
            "environment",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "destruction",
        &concat(&["physics", "geometry"], &concat(ASSETS, CORE)),
    );
    push(
        &mut out,
        "animation",
        &[
            "physics",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
            "asset-pipeline",
            "asset-database",
            "io-streaming",
        ],
    );

    push(
        &mut out,
        "navigation",
        &[
            "physics",
            "world-partition",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "behavior",
        &[
            "navigation",
            "physics",
            "animation",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "population",
        &[
            "navigation",
            "behavior",
            "vehicles",
            "world-partition",
            "time-weather",
            "runtime-kernel",
            "memory",
            "math",
            "ecs",
            "reflection",
            "diagnostics",
        ],
    );

    push(
        &mut out,
        "replication",
        &[
            "transport",
            "ecs",
            "reflection",
            "world-partition",
            "runtime-kernel",
            "memory",
            "math",
            "diagnostics",
        ],
    );
    push(
        &mut out,
        "prediction-lag-compensation",
        &[
            "replication",
            "transport",
            "physics",
            "input",
            "ecs",
            "runtime-kernel",
            "math",
            "reflection",
            "diagnostics",
        ],
    );

    push(
        &mut out,
        "gameplay-framework",
        &[
            "ecs",
            "reflection",
            "math",
            "runtime-kernel",
            "diagnostics",
            "asset-database",
            "input",
            "physics",
            "animation",
            "vehicles",
            "destruction",
            "behavior",
            "world-partition",
            "time-weather",
            "replication",
            "prediction-lag-compensation",
            "audio-engine",
            "vfx",
        ],
    );
    push(
        &mut out,
        "scripting",
        &[
            "ecs",
            "reflection",
            "platform",
            "runtime-kernel",
            "memory",
            "diagnostics",
            "asset-database",
            "asset-pipeline",
            "gameplay-framework",
        ],
    );
    push(
        &mut out,
        "ui-runtime",
        &[
            "renderer",
            "rhi",
            "input",
            "ecs",
            "reflection",
            "platform",
            "math",
            "memory",
            "diagnostics",
            "asset-database",
            "asset-pipeline",
            "io-streaming",
        ],
    );
    push(
        &mut out,
        "narrative-cinematics",
        &[
            "gameplay-framework",
            "animation",
            "audio-engine",
            "ui-runtime",
            "behavior",
            "world-partition",
            "population",
            "time-weather",
        ],
    );
    push(
        &mut out,
        "anti-cheat",
        &[
            "replication",
            "prediction-lag-compensation",
            "gameplay-framework",
            "diagnostics",
            "physics",
            "destruction",
            "transport",
        ],
    );

    push(
        &mut out,
        "online-services",
        &["transport", "replication", "diagnostics", "anti-cheat"],
    );
    push(&mut out, "build-system", &["asset-pipeline", "reflection"]);
    push(
        &mut out,
        "packaging-deployment",
        &["build-system", "io-streaming", "asset-pipeline"],
    );
    push(
        &mut out,
        "telemetry-liveops",
        &["diagnostics", "transport", "online-services", "anti-cheat"],
    );

    push(
        &mut out,
        "editor-shell",
        &["engine-mcp", "agent-orchestration", "ui-runtime"],
    );
    push(
        &mut out,
        "world-editor",
        &[
            "editor-shell",
            "world-partition",
            "terrain-foliage",
            "procedural-generation",
            "time-weather",
            "renderer",
            "physics",
            "asset-database",
            "ecs",
            "reflection",
        ],
    );
    push(
        &mut out,
        "graph-tools",
        &[
            "editor-shell",
            "reflection",
            "materials-shaders",
            "animation",
            "vfx",
            "procedural-generation",
            "scripting",
            "narrative-cinematics",
            "audio-engine",
            "agent-orchestration",
        ],
    );
    push(
        &mut out,
        "collaboration",
        &[
            "editor-shell",
            "asset-database",
            "reflection",
            "graph-tools",
            "transport",
            "engine-mcp",
        ],
    );

    push(
        &mut out,
        "agent-orchestration",
        &[
            "engine-mcp",
            "knowledge-index",
            "verification",
            "collaboration",
            "build-system",
        ],
    );
    push(
        &mut out,
        "engine-mcp",
        &[
            "reflection",
            "runtime-kernel",
            "ecs",
            "diagnostics",
            "editor-shell",
        ],
    );
    push(
        &mut out,
        "knowledge-index",
        &["asset-database", "build-system", "engine-mcp", "reflection"],
    );
    push(
        &mut out,
        "generative-content",
        &[
            "asset-pipeline",
            "asset-database",
            "procedural-generation",
            "agent-orchestration",
            "engine-mcp",
        ],
    );
    push(
        &mut out,
        "verification",
        &[
            "engine-mcp",
            "diagnostics",
            "prediction-lag-compensation",
            "input",
        ],
    );

    out
}

fn push(out: &mut Vec<(&'static str, &'static str)>, from: &'static str, tos: &[&'static str]) {
    for to in tos {
        out.push((from, *to));
    }
}

fn concat(a: &[&'static str], b: &[&'static str]) -> Vec<&'static str> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    out.extend(a.iter().copied());
    out.extend(b.iter().copied());
    out
}

pub fn depends_on(id: &str) -> Vec<&'static Module> {
    let mut found: Vec<_> = edges()
        .into_iter()
        .filter(|(from, _)| *from == id)
        .filter_map(|(_, to)| module(to))
        .collect();
    found.sort_by_key(|module| module.name);
    found
}

pub fn depended_on_by(id: &str) -> Vec<&'static Module> {
    let mut found: Vec<_> = edges()
        .into_iter()
        .filter(|(_, to)| *to == id)
        .filter_map(|(from, _)| module(from))
        .collect();
    found.sort_by_key(|module| module.name);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRATES: &[&str] = &[
        "mer_kernel",
        "mer_memory",
        "mer_math",
        "mer_ecs",
        "mer_platform",
        "mer_reflect",
        "mer_diagnostics",
        "mer_asset_pipeline",
        "mer_io",
        "mer_asset_db",
        "mer_world",
        "mer_terrain",
        "mer_procgen",
        "mer_environment_sim",
        "mer_rhi",
        "mer_renderer",
        "mer_geometry",
        "mer_materials",
        "mer_char_render",
        "mer_lighting",
        "mer_env_render",
        "mer_post",
        "mer_vfx",
        "mer_physics",
        "mer_vehicles",
        "mer_destruction",
        "mer_animation",
        "mer_audio",
        "mer_nav",
        "mer_behavior",
        "mer_population",
        "mer_input",
        "mer_gameplay",
        "mer_script",
        "mer_ui",
        "mer_narrative",
        "mer_net_transport",
        "mer_replication",
        "mer_netcode",
        "mer_anticheat",
        "mer_online",
        "mer_editor",
        "mer_editor_world",
        "mer_editor_graph",
        "mer_collab",
        "mer_agents",
        "mer_engine_mcp",
        "mer_knowledge",
        "mer_genai",
        "mer_verify",
        "mer_build",
        "mer_package",
        "mer_telemetry",
    ];

    #[test]
    fn catalog_matches_the_engine_overview() {
        assert_eq!(modules().len(), 53);
        assert_eq!(CRATES.len(), 53);
        let mut names: Vec<_> = modules().iter().map(|module| module.crate_name).collect();
        names.sort_unstable();
        let mut expected = CRATES.to_vec();
        expected.sort_unstable();
        assert_eq!(names, expected);
        let mut ids: Vec<_> = modules().iter().map(|module| module.id).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before);
    }

    #[test]
    fn phase1_plan_matches_the_roadmap_table_and_status_is_what_exists() {
        let planned = modules()
            .iter()
            .filter(|module| module.phase1_plan.is_some())
            .count();
        assert_eq!(planned, 30);
        let kernel = module("runtime-kernel").unwrap();
        assert_eq!(kernel.status, Progress::V1);
        assert_eq!(kernel.phase1_plan, Some(Progress::V1));
        let physics = module("physics").unwrap();
        assert_eq!(physics.status, Progress::V1);
        assert_eq!(physics.phase1_plan, Some(Progress::Stub));
        assert_eq!(module("vehicles").unwrap().phase1_plan, None);
        assert_eq!(module("editor-shell").unwrap().status, Progress::Stub);
        assert_eq!(module("rhi").unwrap().status, Progress::V1);
        assert_eq!(module("agent-orchestration").unwrap().status, Progress::V1);
        assert_eq!(
            module("packaging-deployment").unwrap().status,
            Progress::NotStarted
        );
        let v1 = [
            "runtime-kernel",
            "memory",
            "math",
            "platform",
            "reflection",
            "rhi",
            "audio-engine",
            "input",
            "agent-orchestration",
            "engine-mcp",
            "knowledge-index",
            "verification",
            "build-system",
            "io-streaming",
            "asset-database",
            "physics",
            "animation",
            "gameplay-framework",
            "scripting",
            "ui-runtime",
            "materials-shaders",
            "post-upscaling",
            "geometry",
            "collaboration",
            "graph-tools",
        ];
        let stub = [
            "ecs",
            "diagnostics",
            "asset-pipeline",
            "renderer",
            "vfx",
            "character-rendering",
            "lighting-gi",
            "environment",
            "navigation",
            "behavior",
            "narrative-cinematics",
            "editor-shell",
            "world-editor",
            "generative-content",
            "telemetry-liveops",
        ];
        for module in modules() {
            if v1.contains(&module.id) {
                assert_eq!(module.status, Progress::V1, "{}", module.id);
            } else if stub.contains(&module.id) {
                assert_eq!(module.status, Progress::Stub, "{}", module.id);
            } else {
                assert_eq!(module.status, Progress::NotStarted, "{}", module.id);
            }
        }
    }

    #[test]
    fn edges_resolve_and_kernel_does_not_depend_on_diagnostics() {
        let ids: std::collections::BTreeSet<_> = modules().iter().map(|module| module.id).collect();
        let edges = edges();
        assert!(edges.len() > 100);
        for (from, to) in &edges {
            assert!(ids.contains(from), "{from}");
            assert!(ids.contains(to), "{to}");
            assert_ne!(from, to);
        }
        let kernel: Vec<_> = edges
            .iter()
            .filter(|(from, _)| *from == "runtime-kernel")
            .map(|(_, to)| *to)
            .collect();
        assert!(kernel.contains(&"memory"));
        assert!(kernel.contains(&"math"));
        assert!(kernel.contains(&"platform"));
        assert!(kernel.contains(&"reflection"));
        assert!(!kernel.contains(&"diagnostics"));
        assert!(depends_on("diagnostics")
            .iter()
            .any(|module| module.id == "runtime-kernel"));
        assert!(depended_on_by("math")
            .iter()
            .any(|module| module.id == "runtime-kernel"));
        assert!(depends_on("editor-shell")
            .iter()
            .any(|module| module.id == "agent-orchestration"));
    }
}
