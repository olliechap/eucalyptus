//! Control remaps (INPUT-21) through the public API with simulated platform events: stick
//! swap, one-handed layouts, and what prompts, rebinding, frames and replays make of them.

use euc_input::*;
use euc_math::Vec2;
use euc_platform::{DeviceId, KeyCode, PadAxis, PadButton, RawInputEvent, RawInputKind, Side};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);

const MOVE: InputAction = InputAction::axis2d("play.move");
const LOOK: InputAction = InputAction::axis2d("play.look");
const STRAFE: InputAction = InputAction::axis1d("play.strafe");
const SPRINT: InputAction = InputAction::button("play.sprint");
const MELEE: InputAction = InputAction::button("play.melee");
const JUMP: InputAction = InputAction::button("play.jump");
const DROP: InputAction = InputAction::button("play.drop");
const AIM: InputAction = InputAction::button("play.aim");
const FIRE: InputAction = InputAction::button("play.fire");
const PREV: InputAction = InputAction::button("play.prev");
const NEXT: InputAction = InputAction::button("play.next");
const MAP: InputAction = InputAction::button("play.map");
const PAUSE: InputAction = InputAction::button("play.pause");

fn actions() -> Vec<InputAction> {
    vec![
        MOVE, LOOK, STRAFE, SPRINT, MELEE, JUMP, DROP, AIM, FIRE, PREV, NEXT, MAP, PAUSE,
    ]
}

fn play() -> InputContext {
    let pad = Control::Gamepad;
    let mut context = InputContext::new("play", 0)
        .bind(
            Binding::new(MOVE.id, Control::PadStick(Side::Left), Trigger::Down)
                .with(Modifier::PlayerStick),
        )
        .bind(
            Binding::new(LOOK.id, Control::PadStick(Side::Right), Trigger::Down)
                .with(Modifier::PlayerStick),
        )
        .bind(Binding::new(
            STRAFE.id,
            Control::PadAxis(PadAxis::LeftX),
            Trigger::Down,
        ));
    for (action, control) in [
        (SPRINT, pad(PadButton::LeftStick)),
        (MELEE, pad(PadButton::RightStick)),
        (JUMP, pad(PadButton::South)),
        (DROP, pad(PadButton::DPadDown)),
        (AIM, Control::PadTrigger(Side::Left)),
        (FIRE, Control::PadTrigger(Side::Right)),
        (PREV, pad(PadButton::LeftShoulder)),
        (NEXT, pad(PadButton::RightShoulder)),
        (MAP, pad(PadButton::Select)),
        (PAUSE, pad(PadButton::Start)),
    ] {
        context = context.bind(Binding::new(action.id, control, Trigger::Down));
    }
    context
}

fn map_with(stick_swap: bool, one_handed: Option<Hand>) -> ActionMap {
    let mut map = ActionMap::new(&actions());
    map.push_context(play());
    map.set_tuning(
        P0,
        InputTuning {
            left_inner: 0.3,
            left_outer: 0.0,
            right_inner: 0.1,
            right_outer: 0.0,
            access: AccessTuning {
                stick_swap,
                one_handed,
                ..AccessTuning::default()
            },
            ..InputTuning::default()
        },
    );
    map
}

fn pad(t_ns: u64, button: PadButton, pressed: bool) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::FIRST_PAD,
        t_ns,
        kind: RawInputKind::PadButton { button, pressed },
    }
}

fn axis(t_ns: u64, axis: PadAxis, value: f32) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::FIRST_PAD,
        t_ns,
        kind: RawInputKind::PadAxis { axis, value },
    }
}

fn close(a: Vec2, b: Vec2) -> bool {
    (a - b).length() < 1e-5
}

/// The actions among `of` that are pressed now.
fn pressed(map: &ActionMap) -> Vec<&'static str> {
    actions()
        .iter()
        .filter(|a| map.pressed(P0, a.id))
        .map(|a| a.name)
        .collect()
}

