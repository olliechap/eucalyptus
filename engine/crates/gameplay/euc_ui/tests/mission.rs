//! The mission HUD set: each widget lays out, binds to signals and draws on the CPU canvas, the
//! reference the GPU path is checked against.

use std::path::Path;

use euc_math::{DVec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_ui::*;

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
    ui.set_style(screen, "padding", "0");
    (ui, screen)
}

fn frame(ui: &mut UiTree, cx: &mut ReactiveCx) {
    ui.update(cx, &UiFrameInput::default());
}

fn canvas(ui: &UiTree, w: u32, h: u32) -> Canvas {
    let mut c = Canvas::new(w, h, Color::BLACK);
    c.draw(ui.draw_list(), ui.text().atlas(), ui.images());
    c
}

fn raw(t: &str) -> TextSource {
    TextSource::Raw(t.into())
}

const BLACK: [u8; 4] = [0, 0, 0, 255];

#[test]
fn crosshair_follows_its_settings_and_spreads() {
    let style = CrosshairStyle::from_settings(|k| match k {
        "ui.crosshair.gap" => Some(SettingValue::Int(3)),
        "ui.crosshair.length" => Some(SettingValue::Int(6)),
        "ui.crosshair.thickness" => Some(SettingValue::Int(2)),
        "ui.crosshair.dot" => Some(SettingValue::Bool(true)),
        "ui.crosshair.outline" => Some(SettingValue::Int(0)),
        "ui.crosshair.color" => Some(SettingValue::Text("green".into())),
        _ => None,
    });
    assert!(style.dot);
    assert_eq!(style.color, Color::rgba8(0, 255, 0, 255));
    let (mut ui, screen) = hud(64.0, 64.0);
    let mut cx = ReactiveCx::new();
    let spread = cx.signal(0.0_f32);
    let node = ui.insert(screen, Crosshair::new(style)).unwrap();
    ui.bind(&cx, node, "spread", move |cx| {
        PropValue::Float(spread.get(cx))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(node).unwrap();
    assert_eq!((r.w, r.h), (64.0, 64.0));
    let c = canvas(&ui, 64, 64);
    let green = [0, 255, 0, 255];
    assert_eq!(c.pixel(32, 32), green, "the dot");
    assert_eq!(c.pixel(32 + 3 + 2, 32), green, "right arm");
    assert_eq!(c.pixel(32 - 3 - 2, 32), green, "left arm");
    assert_eq!(c.pixel(32, 32 - 3 - 2), green, "top arm");
    assert_eq!(c.pixel(32 + 2, 32), BLACK, "the gap");
    assert_eq!(c.pixel(32 + 10, 32), BLACK, "past the arm");
    // Bloom widens the gap.
    spread.set(&mut cx, 5.0);
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 64, 64);
    assert_eq!(c.pixel(32 + 5, 32), BLACK);
    assert_eq!(c.pixel(32 + 9, 32), green);
    // An outline in the style's border colour.
    let outlined = CrosshairStyle {
        outline: 1.0,
        dot: false,
        ..style
    };
    assert_eq!(outlined.parts(32.0, 32.0, 1.0, 0.0).len(), 4);
    let (mut ui, screen) = hud(64.0, 64.0);
    ui.add_style_sheet("Crosshair { border-color: #ff0000; }")
        .unwrap();
    ui.insert(screen, Crosshair::new(outlined)).unwrap();
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 64, 64);
    assert_eq!(
        c.pixel(32 + 6, 30),
        [255, 0, 0, 255],
        "outline above the arm"
    );
}

