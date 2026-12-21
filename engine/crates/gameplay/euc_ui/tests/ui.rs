//! UI runtime acceptance tests: layout, navigation, bindings, screens, input and pixels.

use std::path::Path;

use euc_input::{
    ActionMap, Binding, Control, InputAction, InputContext, PlayerSlot, StickPreview, Trigger,
};
use euc_platform::{DeviceId, MouseButton, PadAxis, PadButton, RawInputEvent, RawInputKind, Side};
use euc_ui::{
    ui_actions, Button, Canvas, Color, Dir, LocKey, Panel, ProgressBar, PropValue, ReactiveCx,
    Rect, ScreenLayer, Slider, StickView, StringTable, Text, TextSource, Toggle, UiAction,
    UiCommand, UiFrameInput, UiInputBridge, UiNodeId, UiRootDesc, UiTree,
};

const P0: PlayerSlot = PlayerSlot(0);

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn tree(w: f32, h: f32) -> UiTree {
    UiTree::new(UiRootDesc {
        width: w,
        height: h,
        scale: 1.0,
    })
}

fn strings() -> StringTable {
    StringTable::from_ron(
        "en",
        r#"{
            "menu.title": "Paused",
            "menu.resume": "Resume",
            "menu.quit": "Quit",
            "hud.height": "Height {$m} m",
        }"#,
    )
    .unwrap()
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx) {
    ui.update(cx, &UiFrameInput::default());
}

#[test]
fn flex_and_grid_layout() {
    let mut ui = tree(400.0, 300.0);
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let row = ui.insert(screen, Panel).unwrap();
    ui.set_style(row, "flex-direction", "row");
    ui.set_style(row, "padding", "10");
    ui.set_style(row, "gap", "5");
    ui.set_style(row, "background", "transparent");
    let a = ui.insert(row, Panel).unwrap();
    ui.set_style(a, "padding", "0");
    ui.set_style(a, "width", "50");
    ui.set_style(a, "height", "20");
    let b = ui.insert(row, Panel).unwrap();
    ui.set_style(b, "padding", "0");
    ui.set_style(b, "flex-grow", "1");
    ui.set_style(b, "height", "20");

    let grid = ui.insert(screen, Panel).unwrap();
    ui.set_style(grid, "display", "grid");
    ui.set_style(grid, "grid-template-columns", "100 1fr");
    ui.set_style(grid, "width", "300");
    ui.set_style(grid, "padding", "0");
    ui.set_style(grid, "gap", "0");
    let cells: Vec<UiNodeId> = (0..4)
        .map(|_| {
            let c = ui.insert(grid, Panel).unwrap();
            ui.set_style(c, "padding", "0");
            ui.set_style(c, "height", "30");
            c
        })
        .collect();
    frame(&mut ui, &mut cx);

    let r = ui.layout_rect(row).unwrap();
    assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 400.0, 40.0));
    assert_eq!(
        ui.layout_rect(a).unwrap(),
        Rect::new(10.0, 10.0, 50.0, 20.0)
    );
    assert_eq!(
        ui.layout_rect(b).unwrap(),
        Rect::new(65.0, 10.0, 325.0, 20.0)
    );
    let g = ui.layout_rect(grid).unwrap();
    assert_eq!(g.y, 40.0, "below the row");
    assert_eq!(
        ui.layout_rect(cells[1]).unwrap(),
        Rect::new(100.0, 40.0, 200.0, 30.0)
    );
    assert_eq!(
        ui.layout_rect(cells[2]).unwrap(),
        Rect::new(0.0, 70.0, 100.0, 30.0)
    );

    // Text is measured by the font: wider text, wider button.
    ui.text_system().add_font("ui", font()).unwrap();
    let short = ui
        .insert(row, Button::new(TextSource::Raw("Go".into())))
        .unwrap();
    let long = ui
        .insert(row, Button::new(TextSource::Raw("Go a long way".into())))
        .unwrap();
    frame(&mut ui, &mut cx);
    let (s, l) = (
        ui.layout_rect(short).unwrap(),
        ui.layout_rect(long).unwrap(),
    );
    assert!(l.w > s.w + 50.0, "{s:?} {l:?}");
    assert!(s.h >= 40.0, "button min-height from the theme");
}

