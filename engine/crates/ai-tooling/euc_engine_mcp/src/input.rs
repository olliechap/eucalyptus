//! `input_*`: a session's actions, contexts and schema, input injected as frames, frame
//! recordings and their diffs, and the input debug overlay's page (INPUT-03).
//!
//! A session's input lives in a [`SessionInput`] world resource. A game's plugin inserts its own
//! action map; a session without one gets the sandbox actions on first use. Injected frames go
//! through `euc_input`'s [`InjectedFrames`] source and always carry the `SYNTHESIZED` flag.

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_ecs::{Resource, World};
use euc_input::{
    ActionMap, ActionValue, ActionValueKind, Binding, Control, InjectedFrames, InputAction,
    InputContext, InputError, InputFrame, InputFrameAssembler, InputFrameRecorder,
    InputFrameRecording, InputOverlay, PlayerSlot, Trigger,
};
use euc_math::Vec2;
use euc_platform::{KeyCode, MouseButton, Side};
use serde_json::{json, Map, Value};

use crate::sessions::{lock, session_arg, SharedSessions};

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
        })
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
) -> Result<Vec<(euc_input::ActionId, ActionValue)>, ToolError> {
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
                "synthesized": frame.flags.contains(euc_input::InputFrameFlags::SYNTHESIZED),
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
            for t in tick..tick + ticks {
                let frame = input
                    .assembler
                    .synthesize(previous.as_ref(), t, &values)
                    .map_err(|e| ToolError::invalid("/actions", e.to_string()))?;
                if input.recording_players.contains(&player) {
                    input.recorder.record(player, &frame);
                }
                input.injected.push(player, frame.clone());
                previous = Some(frame);
            }
            json!({
                "player": player.0,
                "applied_ticks": { "from": tick, "to": tick + ticks - 1 },
                "queued": input.injected.queued(player),
            })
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
            json!({ "recording_id": id, "frames": frames, "bytes": bytes.len(), "hash": bytes_hash(&bytes) })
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
    sessions: SharedSessions,
    recordings: Recordings,
}

impl InputSurface {
    pub fn new(sessions: SharedSessions) -> Self {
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
            .input(session_only.clone()),
            ToolDesc::new(
                "input_list_contexts",
                "List input contexts",
                "A player's active context stack, highest priority first, with each context's bindings.",
                Permission::WorldRead,
            )
            .input(with_player.clone()),
            ToolDesc::new(
                "input_schema",
                "Input frame schema",
                "The net buttons and axes every input frame follows, and the schema hash netcode and recordings check.",
                Permission::WorldRead,
            )
            .input(session_only.clone()),
            ToolDesc::new(
                "input_action_state",
                "Read action values",
                "A player's action values at the session's current tick, from the frame injected for it, and whether that frame is synthesized. `actions` limits the names.",
                Permission::WorldRead,
            )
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
            .input(session_only.clone()),
            ToolDesc::new(
                "input_diff_recordings",
                "Diff input recordings",
                "Where two recordings from input_record_stop first differ, in any sessions: player, tick and field, or `same`.",
                Permission::WorldRead,
            )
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
                "input_overlay",
                "Input debug overlay",
                "The input debug overlay's page for a player as text lines: tick, synthesized flag, context stack and every action's live value.",
                Permission::WorldRead,
            )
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
        let mut sessions = lock(&self.sessions);
        let id = args.required_str("session")?;
        let session = sessions.session(id)?;
        let tick = session.tick;
        let world = &mut session.world;
        let mut value = call_input(input(world), &mut self.recordings, tick, tool, args)?;
        value["session"] = json!(id);
        Ok(ToolOutput::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSurface, Sessions};
    use euc_agent_surface::{Grants, Registry};
    use euc_input::InputSource;

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    fn registry() -> (Registry, SharedSessions) {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(Grants::all());
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry
            .register(InputSurface::new(sessions.clone()))
            .unwrap();
        call(&mut registry, "session_open", json!({})).unwrap();
        (registry, sessions)
    }

