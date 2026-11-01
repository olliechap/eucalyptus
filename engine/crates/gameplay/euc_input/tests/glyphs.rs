//! Input glyphs (INPUT-08): a prompt's glyph follows the device the player used last.

use euc_input::*;
use euc_platform::{
    DeviceEvent, DeviceId, DeviceInfo, DeviceKind, KeyCode, MouseButton, PadButton, RawInputEvent,
    RawInputKind, Side,
};

const P0: PlayerSlot = PlayerSlot(0);
const USE: InputAction = InputAction::button("world.use");
const MOVE: InputAction = InputAction::axis2d("world.move");
const FIRE: InputAction = InputAction::button("world.fire");

fn map() -> ActionMap {
    let mut map = ActionMap::new(&[USE, MOVE, FIRE]);
    map.push_context(
        InputContext::new("world", 10)
            .bind(Binding::new(
                USE.id,
                Control::Key(KeyCode::E),
                Trigger::Pressed,
            ))
            .bind(Binding::new(
                USE.id,
                Control::Gamepad(PadButton::West),
                Trigger::Pressed,
            ))
            .bind(Binding::new(
                MOVE.id,
                "Composite2D(Key:W,Key:S,Key:A,Key:D)".parse().unwrap(),
                Trigger::Down,
            ))
            .bind(Binding::new(
                MOVE.id,
                Control::PadStick(Side::Left),
                Trigger::Down,
            ))
            .bind(Binding::new(
                FIRE.id,
                Control::MouseButton(MouseButton::Left),
                Trigger::Pressed,
            )),
    );
    map
}

const PAD_ART: &str = r#"(
    name: "test pad",
    family: Gamepad,
    licence: "CC0-1.0, made for this test",
    images: {
        "Pad:West": "glyphs/pad/west.png",
        "PadStick:Left": "glyphs/pad/left_stick.png",
    },
)"#;

fn event(device: DeviceId, kind: RawInputKind) -> RawInputEvent {
    RawInputEvent {
        device,
        t_ns: 0,
        kind,
    }
}

#[test]
fn glyph_follows_last_device() {
    let map = map();
    let mut devices = DeviceManager::default();
    devices.handle(&DeviceEvent::Added(DeviceInfo {
        id: DeviceId::FIRST_PAD,
        name: "Test pad".into(),
        kind: DeviceKind::Gamepad,
        virtual_device: false,
        rumble: false,
        motion: false,
        handheld: false,
    }));
    let mut glyphs = InputGlyphs::new();
    glyphs.set(GlyphSet::from_ron(PAD_ART).unwrap());

    // Keyboard and mouse until the player touches something else; no keyboard art, so labels.
    assert_eq!(glyphs.family(P0), DeviceFamily::KeyboardMouse);
    let shown = glyphs.glyphs(&map, P0, USE.id);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].control, Control::Key(KeyCode::E));
    assert_eq!(
        (shown[0].label.as_str(), shown[0].image.as_deref()),
        ("E", None)
    );
    assert_eq!(glyphs.glyphs(&map, P0, MOVE.id)[0].label, "W/A/S/D");
    assert_eq!(glyphs.glyphs(&map, P0, FIRE.id)[0].label, "Mouse Left");

    // A resting stick does not flip the glyphs; a button press does.
    devices.note(&event(
        DeviceId::FIRST_PAD,
        RawInputKind::PadAxis {
            axis: euc_platform::PadAxis::LeftX,
            value: 0.1,
        },
    ));
    assert!(glyphs.observe(&devices.drain_changes()).is_empty());
    devices.note(&event(
        DeviceId::FIRST_PAD,
        RawInputKind::PadButton {
            button: PadButton::South,
            pressed: true,
        },
    ));
    assert_eq!(glyphs.observe(&devices.drain_changes()), vec![P0]);
    assert_eq!(glyphs.family(P0), DeviceFamily::Gamepad);
    let shown = glyphs.glyphs(&map, P0, USE.id);
    assert_eq!(shown[0].control, Control::Gamepad(PadButton::West));
    assert_eq!(shown[0].label, "West");
    assert_eq!(shown[0].image.as_deref(), Some("glyphs/pad/west.png"));
    let stick = &glyphs.glyphs(&map, P0, MOVE.id)[0];
    assert_eq!(
        (stick.label.as_str(), stick.image.as_deref()),
        ("Left Stick", Some("glyphs/pad/left_stick.png"))
    );
    // Nothing bound on the pad: no glyph, and the HUD hides the prompt or falls back.
    assert!(glyphs.glyphs(&map, P0, FIRE.id).is_empty());

    // Back on the keyboard.
    devices.note(&event(
        DeviceId::KEYBOARD,
        RawInputKind::Key {
            key: KeyCode::E,
            pressed: true,
            repeat: false,
        },
    ));
    let changes = devices.drain_changes();
    assert_eq!(glyphs.observe(&changes), vec![P0]);
    assert_eq!(
        glyphs.observe(&changes),
        Vec::<PlayerSlot>::new(),
        "no change twice"
    );
    assert_eq!(glyphs.glyphs(&map, P0, USE.id)[0].label, "E");
}

#[test]
fn glyph_sets_need_a_licence_and_their_own_family() {
    let unlicensed = PAD_ART.replace("CC0-1.0, made for this test", " ");
    assert!(GlyphSet::from_ron(&unlicensed)
        .unwrap_err()
        .to_string()
        .contains("licence"));
    let mixed = PAD_ART.replace("\"Pad:West\"", "\"Key:E\"");
    assert!(GlyphSet::from_ron(&mixed).is_err());
    assert!(GlyphSet::from_ron(&PAD_ART.replace("images", "imagery")).is_err());
}
