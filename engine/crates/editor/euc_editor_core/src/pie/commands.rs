//! The `pie.*` commands: Play, pause, resume, step, stop and status, as editor commands.
//!
//! The Play controls, the palette, shortcuts and agents (`editor_cmd_pie_start` and so on, on
//! the shell's `EditorSurface`) all run these. None of them changes a document, so none is an
//! undo step. Each reads the run's latest events first, so its result is current without a
//! frame loop. `pie.start` asks the host to save the open level first (`pie.autosave`), because
//! the game reads levels from disk.

use euc_agent_surface::Args;
use serde_json::{json, Value as Json};

use crate::command::{
    CommandCtx, CommandDispatcher, CommandInfo, CommandSpec, EditorCommand, Undo,
};
use crate::error::{CommandError, Disabled, EditorError};

use super::{PieDesc, PieMode, PieStartAt};

/// The host request `pie.start` makes: save the open level's changes.
pub const AUTOSAVE: &str = "pie.autosave";

/// Every `pie.*` command id, in the order [`register`] adds them.
pub const COMMANDS: [&str; 6] = [
    StartPlay::ID,
    PausePlay::ID,
    ResumePlay::ID,
    StepPlay::ID,
    StopPlay::ID,
    PlayStatus::ID,
];

/// Registers the `pie.*` commands.
pub fn register(dispatcher: &mut CommandDispatcher) -> Result<(), EditorError> {
    dispatcher.register::<StartPlay>()?;
    dispatcher.register::<PausePlay>()?;
    dispatcher.register::<ResumePlay>()?;
    dispatcher.register::<StepPlay>()?;
    dispatcher.register::<StopPlay>()?;
    dispatcher.register::<PlayStatus>()?;
    Ok(())
}

fn session_schema() -> Json {
    json!({"type": "integer", "minimum": 1, "description": "The session; the current one when left out."})
}

fn session_arg(args: &Json) -> Option<u64> {
    Args(args).u64("session_id")
}

fn fail(reason: String) -> CommandError {
    CommandError::new(reason)
}

/// Why a running-session command cannot run now.
fn running_check(ctx: &CommandCtx<'_>, what: &str) -> Result<(), Disabled> {
    match ctx.pie().control_blocked(what) {
        Some(why) => Err(Disabled::new(why)),
        None => Ok(()),
    }
}

/// `pie.start`: builds the game and plays it.
pub struct StartPlay {
    pub desc: PieDesc,
}

impl EditorCommand for StartPlay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        match self.desc.mode {
            Some(PieMode::SimulateOnly) => "Simulate".into(),
            _ => "Play".into(),
        }
    }
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        match ctx.pie().start_blocked() {
            Some(why) => Err(Disabled::new(why)),
            None => Ok(()),
        }
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        // The game reads the level from disk: save it first.
        ctx.request(AUTOSAVE, json!({}));
        let pie = ctx.pie_mut();
        pie.poll();
        let status = pie.start(self.desc.clone()).map_err(fail)?;
        ctx.set_result(serde_json::to_value(status).unwrap_or(Json::Null));
        Ok(Undo::NotUndoable)
    }
}

impl CommandSpec for StartPlay {
    const ID: &'static str = "pie.start";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Play",
            "Builds the project's game and plays it: standalone in its own window, or simulate_only with no window. Starts at the open level or the game's default, from the player start or the editor camera where the game supports it. Returns the session; read it with pie.status.",
        )
        .args(json!({
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["standalone", "simulate_only", "listen_server", "dedicated_server"], "description": "The editor.pie.default_mode setting when left out. The server modes arrive in phase 3."},
                "start_at": {"type": "string", "enum": ["player_start", "camera"], "description": "The editor.pie.start_at setting when left out."},
                "paused": {"type": "boolean", "description": "Start with the simulation paused, to step from the first tick."},
                "level": {"type": "string", "description": "A level folder relative to the project root; the level open in World when left out."},
                "args": {"type": "array", "items": {"type": "string"}, "description": "More arguments for the game's program, such as [\"--round\", \"3\"]."}
            },
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        let a = Args(args);
        let mode = a
            .str("mode")
            .map(|m| PieMode::parse(m).ok_or_else(|| fail(format!("there is no Play mode {m}"))))
            .transpose()?;
        let start_at = a
            .str("start_at")
            .map(|s| PieStartAt::parse(s).ok_or_else(|| fail(format!("there is no start {s}"))))
            .transpose()?;
        let extra = a
            .get("args")
            .and_then(Json::as_array)
            .map(|list| {
                list.iter()
                    .map(|v| v.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| fail("args must be strings".into()))
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            desc: PieDesc {
                mode,
                start_at,
                paused: a.bool("paused").unwrap_or(false),
                level: a.str("level").map(str::to_string),
                args: extra,
            },
        })
    }
}

/// `pie.pause`: pauses the game's simulation, or resumes it with `paused: false`.
pub struct PausePlay {
    pub session: Option<u64>,
    pub paused: bool,
}

impl EditorCommand for PausePlay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        if self.paused { "Pause" } else { "Resume" }.into()
    }
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        running_check(ctx, if self.paused { "pause" } else { "resume" })
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let pie = ctx.pie_mut();
        pie.poll();
        let status = pie.pause(self.session, self.paused).map_err(fail)?;
        ctx.set_result(serde_json::to_value(status).unwrap_or(Json::Null));
        Ok(Undo::NotUndoable)
    }
}

