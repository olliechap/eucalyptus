//! The engine's MCP server: every agent surface, served to any harness over stdio.
//!
//! [`engine_registry`] collects the engine's surfaces for one project into a
//! [`Registry`](mer_agent_surface::Registry). [`McpServer`] serves that registry over the Model
//! Context Protocol, which Claude Code, Codex CLI, Gemini CLI, Cursor, VS Code and other
//! harnesses speak. The `eucalyptus-mcp` binary wires the two together; see
//! `docs/agents.md` for setup.
//!
//! | Namespace | Tools | Needs |
//! |---|---|---|
//! | `surface` | find tools: namespaces, describe, search | `catalogue.read` |
//! | `engine` | status, module list, one module's spec summary | `catalogue.read` |
//! | `asset` | list, inspect, preview (PNG image content) | `asset.read`, `capture` |
//! | `session` | open, step, snapshot, restore, close headless worlds | `session.manage` |
//! | `ecs` | spawn, set, despawn, query, schedule inside a session | `world.read`, `world.write` |
//! | `tasks` | list, get, create, update the task board | `catalogue.read`, `task.write` |
//! | `settings` | list module settings, read a game's values and broken rules, change live ones | `catalogue.read`, `asset.write` |
//! | `games` | new-game questions, a dry-run plan, and making the game | `catalogue.read`, `asset.write` |
//!
//! The server opens no port and calls no model. Paths stay inside the project root.

#![forbid(unsafe_code)]

mod assets;
mod engine;
mod games;
mod mcp;
mod sessions;
mod settings;
mod tasks;

use std::path::Path;

use mer_agent_surface::{AuditLog, Grants, Registry, RegistryError};

pub use assets::AssetSurface;
pub use engine::EngineSurface;
pub use games::{create_game, CreatedGame, GamesSurface, TASK_ORIGIN};
pub use mcp::{McpServer, PROTOCOL_VERSIONS};
pub use sessions::{
    ComponentType, EcsSurface, Name, SessionSurface, SessionSystem, Sessions, SharedSessions,
    Transform, Velocity, TICK_HZ,
};
pub use settings::SettingsSurface;
pub use tasks::TaskSurface;

/// Every engine surface for the project at `root`. Calls are audited to
/// `<root>/.eucalyptus/audit.jsonl`.
pub fn engine_registry(root: &Path, grants: Grants) -> Result<Registry, RegistryError> {
    let mut registry = Registry::new(grants).with_audit(AuditLog::for_project(root));
    let sessions = Sessions::sandbox();
    registry.register(EngineSurface::new(root))?;
    registry.register(AssetSurface::new(root))?;
    registry.register(SessionSurface(sessions.clone()))?;
    registry.register(EcsSurface(sessions))?;
    registry.register(TaskSurface::new(root))?;
    registry.register(SettingsSurface::new(root))?;
    registry.register(GamesSurface::new(root))?;
    Ok(registry)
}
