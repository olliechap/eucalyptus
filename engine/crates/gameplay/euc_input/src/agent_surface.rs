//! `input_*`: a session's actions, contexts and schema, input injected as frames, frame
//! recordings and their diffs, and the input debug overlay's page (INPUT-03).
//!
//! It lives here behind the `tools` feature (INPUT-14) and reaches sessions through the host's
//! [`SessionAccess`] (MCP-15); `euc_engine_mcp` registers it.
//!
//! A session's input lives in a [`SessionInput`] world resource. A game's plugin inserts its own
//! action map; a session without one gets the sandbox actions on first use. Injected frames go
//! through `euc_input`'s [`InjectedFrames`] source and always carry the `SYNTHESIZED` flag.

use std::sync::Arc;

use crate::{
    ActionMap, ActionValue, ActionValueKind, Binding, Control, InjectedFrames, InputAction,
    InputContext, InputError, InputFrame, InputFrameAssembler, InputFrameRecorder,
    InputFrameRecording, InputOverlay, PlayerSlot, Trigger,
};
use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Resource, World};
use euc_math::Vec2;
use euc_platform::{KeyCode, MouseButton, Side};
use serde_json::{json, Map, Value};

/// The sandbox's actions, for sessions no game gave a map.
pub const SANDBOX_ACTIONS: [InputAction; 6] = [
    InputAction::axis2d("sandbox.move"),
    InputAction::axis2d("sandbox.look"),
    InputAction::button("sandbox.jump"),
    InputAction::button("sandbox.fire"),
    InputAction::button("sandbox.interact"),
    InputAction::button("sandbox.pause").local(),
];
/// Bits per net axis in the sandbox schema.
const SANDBOX_AXIS_BITS: u8 = 8;
/// The most ticks one `input_inject` call queues.
const MAX_INJECT_TICKS: u64 = 3_600;
/// Finished recordings the server keeps; the oldest goes first.
const MAX_RECORDINGS: usize = 16;

/// A session's input: its action map, the frame layout, injected frames and the running
/// recording.
pub struct SessionInput {
    pub map: ActionMap,
    pub assembler: InputFrameAssembler,
    pub injected: InjectedFrames,
    recorder: InputFrameRecorder,
    recording_players: Vec<PlayerSlot>,
    /// The session's aim assist, when the game's plugin set one (INPUT-17). The headless
    /// session runs it each tick on every player's frame ([`Self::run_assist`]) and
    /// `input_aim_assist_trace` reads its trace. It is not the client's
    /// [`crate::InputRuntime::assist`], which runs on the frames a client assembles from devices.
    pub assist: Option<crate::AimAssistRunner>,
}

impl Resource for SessionInput {}

impl SessionInput {
    /// Input over `map`'s actions, with net axes of `axis_bits`.
    pub fn new(map: ActionMap, axis_bits: u8) -> Result<Self, InputError> {
        let assembler = InputFrameAssembler::from_map(&map, axis_bits)?;
        Ok(Self {
            map,
            assembler,
            injected: InjectedFrames::new(),
            recorder: InputFrameRecorder::new(),
            recording_players: Vec::new(),
            assist: None,
        })
    }

    /// Sets the frame limit of later recordings (`input.record.max_frames`, INPUT-18). A
    /// running recording is discarded.
    pub fn set_recording_limit(&mut self, max_frames: usize) {
        self.recorder = InputFrameRecorder::with_max_frames(max_frames);
        self.recording_players.clear();
    }

