//! The Settings screen in a UI tree: widgets per row, values in place, focus, the countdown,
//! the stick visualiser, commands, styling hooks and a short window.

use std::path::Path;

use euc_math::Vec2;
use euc_platform::{MonitorInfo, Side, VideoMode, WINDOW_MODE_KEY};
use euc_settings::{
    Page, PlayerSettings, PlayerSettingsDesc, RowInput, ScreenCommand, ScreenEffect, ScreenState,
    ScreenStyle, SettingsScreen, SCREEN_STYLE,
};
use euc_ui::{
    Dir, ReactiveCx, ScreenLayer, StringTable, UiCommand, UiFrameInput, UiRootDesc, UiTree,
};

const ROWS: [&str; 9] = [
    WINDOW_MODE_KEY,
    "plat.resolution",
    "settings.preset",
    "snd.master_db",
    "snd.sfx_db",
    "input.look.invert_y",
    "input.pad.dead_zone_shape",
    "input.pad.left_inner",
    "input.pad.right_inner",
];

fn settings() -> PlayerSettings {
    PlayerSettings::open(PlayerSettingsDesc::rows(&ROWS), None).0
}

/// A tree with the engine font, the default screen style, the screen's strings and a HUD.
fn tree(settings: &PlayerSettings, width: f32, height: f32) -> UiTree {
    let mut ui = UiTree::new(UiRootDesc {
        width,
        height,
        scale: 1.0,
    });
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    ui.text_system().load_font(&font).unwrap();
    ui.add_style_sheet(SCREEN_STYLE).unwrap();
    let mut table = StringTable::new("en");
    for (id, text) in settings.strings() {
        table.insert(&id, text).unwrap();
    }
    ui.strings_mut().add(table);
    // A game's HUD sits under its menus.
    ui.push_screen(ScreenLayer::Hud);
    ui
}

fn state(settings: &PlayerSettings, page: Page, monitors: &[MonitorInfo]) -> ScreenState {
    settings.screen_state(Some(page), monitors, [Vec2::ZERO, Vec2::new(0.6, 0.0)])
}

fn monitors() -> Vec<MonitorInfo> {
    let mode = |width, height| VideoMode {
        width,
        height,
        refresh_mhz: 60_000,
        bit_depth: 32,
    };
    vec![MonitorInfo {
        name: "Fake 24".into(),
        width: 1920,
        height: 1080,
        refresh_mhz: Some(60_000),
        scale_factor: 1.0,
        modes: vec![mode(1920, 1080), mode(1280, 720)],
    }]
}

/// Shows `state`, runs one UI frame with `input`, and returns the screen's commands.
fn frame(
    screen: &mut SettingsScreen,
    ui: &mut UiTree,
    cx: &mut ReactiveCx,
    state: &ScreenState,
    input: &UiFrameInput,
) -> Vec<ScreenCommand> {
    screen.show(ui, state).unwrap();
    let out = ui.update(cx, input);
    out.commands
        .iter()
        .filter_map(|c| screen.command(c))
        .collect()
}

#[test]
fn a_page_has_a_widget_per_row_tabs_and_the_stick_visualiser() {
    let settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let state = state(&settings, Page::Controls, &[]);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &state,
        &UiFrameInput::default(),
    );
    assert!(screen.is_open());
    assert_eq!(screen.row_nodes().len(), state.view.rows.len());
    assert!(screen.stick_view().is_some());
    assert_eq!(ui.find(".settings-tab").len(), state.view.pages.len());
    let kinds: Vec<&str> = screen
        .row_nodes()
        .iter()
        .filter_map(|n| ui.widget(*n).map(|w| w.type_name()))
        .collect();
    for kind in ["Toggle", "Slider", "Choice"] {
        assert!(kinds.contains(&kind), "{kind}");
    }
    assert!(ui.strings().take_missing().is_empty());
    // The open page's tab has focus and its own class.
    let current = ui.find(".settings-tab-current");
    assert_eq!(current.len(), 1);
    assert_eq!(ui.focused(), Some(current[0]));
    assert_eq!(ui.label(current[0]).as_deref(), Some("Controls"));
    assert_eq!(
        ui.label(ui.find("#settings-back")[0]).as_deref(),
        Some("Back")
    );

    // A page without dead-zone rows has no visualiser.
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &state_audio(&settings),
        &UiFrameInput::default(),
    );
    assert!(screen.stick_view().is_none());
}

fn state_audio(settings: &PlayerSettings) -> ScreenState {
    state(settings, Page::Audio, &[])
}

