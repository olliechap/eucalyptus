//! The controls of a driver, and getting in and out (INPUT-10).

use euc_input::*;
use euc_math::Vec2;
use euc_platform::{DeviceId, KeyCode, PadAxis, PadButton, RawInputEvent, RawInputKind, Side};

const MS: u64 = 1_000_000;
const TICK: u64 = 1_000_000_000 / 60;
const P0: PlayerSlot = PlayerSlot(0);
const P1: PlayerSlot = PlayerSlot(1);

const MOVE: InputAction = InputAction::axis2d("move");
const LOOK: InputAction = InputAction::axis2d("look");
const JUMP: InputAction = InputAction::button("jump");
const USE: InputAction = InputAction::button("use");
const ACCEPT: InputAction = InputAction::button("ui.accept").local();

fn on_foot() -> InputContext {
    let down = |action: InputAction, control: &str| {
        Binding::new(action.id, control.parse().unwrap(), Trigger::Down)
    };
    InputContext::new("on_foot", 10)
        .bind(down(MOVE, "Composite2D(Key:W,Key:S,Key:A,Key:D)"))
        .bind(down(MOVE, "PadStick:Left").with(Modifier::PlayerStick))
        .bind(down(LOOK, "PadStick:Right").with(Modifier::PlayerStick))
        .bind(down(JUMP, "Key:Space"))
        .bind(down(JUMP, "Pad:South"))
        .bind(down(USE, "Key:E"))
        .bind(down(USE, "Pad:West"))
}

fn map() -> ActionMap {
    let mut map = ActionMap::new(&[MOVE, LOOK, JUMP, USE, ACCEPT]);
    map.add_actions(&driving_actions());
    map.push_context(on_foot());
    map
}

fn event(t_ns: u64, kind: RawInputKind) -> RawInputEvent {
    let device = match kind {
        RawInputKind::Key { .. } => DeviceId::KEYBOARD,
        _ => DeviceId::FIRST_PAD,
    };
    RawInputEvent { device, t_ns, kind }
}

fn key(t: u64, key: KeyCode, pressed: bool) -> RawInputEvent {
    let repeat = false;
    event(
        t,
        RawInputKind::Key {
            key,
            pressed,
            repeat,
        },
    )
}

fn axis(t: u64, axis: PadAxis, value: f32) -> RawInputEvent {
    event(t, RawInputKind::PadAxis { axis, value })
}

/// Samples it once a tick, and counts the presses and releases of an action in its frames.
struct Hands {
    map: ActionMap,
    modes: ControlModes,
    frames: InputFrameAssembler,
    tick: u64,
    edges: Vec<bool>,
}

impl Hands {
    fn new() -> Self {
        let map = map();
        let frames = InputFrameAssembler::from_map(&map, 8).unwrap();
        Self {
            map,
            modes: ControlModes::default(),
            frames,
            tick: 0,
            edges: Vec::new(),
        }
    }

    fn tick(&mut self, press: &[(KeyCode, bool)]) {
        let (from, to) = (self.tick * TICK, (self.tick + 1) * TICK);
        let events: Vec<_> = press
            .iter()
            .map(|(k, on)| key(from + MS, *k, *on))
            .collect();
        self.map.process(P0, &events, to);
        self.frames.observe(&self.map, P0, to);
        let frame = self.frames.assemble(P0, self.tick, from, TICK);
        let button = self.frames.button_of(USE.id);
        let of_use = frame.edges.iter().filter(|e| Some(e.button) == button);
        self.edges.extend(of_use.map(|e| e.pressed));
        self.tick += 1;
    }

    fn set(&mut self, mode: ControlMode) -> bool {
        self.modes.set(&mut self.map, P0, mode)
    }
}

#[test]
fn gets_in_and_out_once_for_each_press() {
    let mut hands = Hands::new();
    // A pawn that gets in, or out, by each press of `use`.
    let mut seated = false;
    let mut swaps = 0;
    for (press, ticks) in [(true, 30), (false, 10), (true, 30), (false, 10)] {
        for tick in 0..ticks {
            let had = hands.edges.len();
            let now = [(KeyCode::E, press)];
            hands.tick(&now[..usize::from(tick == 0)]);
            if hands.edges[had..].contains(&true) {
                seated = !seated;
            }
            // Each tick, whether it changed or not.
            swaps += u32::from(hands.set(if seated {
                ControlMode::Driving
            } else {
                ControlMode::OnFoot
            }));
        }
    }
    assert_eq!((seated, swaps), (false, 2));
    assert_eq!(hands.edges, [true, false, true, false]);
    assert_eq!(hands.map.context_names(P0), ["on_foot"]);
}