#[test]
fn spatial_navigation_in_a_grid_with_overrides() {
    let mut ui = tree(600.0, 400.0);
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let grid = ui.insert(screen, Panel).unwrap();
    ui.set_style(grid, "display", "grid");
    ui.set_style(grid, "grid-template-columns", "1fr 1fr 1fr");
    ui.set_style(grid, "width", "300");
    let buttons: Vec<UiNodeId> = (0..9)
        .map(|i| {
            let b = ui
                .insert(grid, Button::new(TextSource::Raw(i.to_string())))
                .unwrap();
            ui.set_id(b, &format!("b{i}"));
            b
        })
        .collect();
    frame(&mut ui, &mut cx);

    assert_eq!(
        ui.navigate(Dir::Right),
        Some(buttons[0]),
        "first nav focuses the first"
    );
    assert_eq!(ui.navigate(Dir::Right), Some(buttons[1]));
    assert_eq!(ui.navigate(Dir::Down), Some(buttons[4]));
    assert_eq!(ui.navigate(Dir::Down), Some(buttons[7]));
    assert_eq!(ui.navigate(Dir::Down), Some(buttons[7]), "edge: stays");
    assert_eq!(ui.navigate(Dir::Left), Some(buttons[6]));
    assert_eq!(ui.navigate(Dir::Up), Some(buttons[3]));
    ui.set_disabled(buttons[0], true);
    frame(&mut ui, &mut cx);
    assert_eq!(
        ui.navigate(Dir::Up),
        Some(buttons[1]),
        "disabled is skipped; the nearest above is diagonal"
    );
    ui.focus(buttons[3]);
    ui.set_nav(buttons[3], Dir::Up, buttons[8]);
    assert_eq!(
        ui.navigate(Dir::Up),
        Some(buttons[8]),
        "explicit override wins"
    );
    assert_eq!(ui.find(":focus"), vec![buttons[8]]);
    assert_eq!(ui.find("#b4"), vec![buttons[4]]);

    // Focus is drawn: the focused button gets the theme's focus border.
    frame(&mut ui, &mut cx);
    assert!(ui.style(buttons[8]).unwrap().border_color.a > 0.0);
    assert_eq!(ui.style(buttons[4]).unwrap().border_color.a, 0.0);
}