#[test]
fn stick_swap_moves_and_looks_with_the_other_stick() {
    let mut map = map_with(true, None);
    map.process(
        P0,
        &[
            axis(MS, PadAxis::RightX, 0.55),
            axis(MS, PadAxis::LeftY, 0.65),
            pad(MS, PadButton::RightStick, true),
        ],
        2 * MS,
    );
    // Each stick keeps its own dead zone: 0.1 for the right one, which moves now, and 0.3 for
    // the left one, which looks.
    let moved = map.axis2d(P0, MOVE.id);
    assert!(close(moved, Vec2::new(0.5, 0.0)), "{moved:?}");
    let looked = map.axis2d(P0, LOOK.id);
    assert!(close(looked, Vec2::new(0.0, 0.5)), "{looked:?}");
    // The sticks' axes and clicks trade places too.
    assert_eq!(map.axis1d(P0, STRAFE.id), 0.55);
    assert_eq!(pressed(&map), ["play.sprint"]);
    // The dead-zone view still shows the physical stick.
    assert_eq!(map.raw_stick(P0, Side::Right), Vec2::new(0.55, 0.0));

    let mut plain = map_with(false, None);
    plain.process(P0, &[axis(MS, PadAxis::RightX, 0.55)], 2 * MS);
    assert_eq!(plain.axis2d(P0, MOVE.id), Vec2::ZERO);
    assert!(close(plain.axis2d(P0, LOOK.id), Vec2::new(0.5, 0.0)));
}

#[test]
fn the_one_handed_layer_applies_only_while_shift_is_held() {
    use PadButton as B;
    for (hand, shift, near, far, cases) in [
        (
            Hand::Left,
            B::LeftShoulder,
            (PadAxis::LeftX, PadAxis::LeftTrigger, MOVE, "play.aim"),
            (LOOK, "play.fire"),
            [
                (B::DPadDown, "play.drop", "play.jump"),
                (B::LeftStick, "play.sprint", "play.melee"),
                (B::Select, "play.map", "play.pause"),
            ],
        ),
        (
            Hand::Right,
            B::RightShoulder,
            (PadAxis::RightX, PadAxis::RightTrigger, LOOK, "play.fire"),
            (MOVE, "play.aim"),
            [
                (B::South, "play.jump", "play.drop"),
                (B::RightStick, "play.melee", "play.sprint"),
                (B::Start, "play.pause", "play.map"),
            ],
        ),
    ] {
        let mut map = map_with(false, Some(hand));
        let mut now = 0;
        let mut step = |map: &mut ActionMap, events: &[RawInputKind]| {
            now += 10 * MS;
            let events: Vec<_> = events
                .iter()
                .map(|&kind| RawInputEvent {
                    device: DeviceId::FIRST_PAD,
                    t_ns: now - MS,
                    kind,
                })
                .collect();
            map.process(P0, &events, now);
        };
        let press = |button, pressed| RawInputKind::PadButton { button, pressed };
        let push = |axis, value| RawInputKind::PadAxis { axis, value };
        let (stick, trigger, own_stick, own_trigger) = near;
        let (far_stick, far_trigger) = far;
        for round in 0..2 {
            // Without the shift the hand's own side works as bound.
            for (button, own, _) in cases {
                step(&mut map, &[press(button, true)]);
                assert_eq!(pressed(&map), [own], "{hand:?} round {round}");
                step(&mut map, &[press(button, false)]);
            }
            step(&mut map, &[push(stick, 1.0), push(trigger, 1.0)]);
            assert_eq!(pressed(&map), [own_trigger]);
            assert_eq!(map.axis2d(P0, own_stick.id).x, 1.0);
            assert_eq!(map.axis2d(P0, far_stick.id), Vec2::ZERO);
            step(&mut map, &[push(trigger, 0.0)]);

            // With it, the same controls are the other side's: the stick at once.
            step(&mut map, &[press(shift, true)]);
            assert_eq!(pressed(&map), Vec::<&str>::new());
            assert_eq!(map.axis2d(P0, own_stick.id), Vec2::ZERO);
            assert_eq!(map.axis2d(P0, far_stick.id).x, 1.0);
            for (button, _, other) in cases {
                step(&mut map, &[press(button, true)]);
                assert_eq!(pressed(&map), [other], "{hand:?} round {round}");
                step(&mut map, &[press(button, false)]);
            }
            step(&mut map, &[push(trigger, 1.0)]);
            assert_eq!(pressed(&map), [far_trigger]);
            // A trigger or button that is down keeps what it reads as past the shift.
            step(&mut map, &[press(shift, false)]);
            assert_eq!(pressed(&map), [far_trigger]);
            assert_eq!(map.axis2d(P0, own_stick.id).x, 1.0);
            step(&mut map, &[push(trigger, 0.0), push(stick, 0.0)]);
            assert_eq!(pressed(&map), Vec::<&str>::new());
        }
        // And a button held from before the shift does not become a new press under it.
        let (button, own, _) = cases[0];
        step(&mut map, &[press(button, true)]);
        let before = map.state(P0, actions().iter().find(|a| a.name == own).unwrap().id);
        step(&mut map, &[press(shift, true)]);
        assert_eq!(pressed(&map), [own]);
        let after = map.state(P0, actions().iter().find(|a| a.name == own).unwrap().id);
        assert_eq!(after.pressed_ns, before.pressed_ns);
        step(&mut map, &[press(button, false)]);
        assert_eq!(pressed(&map), Vec::<&str>::new());
    }
}

