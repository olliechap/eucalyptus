//! Touch controls (INPUT-19): fingers from platform's raw input, with PLAT-37's pointer events
//! beside them, driving a floating stick and on-screen buttons bound to actions.

use euc_input::*;
use euc_math::Vec2;
use euc_platform::{DeviceId, MouseButton, RawInput, RawInputEvent, RawInputKind, TouchPhase};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);

const MOVE: InputAction = InputAction::axis2d("touch.move");
const SWING: InputAction = InputAction::button("touch.swing");
const CAST: InputAction = InputAction::button("touch.cast");
const AIM: InputAction = InputAction::axis2d("touch.aim");
const CLICK: InputAction = InputAction::button("touch.click");
const WALK_TO: InputAction = InputAction::button("touch.walk_to");

/// A 1000 by 500 window: a stick in the left half, two buttons on the right.
fn layout() -> TouchLayout {
    TouchLayout {
        sticks: vec![TouchStick {
            region: TouchRect::new(Vec2::new(0.0, 0.0), Vec2::new(500.0, 500.0)),
            radius_px: 100.0,
            dead_zone: 0.0,
        }],
        buttons: vec![
            TouchButton {
                center: Vec2::new(900.0, 400.0),
                radius_px: 50.0,
                dead_zone: 0.0,
            },
            TouchButton {
                center: Vec2::new(800.0, 300.0),
                radius_px: 50.0,
                dead_zone: 0.2,
            },
        ],
    }
}

fn map(mode: TouchControls) -> ActionMap {
    let mut map = ActionMap::new(&[MOVE, SWING, CAST, AIM, CLICK, WALK_TO]);
    map.push_context(
        InputContext::new("play", 10)
            .bind(Binding::new(
                MOVE.id,
                Control::TouchStick(TouchStickId(0)),
                Trigger::Down,
            ))
            .bind(Binding::new(
                SWING.id,
                Control::TouchButton(TouchButtonId(0)),
                Trigger::Pressed,
            ))
            .bind(Binding::new(
                CAST.id,
                Control::TouchButton(TouchButtonId(1)),
                Trigger::Down,
            ))
            .bind(Binding::new(
                AIM.id,
                Control::TouchAim(TouchButtonId(1)),
                Trigger::Down,
            ))
            .bind(Binding::new(
                WALK_TO.id,
                Control::TouchTap(TouchStickId(0)),
                Trigger::Pressed,
            ))
            .bind(Binding::new(
                CLICK.id,
                Control::MouseButton(MouseButton::Left),
                Trigger::Down,
            )),
    );
    map.set_touch_layout(layout());
    map.set_touch_controls(mode);
    map
}

/// Raw input and the map, fed a sample at a time.
struct Screen {
    raw: RawInput,
    map: ActionMap,
    now: u64,
}

impl Screen {
    fn new() -> Self {
        Self {
            raw: RawInput::headless(),
            map: map(TouchControls::On),
            now: 0,
        }
    }

    fn finger(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32) {
        self.now += MS;
        self.raw.push(RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns: self.now,
            kind: RawInputKind::Touch {
                id,
                phase,
                x,
                y,
                primary: false,
            },
        });
    }

    /// Ends a sample `ms` after the last event.
    fn sample(&mut self, ms: u64) {
        self.now += ms * MS;
        let mut events = Vec::new();
        self.raw.drain_until(self.now, &mut events);
        self.map.process(P0, &events, self.now);
    }

    fn stick(&self) -> Vec2 {
        self.map.axis2d(P0, MOVE.id)
    }
}

fn close(a: Vec2, b: Vec2) -> bool {
    (a.x - b.x).abs() < 1e-4 && (a.y - b.y).abs() < 1e-4
}

