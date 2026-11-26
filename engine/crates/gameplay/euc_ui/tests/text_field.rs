//! Text entry (UI-02): a text field fed by platform text events through the tree.

use euc_platform::{DeviceId, KeyCode, RawInput, RawInputEvent, RawInputKind};
use euc_ui::{
    Button, Dir, EditKey, PropValue, ReactiveCx, ScreenLayer, TextEdit, TextField, TextInput,
    TextSource, UiAction, UiFrameInput, UiNodeId, UiRootDesc, UiTree,
};

fn setup() -> (UiTree, ReactiveCx, UiNodeId, UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: 400.0,
        height: 300.0,
        scale: 1.0,
    });
    let mut cx = ReactiveCx::new();
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let field = ui
        .insert(root, TextField::new("").with_max_chars(12))
        .unwrap();
    ui.set_id(field, "name");
    let ok = ui
        .insert(root, Button::new(TextSource::Raw("OK".into())))
        .unwrap();
    ui.update(&mut cx, &UiFrameInput::default());
    assert!(ui.focus(field));
    (ui, cx, field, ok)
}

fn text_of(ui: &UiTree, field: UiNodeId) -> String {
    ui.widget_as::<TextField>(field).unwrap().text().to_string()
}

fn edit(ui: &mut UiTree, cx: &mut ReactiveCx, edits: Vec<TextEdit>) -> Vec<UiAction> {
    ui.update(
        cx,
        &UiFrameInput {
            text: edits,
            ..Default::default()
        },
    )
    .commands
    .into_iter()
    .map(|c| c.action)
    .collect()
}

fn key(key: EditKey, select: bool) -> TextEdit {
    TextEdit::Key { key, select }
}

#[test]
fn ime_preedit_then_commit() {
    let (mut ui, mut cx, field, _) = setup();
    // Raw events from the platform, through the converter.
    let mut raw = RawInput::headless();
    raw.push_text(DeviceId::KEYBOARD, 1, "a");
    raw.push_ime_preedit(2, "にほ", Some((6, 6)));
    let mut events = Vec::new();
    raw.drain_until(5, &mut events);
    let mut input = TextInput::new();
    let edits = input.edits(&events, &raw);
    let actions = edit(&mut ui, &mut cx, edits);
    assert_eq!(
        actions,
        [UiAction::Changed(PropValue::Text(TextSource::Raw(
            "a".into()
        )))],
        "a preedit changes nothing yet"
    );
    let w = ui.widget_as::<TextField>(field).unwrap();
    assert_eq!(w.preedit(), Some("にほ"));
    assert_eq!(w.text(), "a");
    assert!(
        ui.text_input_area().is_some(),
        "the IME box goes by the field"
    );

    raw.push_ime_commit(6, "日本");
    raw.push_ime_preedit(6, "", None);
    events.clear();
    raw.drain_until(10, &mut events);
    let actions = edit(&mut ui, &mut cx, input.edits(&events, &raw));
    assert_eq!(
        actions,
        [UiAction::Changed(PropValue::Text(TextSource::Raw(
            "a日本".into()
        )))]
    );
    let w = ui.widget_as::<TextField>(field).unwrap();
    assert_eq!(w.preedit(), None);
    assert_eq!(w.caret(), "a日本".len());
}

#[test]
fn selection_replace() {
    let (mut ui, mut cx, field, _) = setup();
    edit(
        &mut ui,
        &mut cx,
        vec![TextEdit::Insert("hello world".into())],
    );
    // Select "world" with Shift and Left five times, then type over it.
    let mut keys = vec![key(EditKey::End, false)];
    keys.extend((0..5).map(|_| key(EditKey::Left, true)));
    edit(&mut ui, &mut cx, keys);
    assert_eq!(ui.widget_as::<TextField>(field).unwrap().selection(), 6..11);
    edit(&mut ui, &mut cx, vec![TextEdit::Insert("there".into())]);
    assert_eq!(text_of(&ui, field), "hello there");

    // Copy all, paste at the end: the tree's clipboard. The limit cuts the paste short.
    edit(
        &mut ui,
        &mut cx,
        vec![key(EditKey::SelectAll, false), key(EditKey::Copy, false)],
    );
    assert_eq!(ui.clipboard(), "hello there");
    edit(
        &mut ui,
        &mut cx,
        vec![key(EditKey::End, false), key(EditKey::Paste, false)],
    );
    assert_eq!(text_of(&ui, field), "hello thereh", "12 characters at most");
    // Cut a selection, and Backspace and Delete at the edges.
    edit(
        &mut ui,
        &mut cx,
        vec![
            key(EditKey::Home, false),
            key(EditKey::Right, true),
            key(EditKey::Cut, false),
            key(EditKey::Backspace, false),
            key(EditKey::End, false),
            key(EditKey::Delete, false),
            key(EditKey::Backspace, false),
        ],
    );
    assert_eq!(ui.clipboard(), "h");
    assert_eq!(text_of(&ui, field), "ello there");
}