/// Every press and release of `action`, by its control's timestamps, over samples `step_ns`
/// apart.
fn edges(
    map: &mut ActionMap,
    events: &[RawInputEvent],
    step_ns: u64,
    end_ns: u64,
    action: ActionId,
) -> Vec<(u64, bool)> {
    let mut out = Vec::new();
    let mut now = 0;
    let (mut press, mut release) = (None, None);
    while now < end_ns {
        let last = now;
        now += step_ns;
        let slice: Vec<_> = events
            .iter()
            .copied()
            .filter(|e| e.t_ns > last && e.t_ns <= now)
            .collect();
        map.process(P0, &slice, now);
        let state = map.state(P0, action);
        for (was, is, down) in [
            (&mut press, state.pressed_ns, true),
            (&mut release, state.released_ns, false),
        ] {
            if is.is_some() && *was != is {
                *was = is;
                out.extend(is.map(|t| (t, down)));
            }
        }
    }
    out
}

#[test]
fn a_lone_shift_tap_is_its_own_press() {
    use PadButton as B;
    for hz in [30u64, 60, 128, 1000] {
        let step = 1_000_000_000 / hz;
        let run = |events: &[RawInputEvent], action: InputAction| {
            edges(
                &mut map_with(false, Some(Hand::Left)),
                events,
                step,
                1_000 * MS,
                action.id,
            )
        };
        let shift = |t, down| pad(t * MS, B::LeftShoulder, down);
        // A tap is the shoulder's own press and release, at the times they were made.
        let tap = [shift(20, true), shift(270, false)];
        assert_eq!(run(&tap, PREV), [(20 * MS, true), (270 * MS, false)]);
        assert_eq!(run(&tap, NEXT), []);
        // Still a tap with the stick pushed from before.
        let running = [
            axis(5 * MS, PadAxis::LeftX, 1.0),
            shift(20, true),
            shift(120, false),
        ];
        assert_eq!(run(&running, PREV).len(), 2, "{hz} Hz");
        // Anything pressed or pushed under it makes it a shift only.
        for used in [
            pad(60 * MS, B::DPadDown, true),
            axis(60 * MS, PadAxis::LeftX, 1.0),
            axis(60 * MS, PadAxis::LeftTrigger, 1.0),
        ] {
            let chord = [shift(20, true), used, shift(120, false)];
            assert_eq!(run(&chord, PREV), [], "{hz} Hz {used:?}");
            assert_eq!(run(&chord, NEXT), [], "{hz} Hz {used:?}");
        }
        // Held alone past a tap it is the other shoulder, from the same instant at any rate.
        let long = [shift(20, true), shift(600, false)];
        assert_eq!(run(&long, PREV), []);
        assert_eq!(
            run(&long, NEXT),
            [(270 * MS, true), (600 * MS, false)],
            "{hz} Hz"
        );
        // Not when the stick is in use: it is looking around.
        let looking = [
            axis(5 * MS, PadAxis::LeftX, 0.6),
            shift(20, true),
            shift(600, false),
        ];
        assert_eq!(run(&looking, PREV), []);
        assert_eq!(run(&looking, NEXT), []);
    }
}