#[test]
fn bindings_update_only_bound_widgets() {
    let mut ui = tree(400.0, 200.0);
    ui.text_system().add_font("ui", font()).unwrap();
    ui.strings_mut().add(strings());
    ui.strings_mut().set_locale("en").unwrap();
    let mut cx = ReactiveCx::new();
    let height = cx.signal(12_i64);
    let stamina = cx.signal(1.0_f32);
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    let label = ui
        .insert(hud, Text::new(TextSource::Raw(String::new())))
        .unwrap();
    let bar = ui.insert(hud, ProgressBar::new(0.0)).unwrap();
    for i in 0..20 {
        ui.insert(hud, Text::new(TextSource::Raw(format!("static {i}"))))
            .unwrap();
    }
    ui.bind(&cx, label, "text", move |cx| {
        PropValue::Text(TextSource::Loc(
            LocKey::from_id("hud.height"),
            vec![("m".into(), height.get(cx).into())],
        ))
    })
    .unwrap();
    ui.bind(&cx, bar, "value", move |cx| {
        PropValue::Float(stamina.get(cx))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    assert_eq!(ui.label(label).as_deref(), Some("Height 12 m"));
    let before = ui.stats();

    stamina.set(&mut cx, 0.25);
    let out = ui.update(&mut cx, &UiFrameInput::default());
    let after = ui.stats();
    assert!(out.repainted);
    assert_eq!(after.bindings_run - before.bindings_run, 1);
    assert_eq!(
        after.layouts, before.layouts,
        "a bar value does not lay out"
    );
    assert_eq!(
        after.nodes_painted - before.nodes_painted,
        1,
        "only the bar repaints"
    );
    assert_eq!(ui.widget_as::<ProgressBar>(bar).unwrap().value, 0.25);

    height.set(&mut cx, 40);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.label(label).as_deref(), Some("Height 40 m"));
    assert_eq!(ui.stats().bindings_run - after.bindings_run, 1);

    // Nothing changed: nothing runs, nothing repaints.
    let idle = ui.stats();
    let out = ui.update(&mut cx, &UiFrameInput::default());
    assert!(!out.repainted);
    assert_eq!(ui.stats().nodes_painted, idle.nodes_painted);
}

#[test]
fn screens_stack_back_restores_focus_and_hud_stays() {
    let mut ui = tree(400.0, 300.0);
    let mut cx = ReactiveCx::new();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    ui.insert(hud, ProgressBar::new(0.5)).unwrap();
    let (pause, root) = ui.push_screen(ScreenLayer::Menu);
    let resume = ui
        .insert(root, Button::new(LocKey::from_id("menu.resume")))
        .unwrap();
    let options = ui
        .insert(root, Button::new(LocKey::from_id("menu.options")))
        .unwrap();
    ui.set_id(options, "options");
    frame(&mut ui, &mut cx);
    assert!(ui.wants_input());
    ui.navigate(Dir::Down);
    ui.navigate(Dir::Down);
    assert_eq!(ui.focused(), Some(options));
    let out = ui.update(
        &mut cx,
        &UiFrameInput {
            accept: true,
            ..Default::default()
        },
    );
    assert_eq!(out.commands.len(), 1);
    assert_eq!(out.commands[0].id.as_deref(), Some("options"));
    assert_eq!(out.commands[0].action, UiAction::Activated);

    let (dialog, droot) = ui.push_screen(ScreenLayer::Modal);
    let toggle = ui
        .insert(droot, Toggle::new(LocKey::from_id("menu.vsync"), false))
        .unwrap();
    frame(&mut ui, &mut cx);
    assert_eq!(ui.focused(), None);
    assert_eq!(
        ui.navigate(Dir::Down),
        Some(toggle),
        "the modal traps focus"
    );
    assert_eq!(ui.navigate(Dir::Up), Some(toggle));
    let out = ui.update(
        &mut cx,
        &UiFrameInput {
            accept: true,
            ..Default::default()
        },
    );
    assert_eq!(
        out.commands[0].action,
        UiAction::Changed(PropValue::Bool(true))
    );
    assert_eq!(ui.find("Toggle:focus"), vec![toggle]);

    let out = ui.update(
        &mut cx,
        &UiFrameInput {
            back: true,
            ..Default::default()
        },
    );
    assert_eq!(out.commands[0].screen, Some(dialog));
    assert_eq!(out.commands[0].action, UiAction::Closed);
    assert!(!ui.is_alive(toggle));
    assert_eq!(ui.focused(), Some(options), "focus restored on back");
    assert_eq!(ui.back(), Some(pause));
    assert!(!ui.wants_input());
    assert!(!ui.is_alive(resume));
    frame(&mut ui, &mut cx);
    assert_eq!(
        ui.draw_list().stats().0,
        2,
        "the HUD bar and its fill remain"
    );
}

/// Removing the last child of a box after a layout: the only screen, or an absolutely placed
/// box inside a panel. Taffy kept the removed boxes on the emptied box and panicked.
#[test]
fn the_last_screen_or_placed_box_can_go_after_a_layout() {
    let mut ui = tree(400.0, 300.0);
    let mut cx = ReactiveCx::new();
    let (menu, root) = ui.push_screen(ScreenLayer::Menu);
    let resume = ui
        .insert(root, Button::new(LocKey::from_id("menu.resume")))
        .unwrap();
    ui.focus(resume);
    frame(&mut ui, &mut cx);
    let out = ui.update(
        &mut cx,
        &UiFrameInput {
            back: true,
            ..Default::default()
        },
    );
    assert_eq!(out.commands[0].screen, Some(menu));
    assert_eq!(out.commands[0].action, UiAction::Closed);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.draw_list().stats().0, 0);

    // The tree lays out again as before.
    ui.add_style_sheet(".placed { position: absolute; left: 10; top: 20; width: 30; height: 40; }")
        .unwrap();
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(root, Panel).unwrap();
    let placed = ui.insert(panel, Panel).unwrap();
    ui.add_class(placed, "placed");
    frame(&mut ui, &mut cx);
    assert!(ui
        .layout_rect(placed)
        .is_some_and(|r| (r.x, r.y, r.h) == (10.0, 20.0, 40.0)));
    ui.remove(placed);
    frame(&mut ui, &mut cx);
    let again = ui
        .insert(panel, Button::new(LocKey::from_id("menu.quit")))
        .unwrap();
    frame(&mut ui, &mut cx);
    assert!(ui.layout_rect(again).is_some_and(|r| r.w > 0.0));
}

