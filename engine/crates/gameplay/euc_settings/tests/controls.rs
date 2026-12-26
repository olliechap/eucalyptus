//! The Controls page's binding rows: listening, saving, conflicts with a swap, locks, and the rows
//! on the Settings screen.

use euc_input::{
    ActionMap, Binding, ConflictChoice, Control, DeviceFamily, InputAction, InputContext,
    PlayerSlot, Trigger,
};
use euc_platform::{DeviceId, KeyCode, RawInputEvent, RawInputKind};
use euc_settings::{
    BindingSlot, Page, PlayerSettings, PlayerSettingsDesc, RebindProgress, ScreenCommand,
    ScreenEffect, ScreenStyle, SessionLocks, SettingsError, SettingsScreen, BINDINGS_LOCK_KEY,
};
use euc_ui::{
    LocKey, ReactiveCx, ScreenLayer, StringTable, TextSource, UiFrameInput, UiRootDesc, UiTree,
};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);
const JUMP: InputAction = InputAction::button("game.jump");
const FIRE: InputAction = InputAction::button("game.fire");

fn map() -> ActionMap {
    let mut map = ActionMap::new(&[JUMP, FIRE]);
    map.push_context(
        InputContext::new("play", 0)
            .bind(Binding::new(
                JUMP.id,
                Control::Key(KeyCode::Space),
                Trigger::Pressed,
            ))
            .bind(Binding::new(
                FIRE.id,
                Control::Key(KeyCode::F),
                Trigger::Pressed,
            )),
    );
    map
}

fn settings() -> PlayerSettings {
    PlayerSettings::open(PlayerSettingsDesc::rows(&["input.look.invert_y"]), None).0
}

fn key(map: &mut ActionMap, t: u64, key: KeyCode) {
    let event = |pressed| RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns: t,
        kind: RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        },
    };
    map.process(P0, &[event(true)], t + MS);
    map.process(P0, &[event(false)], t + 2 * MS);
}

fn first_key(action: euc_input::ActionId) -> BindingSlot {
    BindingSlot {
        action,
        family: DeviceFamily::KeyboardMouse,
        slot: 0,
    }
}

#[test]
fn rebind_row_updates_binding() {
    let mut map = map();
    let mut settings = settings();
    let rows = settings.binding_rows(&map, P0, &[JUMP.id, FIRE.id]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].name, TextSource::key("game.jump"));
    assert_eq!(
        rows[0].cells.len(),
        3,
        "two keyboard slots and one gamepad slot"
    );
    assert_eq!(rows[0].cells[0].text, TextSource::Raw("Space".into()));
    assert_eq!(rows[0].cells[1].text, TextSource::key("settings.bind.none"));

    settings
        .start_rebind(&mut map, P0, first_key(JUMP.id))
        .unwrap();
    assert_eq!(
        settings.poll_rebind(&map).unwrap(),
        Some(RebindProgress::Listening)
    );
    let rows = settings.binding_rows(&map, P0, &[JUMP.id]);
    assert!(rows[0].cells[0].listening);
    assert_eq!(
        rows[0].cells[0].text,
        TextSource::key("settings.bind.listening")
    );

    key(&mut map, 10 * MS, KeyCode::K);
    assert_eq!(
        settings.poll_rebind(&map).unwrap(),
        Some(RebindProgress::Bound(Control::Key(KeyCode::K)))
    );
    assert_eq!(settings.poll_rebind(&map).unwrap(), None, "done");
    assert_eq!(
        map.binding_in_slot(P0, JUMP.id, DeviceFamily::KeyboardMouse, 0),
        Some(Control::Key(KeyCode::K))
    );
    let rows = settings.binding_rows(&map, P0, &[JUMP.id]);
    assert_eq!(rows[0].cells[0].text, TextSource::Raw("K".into()));
    // Saved in the profile: a fresh map with the saved document binds K.
    let saved = settings.store.profile().bindings.clone();
    assert_eq!(saved.keyboard.len(), 1);
    assert_eq!(saved.keyboard[0].action, "game.jump");
    let mut fresh = self::map();
    assert!(fresh.apply_profile(P0, &saved).is_empty());
    assert_eq!(
        fresh.binding_in_slot(P0, JUMP.id, DeviceFamily::KeyboardMouse, 0),
        Some(Control::Key(KeyCode::K))
    );
}

