//! Contexts, gamepad rebinding, replay, buffering and the kernel plugin, through the public
//! API with simulated platform events.

use std::sync::{Arc, Mutex};

use euc_input::*;
use euc_kernel::{App, AppDesc, FramePhase};
use euc_math::Vec2;
use euc_platform::{
    DeviceDesc, DeviceEvent, DeviceId, DeviceInfo, DeviceKind, HapticsCommand, KeyCode, PadAxis,
    PadButton, RawInput, RawInputEvent, RawInputKind, Side,
};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);

const MOVE: InputAction = InputAction::axis2d("climb.move").required();
const GRAB: InputAction = InputAction::button("climb.grab").required();
const DROP: InputAction = InputAction::button("climb.drop");
const STEER: InputAction = InputAction::axis2d("fall.steer");
const NAV: InputAction = InputAction::axis2d("ui.navigate").local();
const ACCEPT: InputAction = InputAction::button("ui.accept").local();

fn actions() -> Vec<InputAction> {
    vec![MOVE, GRAB, DROP, STEER, NAV, ACCEPT]
}

fn climb() -> InputContext {
    InputContext::new("climb", 10)
        .bind(
            Binding::new(MOVE.id, Control::PadStick(Side::Left), Trigger::Down)
                .with(Modifier::PlayerStick),
        )
        .bind(Binding::new(
            MOVE.id,
            "Composite2D(Key:W,Key:S,Key:A,Key:D)".parse().unwrap(),
            Trigger::Down,
        ))
        .bind(Binding::new(
            GRAB.id,
            Control::Gamepad(PadButton::South),
            Trigger::Pressed,
        ))
        .bind(Binding::new(
            GRAB.id,
            Control::Key(KeyCode::Space),
            Trigger::Pressed,
        ))
        .bind(Binding::new(
            DROP.id,
            Control::Gamepad(PadButton::East),
            Trigger::Pressed,
        ))
}

fn menu() -> InputContext {
    InputContext::new("menu", 100)
        .consuming(ConsumePolicy::All)
        .bind(
            Binding::new(NAV.id, Control::PadStick(Side::Left), Trigger::Down)
                .with(Modifier::PlayerStick),
        )
        .bind(Binding::new(
            ACCEPT.id,
            Control::Gamepad(PadButton::South),
            Trigger::Pressed,
        ))
}

fn fall() -> InputContext {
    InputContext::new("fall", 20)
        .consuming(ConsumePolicy::Listed(vec!["fall.steer".into()]))
        .bind(Binding::new(
            STEER.id,
            Control::PadStick(Side::Left),
            Trigger::Down,
        ))
}

fn pad_event(t: u64, kind: RawInputKind) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::FIRST_PAD,
        t_ns: t,
        kind,
    }
}

fn stick(t: u64, x: f32, y: f32) -> Vec<RawInputEvent> {
    vec![
        pad_event(
            t,
            RawInputKind::PadAxis {
                axis: PadAxis::LeftX,
                value: x,
            },
        ),
        pad_event(
            t,
            RawInputKind::PadAxis {
                axis: PadAxis::LeftY,
                value: y,
            },
        ),
    ]
}

fn button(t: u64, button: PadButton, pressed: bool) -> RawInputEvent {
    pad_event(t, RawInputKind::PadButton { button, pressed })
}

fn pad_added() -> DeviceEvent {
    DeviceEvent::Added(DeviceInfo {
        id: DeviceId::FIRST_PAD,
        name: "Test pad".into(),
        kind: DeviceKind::Gamepad,
        virtual_device: false,
        rumble: true,
        motion: false,
        handheld: false,
        make: euc_platform::PadMake::default(),
    })
}