    /// The sandbox actions with a keyboard, mouse and pad context.
    pub fn sandbox() -> Self {
        let [mv, look, jump, fire, interact, pause] = SANDBOX_ACTIONS;
        let key = |k| Control::Key(k);
        let mut map = ActionMap::new(&SANDBOX_ACTIONS);
        map.push_context(
            InputContext::new("sandbox.play", 0)
                .bind(Binding::new(
                    mv.id,
                    Control::Composite2D {
                        up: Box::new(key(KeyCode::W)),
                        down: Box::new(key(KeyCode::S)),
                        left: Box::new(key(KeyCode::A)),
                        right: Box::new(key(KeyCode::D)),
                    },
                    Trigger::Down,
                ))
                .bind(Binding::new(
                    mv.id,
                    Control::PadStick(Side::Left),
                    Trigger::Down,
                ))
                .bind(Binding::new(look.id, Control::MouseDelta, Trigger::Down))
                .bind(Binding::new(
                    look.id,
                    Control::PadStick(Side::Right),
                    Trigger::Down,
                ))
                .bind(Binding::new(jump.id, key(KeyCode::Space), Trigger::Down))
                .bind(Binding::new(
                    fire.id,
                    Control::MouseButton(MouseButton::Left),
                    Trigger::Down,
                ))
                .bind(Binding::new(interact.id, key(KeyCode::E), Trigger::Pressed))
                .bind(Binding::new(
                    pause.id,
                    key(KeyCode::Escape),
                    Trigger::Pressed,
                )),
        );
        Self::new(map, SANDBOX_AXIS_BITS).expect("the sandbox schema fits the wire")
    }

    /// Runs [`Self::assist`], when set, on each player's frame for `tick` (the one injected
    /// for it, else the held one), a tick `dt` seconds long. The session calls it once a tick
    /// before its systems run. The delta goes into the trace only: the session's frames are left
    /// as injected, since nothing in a headless session turns a view.
    pub fn run_assist(&mut self, tick: u64, dt: f32) {
        if self.assist.is_none() {
            return;
        }
        let players: Vec<PlayerSlot> = self.injected.players().collect();
        for player in players {
            let mut frame = self.frame(player, tick);
            if let Some(assist) = self.assist.as_mut() {
                assist.apply(player, &mut frame, dt);
            }
        }
    }

    /// `player`'s frame for `tick`: the one injected for it, else the latest injected before
    /// it, else one at rest.
    fn frame(&self, player: PlayerSlot, tick: u64) -> InputFrame {
        match self.injected.latest(player, tick) {
            Some(frame) => {
                let mut frame = frame.clone();
                if frame.tick != tick {
                    frame.tick = tick;
                    frame.edges.clear();
                }
                frame
            }
            None => InputFrame::new(tick, self.assembler.schema().axes().len()),
        }
    }
}

/// The session's input, made from the sandbox on first use.
fn input(world: &mut World) -> &mut SessionInput {
    if world.resource::<SessionInput>().is_none() {
        world.insert_resource(SessionInput::sandbox());
    }
    world
        .resource_mut::<SessionInput>()
        .expect("inserted above")
}

fn player(args: Args<'_>) -> Result<PlayerSlot, ToolError> {
    let player = args.u64("player").unwrap_or(0);
    u8::try_from(player)
        .map(PlayerSlot)
        .map_err(|_| ToolError::invalid("/player", "expected a player slot from 0 to 255"))
}

fn kind_name(kind: ActionValueKind) -> &'static str {
    match kind {
        ActionValueKind::Button => "button",
        ActionValueKind::Axis1D => "axis1d",
        ActionValueKind::Axis2D => "axis2d",
    }
}

fn value_json(value: ActionValue) -> Value {
    match value {
        ActionValue::Button(down) => json!(down),
        ActionValue::Axis1D(v) => json!(v),
        ActionValue::Axis2D(v) => json!([v.x, v.y]),
    }
}

