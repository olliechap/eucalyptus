//! The engine's module settings files, built in (MCP-19): the catalogue the `settings_*` tools
//! use when the project root has no `docs/game-engine/modules/`, as in a game's own repository.
//! The server is built from the engine commit the game pins, so these are that commit's
//! declarations. A test checks the list against every `.settings.ron` beside the specs.

use euc_reflect::settings::{Catalogue, ModuleSettings};

/// Every engine module's settings file, with its group folder.
pub const ENGINE_CATALOGUE: [(&str, &str); 51] = [
    (
        "ai-tooling",
        include_str!("../../../../../docs/game-engine/modules/ai-tooling/agent-orchestration.settings.ron"),
    ),
    (
        "ai-tooling",
        include_str!("../../../../../docs/game-engine/modules/ai-tooling/engine-mcp.settings.ron"),
    ),
    (
        "ai-tooling",
        include_str!("../../../../../docs/game-engine/modules/ai-tooling/verification.settings.ron"),
    ),
    (
        "assets",
        include_str!("../../../../../docs/game-engine/modules/assets/asset-database.settings.ron"),
    ),
    (
        "assets",
        include_str!("../../../../../docs/game-engine/modules/assets/asset-pipeline.settings.ron"),
    ),
    (
        "assets",
        include_str!("../../../../../docs/game-engine/modules/assets/io-streaming.settings.ron"),
    ),
    (
        "audio",
        include_str!("../../../../../docs/game-engine/modules/audio/audio-engine.settings.ron"),
    ),
    (
        "build-ops",
        include_str!("../../../../../docs/game-engine/modules/build-ops/build-system.settings.ron"),
    ),
    (
        "build-ops",
        include_str!("../../../../../docs/game-engine/modules/build-ops/packaging-deployment.settings.ron"),
    ),
    (
        "build-ops",
        include_str!("../../../../../docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/diagnostics.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/ecs.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/math.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/memory.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/platform.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/reflection.settings.ron"),
    ),
    (
        "core",
        include_str!("../../../../../docs/game-engine/modules/core/runtime-kernel.settings.ron"),
    ),
    (
        "game-ai",
        include_str!("../../../../../docs/game-engine/modules/game-ai/behavior.settings.ron"),
    ),
    (
        "game-ai",
        include_str!("../../../../../docs/game-engine/modules/game-ai/navigation.settings.ron"),
    ),
    (
        "game-ai",
        include_str!("../../../../../docs/game-engine/modules/game-ai/population.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/gameplay-framework.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/input.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/narrative-cinematics.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/player-settings.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/scripting.settings.ron"),
    ),
    (
        "gameplay",
        include_str!("../../../../../docs/game-engine/modules/gameplay/ui-runtime.settings.ron"),
    ),
    (
        "networking",
        include_str!("../../../../../docs/game-engine/modules/networking/anti-cheat.settings.ron"),
    ),
    (
        "networking",
        include_str!("../../../../../docs/game-engine/modules/networking/online-services.settings.ron"),
    ),
    (
        "networking",
        include_str!("../../../../../docs/game-engine/modules/networking/prediction-lag-compensation.settings.ron"),
    ),
    (
        "networking",
        include_str!("../../../../../docs/game-engine/modules/networking/replication.settings.ron"),
    ),
    (
        "networking",
        include_str!("../../../../../docs/game-engine/modules/networking/transport.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/character-rendering.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/environment.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/geometry.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/iso.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/lighting-gi.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/materials-shaders.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/post-upscaling.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/renderer.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/rhi.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/vfx.settings.ron"),
    ),
    (
        "rendering",
        include_str!("../../../../../docs/game-engine/modules/rendering/voxel.settings.ron"),
    ),
    (
        "simulation",
        include_str!("../../../../../docs/game-engine/modules/simulation/animation.settings.ron"),
    ),
    (
        "simulation",
        include_str!("../../../../../docs/game-engine/modules/simulation/destruction.settings.ron"),
    ),
    (
        "simulation",
        include_str!("../../../../../docs/game-engine/modules/simulation/physics.settings.ron"),
    ),
    (
        "simulation",
        include_str!("../../../../../docs/game-engine/modules/simulation/vehicles.settings.ron"),
    ),
    (
        "world",
        include_str!("../../../../../docs/game-engine/modules/world/procedural-generation.settings.ron"),
    ),
    (
        "world",
        include_str!("../../../../../docs/game-engine/modules/world/terrain-foliage.settings.ron"),
    ),
    (
        "world",
        include_str!("../../../../../docs/game-engine/modules/world/tilemap.settings.ron"),
    ),
    (
        "world",
        include_str!("../../../../../docs/game-engine/modules/world/time-weather.settings.ron"),
    ),
    (
        "world",
        include_str!("../../../../../docs/game-engine/modules/world/world-partition.settings.ron"),
    ),
];

/// The built-in catalogue ([`ENGINE_CATALOGUE`]). A file that does not read is left out; the
/// settings check keeps the files readable.
pub fn engine_catalogue() -> Catalogue {
    Catalogue::new(
        ENGINE_CATALOGUE
            .iter()
            .filter_map(|(group, text)| {
                let mut module = ModuleSettings::from_ron(text).ok()?;
                module.group = (*group).to_string();
                Some(module)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_catalogue_is_every_settings_file() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let on_disk = euc_reflect::settings::files::load_catalogue(&root).unwrap();
        let built_in = engine_catalogue();
        let names = |c: &Catalogue| {
            c.modules()
                .iter()
                .map(|m| (m.group.clone(), m.module.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&built_in), names(&on_disk.catalogue));
        assert_eq!(
            built_in.settings().count(),
            on_disk.catalogue.settings().count()
        );
    }
}