#[test]
fn conflict_offers_swap() {
    let mut map = map();
    let mut settings = settings();
    settings
        .start_rebind(&mut map, P0, first_key(JUMP.id))
        .unwrap();
    key(&mut map, 10 * MS, KeyCode::F);
    assert_eq!(
        settings.poll_rebind(&map).unwrap(),
        Some(RebindProgress::Conflict {
            control: Control::Key(KeyCode::F),
            with: vec![FIRE.id],
        })
    );
    let rows = settings.binding_rows(&map, P0, &[JUMP.id, FIRE.id]);
    assert!(rows[0].conflict && !rows[1].conflict);
    assert!(rows[0].note.is_some());

    let done = settings
        .answer_conflict(&mut map, ConflictChoice::Swap)
        .unwrap();
    assert_eq!(done, RebindProgress::Bound(Control::Key(KeyCode::F)));
    let slot = |action| map.binding_in_slot(P0, action, DeviceFamily::KeyboardMouse, 0);
    assert_eq!(slot(JUMP.id), Some(Control::Key(KeyCode::F)));
    assert_eq!(
        slot(FIRE.id),
        Some(Control::Key(KeyCode::Space)),
        "the other action takes the old key"
    );
    assert_eq!(settings.store.profile().bindings.keyboard.len(), 2);

    // Cancel keeps both as they were.
    settings
        .start_rebind(&mut map, P0, first_key(JUMP.id))
        .unwrap();
    key(&mut map, 20 * MS, KeyCode::Space);
    assert!(matches!(
        settings.poll_rebind(&map).unwrap(),
        Some(RebindProgress::Conflict { .. })
    ));
    let done = settings
        .answer_conflict(&mut map, ConflictChoice::Cancel)
        .unwrap();
    assert_eq!(done, RebindProgress::Canceled);
    let slot = |action| map.binding_in_slot(P0, action, DeviceFamily::KeyboardMouse, 0);
    assert_eq!(slot(JUMP.id), Some(Control::Key(KeyCode::F)));
    assert!(settings.rebinding().is_none());
}

#[test]
fn a_lock_keeps_the_bindings() {
    let mut map = map();
    let mut settings = settings();
    let reason = LocKey::from_id("mode.competitive");
    let mut locks = SessionLocks::new();
    locks.pin(
        BINDINGS_LOCK_KEY,
        euc_reflect::settings::SettingValue::Bool(false),
        reason,
    );
    settings.set_locks(locks);
    let err = settings
        .start_rebind(&mut map, P0, first_key(JUMP.id))
        .unwrap_err();
    assert!(matches!(err, SettingsError::Locked { ref key, .. } if key == BINDINGS_LOCK_KEY));
    let rows = settings.binding_rows(&map, P0, &[JUMP.id]);
    assert!(rows[0].locked);
    assert_eq!(rows[0].note, Some(TextSource::from(reason)));
}