#[test]
fn menu_over_climb_gets_the_stick_and_the_buttons() {
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());
    map.process(P0, &stick(MS, 0.8, 0.0), 2 * MS);
    let walking = map.axis2d(P0, MOVE.id);
    // Radial 0.12 / 0.04 dead zone: (0.8 - 0.12) / 0.84.
    assert!((walking.x - 0.68 / 0.84).abs() < 1e-5, "{walking:?}");
    assert_eq!(map.state(P0, MOVE.id).phase, ActionPhase::Started);

    map.push_context(menu());
    map.process(P0, &[], 10 * MS);
    assert_eq!(map.state(P0, MOVE.id).phase, ActionPhase::Canceled);
    assert_eq!(map.axis2d(P0, MOVE.id), Vec2::ZERO);
    let nav = map.axis2d(P0, NAV.id);
    assert!(nav.x > 0.8, "the menu has the stick: {nav:?}");
    // The stick was already held: the menu sees it as held, not as a fresh press.
    assert_eq!(map.state(P0, NAV.id).phase, ActionPhase::Ongoing);

    map.process(P0, &[button(11 * MS, PadButton::South, true)], 12 * MS);
    assert!(map.triggered(P0, ACCEPT.id));
    assert!(!map.triggered(P0, GRAB.id), "the menu consumed South");
    map.process(P0, &[button(13 * MS, PadButton::East, true)], 14 * MS);
    assert!(
        !map.triggered(P0, DROP.id),
        "consume All hides unbound controls too"
    );

    assert!(map.remove_context("menu"));
    map.process(P0, &[], 20 * MS);
    assert_eq!(map.state(P0, MOVE.id).phase, ActionPhase::Ongoing);
    assert!(map.axis2d(P0, MOVE.id).x > 0.5);
    assert_eq!(map.state(P0, MOVE.id).pressed_ns, Some(2 * MS));
}

#[test]
fn listed_consumption_takes_only_the_listed_controls() {
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());
    map.push_context(fall());
    let mut events = stick(MS, 0.0, -1.0);
    events.push(button(MS, PadButton::South, true));
    map.process(P0, &events, 2 * MS);
    assert_eq!(map.axis2d(P0, STEER.id), Vec2::new(0.0, -1.0));
    assert_eq!(
        map.axis2d(P0, MOVE.id),
        Vec2::ZERO,
        "fall consumed the stick"
    );
    assert!(
        map.triggered(P0, GRAB.id),
        "South was not listed, so climb still has it"
    );
    assert_eq!(map.context_names(P0), ["fall", "climb"]);
}

#[test]
fn keyboard_composite_and_player_contexts() {
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());
    let key = |t, key, pressed| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: t,
        kind: RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        },
    };
    map.process(P0, &[key(MS, KeyCode::A, true)], 2 * MS);
    assert_eq!(map.axis2d(P0, MOVE.id), Vec2::new(-1.0, 0.0));
    // A context for player 1 only leaves player 0 alone.
    map.push_player_context(PlayerSlot(1), menu());
    map.process(P0, &[], 3 * MS);
    assert_eq!(map.axis2d(P0, MOVE.id), Vec2::new(-1.0, 0.0));
    assert_eq!(map.context_names(PlayerSlot(1)), ["menu", "climb"]);
}

