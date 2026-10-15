//! Agent orchestration: the task board people and agents share, and the harnesses that run agents.
//!
//! Eucalyptus does not run models itself. An agent harness such as Claude Code runs the model
//! and drives the engine through the MCP server in `mer_engine_mcp`. This crate holds what both
//! sides share:
//!
//! - [`TaskStore`]: tasks on disk in `.eucalyptus/tasks/`. People file them in the studio,
//!   agents read and update them over MCP, and both see the same history.
//! - [`HARNESSES`]: how to connect Claude Code, Codex CLI, Gemini CLI, Cursor and VS Code.
//!
//! This crate does not open a socket and does not call a model.

#![forbid(unsafe_code)]

mod harness;
mod orchestrator;
mod tasks;

pub use harness::{
    find_program, task_prompt, ConfigFormat, Harness, HARNESSES, SERVER_ARGS, SERVER_NAME,
    SERVER_PROGRAM,
};
pub use orchestrator::*;
pub use tasks::{Task, TaskChange, TaskKind, TaskNote, TaskState, TaskStore};