/// Reads `{name: value}`: a bool or number for a button, a number for a 1D axis, `[x, y]` for
/// a 2D axis.
fn parse_values(
    map: &ActionMap,
    values: &Map<String, Value>,
) -> Result<Vec<(crate::ActionId, ActionValue)>, ToolError> {
    let mut out = Vec::new();
    for (name, value) in values {
        let pointer = format!("/actions/{name}");
        let action = map.actions().find(|a| a.name == name).ok_or_else(|| {
            let names: Vec<&str> = map.actions().map(|a| a.name).collect();
            ToolError::invalid(
                pointer.clone(),
                format!("unknown action; actions: {}", names.join(", ")),
            )
        })?;
        if !action.net {
            return Err(ToolError::invalid(
                pointer,
                "a local action never goes into a frame",
            ));
        }
        let number = |v: &Value| v.as_f64().filter(|v| v.is_finite()).map(|v| v as f32);
        let parsed = match action.kind {
            ActionValueKind::Button => value
                .as_bool()
                .or_else(|| number(value).map(|v| v != 0.0))
                .map(ActionValue::Button),
            ActionValueKind::Axis1D => number(value).map(ActionValue::Axis1D),
            ActionValueKind::Axis2D => match value.as_array().map(Vec::as_slice) {
                Some([x, y]) => number(x)
                    .zip(number(y))
                    .map(|(x, y)| ActionValue::Axis2D(Vec2::new(x, y))),
                _ => None,
            },
        };
        let value = parsed.ok_or_else(|| {
            ToolError::invalid(
                pointer,
                match action.kind {
                    ActionValueKind::Button => "expected true, false or a number",
                    ActionValueKind::Axis1D => "expected a number",
                    ActionValueKind::Axis2D => "expected [x, y]",
                },
            )
        })?;
        out.push((action.id, value));
    }
    Ok(out)
}