#[test]
fn hit_marker_flashes_and_fades_and_shows_a_kill() {
    let (mut ui, screen) = hud(64.0, 64.0);
    ui.add_style_sheet("HitMarker { color: #ffffff; alert-color: #ff0000; stroke-width: 2; }")
        .unwrap();
    let mut cx = ReactiveCx::new();
    let mut feed = HitMarkerFeed::new(&mut cx, 0.2);
    let node = ui.insert(screen, HitMarker::new(6.0, 8.0)).unwrap();
    feed.bind(&mut ui, &cx, node).unwrap();
    frame(&mut ui, &mut cx);
    assert!(ui.draw_list().is_empty(), "nothing until a hit");
    feed.hit(&mut cx, false);
    frame(&mut ui, &mut cx);
    let strokes = |ui: &UiTree| {
        ui.draw_list()
            .cmds
            .iter()
            .filter_map(|c| match c {
                DrawCmd::Line { color, .. } => Some(*color),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(strokes(&ui).len(), 4);
    let c = canvas(&ui, 64, 64);
    // Along the down-right diagonal, 10 px out: inside the stroke.
    assert_eq!(c.pixel(32 + 7, 32 + 7), [255, 255, 255, 255]);
    assert_eq!(c.pixel(32, 32), BLACK, "the centre stays clear");
    feed.tick(&mut cx, 0.1);
    frame(&mut ui, &mut cx);
    assert!((strokes(&ui)[0].a - 0.5).abs() < 1e-4, "half faded");
    feed.hit(&mut cx, true);
    frame(&mut ui, &mut cx);
    assert_eq!(strokes(&ui)[0], Color::rgba8(255, 0, 0, 255), "a kill");
    feed.tick(&mut cx, 0.3);
    frame(&mut ui, &mut cx);
    assert!(ui.draw_list().is_empty(), "faded out");
}

#[test]
fn damage_indicator_points_at_the_source_and_turns_with_the_player() {
    let (mut ui, screen) = hud(120.0, 120.0);
    ui.add_style_sheet(
        "DamageIndicator { width: 100; height: 100; stroke-width: 10; alert-color: #ff0000; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let mut feed = DamageFeed::new(&mut cx, 2.0, 4);
    let node = ui.insert(screen, DamageIndicator::new(40.0)).unwrap();
    feed.bind(&mut ui, &cx, node).unwrap();
    // Shot from the east while facing north: the arc is on the right.
    feed.hit(90.0, 1.0);
    feed.tick(&mut cx, 0.0, 0.0);
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(node).unwrap();
    let (cx0, cy0) = r.center();
    let at = |deg: f32| {
        let t = deg.to_radians();
        ((cx0 + 45.0 * t.sin()) as u32, (cy0 - 45.0 * t.cos()) as u32)
    };
    let c = canvas(&ui, 120, 120);
    let red = [255, 0, 0, 255];
    let (x, y) = at(90.0);
    assert_eq!(c.pixel(x, y), red, "right");
    let (x, y) = at(0.0);
    assert_eq!(c.pixel(x, y), BLACK, "not ahead");
    // Turn to face east: the source is now straight ahead.
    feed.tick(&mut cx, 0.5, 90.0);
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 120, 120);
    let (x, y) = at(0.0);
    assert!(c.pixel(x, y)[0] > 150, "ahead now");
    // A second hit from near the same direction refreshes rather than adds.
    feed.hit(95.0, 0.5);
    feed.tick(&mut cx, 0.0, 90.0);
    frame(&mut ui, &mut cx);
    assert_eq!(ui.draw_list().stats().0, 1);
    feed.tick(&mut cx, 2.5, 90.0);
    frame(&mut ui, &mut cx);
    assert!(ui.draw_list().is_empty(), "expired");
}

#[test]
fn kill_feed_keeps_the_newest_rows_and_fades_them() {
    let (mut ui, screen) = hud(320.0, 200.0);
    ui.add_style_sheet(
        "KillFeed { gap: 4; color: #ffffff; accent-color: #ffff00; background: #303030; font-size: 14; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let mut feed = KillFeedModel::new(&mut cx, 1.0, 0.5, 3);
    let node = ui.insert(screen, KillFeed::default()).unwrap();
    feed.bind(&mut ui, &cx, node).unwrap();
    frame(&mut ui, &mut cx);
    assert_eq!(ui.layout_rect(node).unwrap().h, 0.0);
    feed.push(&mut cx, raw("Hero"), raw("Wrench"), raw("Rival"), true);
    frame(&mut ui, &mut cx);
    let one = ui.layout_rect(node).unwrap();
    assert!(one.h > 10.0 && one.w > 60.0, "{one:?}");
    let (boxes, glyphs, _, _) = ui.draw_list().stats();
    assert_eq!(boxes, 1, "the highlight");
    assert_eq!(glyphs, "HeroWrenchRival".len());
    let weapon = ui.draw_list().cmds.iter().filter_map(|c| match c {
        DrawCmd::Glyph { color, .. } => Some(*color),
        _ => None,
    });
    assert!(
        weapon.clone().any(|c| c == Color::rgba8(255, 255, 0, 255)),
        "weapon in accent"
    );
    for name in ["Karen", "Diane", "Bot 3"] {
        feed.push(&mut cx, raw(name), raw("Fists"), raw("Bot"), false);
    }
    assert_eq!(feed.len(), 3, "the oldest left");
    frame(&mut ui, &mut cx);
    assert!(ui.layout_rect(node).unwrap().h > one.h * 2.5);
    assert_eq!(
        ui.widget_as::<KillFeed>(node).unwrap().entries[0].killer,
        raw("Karen")
    );
    feed.tick(&mut cx, 1.25);
    frame(&mut ui, &mut cx);
    let alpha = ui.widget_as::<KillFeed>(node).unwrap().entries[0].alpha;
    assert!((alpha - 0.5).abs() < 1e-4);
    feed.tick(&mut cx, 1.0);
    frame(&mut ui, &mut cx);
    assert!(feed.is_empty());
    assert!(ui.draw_list().is_empty());
}

#[test]
fn objectives_show_state_and_progress() {
    let (mut ui, screen) = hud(300.0, 120.0);
    ui.add_style_sheet(
        "Objectives { padding: 0; gap: 4; color: #ffffff; accent-color: #00ff00; alert-color: #ff0000; font-size: 16; }",
    )
    .unwrap();
    let mut cx = ReactiveCx::new();
    let list = cx.signal(vec![
        Objective::active(raw("Stop the charge")),
        Objective {
            text: raw("Find the cell"),
            state: ObjectiveState::Active,
            progress: Some((1, 3)),
        },
    ]);
    let node = ui.insert(screen, ObjectiveTracker::default()).unwrap();
    ui.bind(&cx, node, "objectives", move |cx| {
        PropValue::Hud(HudData::Objectives(list.get(cx)))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(node).unwrap();
    assert!(r.h > 30.0, "two rows: {r:?}");
    let (_, glyphs, _, _) = ui.draw_list().stats();
    assert_eq!(glyphs, "StopthechargeFindthecell1/3".len());
    assert_eq!(
        ui.widget_as::<ObjectiveTracker>(node)
            .unwrap()
            .value()
            .as_deref(),
        Some("0/2")
    );
    let c = canvas(&ui, 300, 120);
    let first_box_centre = (r.x as u32 + 6, r.y as u32 + 9);
    assert_eq!(
        c.pixel(first_box_centre.0, first_box_centre.1),
        BLACK,
        "open box"
    );
    list.set(
        &mut cx,
        vec![
            Objective {
                state: ObjectiveState::Done,
                ..Objective::active(raw("Stop the charge"))
            },
            Objective {
                text: raw("Find the cell"),
                state: ObjectiveState::Failed,
                progress: Some((1, 3)),
            },
        ],
    );
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 300, 120);
    assert_eq!(
        c.pixel(first_box_centre.0, first_box_centre.1),
        [0, 255, 0, 255],
        "done: filled"
    );
    assert_eq!(
        ui.widget_as::<ObjectiveTracker>(node)
            .unwrap()
            .value()
            .as_deref(),
        Some("1/2")
    );
}

/// A 4×4 map: west half red, east half blue.
fn map(ui: &mut UiTree) -> ImageId {
    let mut rgba = Vec::new();
    for _y in 0..4 {
        for x in 0..4 {
            rgba.extend(if x < 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            });
        }
    }
    ui.images_mut().add(4, 4, rgba).unwrap()
}

#[test]
fn minimap_shows_the_map_around_the_player_with_markers() {
    let (mut ui, screen) = hud(120.0, 120.0);
    ui.add_style_sheet(
        "Minimap { width: 100; height: 100; padding: 0; background: #000000; border-width: 0; color: #ffffff; accent-color: #ffff00; }",
    )
    .unwrap();
    let image = map(&mut ui);
    let frame_m = MapFrame {
        origin: (0.0, 0.0),
        size_m: (400.0, 400.0),
    };
    let mut cx = ReactiveCx::new();
    let view = cx.signal(MapView {
        player: (200.0, 200.0),
        heading: 0.0,
        range_m: 50.0,
        markers: vec![
            MapMarker {
                x: 225.0,
                z: 200.0,
                shape: MarkerShape::Dot,
                color: None,
                clamp: false,
            },
            MapMarker {
                x: 200.0,
                z: 0.0,
                shape: MarkerShape::Square,
                color: Some(Color::rgba8(0, 255, 0, 255)),
                clamp: true,
            },
            MapMarker {
                x: 600.0,
                z: 600.0,
                shape: MarkerShape::Dot,
                color: None,
                clamp: false,
            },
        ],
    });
    let node = ui
        .insert(screen, Minimap::new(Some(image), frame_m))
        .unwrap();
    ui.bind(&cx, node, "view", move |cx| {
        PropValue::Hud(HudData::Map(view.get(cx)))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    let r = ui.layout_rect(node).unwrap();
    let c = canvas(&ui, 120, 120);
    // The player stands on the border between red and blue.
    assert_eq!(
        c.pixel(r.x as u32 + 10, r.y as u32 + 90),
        [255, 0, 0, 255],
        "west is red"
    );
    assert_eq!(
        c.pixel(r.x as u32 + 90, r.y as u32 + 90),
        [0, 0, 255, 255],
        "east is blue"
    );
    // 25 m east at 50 m range is a quarter of the width right of centre.
    assert_eq!(
        c.pixel(r.x as u32 + 75, r.y as u32 + 50),
        [255, 255, 0, 255],
        "the dot"
    );
    // 200 m north clamps to the top edge.
    let w = ui.widget_as::<Minimap>(node).unwrap();
    let (at, clamped) = w.place(r, 200.0, 0.0, true, 6.0).unwrap();
    assert!(clamped && (at.1 - (r.y + 6.0)).abs() < 1e-3, "{at:?}");
    assert_eq!(c.pixel(at.0 as u32, at.1 as u32), [0, 255, 0, 255]);
    assert!(
        w.place(r, 600.0, 600.0, false, 6.0).is_none(),
        "out of range, hidden"
    );
    // The player's arrow is drawn in the centre, pointing north.
    assert_eq!(
        c.pixel(r.x as u32 + 50, r.y as u32 + 45),
        [255, 255, 255, 255]
    );
    // Off the map's edge the background shows instead of a smeared edge texel.
    view.set(
        &mut cx,
        MapView {
            player: (10.0, 200.0),
            ..MapView::default()
        },
    );
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 120, 120);
    assert_eq!(c.pixel(r.x as u32 + 5, r.y as u32 + 80), BLACK);
    assert_eq!(c.pixel(r.x as u32 + 80, r.y as u32 + 80), [255, 0, 0, 255]);
}

/// A pinhole camera at the origin looking down +z: x right, y down, 100 px focal length on a
/// 200 by 200 screen.
fn project(p: WorldPos) -> Option<Projected> {
    let v = p.0;
    let depth = v.z as f32;
    let d = if depth.abs() < 1e-3 { 1e-3 } else { depth };
    Some(Projected {
        x: 100.0 + 100.0 * v.x as f32 / d,
        y: 100.0 + 100.0 * v.y as f32 / d,
        depth,
    })
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3 { x, y, z })
}

#[test]
fn markers_project_clamp_fade_cap_and_declutter() {
    let viewport = Rect::new(0.0, 0.0, 200.0, 200.0);
    let desc = ProjectionDesc::new(viewport, WorldPos::ORIGIN)
        .with_settings(|k| (k == "ui.nameplates.max").then_some(SettingValue::Int(2)));
    assert_eq!(desc.max_nameplates, 2);
    let waypoint = |pos| WorldMarker {
        pos,
        kind: WorldMarkerKind::Waypoint,
        label: raw("Deck"),
        color: None,
        health: None,
    };
    let plate = |pos, name: &str| WorldMarker {
        pos,
        kind: WorldMarkerKind::Nameplate,
        label: raw(name),
        color: None,
        health: Some(0.5),
    };
    let markers = vec![
        waypoint(at(0.0, 0.0, 10.0)),
        waypoint(at(50.0, 0.0, 10.0)),
        waypoint(at(0.0, 0.0, -10.0)),
        plate(at(0.0, 0.0, 10.0), "Karen"),
        plate(at(0.0, 0.0, 20.0), "Diane"),
        plate(at(0.0, 0.0, 40.0), "Pat"),
        plate(at(0.0, 0.0, 60.0), "Too far"),
        plate(at(0.0, 0.0, -5.0), "Behind"),
    ];
    let out = project_markers(&markers, &desc, project);
    let ahead = &out[0];
    assert_eq!((ahead.x, ahead.y, ahead.offscreen), (100.0, 100.0, false));
    assert!((ahead.distance - 10.0).abs() < 1e-4);
    let right = &out[1];
    assert!(right.offscreen && (right.x - (200.0 - desc.edge_margin)).abs() < 1e-3);
    assert!(
        (right.angle - 90.0).abs() < 1e-3,
        "points right: {}",
        right.angle
    );
    let behind = &out[2];
    assert!(behind.offscreen, "a waypoint behind is clamped to the edge");
    let plates: Vec<&ScreenMarker> = out
        .iter()
        .filter(|m| m.kind == WorldMarkerKind::Nameplate)
        .collect();
    assert_eq!(
        plates.len(),
        2,
        "capped at ui.nameplates.max, nearest first"
    );
    assert_eq!(plates[0].label, raw("Karen"));
    assert_eq!(plates[0].alpha, 1.0);
    assert!(
        plates[1].y < plates[0].y,
        "moved up out of the nearer plate's way"
    );

    let all = ProjectionDesc::new(viewport, WorldPos::ORIGIN);
    let out = project_markers(&markers, &all, project);
    let pat = out.iter().find(|m| m.label == raw("Pat")).unwrap();
    assert!((pat.alpha - 0.5).abs() < 1e-4, "fades between 30 and 50 m");
    assert!(!out
        .iter()
        .any(|m| m.label == raw("Too far") || m.label == raw("Behind")));

    // Drawn: a ring with the distance for the waypoint ahead, an arrow at the edge, plates with
    // health bars.
    let (mut ui, screen) = hud(200.0, 200.0);
    let mut cx = ReactiveCx::new();
    let screen_markers = cx.signal(project_markers(&markers, &desc, project));
    let node = ui.insert(screen, WorldMarkers::default()).unwrap();
    ui.bind(&cx, node, "markers", move |cx| {
        PropValue::Hud(HudData::Markers(screen_markers.get(cx)))
    })
    .unwrap();
    frame(&mut ui, &mut cx);
    assert_eq!(ui.layout_rect(node).unwrap(), viewport, "covers the screen");
    let cmds = &ui.draw_list().cmds;
    let rings = cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Circle { stroke, .. } if *stroke > 0.0))
        .count();
    let arrows = cmds
        .iter()
        .filter(|c| matches!(c, DrawCmd::Line { .. }))
        .count();
    assert_eq!(
        (rings, arrows),
        (1, 4),
        "one ring, two edge arrows of two strokes"
    );
    let c = canvas(&ui, 200, 200);
    assert!(
        c.count_not(Rect::new(80.0, 106.0, 40.0, 20.0), Color::BLACK, 0) > 10,
        "distance text"
    );
}

#[test]
fn a_mission_hud_frame_renders_on_the_canvas() {
    // The whole set together, as a game's HUD screen would hold it.
    let (mut ui, screen) = hud(320.0, 240.0);
    ui.set_style(screen, "position", "relative");
    let mut cx = ReactiveCx::new();
    let image = map(&mut ui);
    let minimap = ui
        .insert(
            screen,
            Minimap::new(
                Some(image),
                MapFrame {
                    origin: (0.0, 0.0),
                    size_m: (100.0, 100.0),
                },
            ),
        )
        .unwrap();
    ui.set_prop(
        minimap,
        "view",
        PropValue::Hud(HudData::Map(MapView {
            player: (50.0, 50.0),
            ..MapView::default()
        })),
    );
    let objectives = ui.insert(screen, ObjectiveTracker::default()).unwrap();
    ui.set_prop(
        objectives,
        "objectives",
        PropValue::Hud(HudData::Objectives(vec![Objective::active(raw(
            "Stop the charge",
        ))])),
    );
    let mut kills = KillFeedModel::new(&mut cx, 5.0, 0.5, 5);
    let feed = ui.insert(screen, KillFeed::default()).unwrap();
    kills.bind(&mut ui, &cx, feed).unwrap();
    kills.push(&mut cx, raw("Hero"), raw("Wrench"), raw("Rival"), true);
    ui.insert(screen, Crosshair::new(CrosshairStyle::default()))
        .unwrap();
    let markers = ui.insert(screen, WorldMarkers::default()).unwrap();
    ui.set_prop(
        markers,
        "markers",
        PropValue::Hud(HudData::Markers(project_markers(
            &[WorldMarker {
                pos: at(0.0, 0.0, 12.0),
                kind: WorldMarkerKind::Waypoint,
                label: raw("Apron"),
                color: None,
                health: None,
            }],
            &ProjectionDesc::new(Rect::new(0.0, 0.0, 320.0, 240.0), WorldPos::ORIGIN),
            project,
        ))),
    );
    frame(&mut ui, &mut cx);
    let c = canvas(&ui, 320, 240);
    let lit = c.count_not(Rect::new(0.0, 0.0, 320.0, 240.0), Color::BLACK, 0);
    assert!(lit > 3000, "{lit} pixels drawn");
    let (shapes, glyphs, images, clips) = ui.draw_list().stats();
    assert!(shapes > 10 && glyphs > 20 && images == 1 && clips >= 1);
    let a11y = ui.accessibility_tree().nodes;
    assert!(a11y.iter().any(|n| n.role == A11yRole::List));
}
