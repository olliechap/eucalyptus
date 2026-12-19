//! HUD widgets: each lays out, binds to signals and draws (on the CPU canvas).

use std::path::Path;

use euc_input::{Control, DeviceFamily};
use euc_platform::{KeyCode, PadButton};
use euc_reflect::settings::SettingValue;
use euc_ui::{
    control_label, Canvas, Color, Compass, DrawCmd, Fade, FontId, MeasureCx, Meter, Panel, Prompt,
    PropValue, ReactiveCx, Rect, RingMeter, ScreenLayer, Strings, Style, Subtitle,
    SubtitleSettings, Text, TextSource, TextSystem, Toast, ToastFeed, UiFrameInput, UiNodeId,
    UiRootDesc, UiSettings, UiTree, Widget,
};

fn font() -> Vec<u8> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf");
    std::fs::read(path).expect("engine font")
}

fn hud(w: f32, h: f32) -> (UiTree, UiNodeId) {
    let mut ui = UiTree::new(UiRootDesc {
        width: w,
        height: h,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font()).unwrap();
    let (_, screen) = ui.push_screen(ScreenLayer::Hud);
    ui.set_style(screen, "align-items", "start");
    ui.set_style(screen, "gap", "4");
    (ui, screen)
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx) {
    ui.update(cx, &UiFrameInput::default());
}

fn raw(text: &str) -> TextSource {
    TextSource::Raw(text.into())
}

fn canvas(ui: &UiTree, w: u32, h: u32) -> Canvas {
    let mut canvas = Canvas::new(w, h, Color::BLACK);
    canvas.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    canvas
}

#[test]
fn prompt_shows_the_bound_control_and_follows_a_rebind() {
    let (mut ui, screen) = hud(320.0, 80.0);
    let mut cx = ReactiveCx::new();
    let bound = cx.signal(vec![
        Control::Key(KeyCode::E),
        Control::Gamepad(PadButton::West),
    ]);
    let device = cx.signal(DeviceFamily::KeyboardMouse);
    let prompt = ui
        .insert(screen, Prompt::new(raw("Climb"), raw("")))
        .unwrap();
    ui.bind(&cx, prompt, "control", move |cx| {
        PropValue::Text(control_label(&bound.get(cx), device.get(cx)))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let widget = ui.widget_as::<Prompt>(prompt).unwrap();
    assert_eq!(widget.control, raw("E"));
    let keyboard = ui.layout_rect(prompt).unwrap();
    assert!(keyboard.w > 40.0 && keyboard.h >= 18.0, "{keyboard:?}");
    let (boxes, glyphs, _, _) = ui.draw_list().stats();
    assert_eq!(boxes, 1, "the key cap");
    assert_eq!(glyphs, "EClimb".len());

    // The player picks up a pad: the cap shows the pad binding and the prompt widens.
    device.set(&mut cx, DeviceFamily::Gamepad);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.widget_as::<Prompt>(prompt).unwrap().control, raw("West"));
    assert!(ui.layout_rect(prompt).unwrap().w > keyboard.w);
    // A rebind shows at once.
    bound.set(&mut cx, vec![Control::Gamepad(PadButton::North)]);
    frame(&mut ui, &mut cx);
    assert_eq!(
        ui.widget_as::<Prompt>(prompt).unwrap().control,
        raw("North")
    );

    let wasd = Control::Composite2D {
        up: Box::new(Control::Key(KeyCode::W)),
        down: Box::new(Control::Key(KeyCode::S)),
        left: Box::new(Control::Key(KeyCode::A)),
        right: Box::new(Control::Key(KeyCode::D)),
    };
    assert_eq!(
        control_label(&[wasd], DeviceFamily::Gamepad),
        raw("W/A/S/D"),
        "falls back to any family"
    );
    assert_eq!(control_label(&[], DeviceFamily::Gamepad), raw(""));
}

#[test]
fn meter_switches_colour_below_its_threshold() {
    let (mut ui, screen) = hud(200.0, 40.0);
    ui.add_style_sheet(
        "Meter { width: 100; min-width: 0; height: 10; corner-radius: 0; background: #202020; \
         accent-color: #00ff00; alert-color: #ff0000; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let stamina = cx.signal(0.8_f32);
    let meter = ui.insert(screen, Meter::new(1.0, 0.25)).unwrap();
    ui.bind(&cx, meter, "value", move |cx| {
        PropValue::Float(stamina.get(cx))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(meter).unwrap();
    assert_eq!((r.w, r.h), (100.0, 10.0));
    let c = canvas(&ui, 200, 40);
    let y = (r.y + 5.0) as u32;
    assert_eq!(
        c.pixel(r.x as u32 + 10, y),
        [0, 255, 0, 255],
        "full: accent"
    );
    assert_eq!(c.pixel(r.x as u32 + 90, y), [32, 32, 32, 255], "the track");

    let before = ui.stats();
    stamina.set(&mut cx, 0.1);
    frame(&mut ui, &mut cx);
    assert!(ui.widget_as::<Meter>(meter).unwrap().is_low());
    assert_eq!(
        ui.stats().layouts,
        before.layouts,
        "a value does not lay out"
    );
    assert_eq!(ui.stats().nodes_painted - before.nodes_painted, 1);
    let c = canvas(&ui, 200, 40);
    assert_eq!(c.pixel(r.x as u32 + 5, y), [255, 0, 0, 255], "low: alert");
    assert_eq!(c.pixel(r.x as u32 + 20, y), [32, 32, 32, 255]);
}

#[test]
fn toast_fades_in_holds_and_fades_out() {
    let fade = Fade {
        fade_in: 0.2,
        hold: 1.0,
        fade_out: 0.5,
    };
    assert_eq!(fade.alpha(0.1), 0.5);
    assert_eq!(fade.alpha(0.7), 1.0);
    assert!((fade.alpha(1.45) - 0.5).abs() < 1e-5);
    assert_eq!(fade.alpha(1.7), 0.0);

    let (mut ui, screen) = hud(240.0, 60.0);
    let mut cx = ReactiveCx::new();
    let mut feed = ToastFeed::new(&mut cx, fade);
    let toast = ui.insert(screen, Toast::new(raw(""))).unwrap();
    feed.bind(&mut ui, &cx, toast).unwrap();
    frame(&mut ui, &mut cx);
    assert!(ui.draw_list().is_empty(), "nothing to show");

    feed.push(raw("Checkpoint"));
    feed.push(raw("Saved"));
    feed.tick(&mut cx, 0.0);
    feed.tick(&mut cx, 0.1);
    frame(&mut ui, &mut cx);
    let t = ui.widget_as::<Toast>(toast).unwrap();
    assert_eq!((t.text.clone(), t.alpha), (raw("Checkpoint"), 0.5));
    let half = background_alpha(&ui);
    feed.tick(&mut cx, 0.5);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.widget_as::<Toast>(toast).unwrap().alpha, 1.0);
    let full = background_alpha(&ui);
    assert!((half * 2.0 - full).abs() < 1e-4, "{half} {full}");
    assert!(ui.layout_rect(toast).unwrap().w > 50.0);

    // Past the fade out the first message is gone; the next tick shows the second.
    feed.tick(&mut cx, 2.0);
    frame(&mut ui, &mut cx);
    assert!(!feed.is_showing());
    assert!(ui.draw_list().is_empty());
    feed.tick(&mut cx, 0.1);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.widget_as::<Toast>(toast).unwrap().text, raw("Saved"));
    assert_eq!(feed.queued(), 0);
}

fn background_alpha(ui: &UiTree) -> f32 {
    ui.draw_list()
        .cmds
        .iter()
        .find_map(|c| match c {
            DrawCmd::RoundedRect { color, .. } => Some(color.a),
            _ => None,
        })
        .expect("a box")
}

#[test]
fn subtitle_follows_the_player_settings() {
    let (mut ui, screen) = hud(400.0, 200.0);
    let mut cx = ReactiveCx::new();
    let line = cx.signal(raw("Hold on to the rail."));
    let subtitle = ui
        .insert(screen, Subtitle::new(raw("Lachie"), raw("")))
        .unwrap();
    ui.bind(&cx, subtitle, "text", move |cx| {
        PropValue::Text(line.get(cx))
    })
    .unwrap();
    ui.set_prop(subtitle, "speaker-color", PropValue::Color(Color::WHITE));
    frame(&mut ui, &mut cx);
    let with_name = ui.layout_rect(subtitle).unwrap();
    let (boxes, glyphs, _, _) = ui.draw_list().stats();
    assert_eq!(boxes, 1, "the background box");
    assert_eq!(glyphs, "LachieHoldontotherail.".len());

    let no_names = SubtitleSettings {
        speaker_names: false,
        ..SubtitleSettings::default()
    };
    no_names.apply(&mut ui, subtitle);
    frame(&mut ui, &mut cx);
    let small = ui.layout_rect(subtitle).unwrap();
    assert!(small.h < with_name.h, "no name line");

    let settings = SubtitleSettings::from_settings(|key| match key {
        "ui.subtitles.speaker_names" => Some(SettingValue::Bool(false)),
        "ui.subtitles.size" => Some(SettingValue::Int(200)),
        "ui.subtitles.background" => Some(SettingValue::Int(0)),
        _ => None,
    });
    assert_eq!(settings.size, 2.0);
    assert_eq!(settings.background, 0.0);
    assert!(settings.enabled, "missing keys keep their defaults");
    settings.apply(&mut ui, subtitle);
    frame(&mut ui, &mut cx);
    let big = ui.layout_rect(subtitle).unwrap();
    assert!(big.h > small.h * 1.5, "double size: {small:?} {big:?}");
    let (boxes, glyphs, _, _) = ui.draw_list().stats();
    assert_eq!(boxes, 0, "no box at 0% background");
    assert_eq!(glyphs, "Holdontotherail.".len(), "no speaker name");

    // Speaker colours: the name takes the speaker's colour.
    let colours = SubtitleSettings {
        speaker_colors: true,
        ..SubtitleSettings::default()
    };
    colours.apply(&mut ui, subtitle);
    frame(&mut ui, &mut cx);
    let first_glyph = ui.draw_list().cmds.iter().find_map(|c| match c {
        DrawCmd::Glyph { color, .. } => Some(*color),
        _ => None,
    });
    assert_eq!(first_glyph, Some(Color::WHITE));

    // Subtitles off: nothing drawn, and no text space taken (the style's padding stays).
    ui.set_prop(subtitle, "enabled", PropValue::Bool(false));
    frame(&mut ui, &mut cx);
    assert!(ui.draw_list().is_empty());
    assert_eq!(ui.layout_rect(subtitle).unwrap().h, 12.0);
}

#[test]
fn compass_moves_marks_with_heading_and_clamps_the_target() {
    let (mut ui, screen) = hud(400.0, 60.0);
    ui.add_style_sheet("Compass { width: 200; min-width: 0; height: 30; padding: 0; }")
        .unwrap();
    let mut cx = ReactiveCx::new();
    let heading = cx.signal(0.0_f32);
    let waypoint = cx.signal(30.0_f32);
    let compass = Compass::new(90.0)
        .with_mark(0.0, Some(raw("N")))
        .with_mark(90.0, None);
    assert_eq!(compass.offset(45.0), 0.5);
    assert_eq!(compass.offset(-45.0), -0.5);
    assert_eq!(compass.offset(315.0), -0.5, "bearings wrap");
    let node = ui.insert(screen, compass).unwrap();
    ui.bind(&cx, node, "heading", move |cx| {
        PropValue::Float(heading.get(cx))
    })
    .unwrap();
    ui.bind(&cx, node, "target", move |cx| {
        PropValue::Float(waypoint.get(cx))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let area = ui.layout_rect(node).unwrap();
    assert_eq!((area.w, area.h), (200.0, 30.0));
    let marker = |ui: &UiTree| {
        ui.draw_list().cmds.iter().find_map(|c| match c {
            DrawCmd::Circle { center, .. } => Some(center.0),
            _ => None,
        })
    };
    let mid = area.x + 100.0;
    let x = marker(&ui).expect("target marker");
    assert!((x - (mid + 30.0 / 90.0 * 200.0)).abs() < 0.01, "{x}");
    let (_, labels, _, _) = ui.draw_list().stats();
    assert_eq!(labels, 1, "N in view");

    // Turn to face east: N leaves the bar and the waypoint behind sticks to the left edge.
    heading.set(&mut cx, 90.0);
    waypoint.set(&mut cx, 300.0);
    frame(&mut ui, &mut cx);
    let (_, labels, _, _) = ui.draw_list().stats();
    assert_eq!(labels, 0);
    let w = ui.widget_as::<Compass>(node).unwrap();
    let radius = 30.0 * 0.2;
    let (x, clamped) = w.target_x(area, radius).unwrap();
    assert!(clamped && (x - (area.x + radius)).abs() < 1e-4, "{x}");
    assert_eq!(marker(&ui), Some(x));
    assert_eq!(w.value().as_deref(), Some("90"));
    let clip = ui.draw_list().cmds.get(1);
    assert_eq!(
        clip,
        Some(&DrawCmd::PushClip(area)),
        "after the background, a clip"
    );
    ui.set_prop(node, "has-target", PropValue::Bool(false));
    frame(&mut ui, &mut cx);
    assert_eq!(marker(&ui), None);
}

#[test]
fn layout_debug_view_outlines_every_box() {
    let (mut ui, screen) = hud(200.0, 100.0);
    let mut cx = ReactiveCx::new();
    ui.insert(screen, Meter::new(0.5, 0.2)).unwrap();
    ui.insert(screen, Toast::new(raw("x"))).unwrap();
    frame(&mut ui, &mut cx);
    let plain = ui.draw_list().len();
    let settings = UiSettings::from_settings(|key| {
        (key == "ui.debug.layout").then_some(SettingValue::Bool(true))
    });
    assert!(settings.debug_layout);
    // No string tables here, so the locale part reports an error; the debug view still applies.
    let _ = settings.apply(&mut ui, 1.0);
    let out = ui.update(&mut cx, &UiFrameInput::default());
    assert!(out.repainted);
    let outlines = ui
        .draw_list()
        .cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::RoundedRect { color, border_width, .. } if color.a == 0.0 && *border_width == 1.0))
        .count();
    assert_eq!(outlines, 3, "the screen and its two widgets");
    assert_eq!(ui.draw_list().len(), plain + 3);
    let r: Rect = ui.layout_rect(screen).unwrap();
    assert_eq!((r.w, r.h), (200.0, 100.0));
}

#[test]
fn ring_meter_fills_clockwise_from_the_top_and_turns_alert_below_its_threshold() {
    let (mut ui, screen) = hud(120.0, 120.0);
    ui.add_style_sheet(
        "RingMeter { width: 100; height: 100; stroke-width: 10; border-color: #404040; \
         accent-color: #00ff00; alert-color: #ff0000; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let stamina = cx.signal(0.25_f32);
    let ring = ui.insert(screen, RingMeter::new(1.0, 0.2)).unwrap();
    ui.bind(&cx, ring, "value", move |cx| {
        PropValue::Float(stamina.get(cx))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(ring).unwrap();
    assert_eq!((r.w, r.h), (100.0, 100.0));
    let (cx0, cy0) = r.center();
    // A point on the middle of the band at a clock angle in degrees (0 is 12 o'clock).
    let at = |deg: f32| {
        let t = deg.to_radians();
        ((cx0 + 45.0 * t.sin()) as u32, (cy0 - 45.0 * t.cos()) as u32)
    };
    let c = canvas(&ui, 120, 120);
    let px = |c: &Canvas, deg: f32| {
        let (x, y) = at(deg);
        c.pixel(x, y)
    };
    let (green, red, track) = ([0, 255, 0, 255], [255, 0, 0, 255], [64, 64, 64, 255]);
    assert_eq!(px(&c, 10.0), green, "a quarter: from the top");
    assert_eq!(px(&c, 80.0), green, "to three o'clock");
    assert_eq!(px(&c, 135.0), track, "the rest is the track");
    assert_eq!(px(&c, 270.0), track);
    assert_eq!(px(&c, 350.0), track, "anticlockwise of the top is empty");
    assert_eq!(
        c.pixel(cx0 as u32, cy0 as u32),
        [0, 0, 0, 255],
        "the middle is clear"
    );
    assert_eq!(
        c.pixel(r.x as u32 + 1, r.y as u32 + 1),
        [0, 0, 0, 255],
        "outside the band"
    );
    let a11y = ui.accessibility_tree().nodes;
    assert!(a11y.iter().any(|n| n.value.as_deref() == Some("0.25")));

    stamina.set(&mut cx, 0.1);
    frame(&mut ui, &mut cx);
    assert!(ui.widget_as::<RingMeter>(ring).unwrap().is_low());
    let c = canvas(&ui, 120, 120);
    assert_eq!(px(&c, 15.0), red, "low: alert");
    assert_eq!(px(&c, 80.0), track);

    stamina.set(&mut cx, 1.0);
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 120, 120);
    for deg in [0.0, 90.0, 180.0, 270.0, 359.0] {
        assert_eq!(px(&c, deg), green, "full at {deg}");
    }
    stamina.set(&mut cx, 0.0);
    frame(&mut ui, &mut cx);
    let arcs = ui
        .draw_list()
        .cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Arc { .. }))
        .count();
    assert_eq!(arcs, 1, "empty: the track only");
}

#[test]
fn text_shadow_is_soft_and_under_every_glyph() {
    let (mut ui, screen) = hud(200.0, 60.0);
    ui.add_style_sheet(
        // Hinted glyphs: the coverage atlas's tent-filtered shadows (field glyphs' shadows are
        // in `tests/fields.rs`).
        ".hud Text { color: #ffffff; font-size: 28; text-shadow: 2 3 3 #000000; \
         text-rendering: optimizeLegibility; }\n\
         .hard Text { text-shadow: 2 2 #000000; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let panel = ui.insert(screen, Panel).unwrap();
    ui.set_style(panel, "background", "transparent");
    ui.add_class(panel, "hud");
    ui.insert(panel, Text::new(raw("HUD 40"))).unwrap();
    frame(&mut ui, &mut cx);
    let cmds = &ui.draw_list().cmds;
    let first_glyph = cmds
        .iter()
        .position(|c| matches!(c, DrawCmd::Glyph { .. }))
        .unwrap();
    let shadows = cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::GlyphShadow { .. }))
        .count();
    let glyphs = cmds.len() - first_glyph;
    assert!(
        shadows >= 4 && shadows == glyphs,
        "{shadows} shadows, {glyphs} glyphs"
    );
    assert!(
        cmds[..first_glyph]
            .iter()
            .filter(|c| matches!(c, DrawCmd::GlyphShadow { .. }))
            .count()
            == shadows,
        "every shadow before the first glyph"
    );

    // On a grey ground the shadow darkens, softly, beyond the glyphs' own coverage.
    let grey = Color::rgba8(128, 128, 128, 255);
    let draw = |ui: &UiTree| {
        let mut c = Canvas::new(200, 60, grey);
        c.draw(ui.draw_list(), ui.text().atlas(), ui.images());
        c
    };
    let c = draw(&ui);
    let (mut dark, mut soft, mut white) = (0, 0, 0);
    for p in &c.pixels {
        match p[0] {
            0..=20 => dark += 1,
            21..=110 => soft += 1,
            250..=255 => white += 1,
            _ => {}
        }
    }
    assert!(white > 20, "the text stays white over its shadow: {white}");
    assert!(
        soft > 100 && soft > dark,
        "a soft edge: {soft} soft, {dark} dark"
    );

    // A hard shadow: no blur, glyph-shaped, through a second descendant rule.
    ui.add_class(panel, "hard");
    frame(&mut ui, &mut cx);
    let cmds = &ui.draw_list().cmds;
    assert!(!cmds
        .iter()
        .any(|c| matches!(c, DrawCmd::GlyphShadow { .. })));
    let glyphs = cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Glyph { .. }))
        .count();
    assert_eq!(
        glyphs,
        2 * shadows,
        "a hard shadow is a dark copy of each glyph"
    );

    // Outside `.hud` the text has no shadow.
    ui.remove_class(panel, "hud");
    ui.remove_class(panel, "hard");
    frame(&mut ui, &mut cx);
    let glyphs = ui
        .draw_list()
        .cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Glyph { .. }))
        .count();
    assert_eq!(glyphs, shadows);
}