/// FNV-1a over a recording's `.mrec` bytes.
fn bytes_hash(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// Recordings finished in any session, by id.
#[derive(Default)]
struct Recordings {
    kept: Vec<(String, InputFrameRecording)>,
    next: u32,
}

impl Recordings {
    fn get(&self, id: &str) -> Result<&InputFrameRecording, ToolError> {
        self.kept
            .iter()
            .find(|(rid, _)| rid == id)
            .map(|(_, r)| r)
            .ok_or_else(|| {
                let ids: Vec<&str> = self.kept.iter().map(|(id, _)| id.as_str()).collect();
                ToolError::not_found(
                    format!("recording {id}"),
                    format!("Recordings kept: {}.", ids.join(", ")),
                )
            })
    }
}

fn call_input(
    input: &mut SessionInput,
    recordings: &mut Recordings,
    tick: u64,
    tool: &str,
    args: Args<'_>,
) -> Result<Value, ToolError> {
    Ok(match tool {
        "input_list_actions" => {
            let actions: Vec<Value> = input
                .map
                .actions()
                .map(|a| {
                    json!({
                        "id": format!("{:08x}", a.id.0),
                        "name": a.name,
                        "kind": kind_name(a.kind),
                        "net": a.net,
                        "required": a.required,
                        "buffer_secs": a.buffer_secs,
                    })
                })
                .collect();
            json!({ "actions": actions })
        }
        "input_list_contexts" => {
            let player = player(args)?;
            let contexts = input.map.active_contexts(player);
            json!({
                "player": player.0,
                "stack": input.map.context_names(player),
                "contexts": serde_json::to_value(contexts)
                    .map_err(|e| ToolError::failed(e.to_string()))?,
            })
        }
        "input_schema" => {
            let schema = input.assembler.schema();
            json!({
                "hash": format!("{:016x}", schema.hash()),
                "buttons": schema.buttons(),
                "axes": schema.axes().iter().map(|a| json!({ "name": a.name, "bits": a.bits })).collect::<Vec<_>>(),
            })
        }
        "input_action_state" => {
            let player = player(args)?;
            let frame = input.frame(player, tick);
            let wanted: Option<Vec<&str>> = args
                .get("actions")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect());
            let mut actions = Map::new();
            for (name, value) in
                InputOverlay::new(&input.map, &input.assembler, player, &frame).actions
            {
                if wanted.as_ref().is_none_or(|w| w.contains(&name.as_str())) {
                    actions.insert(name, value_json(value));
                }
            }
            json!({
                "player": player.0,
                "tick": tick,
                "synthesized": frame.flags.contains(crate::InputFrameFlags::SYNTHESIZED),
                "actions": actions,
            })
        }
        "input_inject" => {
            let player = player(args)?;
            let values = args
                .get("actions")
                .and_then(Value::as_object)
                .ok_or_else(|| ToolError::invalid("/actions", "expected {name: value}"))?;
            let values = parse_values(&input.map, values)?;
            let ticks = args.u64("ticks").unwrap_or(1);
            if !(1..=MAX_INJECT_TICKS).contains(&ticks) {
                return Err(ToolError::invalid(
                    "/ticks",
                    format!("expected 1 to {MAX_INJECT_TICKS}"),
                ));
            }
            input.injected.discard_before(tick);
            let mut previous = tick
                .checked_sub(1)
                .map(|before| input.frame(player, before));
            let mut capped = false;
            for t in tick..tick + ticks {
                let frame = input
                    .assembler
                    .synthesize(previous.as_ref(), t, &values)
                    .map_err(|e| ToolError::invalid("/actions", e.to_string()))?;
                if input.recording_players.contains(&player)
                    && !input.recorder.record(player, &frame)
                {
                    capped = input.recorder.is_capped();
                }
                input.injected.push(player, frame.clone());
                previous = Some(frame);
            }
            let mut out = json!({
                "player": player.0,
                "applied_ticks": { "from": tick, "to": tick + ticks - 1 },
                "queued": input.injected.queued(player),
            });
            if capped {
                out["recording_capped"] = json!(format!(
                    "the recording reached its limit of {} frames and keeps no more; input_record_stop ends it",
                    input.recorder.max_frames()
                ));
            }
            out
        }
        "input_record_start" => {
            if input.recorder.is_recording() {
                return Err(ToolError::failed(
                    "a recording is already running; input_record_stop ends it".to_string(),
                ));
            }
            let players: Vec<PlayerSlot> = match args.get("players").and_then(Value::as_array) {
                Some(list) => list
                    .iter()
                    .map(|p| {
                        p.as_u64()
                            .and_then(|p| u8::try_from(p).ok())
                            .map(PlayerSlot)
                            .ok_or_else(|| ToolError::invalid("/players", "expected player slots"))
                    })
                    .collect::<Result<_, _>>()?,
                None => vec![PlayerSlot(0)],
            };
            let seed = args.u64("seed").unwrap_or(0);
            input
                .recorder
                .start(&players, input.assembler.schema(), seed, tick);
            input.recording_players = players;
            json!({ "start_tick": tick })
        }
        "input_record_stop" => {
            let capped = input.recorder.is_capped();
            let recording = input.recorder.stop().ok_or_else(|| {
                ToolError::failed(
                    "no recording is running; input_record_start starts one".to_string(),
                )
            })?;
            input.recording_players.clear();
            recordings.next += 1;
            let id = format!("r{}", recordings.next);
            let frames: usize = recording.players.values().map(Vec::len).sum();
            let bytes = recording
                .encode(input.assembler.schema())
                .map_err(|e| ToolError::failed(e.to_string()))?;
            if recordings.kept.len() == MAX_RECORDINGS {
                recordings.kept.remove(0);
            }
            recordings.kept.push((id.clone(), recording));
            json!({ "recording_id": id, "frames": frames, "bytes": bytes.len(), "hash": bytes_hash(&bytes), "capped": capped })
        }
        "input_aim_assist_trace" => {
            let player = player(args)?;
            let ticks = args.u64("ticks").unwrap_or(60);
            if !(1..=crate::AIM_ASSIST_TRACE_TICKS as u64).contains(&ticks) {
                return Err(ToolError::invalid(
                    "/ticks",
                    format!("expected 1 to {}", crate::AIM_ASSIST_TRACE_TICKS),
                ));
            }
            let rows: Vec<Value> = input
                .assist
                .as_ref()
                .map(|assist| assist.trace(player, ticks as usize))
                .unwrap_or_default()
                .iter()
                .map(|row| {
                    json!({
                        "tick": row.tick,
                        "source": match row.source {
                            crate::LookSource::Mouse => "mouse",
                            crate::LookSource::Stick => "stick",
                            crate::LookSource::Gyro => "gyro",
                        },
                        "moving": row.moving,
                        "target": row.step.target,
                        "slowdown": row.step.slowdown,
                        "rotation": { "yaw": row.step.rotation.yaw, "pitch": row.step.rotation.pitch },
                        "delta": { "yaw": row.step.delta.yaw, "pitch": row.step.delta.pitch },
                    })
                })
                .collect();
            json!({
                "player": player.0,
                "active": input.assist.is_some(),
                "rows": rows,
            })
        }
        "input_overlay" => {
            let player = player(args)?;
            let frame = input.frame(player, tick);
            json!({
                "lines": InputOverlay::new(&input.map, &input.assembler, player, &frame).lines(),
            })
        }
        _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
    })
}