#[test]
fn glyphs_follow_the_remap() {
    let mut glyphs = InputGlyphs::new();
    glyphs.set(
        GlyphSet::from_ron(
            r#"(name: "test pad", family: Gamepad, licence: "CC0-1.0, made for this test",
                images: { "PadStick:Right": "r.png", "Pad:DPadDown": "down.png",
                    "Pad:LeftShoulder": "lb.png" })"#,
        )
        .unwrap(),
    );
    glyphs.set_kind(P0, euc_platform::DeviceKind::Gamepad);
    let label =
        |map: &ActionMap, action: InputAction| glyphs.glyphs(map, P0, action.id)[0].label.clone();

    let plain = map_with(false, None);
    assert_eq!(label(&plain, MOVE), "Left Stick");
    assert_eq!(label(&plain, PREV), "LeftShoulder");

    let swapped = map_with(true, None);
    let shown = &glyphs.glyphs(&swapped, P0, MOVE.id)[0];
    assert_eq!(shown.control, Control::PadStick(Side::Right));
    assert_eq!(
        (shown.label.as_str(), shown.image.as_deref()),
        ("Right Stick", Some("r.png"))
    );
    assert_eq!(label(&swapped, SPRINT), "RightStick");
    assert_eq!(label(&swapped, STRAFE), "RightX");
    assert_eq!(label(&swapped, JUMP), "South");

    let left = map_with(false, Some(Hand::Left));
    assert_eq!(label(&left, MOVE), "Left Stick");
    assert_eq!(label(&left, LOOK), "LeftShoulder + Left Stick");
    assert_eq!(label(&left, FIRE), "LeftShoulder + Left Trigger");
    assert_eq!(label(&left, PREV), "LeftShoulder");
    assert_eq!(label(&left, NEXT), "Hold LeftShoulder");
    assert_eq!(label(&left, PAUSE), "LeftShoulder + Select");
    assert_eq!(label(&left, MAP), "Select");
    let right = map_with(false, Some(Hand::Right));
    assert_eq!(label(&right, MAP), "RightShoulder + Start");
    assert_eq!(label(&right, PAUSE), "Start");
    let jump = &glyphs.glyphs(&left, P0, JUMP.id)[0];
    assert_eq!(jump.label, "LeftShoulder + DPadDown");
    assert_eq!(jump.image, None, "one image cannot say a chord");
    let parts: Vec<_> = jump.chord.iter().map(|g| g.image.as_deref()).collect();
    assert_eq!(parts, [Some("lb.png"), Some("down.png")]);
}

#[test]
fn a_captured_control_drives_the_action_under_a_remap() {
    let mut map = map_with(true, None);
    let ticket = map
        .listen_slot(P0, MOVE.id, DeviceFamily::Gamepad, 0)
        .unwrap();
    // The player pushes the physical left stick for "move", which the swap reads as the right.
    map.process(P0, &[axis(MS, PadAxis::LeftX, 0.9)], 2 * MS);
    assert!(matches!(map.poll(ticket), RebindStatus::Conflict { .. }));
    map.resolve_conflict(ticket, ConflictChoice::Swap).unwrap();
    // The push that was captured does nothing until the stick has rested.
    map.process(P0, &[axis(3 * MS, PadAxis::LeftX, 1.0)], 4 * MS);
    assert_eq!(map.axis2d(P0, MOVE.id), Vec2::ZERO);
    map.process(
        P0,
        &[
            axis(5 * MS, PadAxis::LeftX, 0.0),
            axis(6 * MS, PadAxis::LeftX, 1.0),
        ],
        7 * MS,
    );
    assert_eq!(map.axis2d(P0, MOVE.id).x, 1.0);
    assert_eq!(map.axis2d(P0, LOOK.id), Vec2::ZERO);
}

#[test]
fn a_change_of_remap_makes_no_press() {
    let swap_face = ControlRemap::from_ron(
        r#"(pairs: [(from: "Pad:South", to: "Pad:DPadDown"), (from: "Pad:DPadDown", to: "Pad:South")])"#,
    )
    .unwrap();
    let mut map = map_with(false, None);
    map.set_control_remap(P0, Some(swap_face.clone())).unwrap();
    assert_eq!(map.control_remap(P0), Some(swap_face));
    map.process(P0, &[pad(MS, PadButton::South, true)], 2 * MS);
    assert_eq!(pressed(&map), ["play.drop"]);
    // Off again, as from a settings page, with the button still down: it stays what it was.
    map.set_control_remap(P0, None).unwrap();
    map.process(P0, &[], 3 * MS);
    assert_eq!(pressed(&map), ["play.drop"]);
    assert_eq!(map.state(P0, JUMP.id).pressed_ns, None);
    map.process(P0, &[pad(4 * MS, PadButton::South, false)], 5 * MS);
    assert_eq!(pressed(&map), Vec::<&str>::new());
    map.process(P0, &[pad(6 * MS, PadButton::South, true)], 7 * MS);
    assert_eq!(pressed(&map), ["play.jump"]);

    // A player's own remap wins over the rows, even an empty one; a bad one changes nothing.
    let mut map = map_with(true, None);
    map.set_control_remap(P0, Some(ControlRemap::default()))
        .unwrap();
    let bad = ControlRemap {
        pairs: vec![ControlPair::new(
            Control::PadStick(Side::Left),
            Control::Key(KeyCode::A),
        )],
        layer: None,
    };
    assert!(map.set_control_remap(P0, Some(bad)).is_err());
    map.process(P0, &[axis(8 * MS, PadAxis::LeftX, 1.0)], 9 * MS);
    assert_eq!(map.axis2d(P0, MOVE.id).x, 1.0);
    map.set_control_remap(P0, None).unwrap();
    map.process(P0, &[], 10 * MS);
    assert_eq!(map.axis2d(P0, LOOK.id).x, 1.0);
}

