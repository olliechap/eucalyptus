//! Style transitions and transforms (UI-08): eased values, delays, reduced motion, and the
//! draw-time placement a `transform` gives everything under an element.

use euc_ui::{
    DrawCmd, Panel, ReactiveCx, Rect, ScreenLayer, UiFrameInput, UiNodeId, UiRootDesc, UiTree,
};

fn tree() -> UiTree {
    UiTree::new(UiRootDesc {
        width: 200.0,
        height: 100.0,
        scale: 1.0,
    })
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx) {
    ui.update(cx, &UiFrameInput::default());
}

/// A 40×20 panel at (10, 10) with a plain black box and `transition`.
fn panel(ui: &mut UiTree, transition: &str) -> UiNodeId {
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    ui.set_style(screen, "padding", "10");
    ui.set_style(screen, "background", "transparent");
    let p = ui.insert(screen, Panel).unwrap();
    for (k, v) in [
        ("width", "40"),
        ("height", "20"),
        ("padding", "0"),
        ("border-radius", "0"),
        ("border-width", "0"),
        ("background", "#000000"),
        ("transition", transition),
    ] {
        ui.set_style(p, k, v);
    }
    p
}

fn shown_red(ui: &UiTree, p: UiNodeId) -> f32 {
    ui.shown_style(p).unwrap().background.r
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn a_colour_eases_over_its_transition() {
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let p = panel(&mut ui, "background 200ms linear");
    frame(&mut ui, &mut cx);
    assert!(!ui.animating(), "the first style does not transition");

    ui.set_style(p, "background", "#ffffff");
    frame(&mut ui, &mut cx);
    // Layout and queries see the new style at once; painting starts from the old one.
    assert!(near(ui.style(p).unwrap().background.r, 1.0));
    assert!(near(shown_red(&ui, p), 0.0));
    assert!(ui.animating());

    let mut seen = Vec::new();
    for _ in 0..4 {
        ui.advance(0.05);
        frame(&mut ui, &mut cx);
        seen.push(shown_red(&ui, p));
    }
    assert!(near(seen[0], 0.25) && near(seen[1], 0.5) && near(seen[2], 0.75));
    assert!(near(seen[3], 1.0));
    assert!(!ui.animating(), "a finished transition is dropped");

    // The painted box follows the shown colour.
    let painted = ui.draw_list().cmds.iter().any(
        |c| matches!(c, DrawCmd::Rect { color, .. } if near(color.r, 1.0) && near(color.g, 1.0)),
    );
    assert!(painted);
}

#[test]
fn delays_easing_and_a_change_mid_flight() {
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let p = panel(&mut ui, "opacity 100ms ease-in 50ms");
    frame(&mut ui, &mut cx);
    ui.set_style(p, "opacity", "0");
    frame(&mut ui, &mut cx);
    ui.advance(0.04);
    frame(&mut ui, &mut cx);
    assert!(
        near(ui.shown_style(p).unwrap().opacity, 1.0),
        "still in its delay"
    );
    ui.advance(0.06);
    frame(&mut ui, &mut cx);
    // Half way through an ease-in: 1 - 0.5³.
    let half = ui.shown_style(p).unwrap().opacity;
    assert!(near(half, 0.875), "{half}");

    // Going back starts from the drawn value, not from the end.
    ui.set_style(p, "opacity", "1");
    frame(&mut ui, &mut cx);
    assert!(near(ui.shown_style(p).unwrap().opacity, half));
    ui.advance(1.0);
    frame(&mut ui, &mut cx);
    assert!(near(ui.shown_style(p).unwrap().opacity, 1.0));
    assert!(!ui.animating());
}

#[test]
fn reduced_motion_disables_transitions() {
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let p = panel(&mut ui, "all 300ms ease-out");
    frame(&mut ui, &mut cx);

    // Turned on mid-flight, a running transition jumps to its end.
    ui.set_style(p, "background", "#ffffff");
    frame(&mut ui, &mut cx);
    assert!(ui.animating());
    ui.set_reduced_motion(true);
    assert!(!ui.animating());
    frame(&mut ui, &mut cx);
    assert!(near(shown_red(&ui, p), 1.0));

    // While on, changes take effect at once.
    ui.set_style(p, "background", "#000000");
    ui.set_style(p, "transform", "translate(5, 0) scale(1.5)");
    frame(&mut ui, &mut cx);
    assert!(!ui.animating());
    let shown = ui.shown_style(p).unwrap();
    assert!(near(shown.background.r, 0.0));
    assert_eq!((shown.translate, shown.scale), ((5.0, 0.0), 1.5));

    ui.set_reduced_motion(false);
    ui.set_style(p, "background", "#ffffff");
    frame(&mut ui, &mut cx);
    assert!(ui.animating(), "off again, transitions run");
}

#[test]
fn a_transform_places_what_the_element_draws() {
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let p = panel(&mut ui, "none");
    let child = ui.insert(p, Panel).unwrap();
    for (k, v) in [
        ("width", "10"),
        ("height", "10"),
        ("padding", "0"),
        ("border-radius", "0"),
        ("border-width", "0"),
        ("background", "#ff0000"),
    ] {
        ui.set_style(child, k, v);
    }
    frame(&mut ui, &mut cx);
    let rects = |ui: &UiTree| -> Vec<Rect> {
        ui.draw_list()
            .cmds
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Rect { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        rects(&ui),
        [
            Rect::new(10.0, 10.0, 40.0, 20.0),
            Rect::new(10.0, 10.0, 10.0, 10.0)
        ]
    );

    // Scaled about the panel's centre (30, 20), then moved; the child goes with it.
    ui.set_style(p, "transform", "translate(4, -2) scale(2)");
    frame(&mut ui, &mut cx);
    assert_eq!(ui.layout_rect(p), Some(Rect::new(10.0, 10.0, 40.0, 20.0)));
    assert_eq!(
        rects(&ui),
        [
            Rect::new(-6.0, -2.0, 80.0, 40.0),
            Rect::new(-6.0, -2.0, 20.0, 20.0)
        ]
    );

    // A transition on `transform` eases the placement.
    ui.set_style(p, "transition", "transform 100ms");
    frame(&mut ui, &mut cx);
    ui.set_style(p, "transform", "none");
    frame(&mut ui, &mut cx);
    ui.advance(0.05);
    frame(&mut ui, &mut cx);
    let shown = ui.shown_style(p).unwrap();
    assert!(near(shown.scale, 1.5) && near(shown.translate.0, 2.0));
}

#[test]
fn layers_keep_their_revision_while_another_changes() {
    let mut ui = tree();
    let mut cx = ReactiveCx::new();
    let p = panel(&mut ui, "none");
    let (_, menu) = ui.push_screen(ScreenLayer::Menu);
    let m = ui.insert(menu, Panel).unwrap();
    ui.set_style(m, "width", "30");
    ui.set_style(m, "height", "30");
    frame(&mut ui, &mut cx);
    let (hud, hud_rev) = ui.layer_list(ScreenLayer::Hud);
    let (menu_list, menu_rev) = ui.layer_list(ScreenLayer::Menu);
    assert!(!hud.is_empty() && !menu_list.is_empty());
    let all = ui.draw_list().cmds.len();
    assert_eq!(all, hud.cmds.len() + menu_list.cmds.len());

    ui.set_style(p, "background", "#ffffff");
    frame(&mut ui, &mut cx);
    assert_ne!(ui.layer_list(ScreenLayer::Hud).1, hud_rev);
    assert_eq!(ui.layer_list(ScreenLayer::Menu).1, menu_rev);
    assert!(ui.layer_list(ScreenLayer::Modal).0.is_empty());
}

#[test]
fn the_reduced_motion_setting_reaches_the_tree() {
    let mut ui = tree();
    let settings = euc_ui::UiSettings::from_settings(|key| {
        (key == euc_ui::REDUCED_MOTION_KEY)
            .then_some(euc_reflect::settings::SettingValue::Bool(true))
    });
    assert!(settings.reduced_motion);
    // No string tables here, so the locale part reports an error; the rest still applies.
    let _ = settings.apply(&mut ui, 1.0);
    assert!(ui.reduced_motion());
}