#[test]
fn slider_and_choice_take_left_and_right_pointer_drags() {
    let mut ui = tree(400.0, 200.0);
    let mut cx = ReactiveCx::new();
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let slider = ui
        .insert(
            root,
            Slider::new(LocKey::from_id("opt.volume"), 0.5, 0.0, 1.0, 0.1),
        )
        .unwrap();
    let below = ui
        .insert(root, Button::new(LocKey::from_id("opt.back")))
        .unwrap();
    frame(&mut ui, &mut cx);
    ui.focus(slider);
    let right = UiFrameInput {
        navigate: Some(Dir::Right),
        ..Default::default()
    };
    let out = ui.update(&mut cx, &right);
    assert_eq!(
        out.commands[0].action,
        UiAction::Changed(PropValue::Float(0.6))
    );
    assert_eq!(
        ui.focused(),
        Some(slider),
        "left and right adjust, not move"
    );
    let r = ui.layout_rect(slider).unwrap();
    let (x, y) = (r.right() - 14.0, r.center().1);
    let press = UiFrameInput {
        pointer: Some((x, y)),
        pointer_down: true,
        ..Default::default()
    };
    ui.update(&mut cx, &press);
    let v = ui.widget_as::<Slider>(slider).unwrap().value;
    assert!(v > 0.85, "{v}");
    ui.update(
        &mut cx,
        &UiFrameInput {
            navigate: Some(Dir::Down),
            ..Default::default()
        },
    );
    assert_eq!(ui.focused(), Some(below));
}