/// A deterministic run over every pad control, with the shift going up and down.
fn session() -> Vec<(u64, Vec<RawInputEvent>)> {
    let mut rng = euc_math::Rng::stream(21, euc_math::StreamId::from_name("input.remap"));
    let mut held = [false; PadButton::ALL.len()];
    let mut now = 0;
    (0..2_000)
        .map(|_| {
            let from = now;
            now += 1_000_000_000 / 120;
            let mut events = Vec::new();
            for i in 0..rng.next_u32() % 3 {
                let t = from + 1 + u64::from(i) * MS;
                if rng.next_u32().is_multiple_of(3) {
                    let axes = [
                        PadAxis::LeftX,
                        PadAxis::LeftY,
                        PadAxis::RightX,
                        PadAxis::RightY,
                        PadAxis::LeftTrigger,
                        PadAxis::RightTrigger,
                    ];
                    let a = axes[rng.next_u32() as usize % axes.len()];
                    events.push(axis(t, a, (rng.next_u32() % 101) as f32 / 100.0));
                } else {
                    let b = rng.next_u32() as usize % held.len();
                    held[b] = !held[b];
                    events.push(pad(t, PadButton::ALL[b], held[b]));
                }
            }
            (now, events)
        })
        .collect()
}

#[test]
fn raw_replay_under_a_remap_is_bit_identical_and_frames_carry_the_result() {
    for (swap, hand) in [
        (true, None),
        (false, Some(Hand::Left)),
        (true, Some(Hand::Right)),
    ] {
        let mut live = InputRuntime::new(map_with(swap, hand));
        live.frames = Some(InputFrameAssembler::from_map(&live.map, 8).unwrap());
        live.recorder.start(0, 0);
        let schema = live.frames.as_ref().unwrap().schema().clone();
        let mut digests = Vec::new();
        for (now, events) in session() {
            live.feed(&[], &events, now);
            digests.push(live.map.digest());
        }
        let frames = live.assemble_frames(0, 0, 20_000_000_000);
        assert_eq!(schema.buttons().len(), 10);
        assert!(!frames[0].1.edges.is_empty());
        let recording = live.recorder.stop().unwrap();
        let bytes = recording.encode();
        let read = InputRecording::decode(&bytes).unwrap();
        let mut again = InputRuntime::new(map_with(swap, hand));
        assert_eq!(again.replay(&read), digests);
        // The recording holds the physical controls: another layout replays differently.
        let mut plain = InputRuntime::new(map_with(false, None));
        assert_ne!(plain.replay(&read), digests);
    }
}

#[test]
fn the_flick_stick_follows_the_look_stick() {
    let turn = |swap: bool, a: PadAxis| {
        let mut runtime = InputRuntime::new(map_with(swap, None));
        runtime.look = Some(LookLatch::new(P0, 0.001));
        runtime.gyro.settings.flick_stick = true;
        runtime.gyro.settings.flick_time_ms = 0;
        runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
        runtime.feed(&[], &[axis(MS, a, 1.0)], 2 * MS);
        runtime.feed(&[], &[], 3 * MS);
        let frame = runtime.assemble_frames(0, 0, 4 * MS).remove(0).1;
        frame.view
    };
    let still = turn(false, PadAxis::LeftX);
    let flicked = turn(false, PadAxis::RightX);
    assert_ne!(still, flicked);
    assert_eq!(turn(true, PadAxis::LeftX), flicked);
    assert_eq!(turn(true, PadAxis::RightX), still);
}
