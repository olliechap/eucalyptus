//! The `input_*` surface over this server's sessions (INPUT-03, INPUT-14).

use std::sync::Arc;

use euc_agent_surface::session::SessionAccess;
use euc_agent_surface::{CallContext, Grants, Registry, ToolError};
use euc_ecs::World;
use euc_engine_mcp::{InputSurface, SessionInput, SessionSurface, Sessions, SharedSessions};
use euc_input::{InputFrameFlags, InputSource, PlayerSlot};
use serde_json::{json, Value};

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
    let access: Arc<dyn SessionAccess> = sessions.clone();
    access
        .with_session("s1", |session| {
            let world = session.get_mut::<World>().unwrap();
            let input = world.resource_mut::<SessionInput>().unwrap();
            for tick in 0..3 {
                let frame = input.injected.frame(PlayerSlot(0), tick).unwrap();
                assert!(frame.flags.contains(InputFrameFlags::SYNTHESIZED));
            }
            assert!(input.injected.frame(PlayerSlot(0), 3).is_none());
            Ok(())
        })
        .unwrap();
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

/// A target dead ahead that strafes right.
struct Ahead;
impl euc_input::AimAssist for Ahead {
    fn targets(
        &self,
        _: PlayerSlot,
        _: euc_input::ViewAngles,
        out: &mut Vec<euc_input::AimTarget>,
    ) {
        out.push(euc_input::AimTarget {
            offset: euc_math::Vec3::new(0.2, 0.0, -10.0),
            velocity: euc_math::Vec3::new(3.0, 0.0, 0.0),
            net_id: 42,
            visible: true,
            priority: 1.0,
        });
    }
}

/// INPUT-17 review C3: the session runs the aim assist its game set on every tick it steps,
/// on each player's injected frame, and `input_aim_assist_trace` reads what it played. Before a
/// game sets one, the tool answers `active: false`.
#[test]
fn a_session_runs_the_games_aim_assist_each_tick() {
    let (mut registry, sessions) = registry();
    let off = call(
        &mut registry,
        "input_aim_assist_trace",
        json!({ "session": "s1" }),
    )
    .unwrap();
    assert_eq!(off["active"], false);
    assert_eq!(off["rows"], json!([]));
    let access: Arc<dyn SessionAccess> = sessions.clone();
    access
        .with_session("s1", |session| {
            let world = session.get_mut::<World>().unwrap();
            let input = world.resource_mut::<SessionInput>().unwrap();
            let mv = euc_input::SANDBOX_ACTIONS[0].id;
            let look = euc_input::SANDBOX_ACTIONS[1].id;
            let settings = euc_input::AimAssistSettings::from_settings(|_| None);
            let runner = euc_input::AimAssistRunner::new(settings, Arc::new(Ahead))
                .with_motion_actions(&input.assembler, &[mv, look]);
            let (x, _) = input.assembler.axes_of(mv).unwrap();
            let mut frame = euc_input::InputFrame::new(0, input.assembler.schema().axes().len());
            frame.device_kind = euc_platform::DeviceKind::Gamepad;
            frame.axes[x] = 1.0;
            input.injected.push(PlayerSlot(0), frame);
            input.assist = Some(runner);
            Ok(())
        })
        .unwrap();
    call(
        &mut registry,
        "session_step",
        json!({ "session": "s1", "ticks": 4 }),
    )
    .unwrap();
    let on = call(
        &mut registry,
        "input_aim_assist_trace",
        json!({ "session": "s1", "ticks": 10 }),
    )
    .unwrap();
    assert_eq!(on["active"], true);
    let rows = on["rows"].as_array().unwrap();
    // One row a stepped tick, the held frame carried forward.
    let ticks: Vec<u64> = rows.iter().map(|r| r["tick"].as_u64().unwrap()).collect();
    assert_eq!(ticks, [0, 1, 2, 3], "{on}");
    assert!(
        rows.iter()
            .all(|r| r["source"] == "stick" && r["moving"] == true),
        "{on}"
    );
    assert_eq!(rows[3]["target"], 42);
    assert!(rows[3]["delta"]["yaw"].as_f64().unwrap() != 0.0, "{on}");
}