#[test]
fn the_controls_page_draws_the_rows_and_sends_rebinds() {
    let mut map = map();
    let mut settings = settings();
    let mut ui = UiTree::new(UiRootDesc {
        width: 1280.0,
        height: 720.0,
        scale: 1.0,
    });
    ui.add_style_sheet(euc_settings::SCREEN_STYLE).unwrap();
    let mut table = StringTable::new("en");
    for (id, text) in settings.strings() {
        table.insert(&id, text).unwrap();
    }
    table.insert("game.jump", "Jump").unwrap();
    table.insert("game.fire", "Fire").unwrap();
    ui.strings_mut().add(table);
    ui.push_screen(ScreenLayer::Hud);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());

    let state = |settings: &PlayerSettings, map: &ActionMap| {
        let mut state = settings.screen_state(Some(Page::Controls), &[], [Default::default(); 2]);
        state.view.bindings = settings.binding_rows(map, P0, &[JUMP.id, FIRE.id]);
        state
    };
    let run = |screen: &mut SettingsScreen,
               ui: &mut UiTree,
               cx: &mut ReactiveCx,
               state: &euc_settings::ScreenState,
               input: &UiFrameInput| {
        screen.show(ui, state).unwrap();
        ui.update(cx, input)
            .commands
            .iter()
            .filter_map(|c| screen.command(c))
            .collect::<Vec<_>>()
    };
    run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &UiFrameInput::default(),
    );
    let cell = ui.find("#settings-bind-0-0")[0];
    assert_eq!(ui.label(cell).as_deref(), Some("Space"));
    assert_eq!(ui.find(".settings-binding").len(), 2);
    assert!(ui.strings().take_missing().is_empty());

    ui.focus(cell);
    let accept = UiFrameInput {
        accept: true,
        ..UiFrameInput::default()
    };
    let commands = run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &accept,
    );
    assert_eq!(commands, [ScreenCommand::Rebind(first_key(JUMP.id))]);
    let effect = settings.run(commands[0], Page::Controls, &[]).unwrap();
    let ScreenEffect::Rebind(at) = effect else {
        panic!("{effect:?}");
    };
    settings.start_rebind(&mut map, P0, at).unwrap();
    run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &UiFrameInput::default(),
    );
    assert_eq!(
        ui.label(cell).as_deref(),
        Some("Press a control"),
        "set in place"
    );

    // A conflict shows Swap and Cancel, with Swap focused.
    key(&mut map, 10 * MS, KeyCode::F);
    settings.poll_rebind(&map).unwrap();
    run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &UiFrameInput::default(),
    );
    let swap = ui.find("#settings-bind-swap")[0];
    assert_eq!(ui.focused(), Some(swap));
    let commands = run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &accept,
    );
    assert_eq!(commands, [ScreenCommand::Conflict(ConflictChoice::Swap)]);
    let ScreenEffect::Conflict(choice) = settings.run(commands[0], Page::Controls, &[]).unwrap()
    else {
        panic!("a conflict answer");
    };
    settings.answer_conflict(&mut map, choice).unwrap();
    run(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, &map),
        &UiFrameInput::default(),
    );
    assert!(ui.find("#settings-bind-swap").is_empty());
    assert_eq!(
        ui.label(ui.find("#settings-bind-1-0")[0]).as_deref(),
        Some("Space")
    );
}

/// SET-23: a game that asks for two gamepad slots shows both, and each rebinds on its own.
#[test]
fn a_second_pad_button_has_a_slot_of_its_own() {
    use euc_platform::{PadButton, PadMake};
    let mut map = ActionMap::new(&[JUMP, FIRE]);
    let pad = |action: InputAction, button| {
        Binding::new(action.id, Control::Gamepad(button), Trigger::Pressed)
    };
    map.push_context(
        InputContext::new("play", 0)
            .bind(pad(JUMP, PadButton::South))
            .bind(pad(JUMP, PadButton::LeftShoulder))
            .bind(pad(FIRE, PadButton::West)),
    );
    let desc = PlayerSettingsDesc::rows(&["input.look.invert_y"]).with_gamepad_slots(2);
    let mut settings = PlayerSettings::open(desc, None).0;
    settings.pad_make = PadMake::Xbox;
    let shown = |settings: &PlayerSettings, map: &ActionMap| -> Vec<_> {
        settings.binding_rows(map, P0, &[JUMP.id])[0]
            .cells
            .iter()
            .map(|c| c.text.clone())
            .collect()
    };
    let raw = |s: &str| TextSource::Raw(s.into());
    let cells = shown(&settings, &map);
    assert_eq!(cells.len(), 4, "two keyboard slots and two gamepad slots");
    assert_eq!(cells[2..], [raw("A"), raw("LB")]);

    let second = BindingSlot {
        action: JUMP.id,
        family: DeviceFamily::Gamepad,
        slot: 1,
    };
    settings.start_rebind(&mut map, P0, second).unwrap();
    for pressed in [true, false] {
        let button = PadButton::RightShoulder;
        let event = RawInputEvent {
            device: DeviceId::FIRST_PAD,
            t_ns: 50 * MS,
            kind: RawInputKind::PadButton { button, pressed },
        };
        map.process(P0, &[event], 51 * MS);
    }
    assert_eq!(
        settings.poll_rebind(&map).unwrap(),
        Some(RebindProgress::Bound(Control::Gamepad(
            PadButton::RightShoulder
        )))
    );
    assert_eq!(shown(&settings, &map)[2..], [raw("A"), raw("RB")]);
    let saved = &settings.store.profile().bindings;
    assert_eq!(saved.gamepad.len(), 1);
    assert_eq!(saved.gamepad[0].slot, 1);
}