#[test]
fn small_menu_draws_to_pixels() {
    let mut ui = tree(240.0, 160.0);
    ui.text_system().add_font("ui", font()).unwrap();
    ui.strings_mut().add(strings());
    ui.strings_mut().set_locale("en").unwrap();
    ui.add_style_sheet(
        r#"
        Screen { align-items: center; justify-content: center; }
        Panel { background: #202020; padding: 12; gap: 8; corner-radius: 0; width: 200; }
        Text { color: #ffffff; font-size: 20; }
        Button { background: #404040; color: #ffffff; corner-radius: 0; }
        Button:focus { border-color: #ffd24a; }
        "#,
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let (_, screen) = ui.push_screen(ScreenLayer::Menu);
    let panel = ui.insert(screen, Panel).unwrap();
    let title = ui
        .insert(panel, Text::new(LocKey::from_id("menu.title")))
        .unwrap();
    let resume = ui
        .insert(panel, Button::new(LocKey::from_id("menu.resume")))
        .unwrap();
    let quit = ui
        .insert(panel, Button::new(LocKey::from_id("menu.quit")))
        .unwrap();
    frame(&mut ui, &mut cx);
    ui.focus(resume);
    frame(&mut ui, &mut cx);

    let list = ui.draw_list();
    let (boxes, glyphs, _, _) = list.stats();
    assert_eq!(boxes, 3, "panel and two buttons");
    assert_eq!(glyphs, "PausedResumeQuit".len());

    let mut canvas = Canvas::new(240, 160, Color::BLACK);
    canvas.draw(list, ui.text().atlas(), ui.images());
    let p = ui.layout_rect(panel).unwrap();
    assert_eq!(p.w, 200.0);
    assert_eq!(p.x, 20.0, "centred");
    // Panel background at its padding.
    assert_eq!(
        canvas.pixel(p.x as u32 + 3, p.y as u32 + 3),
        [32, 32, 32, 255]
    );
    // Outside the panel stays clear.
    assert_eq!(canvas.pixel(2, 2), [0, 0, 0, 255]);
    // The focused button has a gold border, the other does not.
    let r = ui.layout_rect(resume).unwrap();
    assert_eq!(
        canvas.pixel(r.center().0 as u32, r.y as u32),
        [255, 210, 74, 255]
    );
    let q = ui.layout_rect(quit).unwrap();
    assert_eq!(
        canvas.pixel(q.center().0 as u32, q.y as u32),
        [64, 64, 64, 255]
    );
    // Text has ink: bright pixels inside the title and the button labels.
    let t = ui.layout_rect(title).unwrap();
    let ink = canvas.count_not(t, Color::rgba8(32, 32, 32, 255), 40);
    assert!(ink > 40, "title ink {ink}");
    let ink = canvas.count_not(q.inset(4.0), Color::rgba8(64, 64, 64, 255), 40);
    assert!(ink > 30, "label ink {ink}");
    let a11y = ui.accessibility_tree();
    assert!(a11y
        .nodes
        .iter()
        .any(|n| n.label == "Resume" && n.id == a11y.focus));
}

#[test]
fn stick_view_draws_raw_and_processed_positions() {
    let tuning = euc_input::InputTuning::default();
    let preview: StickPreview = tuning.preview(Side::Left, euc_math::Vec2::new(0.1, 0.0));
    assert_eq!(
        preview.processed,
        euc_math::Vec2::ZERO,
        "inside the dead zone"
    );
    let mut ui = tree(200.0, 200.0);
    let mut cx = ReactiveCx::new();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    let view = ui.insert(hud, StickView::new(preview)).unwrap();
    frame(&mut ui, &mut cx);
    let circles = ui
        .draw_list()
        .cmds
        .iter()
        .filter(|c| matches!(c, euc_ui::DrawCmd::Circle { .. }))
        .count();
    assert_eq!(
        circles, 5,
        "travel, inner zone, outer zone, raw dot, processed dot"
    );
    let moved = tuning.preview(Side::Left, euc_math::Vec2::new(0.9, 0.0));
    ui.set_prop(view, "stick", PropValue::Stick(moved));
    frame(&mut ui, &mut cx);
    assert!(ui.widget_as::<StickView>(view).unwrap().preview.processed.x > 0.8);
}

const BUILD_PLACE: InputAction = InputAction::button("build.place");

/// One play frame: the bridge follows the tree, the map takes the mouse events, the tree
/// updates.
fn play_frame(
    map: &mut ActionMap,
    bridge: &mut UiInputBridge,
    ui: &mut UiTree,
    cx: &mut ReactiveCx,
    t: &mut u64,
    events: &[RawInputKind],
) -> Vec<UiCommand> {
    bridge.sync(map, ui.wants_input());
    *t += 16_000_000;
    let events: Vec<_> = events
        .iter()
        .map(|kind| RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns: *t,
            kind: *kind,
        })
        .collect();
    map.process(P0, &events, *t + 1);
    let input = bridge.frame(map, 0.016);
    ui.update(cx, &input).commands
}

/// UI-21: a HUD button is clicked during play with no menu open; the game's own action on the
/// same mouse button still fires, and `pointer_over` tells the game the click was the UI's; a
/// menu opened over the HUD still takes everything.
#[test]
fn a_hud_button_takes_a_click_while_the_game_keeps_its_input() {
    let mut actions = vec![BUILD_PLACE];
    actions.extend(ui_actions());
    let mut map = ActionMap::new(&actions);
    map.push_context(InputContext::new("play", 10).bind(Binding::new(
        BUILD_PLACE.id,
        Control::MouseButton(MouseButton::Left),
        Trigger::Down,
    )));
    let mut bridge = UiInputBridge::new(P0);
    let mut ui = tree(400.0, 300.0);
    let mut cx = ReactiveCx::new();
    let (_, hud) = ui.push_screen(ScreenLayer::Hud);
    let tool = ui
        .insert(hud, Button::new(TextSource::Raw("Wall".into())))
        .unwrap();
    ui.set_style(tool, "width", "100");
    ui.set_style(tool, "height", "40");
    let mut t = 0;
    play_frame(&mut map, &mut bridge, &mut ui, &mut cx, &mut t, &[]);
    let r = ui.layout_rect(tool).unwrap();
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let world = (390.0, 290.0);
    assert!(!r.contains(world.0, world.1));
    assert!(ui.pointer_over(x, y) && ui.widget_under(x, y) == Some(tool));
    assert!(!ui.pointer_over(world.0, world.1) && ui.widget_under(world.0, world.1).is_none());

    let at = |x: f32, y: f32| RawInputKind::MousePosition { x, y };
    let button = |pressed| RawInputKind::MouseButton {
        button: MouseButton::Left,
        pressed,
    };
    // Press and release over the button: it activates, and the game's action fired too.
    let pressed = play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[at(x, y), button(true)],
    );
    assert!(pressed.is_empty());
    assert!(map.pressed(P0, BUILD_PLACE.id), "the game keeps its action");
    assert_eq!(ui.focused(), None, "a HUD press takes no focus");
    let released = play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[button(false)],
    );
    assert_eq!(released.len(), 1, "{released:?}");
    assert_eq!(released[0].node, tool);
    assert_eq!(released[0].action, UiAction::Activated);

    // A click on the world is the game's alone.
    play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[at(world.0, world.1), button(true)],
    );
    assert!(map.pressed(P0, BUILD_PLACE.id));
    let none = play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[button(false)],
    );
    assert!(none.is_empty());

    // A menu over the HUD traps input: the HUD button is out of reach and the game's action
    // does not fire.
    let (menu, page) = ui.push_screen(ScreenLayer::Menu);
    let spacer = ui.insert(page, Panel).unwrap();
    ui.set_style(spacer, "height", "200");
    let resume = ui
        .insert(page, Button::new(TextSource::Raw("Resume".into())))
        .unwrap();
    play_frame(&mut map, &mut bridge, &mut ui, &mut cx, &mut t, &[]);
    assert!(!ui.layout_rect(resume).unwrap().contains(x, y));
    assert!(
        ui.pointer_over(world.0, world.1),
        "an open menu takes every click"
    );
    assert_ne!(ui.widget_under(x, y), Some(tool));
    play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[at(x, y), button(true)],
    );
    assert!(
        !map.pressed(P0, BUILD_PLACE.id),
        "the menu consumes the button"
    );
    let trapped = play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[button(false)],
    );
    assert!(trapped.iter().all(|c| c.node != tool), "{trapped:?}");

    // Closed again, the HUD takes the pointer back.
    ui.pop_screen(menu);
    play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[button(true)],
    );
    let again = play_frame(
        &mut map,
        &mut bridge,
        &mut ui,
        &mut cx,
        &mut t,
        &[button(false)],
    );
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].node, tool);
}