#[test]
fn navigation_leaves_the_field_on_controller() {
    let (mut ui, mut cx, field, ok) = setup();
    // Keyboard: Left arrives as an edit, and the same frame's navigation is not taken.
    edit(&mut ui, &mut cx, vec![TextEdit::Insert("ab".into())]);
    ui.update(
        &mut cx,
        &UiFrameInput {
            navigate: Some(Dir::Left),
            accept: true,
            text: vec![key(EditKey::Left, false), TextEdit::Insert(" ".into())],
            ..Default::default()
        },
    );
    assert_eq!(ui.focused(), Some(field));
    assert_eq!(text_of(&ui, field), "a b");
    // Controller: no text this frame, so the D-pad moves focus out of the field.
    ui.update(
        &mut cx,
        &UiFrameInput {
            navigate: Some(Dir::Down),
            ..Default::default()
        },
    );
    assert_eq!(ui.focused(), Some(ok));
    assert_eq!(ui.text_input_area(), None, "text input goes off");
    // Text sent while a button has focus goes nowhere.
    edit(&mut ui, &mut cx, vec![TextEdit::Insert("x".into())]);
    assert_eq!(text_of(&ui, field), "a b");
    // Back in the field, accept submits it.
    ui.navigate(Dir::Up);
    let out = ui.update(
        &mut cx,
        &UiFrameInput {
            accept: true,
            ..Default::default()
        },
    );
    assert_eq!(out.commands[0].id.as_deref(), Some("name"));
    assert_eq!(out.commands[0].action, UiAction::Activated);
}

#[test]
fn ctrl_shortcuts_are_not_text() {
    let raw = RawInput::headless();
    let ev = |kind| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: 0,
        kind,
    };
    let press = |key, pressed| {
        ev(RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        })
    };
    let events = [
        press(KeyCode::ControlLeft, true),
        press(KeyCode::V, true),
        ev(RawInputKind::Char('v')),
        press(KeyCode::ControlLeft, false),
        press(KeyCode::ShiftLeft, true),
        press(KeyCode::Home, true),
        ev(RawInputKind::Char('Q')),
        ev(RawInputKind::Char('!')),
    ];
    let edits = TextInput::new().edits(&events, &raw);
    assert_eq!(
        edits,
        [
            key(EditKey::Paste, false),
            key(EditKey::Home, true),
            TextEdit::Insert("Q!".into())
        ]
    );
}

#[test]
fn altgr_characters_are_text_not_shortcuts() {
    let raw = RawInput::headless();
    let ev = |kind| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: 0,
        kind,
    };
    let press = |key, pressed| {
        ev(RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        })
    };
    // Windows reports AltGr as Ctrl+Alt; AltGr+Q is `@` on a German layout.
    let events = [
        press(KeyCode::ControlLeft, true),
        press(KeyCode::AltRight, true),
        press(KeyCode::Q, true),
        ev(RawInputKind::Char('@')),
        press(KeyCode::V, true),
        press(KeyCode::AltRight, false),
        press(KeyCode::ControlLeft, false),
    ];
    assert_eq!(
        TextInput::new().edits(&events, &raw),
        [TextEdit::Insert("@".into())]
    );
}

/// UI-17: Alt pressed, then the window loses focus before Alt comes up (Alt-Tab): the release
/// goes to the other app. Back in the window, Ctrl+A still selects all, because losing focus
/// released the modifiers. Without the focus loss the stuck Alt makes Ctrl+A AltGr text.
#[test]
fn modifiers_clear_when_focus_is_lost() {
    let k = |key, pressed| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: euc_platform::now_ns(),
        kind: RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        },
    };
    let ctrl_a = |raw: &mut RawInput| {
        raw.push(k(KeyCode::ControlLeft, true));
        raw.push(k(KeyCode::A, true));
        raw.push(k(KeyCode::A, false));
        raw.push(k(KeyCode::ControlLeft, false));
    };
    let select_all = |edits: &[TextEdit]| {
        edits.iter().any(|e| {
            matches!(
                e,
                TextEdit::Key {
                    key: EditKey::SelectAll,
                    ..
                }
            )
        })
    };
    for lose_focus in [false, true] {
        let (mut ui, mut cx, field, _) = setup();
        edit(&mut ui, &mut cx, vec![TextEdit::Insert("hello".into())]);
        let mut raw = RawInput::headless();
        let mut input = TextInput::new();
        let mut events = Vec::new();
        raw.push(k(KeyCode::AltLeft, true));
        raw.drain_until(u64::MAX, &mut events);
        assert!(input.edits(&events, &raw).is_empty());
        if lose_focus {
            raw.set_window_focused(false);
            raw.set_window_focused(true);
        }
        ctrl_a(&mut raw);
        events.clear();
        raw.drain_until(u64::MAX, &mut events);
        let edits = input.edits(&events, &raw);
        assert_eq!(
            select_all(&edits),
            lose_focus,
            "lose focus {lose_focus}: {edits:?}"
        );
        if lose_focus {
            edit(&mut ui, &mut cx, edits);
            edit(&mut ui, &mut cx, vec![TextEdit::Insert("x".into())]);
            assert_eq!(text_of(&ui, field), "x", "the selection was replaced");
        }
    }
}