#[test]
fn a_style_picks_its_font_by_family_and_weight() {
    let mut text = TextSystem::new();
    text.add_font("body", font()).unwrap();
    let display = text.add_font("display", font()).unwrap();
    let strings = Strings::new();
    let style = Style {
        font_family: vec!["display".into(), "sans-serif".into()],
        ..Style::default()
    };
    let cx = MeasureCx {
        text: &mut text,
        strings: &strings,
        style: &style,
        scale: 1.0,
    };
    assert_eq!(cx.font(), Some(display));
    let style = Style {
        font_family: vec!["Ubuntu".into()],
        font_weight: Some(700),
        ..Style::default()
    };
    let cx = MeasureCx {
        text: &mut text,
        strings: &strings,
        style: &style,
        scale: 1.0,
    };
    assert_eq!(cx.font(), Some(FontId(0)), "same weight: chain order");

    // Through a sheet: the text lays out in the picked font.
    let (mut ui, screen) = hud(200.0, 60.0);
    ui.text_system().add_font("display", font()).unwrap();
    ui.add_style_sheet(".title { font-family: display; font-size: 24; }")
        .unwrap();
    let title = ui.insert(screen, Text::new(raw("Sky"))).unwrap();
    let mut cx = ReactiveCx::new();
    frame(&mut ui, &mut cx);
    let before = ui.layout_rect(title).unwrap();
    ui.add_class(title, "title");
    frame(&mut ui, &mut cx);
    let style = ui.style(title).unwrap();
    assert_eq!(style.font_family, vec!["display"]);
    assert!(
        ui.layout_rect(title).unwrap().h > before.h,
        "the bigger font lays out again"
    );
}