const CLIMB_MOVE: InputAction = InputAction::axis2d("climb.move");

#[test]
fn menu_context_takes_the_stick_from_climbing() {
    let mut actions = vec![CLIMB_MOVE];
    actions.extend(ui_actions());
    let mut map = ActionMap::new(&actions);
    map.push_context(InputContext::new("climb", 10).bind(Binding::new(
        CLIMB_MOVE.id,
        Control::PadStick(Side::Left),
        Trigger::Down,
    )));
    let mut bridge = UiInputBridge::new(P0);
    let ms = 1_000_000_u64;
    let stick = |t: u64, y: f32| {
        vec![
            RawInputEvent {
                device: DeviceId::FIRST_PAD,
                t_ns: t,
                kind: RawInputKind::PadAxis {
                    axis: PadAxis::LeftX,
                    value: 0.0,
                },
            },
            RawInputEvent {
                device: DeviceId::FIRST_PAD,
                t_ns: t,
                kind: RawInputKind::PadAxis {
                    axis: PadAxis::LeftY,
                    value: y,
                },
            },
        ]
    };
    map.process(P0, &stick(ms, -0.9), 2 * ms);
    assert!(map.axis2d(P0, CLIMB_MOVE.id).y < -0.5);

    bridge.sync(&mut map, true);
    map.process(P0, &stick(3 * ms, -0.9), 4 * ms);
    assert_eq!(
        map.axis2d(P0, CLIMB_MOVE.id),
        euc_math::Vec2::ZERO,
        "consumed"
    );
    let first = bridge.frame(&map, 0.016);
    assert_eq!(first.navigate, Some(Dir::Down));
    // Held: no repeat before the delay, then repeats.
    let mut steps = 0;
    for _ in 0..30 {
        if bridge.frame(&map, 0.016).navigate.is_some() {
            steps += 1;
        }
    }
    assert_eq!(steps, 1, "one repeat after 0.4 s within 0.48 s");
    map.process(
        P0,
        &[RawInputEvent {
            device: DeviceId::FIRST_PAD,
            t_ns: 5 * ms,
            kind: RawInputKind::PadButton {
                button: PadButton::South,
                pressed: true,
            },
        }],
        6 * ms,
    );
    assert!(bridge.frame(&map, 0.016).accept);
    assert!(!bridge.frame(&map, 0.016).accept, "accept is an edge");

    bridge.sync(&mut map, false);
    map.process(P0, &stick(7 * ms, -0.9), 8 * ms);
    assert!(
        map.axis2d(P0, CLIMB_MOVE.id).y < -0.5,
        "climbing gets it back"
    );
}

