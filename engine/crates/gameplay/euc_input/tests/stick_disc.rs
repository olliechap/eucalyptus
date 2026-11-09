//! Every 2D action goes on the wire inside the unit disc (ACHT-04), so the server's anti-cheat can
//! report a stick pair longer than 1: a keyboard diagonal (the composite reads it at unit length)
//! and a raw square-gate pad's corner, which reads (1, 1) until the frame assembler clamps it.

use euc_input::*;
use euc_platform::{DeviceId, KeyCode, PadAxis, RawInputEvent, RawInputKind, Side};

const MS: u64 = 1_000_000;
const TICK_NS: u64 = 1_000_000_000 / 60;
const P0: PlayerSlot = PlayerSlot(0);
const MOVE: InputAction = InputAction::axis2d("move");

fn map() -> ActionMap {
    let mut map = ActionMap::new(&[MOVE]);
    map.push_context(
        InputContext::new("play", 0)
            .bind(Binding::new(
                MOVE.id,
                "Composite2D(Key:W,Key:S,Key:A,Key:D)".parse().unwrap(),
                Trigger::Down,
            ))
            // Raw: no dead zone or curve, as a square-gate or third-party pad might be bound.
            .bind(Binding::new(
                MOVE.id,
                Control::PadStick(Side::Left),
                Trigger::Down,
            )),
    );
    map
}

fn length_on_the_wire(map: &ActionMap) -> (f32, f32, f32) {
    let mut assembler = InputFrameAssembler::from_map(map, 16).unwrap();
    assembler.observe(map, P0, 10 * MS);
    let frame = assembler.assemble(P0, 0, 0, TICK_NS);
    let (x, y) = assembler.axes_of(MOVE.id).unwrap();
    let (x, y) = (frame.axes[x], frame.axes[y.unwrap()]);
    ((x * x + y * y).sqrt(), x, y)
}

#[test]
fn a_keyboard_diagonal_is_inside_the_unit_disc() {
    let mut map = map();
    let key = |key| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: MS,
        kind: RawInputKind::Key {
            key,
            pressed: true,
            repeat: false,
        },
    };
    map.process(P0, &[key(KeyCode::W), key(KeyCode::D)], 2 * MS);
    // The composite already reads a diagonal at unit length; the wire keeps it there.
    let v = map.axis2d(P0, MOVE.id);
    assert!((v.length() - 1.0).abs() < 1e-4, "{v:?}");
    let (len, x, y) = length_on_the_wire(&map);
    assert!(len <= 1.0 + 1e-4, "length on the wire {len}");
    assert!(
        x > 0.7 && y.abs() > 0.7,
        "the direction is kept: ({x}, {y})"
    );
}

#[test]
fn a_square_gate_corner_is_inside_the_unit_disc() {
    let mut map = map();
    let axis = |axis, value| RawInputEvent {
        device: DeviceId::FIRST_PAD,
        t_ns: MS,
        kind: RawInputKind::PadAxis { axis, value },
    };
    map.process(
        P0,
        &[axis(PadAxis::LeftX, 1.0), axis(PadAxis::LeftY, 1.0)],
        2 * MS,
    );
    let (len, x, y) = length_on_the_wire(&map);
    assert!(len <= 1.0 + 1e-4, "length on the wire {len}");
    assert!(
        (x.abs() - y.abs()).abs() < 0.02,
        "the direction is kept: ({x}, {y})"
    );
}