#[test]
fn gamepad_rebinding_covers_buttons_sticks_conflicts_and_cancel() {
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());

    // A button, into the gamepad family only.
    let ticket = map
        .listen_slot(P0, GRAB.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    map.process(P0, &[button(MS, PadButton::North, true)], 2 * MS);
    assert_eq!(
        map.poll(ticket),
        RebindStatus::Captured(Control::Gamepad(PadButton::North))
    );
    assert!(
        !map.triggered(P0, GRAB.id),
        "the captured press does not fire"
    );
    let profile = map.profile(P0);
    assert!(
        profile.keyboard.is_empty(),
        "the keyboard document is untouched"
    );
    assert_eq!(profile.gamepad.len(), 1);
    assert_eq!(
        map.bindings_for(P0, GRAB.id),
        [
            Control::Gamepad(PadButton::North),
            Control::Key(KeyCode::Space)
        ]
    );

    // A stick, for a 2D action.
    let ticket = map
        .listen_slot(P0, MOVE.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    map.process(
        P0,
        &[pad_event(
            3 * MS,
            RawInputKind::PadAxis {
                axis: PadAxis::RightX,
                value: 0.9,
            },
        )],
        4 * MS,
    );
    assert_eq!(
        map.poll(ticket),
        RebindStatus::Captured(Control::PadStick(Side::Right))
    );
    // The captured deflection does not move the player until the stick rests.
    assert_eq!(map.axis2d(P0, MOVE.id), Vec2::ZERO);
    let right = |t, v| {
        pad_event(
            t,
            RawInputKind::PadAxis {
                axis: PadAxis::RightX,
                value: v,
            },
        )
    };
    map.process(P0, &[right(5 * MS, 0.0), right(6 * MS, 0.7)], 7 * MS);
    assert!(map.axis2d(P0, MOVE.id).x > 0.6);

    // A conflict offers a swap: grab takes East, drop takes grab's old North.
    let ticket = map
        .listen_slot(P0, GRAB.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    map.set_rebind_options(RebindOptions {
        cancel: vec![Control::Gamepad(PadButton::Start)],
        cancel_window_secs: 0.5,
    });
    map.process(P0, &[button(8 * MS, PadButton::East, true)], 9 * MS);
    assert_eq!(
        map.poll(ticket),
        RebindStatus::Conflict {
            control: Control::Gamepad(PadButton::East),
            with: vec![DROP.id]
        }
    );
    map.resolve_conflict(ticket, ConflictChoice::Swap).unwrap();
    assert_eq!(
        map.bindings_for(P0, GRAB.id)[0],
        Control::Gamepad(PadButton::East)
    );
    assert_eq!(
        map.bindings_for(P0, DROP.id),
        [Control::Gamepad(PadButton::North)]
    );

    // The cancel control aborts once the window passes; a second press binds it.
    let ticket = map
        .listen_slot(P0, DROP.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    map.process(P0, &[button(10 * MS, PadButton::Start, true)], 11 * MS);
    assert_eq!(map.poll(ticket), RebindStatus::CancelPending);
    map.process(P0, &[], 600 * MS);
    assert_eq!(map.poll(ticket), RebindStatus::Canceled);
    let ticket = map
        .listen_slot(P0, DROP.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    map.process(
        P0,
        &[
            button(700 * MS, PadButton::Start, false),
            button(701 * MS, PadButton::Start, true),
        ],
        702 * MS,
    );
    assert_eq!(map.poll(ticket), RebindStatus::CancelPending);
    map.process(
        P0,
        &[
            button(750 * MS, PadButton::Start, false),
            button(760 * MS, PadButton::Start, true),
        ],
        770 * MS,
    );
    assert_eq!(
        map.poll(ticket),
        RebindStatus::Captured(Control::Gamepad(PadButton::Start))
    );

    // A required action keeps one binding per family.
    assert!(map
        .unbind(P0, GRAB.id, DeviceFamily::KeyboardMouse, 0)
        .is_err());
    assert_eq!(map.bindings_for(P0, GRAB.id).len(), 2);
    map.unbind(P0, DROP.id, DeviceFamily::Gamepad, 0).unwrap();
    assert!(map.bindings_for(P0, DROP.id).is_empty());

    // The document round trips through RON and JSON and applies to a fresh map.
    let profile = map.profile(P0);
    let ron = profile.to_ron().unwrap();
    assert_eq!(BindingProfile::from_ron(&ron).unwrap(), profile);
    let json = profile.to_json().unwrap();
    assert_eq!(BindingProfile::from_json(&json).unwrap(), profile);
    let mut fresh = ActionMap::new(&actions());
    fresh.push_context(climb());
    assert!(fresh.apply_profile(P0, &profile).is_empty());
    assert_eq!(
        fresh.bindings_for(P0, GRAB.id),
        map.bindings_for(P0, GRAB.id)
    );
    assert_eq!(
        fresh.bindings_for(P0, MOVE.id),
        map.bindings_for(P0, MOVE.id)
    );
}

#[test]
fn trigger_threshold_and_second_keyboard_slot() {
    const FIRE: InputAction = InputAction::button("fire");
    let mut map = ActionMap::new(&[FIRE]);
    map.push_context(
        InputContext::new("play", 0)
            .bind(Binding::new(
                FIRE.id,
                Control::PadTrigger(Side::Right),
                Trigger::Down,
            ))
            .bind(Binding::new(
                FIRE.id,
                Control::Key(KeyCode::F),
                Trigger::Down,
            )),
    );
    map.set_tuning(
        P0,
        InputTuning {
            trigger_threshold: 0.3,
            ..InputTuning::default()
        },
    );
    let trigger = |t, v| {
        pad_event(
            t,
            RawInputKind::PadAxis {
                axis: PadAxis::RightTrigger,
                value: v,
            },
        )
    };
    map.process(P0, &[trigger(MS, 0.25)], 2 * MS);
    assert!(!map.pressed(P0, FIRE.id));
    map.process(P0, &[trigger(3 * MS, 0.35)], 4 * MS);
    assert!(map.pressed(P0, FIRE.id));
    map.set_binding(P0, FIRE.id, 1, Control::Key(KeyCode::G))
        .unwrap();
    assert_eq!(
        map.bindings_for(P0, FIRE.id),
        [
            Control::PadTrigger(Side::Right),
            Control::Key(KeyCode::F),
            Control::Key(KeyCode::G)
        ]
    );
}

#[test]
fn buffered_press_fires_once() {
    const JUMP: InputAction = InputAction::button("jump").buffered(0.12);
    let mut map = ActionMap::new(&[JUMP]);
    map.push_context(InputContext::new("play", 0).bind(Binding::new(
        JUMP.id,
        Control::Gamepad(PadButton::South),
        Trigger::Pressed,
    )));
    map.process(P0, &[button(10 * MS, PadButton::South, true)], 16 * MS);
    map.process(P0, &[], 100 * MS);
    assert_eq!(map.consume_buffered(P0, JUMP.id, 0.0), Some(10 * MS));
    assert_eq!(
        map.consume_buffered(P0, JUMP.id, 0.0),
        None,
        "consumed once"
    );
    map.process(P0, &[button(200 * MS, PadButton::South, false)], 210 * MS);
    map.process(P0, &[button(220 * MS, PadButton::South, true)], 230 * MS);
    map.process(P0, &[], 400 * MS);
    assert_eq!(map.consume_buffered(P0, JUMP.id, 0.0), None, "too old");
}

/// A scripted session: hot-plug, stick sweeps, presses, a context change and a rebind.
fn session() -> Vec<(u64, Vec<DeviceEvent>, Vec<RawInputEvent>)> {
    let mut out = Vec::new();
    out.push((MS, vec![pad_added()], Vec::new()));
    for i in 0..40u64 {
        let t = (i + 2) * 8 * MS;
        let angle = i as f32 * 0.3;
        let mut events = stick(t - MS, angle.cos() * 0.93, angle.sin() * 0.61);
        if i % 7 == 3 {
            events.push(button(t - 2 * MS, PadButton::South, true));
        }
        if i % 7 == 5 {
            events.push(button(t - 3 * MS, PadButton::South, false));
        }
        if i % 9 == 4 {
            events.push(pad_event(
                t - MS,
                RawInputKind::PadAxis {
                    axis: PadAxis::RightTrigger,
                    value: 0.1 + i as f32 / 97.0,
                },
            ));
        }
        out.push((t, Vec::new(), events));
    }
    out
}

fn runtime() -> InputRuntime {
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());
    map.push_context(fall());
    map.set_default_tuning(InputTuning {
        dead_zone_shape: DeadZoneKind::Axial,
        curve: ResponseCurve::Power(POWER_CURVE_EXPONENT),
        ..InputTuning::default()
    });
    InputRuntime::new(map)
}

#[test]
fn recording_replays_bit_identically() {
    let mut live = runtime();
    live.recorder.start(42, 0);
    let mut digests = Vec::new();
    for (i, (now, devices, events)) in session().into_iter().enumerate() {
        if i == 20 {
            live.map.remove_context("fall");
        }
        live.feed(&devices, &events, now);
        digests.push(live.map.digest());
    }
    let recording = live.recorder.stop().unwrap();
    let bytes = recording.encode();
    let decoded = InputRecording::decode(&bytes).unwrap();
    assert_eq!(decoded.encode(), bytes, "the encoding is stable");

    // Replay with the same context change at the same sample.
    let mut replay = runtime();
    let mut replayed = Vec::new();
    for (i, sample) in decoded.samples.iter().enumerate() {
        if i == 20 {
            replay.map.remove_context("fall");
        }
        replay.feed(&sample.devices, &sample.events, sample.now_ns);
        replayed.push(replay.map.digest());
    }
    assert_eq!(replayed, digests);
    assert!(
        digests.windows(2).any(|w| w[0] != w[1]),
        "the session moves actions"
    );

    // Without the context change the replay diverges, so the digest sees real state.
    let mut other = runtime();
    assert_ne!(other.replay(&decoded), digests);
}

#[test]
fn plugin_samples_each_frame_and_drives_rumble() {
    let raw = Arc::new(Mutex::new(RawInput::headless()));
    let pad = raw.lock().unwrap().connect(DeviceDesc {
        name: "Pad".into(),
        kind: DeviceKind::Gamepad,
        serial: "pad".into(),
        virtual_device: false,
        rumble: true,
        motion: false,
        handheld: false,
        make: euc_platform::PadMake::default(),
    });
    let mut map = ActionMap::new(&actions());
    map.push_context(climb());
    let runtime = Arc::new(Mutex::new(InputRuntime::new(map)));
    let mut app = App::new(AppDesc::default()).unwrap();
    app.add_plugin(&InputPlugin::new(
        Arc::clone(&runtime),
        Arc::clone(&raw),
        InputClock::Simulated,
    ))
    .unwrap();
    assert!(app
        .frame_loop()
        .callbacks()
        .any(|(phase, name)| phase == FramePhase::InputSample && name == "input.sample"));

    // A press at 20 ms is not seen by the frame that ends at 16.7 ms.
    raw.lock().unwrap().inject(&[RawInputEvent {
        device: pad,
        t_ns: 20 * MS,
        kind: RawInputKind::PadButton {
            button: PadButton::South,
            pressed: true,
        },
    }]);
    app.step_frames(1, 1.0 / 60.0);
    assert!(!runtime.lock().unwrap().map.triggered(P0, GRAB.id));
    app.step_frames(1, 1.0 / 60.0);
    assert!(runtime.lock().unwrap().map.triggered(P0, GRAB.id));

    {
        let mut rt = runtime.lock().unwrap();
        rt.apply_tuning(
            P0,
            InputTuning {
                vibration: 0.5,
                ..InputTuning::default()
            },
        );
        let now = rt.now_ns();
        rt.haptics
            .play(P0, HapticEffect::new(0.8, 0.4, 500), 1.0, 0, now);
    }
    app.step_frames(1, 1.0 / 60.0);
    let sent = raw.lock().unwrap().sent_haptics().to_vec();
    assert_eq!(sent.len(), 1);
    match sent[0] {
        (device, HapticsCommand::Rumble { low, high, .. }) => {
            assert_eq!(device, pad);
            assert!((low - 0.4).abs() < 1e-6 && (high - 0.2).abs() < 1e-6);
        }
        ref other => panic!("expected rumble, got {other:?}"),
    }
    assert_eq!(
        runtime.lock().unwrap().devices.last_kind(P0),
        Some(DeviceKind::Gamepad)
    );
}

#[test]
fn contexts_from_data_match_contexts_from_code() {
    let def = ContextDef::from_ron(
        r#"(
            name: "menu",
            priority: 100,
            consume: All,
            bindings: [
                (action: "ui.navigate", control: "PadStick:Left", modifiers: [PlayerStick]),
                (action: "ui.accept", control: "Pad:South", trigger: Pressed),
            ],
        )"#,
    )
    .unwrap();
    assert_eq!(def.resolve(), menu());
    assert!(ContextDef::from_ron("(name: 1)").is_err());
}