#[test]
fn descendant_selectors_restyle_when_an_ancestor_changes() {
    let mut ui = tree(300.0, 200.0);
    let mut cx = ReactiveCx::new();
    ui.add_style_sheet(
        ".hud Text { color: #ffffff; }\n\
         .hud > Panel > Text { color: #00ff00; }\n\
         Panel:focus Text { color: #ff0000; }",
    )
    .unwrap();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let outer = ui.insert(screen, Panel).unwrap();
    let inner = ui.insert(outer, Panel).unwrap();
    let near = ui
        .insert(outer, Text::new(TextSource::Raw("a".into())))
        .unwrap();
    let deep = ui
        .insert(inner, Text::new(TextSource::Raw("b".into())))
        .unwrap();
    frame(&mut ui, &mut cx);
    let fg = |ui: &UiTree, n: UiNodeId| ui.style(n).unwrap().color;
    let default_fg = Color::parse_hex("#e8eaf0").unwrap();
    assert_eq!((fg(&ui, near), fg(&ui, deep)), (default_fg, default_fg));

    ui.add_class(outer, "hud");
    frame(&mut ui, &mut cx);
    assert_eq!(
        fg(&ui, near),
        Color::WHITE,
        "a class on an ancestor restyles the subtree"
    );
    assert_eq!(
        fg(&ui, deep),
        Color::rgba8(0, 255, 0, 255),
        "the child chain wins"
    );
    assert_eq!(ui.find(".hud Text").len(), 2);
    assert_eq!(ui.find(".hud > Text"), vec![near]);
    assert_eq!(ui.find(".hud > Panel > Text"), vec![deep]);
    assert!(ui.find(".hud >").is_empty(), "a bad selector finds nothing");

    ui.remove_class(outer, "hud");
    frame(&mut ui, &mut cx);
    assert_eq!((fg(&ui, near), fg(&ui, deep)), (default_fg, default_fg));
    assert!(ui.find(".hud Text").is_empty());
}