#[test]
fn an_edit_comes_back_as_a_command_and_the_value_changes_in_place() {
    let mut settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let audio = state_audio(&settings);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &audio,
        &UiFrameInput::default(),
    );
    // Left on the master volume (at 100%) asks for 95%.
    let master = audio
        .view
        .rows
        .iter()
        .position(|r| r.key == "snd.master_db")
        .unwrap();
    let node = screen.row_node(master).unwrap();
    ui.focus(node);
    let left = UiFrameInput {
        navigate: Some(Dir::Left),
        ..UiFrameInput::default()
    };
    let commands = frame(&mut screen, &mut ui, &mut cx, &audio, &left);
    let edit = ScreenCommand::Edit {
        row: master,
        input: RowInput::Float(95.0),
    };
    assert_eq!(commands, [edit]);
    assert_eq!(
        settings.run(edit, Page::Audio, &[]).unwrap(),
        ScreenEffect::Changed
    );
    // Only the value changed, so the row was not built again: the list keeps its scroll and
    // the row its focus.
    let audio = state_audio(&settings);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &audio,
        &UiFrameInput::default(),
    );
    assert_eq!(screen.built(), Some(&audio.view));
    assert_eq!(screen.row_node(master), Some(node));
    assert_eq!(screen.focused_row(&ui), Some(master));
    // A tab asks for its page.
    let tab = ui.find("#settings-page-graphics")[0];
    ui.focus(tab);
    let accept = UiFrameInput {
        accept: true,
        ..UiFrameInput::default()
    };
    assert_eq!(
        frame(&mut screen, &mut ui, &mut cx, &audio, &accept),
        [ScreenCommand::Page(Page::Graphics)]
    );
}

#[test]
fn a_rebuild_keeps_focus_on_the_row_that_had_it() {
    let mut settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let graphics = state(&settings, Page::Graphics, &[]);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &graphics,
        &UiFrameInput::default(),
    );
    let preset = 0;
    let node = screen.row_node(preset).unwrap();
    ui.focus(node);
    // The Low preset changes the value in place; an edited effects row brings Custom under the
    // preset, so the layout changes and the page is built again.
    let low = ScreenCommand::Edit {
        row: preset,
        input: RowInput::Index(0),
    };
    settings.run(low, Page::Graphics, &[]).unwrap();
    let in_place = state(&settings, Page::Graphics, &[]);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &in_place,
        &UiFrameInput::default(),
    );
    assert_eq!(screen.row_node(preset), Some(node));
    settings
        .store
        .set(
            "vfx.tier",
            euc_reflect::settings::SettingValue::Text("high".into()),
        )
        .unwrap();
    let changed = state(&settings, Page::Graphics, &[]);
    assert!(changed.view.rows[preset].note.is_some());
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &changed,
        &UiFrameInput::default(),
    );
    assert_eq!(screen.built(), Some(&changed.view));
    assert_ne!(screen.row_node(preset), Some(node), "built again");
    assert_eq!(screen.focused_row(&ui), Some(preset));
}

#[test]
fn a_display_change_shows_the_countdown_with_keep_focused() {
    let mut settings = settings();
    let monitors = monitors();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let display = state(&settings, Page::Display, &monitors);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &display,
        &UiFrameInput::default(),
    );
    let windowed = ScreenCommand::Edit {
        row: 0,
        input: RowInput::Index(0),
    };
    assert!(matches!(
        settings.run(windowed, Page::Display, &monitors).unwrap(),
        ScreenEffect::Display(_)
    ));
    settings.tick(2.2);
    let waiting = state(&settings, Page::Display, &monitors);
    assert!(waiting.view.confirming);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &waiting,
        &UiFrameInput::default(),
    );
    let keep = ui.find("#settings-keep")[0];
    assert_eq!(ui.focused(), Some(keep));
    let confirm = ui.find(".settings-confirm Text")[0];
    assert_eq!(
        ui.label(confirm).as_deref(),
        Some("Keep this display mode? It goes back in 13 s.")
    );
    let accept = UiFrameInput {
        accept: true,
        ..UiFrameInput::default()
    };
    assert_eq!(
        frame(&mut screen, &mut ui, &mut cx, &waiting, &accept),
        [ScreenCommand::KeepDisplay]
    );
    assert!(ui.find("#settings-revert").len() == 1);
}

#[test]
fn the_stick_follows_the_focused_dead_zone_row() {
    let settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let controls = state(&settings, Page::Controls, &[]);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &controls,
        &UiFrameInput::default(),
    );
    let stick = screen.stick_view().unwrap();
    let label = ui.find(".settings-stick-label")[0];
    assert!(ui.label(label).unwrap().starts_with("Left stick"));
    let right = controls
        .view
        .rows
        .iter()
        .position(|r| r.stick == Some(Side::Right))
        .unwrap();
    ui.focus(screen.row_node(right).unwrap());
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &controls,
        &UiFrameInput::default(),
    );
    assert!(ui.label(label).unwrap().starts_with("Right stick"));
    let shown = ui.widget_as::<euc_ui::StickView>(stick).map(|w| w.preview);
    assert_eq!(shown, Some(controls.sticks[1]));
}