#[test]
fn a_stick_follows_its_finger_and_centres_where_it_starts() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 200.0, 300.0);
    screen.sample(1);
    assert_eq!(screen.stick(), Vec2::ZERO, "centred where it touched");
    let view = screen.map.touch_view(P0);
    assert!(view.shown && view.sticks[0].active);
    assert_eq!(view.sticks[0].base, Vec2::new(200.0, 300.0));
    // Half the radius to the right, then up: speed from how far it is pushed.
    screen.finger(1, TouchPhase::Moved, 250.0, 300.0);
    screen.sample(1);
    assert!(
        close(screen.stick(), Vec2::new(0.5, 0.0)),
        "{:?}",
        screen.stick()
    );
    screen.finger(1, TouchPhase::Moved, 200.0, 200.0);
    screen.sample(1);
    assert!(
        close(screen.stick(), Vec2::new(0.0, 1.0)),
        "{:?}",
        screen.stick()
    );
    // Past the radius the base follows, so turning back answers at once.
    screen.finger(1, TouchPhase::Moved, 200.0, 100.0);
    screen.sample(1);
    let view = screen.map.touch_view(P0);
    assert!(close(view.sticks[0].base, Vec2::new(200.0, 200.0)));
    screen.finger(1, TouchPhase::Moved, 200.0, 150.0);
    screen.sample(1);
    assert!(
        close(screen.stick(), Vec2::new(0.0, 0.5)),
        "{:?}",
        screen.stick()
    );
    // Lifted: no movement, facing kept.
    screen.finger(1, TouchPhase::Ended, 200.0, 150.0);
    screen.sample(1);
    assert_eq!(screen.stick(), Vec2::ZERO);
    let view = screen.map.touch_view(P0);
    assert!(!view.sticks[0].active);
    assert!(close(view.sticks[0].facing, Vec2::new(0.0, 1.0)));
    // The next touch centres the stick where it lands.
    screen.finger(2, TouchPhase::Started, 400.0, 100.0);
    screen.sample(1);
    assert_eq!(
        screen.map.touch_view(P0).sticks[0].base,
        Vec2::new(400.0, 100.0)
    );
    // The stick's finger was the pointer's, but it neither clicked nor moved the cursor.
    assert!(!screen.map.pressed(P0, CLICK.id));
    assert_eq!(screen.map.cursor(P0), None);
}

#[test]
fn two_fingers_drive_a_stick_and_a_button() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 100.0, 100.0);
    screen.finger(1, TouchPhase::Moved, 100.0, 200.0);
    screen.finger(2, TouchPhase::Started, 905.0, 395.0);
    screen.sample(1);
    assert!(close(screen.stick(), Vec2::new(0.0, -1.0)));
    assert!(screen.map.triggered(P0, SWING.id), "pressed this sample");
    screen.sample(16);
    assert!(!screen.map.triggered(P0, SWING.id), "once per press");
    assert!(close(screen.stick(), Vec2::new(0.0, -1.0)), "still held");
    // A third finger on the free button while both are held.
    screen.finger(3, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, CAST.id));
    // A finger on no control is not the pointer either: the first one was.
    screen.finger(4, TouchPhase::Started, 700.0, 50.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CLICK.id));
    // Off, the same fingers are only the pointer.
    let mut off = Screen::new();
    off.map.set_touch_controls(TouchControls::Off);
    off.finger(1, TouchPhase::Started, 100.0, 100.0);
    off.finger(1, TouchPhase::Moved, 100.0, 200.0);
    off.sample(1);
    assert_eq!(off.stick(), Vec2::ZERO);
    assert!(off.map.pressed(P0, CLICK.id));
    assert_eq!(off.map.cursor(P0), Some(Vec2::new(100.0, 200.0)));
    assert!(!off.map.touch_view(P0).shown);
}