#[test]
fn inherited_properties_restyle_only_the_changed_subtree() {
    let mut ui = tree(300.0, 200.0);
    let mut cx = ReactiveCx::new();
    ui.add_style_sheet(".big { font-size: 24; }\n.half { font-size: 0.5em; padding: 1em; }")
        .unwrap();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    let a = ui.insert(screen, Panel).unwrap();
    let a_child = ui.insert(a, Panel).unwrap();
    let a_leaf = ui.insert(a_child, Panel).unwrap();
    let b = ui.insert(screen, Panel).unwrap();
    let b_child = ui.insert(b, Panel).unwrap();
    frame(&mut ui, &mut cx);
    let style = |ui: &UiTree, n: UiNodeId| ui.style(n).unwrap().clone();
    // The theme sets the text colour on Screen; everything under it inherits it.
    let fg = Color::parse_hex("#e8eaf0").unwrap();
    assert_eq!(style(&ui, a_leaf).color, fg);
    assert_eq!(style(&ui, a_leaf).font_size, 18.0);

    // Colour is inherited: A's subtree takes it, B's does not, and only A's three restyle.
    let before = ui.stats().nodes_styled;
    ui.set_style(a, "color", "#ff0000");
    frame(&mut ui, &mut cx);
    let red = Color::rgba8(255, 0, 0, 255);
    assert_eq!(style(&ui, a_child).color, red);
    assert_eq!(style(&ui, a_leaf).color, red);
    assert_eq!(style(&ui, b_child).color, fg);
    assert_eq!(ui.stats().nodes_styled - before, 3);

    // A property that is not inherited restyles the one node.
    let before = ui.stats().nodes_styled;
    ui.set_style(a, "background", "#202020");
    frame(&mut ui, &mut cx);
    assert_eq!(ui.stats().nodes_styled - before, 1);
    let panel = Color::parse_hex("#1d2129f0").unwrap();
    assert_eq!(
        style(&ui, a_child).background,
        panel,
        "the theme's, not A's"
    );

    // `inherit` takes any property from the parent.
    ui.set_style(a_child, "background", "inherit");
    frame(&mut ui, &mut cx);
    assert_eq!(style(&ui, a_child).background, style(&ui, a).background);
    ui.set_style(a, "background", "#404040");
    frame(&mut ui, &mut cx);
    assert_eq!(
        style(&ui, a_child).background,
        Color::rgba8(64, 64, 64, 255),
        "a child that takes a property with `inherit` follows it"
    );

    // `em`: in font-size the parent's size, elsewhere the element's own, in any order.
    ui.add_class(b, "big");
    ui.add_class(b_child, "half");
    frame(&mut ui, &mut cx);
    assert_eq!(style(&ui, b_child).font_size, 12.0);
    assert_eq!(style(&ui, b_child).padding.left, 12.0);
    // A change to the parent's size reaches the child's em lengths.
    ui.set_style(b, "font-size", "40");
    frame(&mut ui, &mut cx);
    assert_eq!(style(&ui, b_child).font_size, 20.0);
    assert_eq!(style(&ui, b_child).padding.top, 20.0);
}