#[test]
fn back_and_the_ui_back_action_leave_and_other_screens_are_ignored() {
    let settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let audio = state_audio(&settings);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &audio,
        &UiFrameInput::default(),
    );
    // The back action pops the screen: the screen forgets its widgets.
    let back = UiFrameInput {
        back: true,
        ..UiFrameInput::default()
    };
    assert_eq!(
        frame(&mut screen, &mut ui, &mut cx, &audio, &back),
        [ScreenCommand::Back]
    );
    assert!(!screen.is_open());
    assert!(screen.row_nodes().is_empty());
    // Back's button says the same; Close pops the screen.
    screen.show(&mut ui, &audio).unwrap();
    let id = screen.screen();
    ui.focus(ui.find("#settings-back")[0]);
    let accept = UiFrameInput {
        accept: true,
        ..UiFrameInput::default()
    };
    let out = ui.update(&mut cx, &accept);
    let commands: Vec<_> = out
        .commands
        .iter()
        .filter_map(|c| screen.command(c))
        .collect();
    assert_eq!(commands, [ScreenCommand::Back]);
    screen.close(&mut ui);
    assert!(!screen.is_open());
    assert_eq!(ui.top_screen(ScreenLayer::Menu), None);
    // A command from another screen is not the screen's.
    let (other, root) = ui.push_screen(ScreenLayer::Menu);
    assert_ne!(Some(other), id);
    screen.show(&mut ui, &audio).unwrap();
    let foreign = UiCommand {
        screen: Some(other),
        node: root,
        id: Some(euc_settings::BACK_ID.into()),
        action: euc_ui::UiAction::Activated,
    };
    assert_eq!(screen.command(&foreign), None);
}

#[test]
fn the_game_names_the_classes() {
    let settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let style = ScreenStyle {
        fill: "fill".into(),
        panel: "menu settings".into(),
        title: "big".into(),
        tab: "tab".into(),
        row: "setting".into(),
        ..ScreenStyle::default()
    };
    let mut screen = SettingsScreen::new(style);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &state(&settings, Page::Controls, &[]),
        &UiFrameInput::default(),
    );
    assert_eq!(ui.find(".fill > .menu").len(), 1);
    assert_eq!(ui.find(".fill > .settings").len(), 1);
    assert_eq!(ui.find(".settings > .big").len(), 1);
    assert_eq!(ui.find(".tab").len(), 4);
    assert_eq!(ui.find(".setting").len(), screen.row_nodes().len());
    assert!(ui.find(".settings-tab").is_empty());
}

#[test]
fn the_default_style_fits_a_short_window_with_back_on_screen() {
    let settings = settings();
    let (w, h) = (960.0, 540.0);
    let mut ui = tree(&settings, w, h);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    for page in [Page::Audio, Page::Controls] {
        let state = state(&settings, page, &[]);
        frame(
            &mut screen,
            &mut ui,
            &mut cx,
            &state,
            &UiFrameInput::default(),
        );
        frame(
            &mut screen,
            &mut ui,
            &mut cx,
            &state,
            &UiFrameInput::default(),
        );
        let back = ui.find("#settings-back")[0];
        let rect = ui.layout_rect(back).unwrap();
        assert!(
            rect.y >= 0.0 && rect.bottom() <= h,
            "{page:?}: Back at {rect:?}"
        );
        let tab = ui.find(".settings-tab")[0];
        assert!(ui.layout_rect(tab).unwrap().y >= 0.0, "{page:?}");
        // The default style styles the panel.
        let panel = ui.find(".settings-panel")[0];
        assert!(ui.style(panel).unwrap().background.a > 0.5);
    }
}

#[test]
fn the_screen_draws_in_a_bitmap_font_the_game_loads() {
    let settings = settings();
    let mut ui = tree(&settings, 1280.0, 720.0);
    let mut cx = ReactiveCx::new();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let audio = state(&settings, Page::Audio, &[]);
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &audio,
        &UiFrameInput::default(),
    );
    // The game loads its font after start-up and styles every widget with it.
    let (desc, image) = euc_ui::sample_bitmap_font();
    ui.text_system()
        .add_bitmap_font("game-pixel", desc, &image)
        .unwrap();
    ui.add_style_sheet("* { font-family: game-pixel; }")
        .unwrap();
    frame(
        &mut screen,
        &mut ui,
        &mut cx,
        &audio,
        &UiFrameInput::default(),
    );
    let glyphs: Vec<euc_ui::Rect> = ui
        .draw_list()
        .cmds
        .iter()
        .filter_map(|cmd| match cmd {
            euc_ui::DrawCmd::Glyph { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert!(glyphs.len() > 20, "{} glyphs", glyphs.len());
    for r in &glyphs {
        assert!(
            r.w % 8.0 == 0.0 && r.w == r.h,
            "a whole multiple of the cell: {r:?}"
        );
        assert_eq!((r.x.fract(), r.y.fract()), (0.0, 0.0), "{r:?}");
    }
}