impl CommandSpec for PausePlay {
    const ID: &'static str = "pie.pause";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Pause Play",
            "Stops the running game's fixed ticks; it keeps drawing. With paused: false it resumes. Only for games that take pause from the studio (status says can_pause).",
        )
        .args(json!({
            "type": "object",
            "properties": {"session_id": session_schema(), "paused": {"type": "boolean", "description": "True to pause (the default), false to resume."}},
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            session: session_arg(args),
            paused: Args(args).bool("paused").unwrap_or(true),
        })
    }
}

/// `pie.resume`: runs the paused game's ticks again.
pub struct ResumePlay {
    pub session: Option<u64>,
}

impl EditorCommand for ResumePlay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Resume".into()
    }
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        PausePlay {
            session: self.session,
            paused: false,
        }
        .can_execute(ctx)
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        PausePlay {
            session: self.session,
            paused: false,
        }
        .execute(ctx)
    }
}

impl CommandSpec for ResumePlay {
    const ID: &'static str = "pie.resume";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Resume Play",
            "Runs the paused game's fixed ticks again.",
        )
        .args(json!({
            "type": "object",
            "properties": {"session_id": session_schema()},
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            session: session_arg(args),
        })
    }
}

/// `pie.step`: pauses, then runs exactly `ticks` fixed ticks.
pub struct StepPlay {
    pub session: Option<u64>,
    pub ticks: u32,
}

impl EditorCommand for StepPlay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        match self.ticks {
            1 => "Step one tick".into(),
            n => format!("Step {n} ticks"),
        }
    }
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        running_check(ctx, "step")
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let pie = ctx.pie_mut();
        pie.poll();
        let status = pie.step(self.session, self.ticks).map_err(fail)?;
        ctx.set_result(serde_json::to_value(status).unwrap_or(Json::Null));
        Ok(Undo::NotUndoable)
    }
}

impl CommandSpec for StepPlay {
    const ID: &'static str = "pie.step";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Step Play",
            "Pauses the running game, then runs exactly this many fixed ticks (one by default). The game reports the new tick; read it with pie.status. Only for games that take step from the studio (status says can_step).",
        )
        .args(json!({
            "type": "object",
            "properties": {"session_id": session_schema(), "ticks": {"type": "integer", "minimum": 1, "maximum": 100000, "description": "Fixed ticks to run; 1 when left out."}},
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            session: session_arg(args),
            ticks: Args(args).u64("ticks").unwrap_or(1).clamp(1, 100_000) as u32,
        })
    }
}

/// `pie.stop`: ends Play and comes back to the editor.
pub struct StopPlay {
    pub session: Option<u64>,
}

impl EditorCommand for StopPlay {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Stop".into()
    }
    fn can_execute(&self, ctx: &CommandCtx<'_>) -> Result<(), Disabled> {
        if ctx.pie().is_live() {
            Ok(())
        } else {
            Err(Disabled::new("Play is not running."))
        }
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let pie = ctx.pie_mut();
        pie.poll();
        let (status, notice) = pie.stop(self.session).map_err(fail)?;
        pie.notify(notice);
        ctx.set_result(serde_json::to_value(status).unwrap_or(Json::Null));
        Ok(Undo::NotUndoable)
    }
}

impl CommandSpec for StopPlay {
    const ID: &'static str = "pie.stop";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Stop Play",
            "Asks the game to exit and comes back to the editor; the studio ends it if it has not exited within a few seconds. Stops a build too. Nothing made during Play changes the level.",
        )
        .args(json!({
            "type": "object",
            "properties": {"session_id": session_schema()},
            "additionalProperties": false
        }))
        .undo(Undo::NotUndoable)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            session: session_arg(args),
        })
    }
}

/// `pie.status`: the current or last session.
pub struct PlayStatus {
    pub session: Option<u64>,
}

impl EditorCommand for PlayStatus {
    fn id(&self) -> &'static str {
        Self::ID
    }
    fn label(&self) -> String {
        "Play status".into()
    }
    fn execute(&self, ctx: &mut CommandCtx<'_>) -> Result<Undo, CommandError> {
        let pie = ctx.pie_mut();
        pie.poll();
        if let (Some(asked), Some(status)) = (self.session, pie.status()) {
            if asked != status.session_id {
                return Err(fail(format!(
                    "Session {asked} is not the current one; Play is on session {}.",
                    status.session_id
                )));
            }
        }
        let status = pie.status_json();
        ctx.set_result(status);
        Ok(Undo::ReadOnly)
    }
}

impl CommandSpec for PlayStatus {
    const ID: &'static str = "pie.status";
    fn info() -> CommandInfo {
        CommandInfo::new(
            Self::ID,
            "Play status",
            "The current or last Play session: its state (building, starting, running, paused, stopping, stopped, failed), tick, what the game honours, its own facts in detail, an error in words, and its newest log lines.",
        )
        .args(json!({
            "type": "object",
            "properties": {"session_id": session_schema()},
            "additionalProperties": false
        }))
        .undo(Undo::ReadOnly)
    }
    fn from_args(args: &Json) -> Result<Self, CommandError> {
        Ok(Self {
            session: session_arg(args),
        })
    }
}