    #[test]
    fn lists_the_sandbox_actions_contexts_and_schema() {
        let (mut registry, _) = registry();
        let actions = call(
            &mut registry,
            "input_list_actions",
            json!({ "session": "s1" }),
        )
        .unwrap();
        let names: Vec<&str> = actions["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"sandbox.jump"), "{names:?}");
        let contexts = call(
            &mut registry,
            "input_list_contexts",
            json!({ "session": "s1" }),
        )
        .unwrap();
        assert_eq!(contexts["stack"], json!(["sandbox.play"]));
        assert!(
            contexts["contexts"][0]["bindings"]
                .as_array()
                .unwrap()
                .len()
                >= 6
        );
        let schema = call(&mut registry, "input_schema", json!({ "session": "s1" })).unwrap();
        assert_eq!(
            schema["buttons"],
            json!(["sandbox.fire", "sandbox.interact", "sandbox.jump"])
        );
        assert_eq!(schema["axes"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn injected_input_is_synthesized_and_reaches_its_ticks() {
        let (mut registry, sessions) = registry();
        let injected = call(
            &mut registry,
            "input_inject",
            json!({ "session": "s1", "actions": { "sandbox.jump": true, "sandbox.move": [0.0, 1.0] }, "ticks": 3 }),
        )
        .unwrap();
        assert_eq!(injected["applied_ticks"], json!({ "from": 0, "to": 2 }));
        let state = call(
            &mut registry,
            "input_action_state",
            json!({ "session": "s1", "actions": ["sandbox.jump", "sandbox.move"] }),
        )
        .unwrap();
        assert_eq!(state["synthesized"], true);
        assert_eq!(state["actions"]["sandbox.jump"], true);
        assert_eq!(state["actions"]["sandbox.move"], json!([0.0, 1.0]));
        let overlay = call(&mut registry, "input_overlay", json!({ "session": "s1" })).unwrap();
        assert_eq!(overlay["lines"][0], "input  player 0  tick 0  synthesized");
        {
            let mut sessions = lock(&sessions);
            let session = sessions.session("s1").unwrap();
            let input = session.world.resource_mut::<SessionInput>().unwrap();
            for tick in 0..3 {
                let frame = input.injected.frame(PlayerSlot(0), tick).unwrap();
                assert!(frame
                    .flags
                    .contains(euc_input::InputFrameFlags::SYNTHESIZED));
            }
            assert!(input.injected.frame(PlayerSlot(0), 3).is_none());
        }
        let err = call(
            &mut registry,
            "input_inject",
            json!({ "session": "s1", "actions": { "sandbox.pause": true } }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("local action"), "{err}");
        let err = call(
            &mut registry,
            "input_inject",
            json!({ "session": "s1", "actions": { "sandbox.move": true } }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("[x, y]"), "{err}");
    }

    #[test]
    fn recordings_of_the_same_input_match_and_differences_are_found() {
        let (mut registry, _) = registry();
        let record = |registry: &mut Registry, session: &str, jump: bool| {
            if session != "s1" {
                call(registry, "session_open", json!({})).unwrap();
            }
            call(
                registry,
                "input_record_start",
                json!({ "session": session }),
            )
            .unwrap();
            call(
                registry,
                "input_inject",
                json!({ "session": session, "actions": { "sandbox.fire": true }, "ticks": 2 }),
            )
            .unwrap();
            call(
                registry,
                "session_step",
                json!({ "session": session, "ticks": 2 }),
            )
            .unwrap();
            call(
                registry,
                "input_inject",
                json!({ "session": session, "actions": { "sandbox.jump": jump } }),
            )
            .unwrap();
            call(registry, "input_record_stop", json!({ "session": session })).unwrap()
        };
        let a = record(&mut registry, "s1", true);
        let b = record(&mut registry, "s2", true);
        let c = record(&mut registry, "s3", false);
        assert_eq!(a["recording_id"], "r1");
        assert_eq!(a["frames"], 3);
        assert_eq!(a["hash"], b["hash"]);
        assert_ne!(a["hash"], c["hash"]);
        let same = call(
            &mut registry,
            "input_diff_recordings",
            json!({ "a": "r1", "b": "r2" }),
        )
        .unwrap();
        assert_eq!(same["same"], true);
        let differ = call(
            &mut registry,
            "input_diff_recordings",
            json!({ "a": "r1", "b": "r3" }),
        )
        .unwrap();
        assert_eq!(differ["same"], false);
        assert_eq!(differ["tick"], 2);
        assert_eq!(differ["field"], "buttons");
        let err = call(
            &mut registry,
            "input_record_stop",
            json!({ "session": "s1" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("input_record_start"), "{err}");
        let err = call(
            &mut registry,
            "input_diff_recordings",
            json!({ "a": "r1", "b": "r9" }),
        )
        .unwrap_err();
        assert!(err.to_string().contains("r1, r2, r3"), "{err}");
    }
}