#[test]
fn what_is_held_goes_on_as_the_other_thing() {
    let mut hands = Hands::new();
    hands.tick(&[(KeyCode::W, true), (KeyCode::Space, true)]);
    assert_eq!(hands.map.axis2d(P0, MOVE.id), Vec2::new(0.0, 1.0));
    assert!(hands.map.pressed(P0, JUMP.id));

    assert!(hands.set(ControlMode::Driving));
    hands.tick(&[]);
    assert_eq!(hands.map.axis1d(P0, THROTTLE.id), 1.0);
    assert!(hands.map.pressed(P0, HANDBRAKE.id));
    for action in [MOVE, JUMP] {
        let state = hands.map.state(P0, action.id);
        assert_eq!(state.phase, ActionPhase::Canceled, "{}", action.name);
    }

    assert!(hands.set(ControlMode::OnFoot));
    hands.tick(&[]);
    assert_eq!(hands.map.axis2d(P0, MOVE.id), Vec2::new(0.0, 1.0));
    let throttle = hands.map.state(P0, THROTTLE.id);
    assert_eq!(throttle.phase, ActionPhase::Canceled);
    assert_eq!(throttle.value.as_f32(), 0.0);
}

#[test]
fn a_context_replaced_while_it_is_there_goes_too() {
    let mut hands = Hands::new();
    assert!(hands.set(ControlMode::Driving));
    let other = InputContext::new("truck", DRIVING_PRIORITY);
    hands.modes = hands.modes.clone().with(ControlMode::Driving, other);
    assert!(hands.set(ControlMode::OnFoot));
    assert_eq!(hands.map.context_names(P0), ["on_foot"]);
    assert!(hands.set(ControlMode::Driving));
    assert_eq!(hands.map.context_names(P0), ["truck", "on_foot"]);
}

#[test]
fn may_be_told_every_tick() {
    let mut hands = Hands::new();
    let changes = (0..1000)
        .filter(|_| hands.set(ControlMode::Driving))
        .count();
    assert_eq!(changes, 1);
    assert_eq!(hands.map.context_names(P0), [DRIVING_CONTEXT, "on_foot"]);
    // A passenger and a rider have no context of their own, unless the game gives one.
    for mode in [ControlMode::Passenger, ControlMode::Riding] {
        assert!(hands.set(mode));
        assert_eq!(hands.modes.mode(P0), mode);
        assert_eq!(hands.map.context_names(P0), ["on_foot"]);
    }
    hands.modes = ControlModes::default().with(
        ControlMode::Riding,
        InputContext::new("rides", DRIVING_PRIORITY),
    );
    assert!(hands.set(ControlMode::Riding));
    assert_eq!(hands.map.context_names(P0), ["rides", "on_foot"]);
    assert!(hands.set(ControlMode::Driving));
    assert_eq!(hands.map.context_names(P0), [DRIVING_CONTEXT, "on_foot"]);
}

#[test]
fn a_menu_takes_the_wheel() {
    let mut map = map();
    ControlModes::default().set(&mut map, P0, ControlMode::Driving);
    let held = [
        axis(MS, PadAxis::RightTrigger, 1.0),
        axis(MS, PadAxis::LeftTrigger, 1.0),
        axis(MS, PadAxis::LeftX, 1.0),
    ];
    map.process(P0, &held, 2 * MS);
    let driven = [THROTTLE, BRAKE, STEER];
    assert!(driven.iter().all(|a| map.axis1d(P0, a.id) == 1.0));
    let accept = Binding::new(ACCEPT.id, Control::Key(KeyCode::Enter), Trigger::Pressed);
    let menu = InputContext::new("menu", 100).consuming(ConsumePolicy::All);
    map.push_context(menu.bind(accept));
    map.process(P0, &[], 3 * MS);
    for action in driven {
        let state = map.state(P0, action.id);
        assert_eq!(state.phase, ActionPhase::Canceled, "{}", action.name);
        assert_eq!(state.value.as_f32(), 0.0);
    }
}

#[test]
fn one_drives_while_another_walks() {
    let mut map = map();
    let mut modes = ControlModes::default();
    modes.set(&mut map, P0, ControlMode::Driving);
    assert_eq!(modes.mode(P1), ControlMode::OnFoot);
    for player in [P0, P1] {
        let events = [
            axis(MS, PadAxis::LeftX, 1.0),
            axis(MS, PadAxis::RightTrigger, 1.0),
            axis(MS, PadAxis::RightX, 1.0),
        ];
        map.process(player, &events, 2 * MS);
    }
    let reads = |p| {
        let one = |a: InputAction| map.axis1d(p, a.id);
        (
            one(THROTTLE),
            one(STEER),
            map.axis2d(p, MOVE.id).x,
            map.axis2d(p, LOOK.id).x,
        )
    };
    // Whoever drives looks about as before.
    assert_eq!(reads(P0), (1.0, 1.0, 0.0, 1.0));
    assert_eq!(reads(P1), (0.0, 0.0, 1.0, 1.0));
}