#[test]
fn a_held_button_charges() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    for _ in 0..30 {
        screen.sample(16);
    }
    let state = screen.map.state(P0, CAST.id);
    assert!(state.held_secs > 0.45, "{}", state.held_secs);
    // Dragged to aim: down and to the left, over the radius; a small drag is in the dead zone.
    screen.finger(1, TouchPhase::Moved, 805.0, 300.0);
    screen.sample(1);
    assert_eq!(screen.map.axis2d(P0, AIM.id), Vec2::ZERO);
    screen.finger(1, TouchPhase::Moved, 750.0, 350.0);
    screen.sample(1);
    let aim = screen.map.axis2d(P0, AIM.id);
    assert!(aim.x < 0.0 && aim.y < 0.0, "{aim:?}");
    // Released: the cast ends, and the sample it ends in still reads its aim.
    screen.finger(1, TouchPhase::Ended, 750.0, 350.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CAST.id));
    assert_eq!(screen.map.axis2d(P0, AIM.id), aim);
    screen.sample(16);
    assert_eq!(screen.map.axis2d(P0, AIM.id), Vec2::ZERO);
}

#[test]
fn a_finger_keeps_its_control_when_it_leaves_the_region() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 450.0, 250.0);
    // Across into the buttons' half and over a button: still the stick's.
    screen.finger(1, TouchPhase::Moved, 900.0, 400.0);
    screen.sample(1);
    assert!((screen.stick().length() - 1.0).abs() < 1e-4);
    assert!(!screen.map.pressed(P0, SWING.id));
    // A button's finger dragged over the stick's region stays the button's.
    screen.finger(2, TouchPhase::Started, 900.0, 400.0);
    screen.finger(2, TouchPhase::Moved, 100.0, 100.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, SWING.id));
    // A cancelled finger lets its control go.
    screen.finger(2, TouchPhase::Cancelled, 100.0, 100.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, SWING.id));
}

#[test]
fn auto_shows_the_controls_after_a_touch_and_hides_them_for_a_mouse() {
    let mut screen = Screen::new();
    screen.map.set_touch_controls(TouchControls::Auto);
    assert!(!screen.map.touch_view(P0).shown);
    // The first touch shows them, and is the pointer's.
    screen.finger(1, TouchPhase::Started, 100.0, 100.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, CLICK.id));
    assert!(screen.map.touch_view(P0).shown);
    screen.finger(1, TouchPhase::Ended, 100.0, 100.0);
    screen.finger(2, TouchPhase::Started, 100.0, 100.0);
    screen.finger(2, TouchPhase::Moved, 200.0, 100.0);
    screen.sample(1);
    assert!(close(screen.stick(), Vec2::new(1.0, 0.0)));
    screen.finger(2, TouchPhase::Ended, 200.0, 100.0);
    screen.sample(1);
    // A mouse moves: they go.
    screen.now += MS;
    screen.raw.push(RawInputEvent {
        device: DeviceId::MOUSE,
        t_ns: screen.now,
        kind: RawInputKind::MousePosition { x: 5.0, y: 5.0 },
    });
    screen.sample(1);
    assert!(!screen.map.touch_view(P0).shown);
}

#[test]
fn a_button_the_layout_loses_under_a_finger_is_released() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, CAST.id));
    // The layout shrinks (a resize) while the finger holds the second button.
    let mut small = layout();
    small.buttons.truncate(1);
    screen.map.set_touch_layout(small);
    screen.finger(1, TouchPhase::Ended, 800.0, 300.0);
    screen.sample(1);
    assert!(
        !screen.map.pressed(P0, CAST.id),
        "released, not held for ever"
    );
}

#[test]
fn a_second_start_for_a_finger_already_down_moves_it() {
    let mut screen = Screen::new();
    screen.finger(1, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    // A lost lift: the same finger starts again elsewhere. It keeps its button.
    screen.finger(1, TouchPhase::Started, 100.0, 100.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, CAST.id));
    assert_eq!(screen.stick(), Vec2::ZERO);
    screen.finger(1, TouchPhase::Ended, 100.0, 100.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CAST.id));
}