/// Reads and drives a session's input.
pub struct InputSurface {
    sessions: Arc<dyn SessionAccess>,
    recordings: Recordings,
}

impl InputSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self {
            sessions,
            recordings: Recordings::default(),
        }
    }
}

impl AgentSurface for InputSurface {
    fn namespace(&self) -> &'static str {
        "input"
    }

    fn summary(&self) -> &'static str {
        "A session's input actions, contexts and frame schema, action values injected as synthesized frames, frame recordings and their diffs, and the input debug overlay."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let session_only = json!({
            "type": "object",
            "properties": { "session": session_arg() },
            "required": ["session"],
            "additionalProperties": false
        });
        let with_player = json!({
            "type": "object",
            "properties": { "session": session_arg(), "player": { "type": "integer", "minimum": 0, "maximum": 255 } },
            "required": ["session"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "input_list_actions",
                "List input actions",
                "The session's input actions: id, name, kind, whether it goes into a network frame, required, and buffer window. A session no game gave a map uses the sandbox actions.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"actions": {"type": "array", "items": {"type": "object", "properties": {"buffer_secs": {"type": "number"}, "id": {"type": "string"}, "kind": {"type": "string"}, "name": {"type": "string"}, "net": {"type": "boolean"}, "required": {"type": "boolean"}}}}, "session": {"type": "string"}}, "required": ["actions", "session"]}))
            .example("The actions", serde_json::json!({"session": "s1"}))
            .input(session_only.clone()),
            ToolDesc::new(
                "input_list_contexts",
                "List input contexts",
                "A player's active context stack, highest priority first, with each context's bindings.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"contexts": {"type": "array", "items": {"type": "object", "properties": {"bindings": {"type": "array", "items": {"type": "object"}}, "consume": {"type": "string"}, "name": {"type": "string"}, "priority": {"type": "integer"}}}}, "player": {"type": "integer"}, "session": {"type": "string"}, "stack": {"type": "array", "items": {"type": "string"}}}, "required": ["contexts", "player", "session", "stack"]}))
            .example("The input contexts", serde_json::json!({"session": "s1"}))
            .input(with_player.clone()),
            ToolDesc::new(
                "input_schema",
                "Input frame schema",
                "The net buttons and axes every input frame follows, and the schema hash netcode and recordings check.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"axes": {"type": "array", "items": {"type": "object", "properties": {"bits": {"type": "integer"}, "name": {"type": "string"}}}}, "buttons": {"type": "array", "items": {"type": "string"}}, "hash": {"type": "string"}, "session": {"type": "string"}}, "required": ["axes", "buttons", "hash", "session"]}))
            .example("The input schema", serde_json::json!({"session": "s1"}))
            .input(session_only.clone()),
            ToolDesc::new(
                "input_action_state",
                "Read action values",
                "A player's action values at the session's current tick, from the frame injected for it, and whether that frame is synthesized. `actions` limits the names.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"actions": {"type": "object", "properties": {"sandbox.fire": {"type": "boolean"}, "sandbox.interact": {"type": "boolean"}, "sandbox.jump": {"type": "boolean"}, "sandbox.look": {"type": "array", "items": {"type": "number"}}, "sandbox.move": {"type": "array", "items": {"type": "number"}}, "sandbox.pause": {"type": "boolean"}}}, "player": {"type": "integer"}, "session": {"type": "string"}, "synthesized": {"type": "boolean"}, "tick": {"type": "integer"}}, "required": ["actions", "player", "session", "synthesized", "tick"]}))
            .example("Every action's value", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "player": { "type": "integer", "minimum": 0, "maximum": 255 },
                    "actions": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "input_inject",
                "Inject input",
                "Queues frames holding these action values for a player from the session's current tick for `ticks` ticks, in place of devices. Every injected frame carries the SYNTHESIZED flag. Actions not named are at rest; at most three buttons may change in one tick.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"applied_ticks": {"type": "object", "properties": {"from": {"type": "integer"}, "to": {"type": "integer"}}}, "player": {"type": "integer"}, "queued": {"type": "integer"}, "session": {"type": "string"}}, "required": ["applied_ticks", "player", "queued", "session"]}))
            .example("Jump and move right", serde_json::json!({"session": "s1", "actions": {"sandbox.jump": true, "sandbox.move": [1.0, 0.0]}}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "player": { "type": "integer", "minimum": 0, "maximum": 255 },
                    "actions": { "type": "object", "description": "{name: value}: true or false for a button, a number for a 1D axis, [x, y] for a 2D axis." },
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MAX_INJECT_TICKS }
                },
                "required": ["session", "actions"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "input_record_start",
                "Start an input recording",
                "Starts recording the frames of these players (player 0 by default) from the current tick.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"session": {"type": "string"}, "start_tick": {"type": "integer"}}, "required": ["session", "start_tick"]}))
            .example("Start recording", serde_json::json!({"session": "s1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "players": { "type": "array", "items": { "type": "integer", "minimum": 0, "maximum": 255 } },
                    "seed": { "type": "integer", "minimum": 0 }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "input_record_stop",
                "Stop an input recording",
                "Stops the recording and keeps it in the session: its id, frame count, and the size and hash of its .mrec encoding.",
                Permission::WorldWrite,
            )
            .example("Stop recording", serde_json::json!({"session": "s1"}))
            .input(session_only.clone()),
            ToolDesc::new(
                "input_diff_recordings",
                "Diff input recordings",
                "Where two recordings from input_record_stop first differ, in any sessions: player, tick and field, or `same`.",
                Permission::WorldRead,
            )
            .example("Two runs of the same input", serde_json::json!({"a": "r1", "b": "r2"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "a": { "type": "string" },
                    "b": { "type": "string" }
                },
                "required": ["a", "b"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "input_aim_assist_trace",
                "Trace aim assist",
                "A player's last ticks of aim assist in this headless session, oldest first: the look source, whether they moved (their look, or the move and look axes the game named), the held target's net id, the slowdown on their own look, the rotation that follows the target and the delta (radians). The session runs the aim assist its game's plugin set each tick on every player's injected frame. `active` is false and the rows are empty when the game set none: the engine sets none itself.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"active": {"type": "boolean"}, "player": {"type": "integer"}, "rows": {"type": "array"}, "session": {"type": "string"}}, "required": ["active", "player", "rows", "session"]}))
            .example("The last second of assist", serde_json::json!({"session": "s1", "ticks": 60}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "player": { "type": "integer", "minimum": 0, "maximum": 255 },
                    "ticks": { "type": "integer", "minimum": 1, "maximum": 600, "description": "How many of the last ticks, up to 600 (default 60)." }
                },
                "required": ["session"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "input_overlay",
                "Input debug overlay",
                "The input debug overlay's page for a player as text lines: tick, synthesized flag, context stack and every action's live value.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"lines": {"type": "array", "items": {"type": "string"}}, "session": {"type": "string"}}, "required": ["lines", "session"]}))
            .example("What the player is pressing", serde_json::json!({"session": "s1"}))
            .input(with_player),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        if tool == "input_diff_recordings" {
            let a = self.recordings.get(args.required_str("a")?)?;
            let b = self.recordings.get(args.required_str("b")?)?;
            let value = match InputFrameRecording::diff(a, b) {
                None => json!({ "same": true }),
                Some(diff) => json!({
                    "same": false,
                    "player": diff.player.0,
                    "tick": diff.tick,
                    "field": diff.field,
                }),
            };
            return Ok(ToolOutput::new(value));
        }
        let id = args.required_str("session")?;
        let recordings = &mut self.recordings;
        let mut value = self.sessions.with_session(id, |session| {
            let tick = session.tick();
            let world = session.require_mut::<World>("the world", "Open a session.")?;
            call_input(input(world), recordings, tick, tool, args)
        })?;
        value["session"] = json!(id);
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ahead;
    impl crate::AimAssist for Ahead {
        fn targets(&self, _: PlayerSlot, _: crate::ViewAngles, out: &mut Vec<crate::AimTarget>) {
            // Straight ahead, 10 m off, strafing right.
            out.push(crate::AimTarget {
                offset: euc_math::Vec3::new(0.2, 0.0, -10.0),
                velocity: euc_math::Vec3::new(3.0, 0.0, 0.0),
                net_id: 42,
                visible: true,
                priority: 1.0,
            });
        }
    }

    /// INPUT-17 through the surface: the trace is empty until the game sets aim assist, then
    /// holds a row a tick that the session ran it, the held target named by net id.
    #[test]
    fn the_aim_assist_trace_reads_each_tick() {
        let mut input = SessionInput::sandbox();
        let mut recordings = Recordings::default();
        let mut call = |input: &mut SessionInput, args: Value| {
            call_input(
                input,
                &mut recordings,
                0,
                "input_aim_assist_trace",
                Args(&args),
            )
        };
        let off = call(&mut input, json!({})).unwrap();
        assert_eq!(off["active"], false);
        assert_eq!(off["rows"], json!([]));
        let settings = crate::AimAssistSettings::from_settings(|_| None);
        let [mv, look, ..] = SANDBOX_ACTIONS;
        input.assist = Some(
            crate::AimAssistRunner::new(settings, Arc::new(Ahead))
                .with_motion_actions(&input.assembler, &[mv.id, look.id]),
        );
        let (x, _) = input.assembler.axes_of(mv.id).unwrap();
        let mut frame = InputFrame::new(0, input.assembler.schema().axes().len());
        frame.device_kind = euc_platform::DeviceKind::Gamepad;
        frame.axes[x] = 0.5;
        input.injected.push(PlayerSlot(0), frame);
        // The session runs it each tick on the held frame.
        for tick in 0..5 {
            input.run_assist(tick, 1.0 / 60.0);
        }
        let on = call(&mut input, json!({ "ticks": 3 })).unwrap();
        assert_eq!(on["active"], true);
        let rows = on["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3, "{on}");
        assert_eq!(rows[0]["tick"], 2);
        assert_eq!(rows[2]["source"], "stick");
        assert_eq!(rows[2]["target"], 42);
        assert!(rows[2]["delta"]["yaw"].as_f64().unwrap() != 0.0, "{on}");
        assert!(call(&mut input, json!({ "ticks": 601 })).is_err());
    }

    /// INPUT-18 through the surface: inject reports the cap once it is reached, and stop says
    /// the recording was capped and kept exactly the limit.
    #[test]
    fn inject_and_stop_report_a_capped_recording() {
        let mut input = SessionInput::sandbox();
        input.set_recording_limit(5);
        let mut recordings = Recordings::default();
        let mut call = |input: &mut SessionInput, tick: u64, tool: &str, args: Value| {
            call_input(input, &mut recordings, tick, tool, Args(&args))
        };
        call(&mut input, 0, "input_record_start", json!({})).unwrap();
        let under = call(
            &mut input,
            0,
            "input_inject",
            json!({ "actions": { "sandbox.jump": true }, "ticks": 5 }),
        )
        .unwrap();
        assert!(under.get("recording_capped").is_none(), "{under}");
        let over = call(
            &mut input,
            5,
            "input_inject",
            json!({ "actions": { "sandbox.jump": true }, "ticks": 2 }),
        )
        .unwrap();
        assert!(
            over["recording_capped"]
                .as_str()
                .is_some_and(|s| s.contains("limit of 5 frames")),
            "{over}"
        );
        let stopped = call(&mut input, 7, "input_record_stop", json!({})).unwrap();
        assert_eq!(stopped["capped"], true);
        assert_eq!(stopped["frames"], 5);
    }
}