/// What a pad gives for how far its trigger and its stick are moved.
#[test]
fn pedals_and_steering_follow_the_players_curves() {
    let read = |tuning: &InputTuning, x: f32| {
        let mut map = map();
        map.set_default_tuning(tuning.clone());
        ControlModes::default().set(&mut map, P0, ControlMode::Driving);
        let events = [
            axis(MS, PadAxis::RightTrigger, x),
            axis(MS, PadAxis::LeftX, -x),
        ];
        map.process(P0, &events, 2 * MS);
        (map.axis1d(P0, THROTTLE.id), -map.axis1d(P0, STEER.id))
    };
    for power in [0.5f32, 1.0, 3.0] {
        let tuning = InputTuning {
            pedal_curve: power,
            steer_curve: power,
            pedal_inner: 0.1,
            left_inner: 0.2,
            left_outer: 0.0,
            // Of the look stick: not theirs.
            curve: ResponseCurve::Power(2.0),
            trigger_threshold: 0.6,
            ..InputTuning::default()
        };
        assert_eq!(read(&tuning, 0.0), (0.0, 0.0));
        assert_eq!(read(&tuning, 0.1), (0.0, 0.0));
        assert_eq!(read(&tuning, 1.0), (1.0, 1.0));
        let (pedal, steer) = read(&tuning, 0.55);
        assert!((pedal - 0.5f32.powf(power)).abs() < 1e-5, "{pedal}");
        assert!((steer - 0.4375f32.powf(power)).abs() < 1e-5, "{steer}");
        let mut last = (0.0, 0.0);
        for step in 0..=100 {
            let now = read(&tuning, step as f32 / 100.0);
            assert!(
                now.0 >= last.0 && now.1 >= last.1,
                "{step}: {now:?}, {last:?}"
            );
            last = now;
        }
    }
}

#[test]
fn the_rows_reach_the_curves() {
    use euc_reflect::settings::SettingValue;
    let rows = |pedal: f64| {
        InputTuning::from_settings(|key| match key {
            DRIVE_PEDAL_CURVE_KEY => Some(SettingValue::Float(pedal)),
            DRIVE_STEER_CURVE_KEY => Some(SettingValue::Float(2.0)),
            DRIVE_PEDAL_INNER_KEY => Some(SettingValue::Float(0.25)),
            _ => None,
        })
    };
    let read = rows(3.0);
    let curves = (read.pedal_curve, read.steer_curve, read.pedal_inner);
    assert_eq!(curves, (3.0, 2.0, 0.25));
    // One that is out of its range is the default.
    assert_eq!(rows(9.0).pedal_curve, InputTuning::default().pedal_curve);
}

#[test]
fn every_control_can_be_changed_shown_and_reached() {
    let mut map = map();
    ControlModes::default().set(&mut map, P0, ControlMode::Driving);
    let remaps = [
        None,
        Some(ControlRemap::stick_swap()),
        Some(ControlRemap::one_handed(Hand::Left)),
        Some(ControlRemap::one_handed(Hand::Right)),
    ];
    let mut taken = Vec::new();
    for action in driving_actions() {
        let controls = map.bindings_for(P0, action.id);
        assert!(!controls.is_empty(), "{}", action.name);
        for control in &controls {
            assert!(!glyph_label(control).is_empty());
            assert!(!taken.contains(control), "{control:?} is there twice");
            taken.push(control.clone());
            for remap in &remaps {
                map.set_control_remap(P0, remap.clone()).unwrap();
                let physical = map.reached_by(P0, control);
                assert!(!glyph_label(&physical.control).is_empty());
            }
            map.set_control_remap(P0, None).unwrap();
        }
    }
    // Getting out and looking about are left alone.
    let mut hidden = Vec::new();
    taken.iter().for_each(|control| control.keys(&mut hidden));
    let free = [
        Control::Key(KeyCode::E),
        Control::Key(KeyCode::F),
        Control::Gamepad(PadButton::East),
        Control::Gamepad(PadButton::West),
        Control::Gamepad(PadButton::North),
        Control::PadStick(Side::Right),
        Control::MouseDelta,
    ];
    let mut keys = Vec::new();
    free.iter().for_each(|control| control.keys(&mut keys));
    assert!(keys.iter().all(|key| !hidden.contains(key)));

    // A key of the player's own.
    let ticket = map.listen(P0, HANDBRAKE.id);
    map.process(P0, &[key(MS, KeyCode::B, true)], 2 * MS);
    assert!(
        matches!(map.poll(ticket), RebindStatus::Captured(_)),
        "{:?}",
        map.poll(ticket)
    );
    map.process(P0, &[key(3 * MS, KeyCode::B, false)], 4 * MS);
    map.process(P0, &[key(5 * MS, KeyCode::B, true)], 6 * MS);
    assert!(map.pressed(P0, HANDBRAKE.id));
}

/// The context as a file: what a game that wants another begins from.
#[test]
fn reads_from_ron() {
    let text = r#"(
        name: "driving", priority: 50, consume: Listed(["throttle"]),
        bindings: [
            (action: "throttle", control: "PadTrigger:Right", modifiers: [PlayerPedal]),
            (action: "steer", control: "PadAxis:LeftX", modifiers: [PlayerSteer]),
        ],
    )"#;
    let context = ContextDef::from_ron(text).unwrap().resolve();
    let ready = driving_context();
    for binding in &context.bindings {
        assert!(ready.bindings.contains(binding), "{binding:?}");
    }
}