#[test]
fn a_hidden_button_takes_no_finger_and_lets_its_finger_go() {
    let mut screen = Screen::new();
    screen.map.set_touch_button_hidden(TouchButtonId(1), true);
    assert!(screen.map.touch_button_hidden(TouchButtonId(1)));
    let view = screen.map.touch_view(P0);
    assert!(view.buttons[1].hidden && !view.buttons[0].hidden);
    // A finger on the hidden button is no press: it starts on no control, so it is the
    // pointer's.
    screen.finger(1, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CAST.id));
    assert!(screen.map.pressed(P0, CLICK.id), "the pointer's finger");
    screen.finger(1, TouchPhase::Ended, 800.0, 300.0);
    screen.sample(1);
    // Shown again, it takes fingers; hidden under a finger, it is released at the next sample
    // and the finger does not take it back.
    screen.map.set_touch_button_hidden(TouchButtonId(1), false);
    screen.finger(2, TouchPhase::Started, 800.0, 300.0);
    screen.sample(1);
    assert!(screen.map.pressed(P0, CAST.id));
    screen.map.set_touch_button_hidden(TouchButtonId(1), true);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CAST.id), "released when hidden");
    assert!(!screen.map.touch_view(P0).buttons[1].pressed);
    screen.finger(2, TouchPhase::Moved, 801.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CAST.id));
    screen.finger(2, TouchPhase::Ended, 801.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.pressed(P0, CLICK.id));
    // The other button works throughout.
    screen.finger(3, TouchPhase::Started, 900.0, 400.0);
    screen.sample(1);
    assert!(screen.map.triggered(P0, SWING.id));
}

#[test]
fn a_quick_still_touch_on_the_stick_is_a_tap() {
    let mut screen = Screen::new();
    assert_eq!(screen.map.touch_tap_secs(), TOUCH_TAP_SECS_DEFAULT);
    screen.finger(1, TouchPhase::Started, 200.0, 300.0);
    screen.sample(50);
    assert!(!screen.map.triggered(P0, WALK_TO.id), "not until it lifts");
    screen.finger(1, TouchPhase::Ended, 200.0, 300.0);
    screen.sample(1);
    assert!(screen.map.triggered(P0, WALK_TO.id), "a tap on lift");
    assert_eq!(screen.stick(), Vec2::ZERO, "the stick never moved");
    assert_eq!(
        screen.map.touch_view(P0).sticks[0].tap,
        Some(Vec2::new(200.0, 300.0))
    );
    screen.sample(16);
    assert!(!screen.map.triggered(P0, WALK_TO.id), "once");
    assert_eq!(screen.map.touch_view(P0).sticks[0].tap, None);

    // Held too long: no tap.
    screen.finger(2, TouchPhase::Started, 200.0, 300.0);
    screen.sample(300);
    screen.finger(2, TouchPhase::Ended, 200.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.triggered(P0, WALK_TO.id));

    // Pushed out of the dead zone and back: a drive, not a tap.
    screen.finger(3, TouchPhase::Started, 200.0, 300.0);
    screen.finger(3, TouchPhase::Moved, 260.0, 300.0);
    screen.finger(3, TouchPhase::Moved, 200.0, 300.0);
    screen.finger(3, TouchPhase::Ended, 200.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.triggered(P0, WALK_TO.id));

    // A cancel is no tap; a longer tap time takes a slower tap.
    screen.finger(4, TouchPhase::Started, 200.0, 300.0);
    screen.finger(4, TouchPhase::Cancelled, 200.0, 300.0);
    screen.sample(1);
    assert!(!screen.map.triggered(P0, WALK_TO.id));
    screen.map.set_touch_tap_secs(0.5);
    screen.finger(5, TouchPhase::Started, 200.0, 300.0);
    screen.sample(300);
    screen.finger(5, TouchPhase::Ended, 200.0, 300.0);
    screen.sample(1);
    assert!(screen.map.triggered(P0, WALK_TO.id));
}
