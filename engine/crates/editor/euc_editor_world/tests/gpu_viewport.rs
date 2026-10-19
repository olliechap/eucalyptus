//! The GPU viewport on whatever adapter is present (lavapipe in CI): the sample level draws lit,
//! the ID buffer picks the actor under a pixel, and the view modes and night preview render.
//! Each test returns early without an adapter.

use std::path::Path;

use euc_editor_world::picking::{self, PickRules};
use euc_editor_world::sample::sample_path;
use euc_editor_world::{
    Camera, ComponentRegistry, LevelViewport, LightingPreview, Vec3d, ViewMode, ViewportOptions,
    WorldDocument,
};

fn project() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap()
}

fn mean(rgba: &[u8]) -> f64 {
    let sum: u64 = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]))
        .sum();
    sum as f64 / (rgba.len() / 4 * 3) as f64
}

#[test]
fn the_sample_level_draws_lit_and_picks_by_id() {
    let Ok(mut viewport) = LevelViewport::headless(project()) else {
        eprintln!("no GPU adapter; skipped");
        return;
    };
    let doc = WorldDocument::load(
        project(),
        sample_path(project()),
        ComponentRegistry::with_builtins(),
    )
    .unwrap();
    let box_a = doc.actors().find(|a| a.name == "Box A").unwrap().guid;
    let floor = doc.actors().find(|a| a.name == "Floor").unwrap().guid;
    let options = ViewportOptions::default();
    viewport.sync(&doc, &options);
    assert!(viewport.problems.is_empty(), "{:?}", viewport.problems);
    let lit = viewport.lit_by();
    assert!(lit.sun.is_some() && !lit.default_sun);
    assert_eq!(lit.lamps, 1);

    let target = Vec3d::new(-2.0, 0.5, -1.0);
    let camera = Camera::looking_at(Vec3d::new(-2.0, 3.0, 5.0), target);
    let mut frame = viewport.render(&camera, 160, 120, ViewMode::Lit).unwrap();
    for _ in 0..3 {
        frame = viewport.render(&camera, 160, 120, ViewMode::Lit).unwrap();
    }
    assert_eq!((frame.width, frame.height), (160, 120));
    if let Ok(dir) = std::env::var("EUC_WORLD_SHOTS") {
        let big = viewport.render(&camera, 640, 400, ViewMode::Lit).unwrap();
        let png = euc_asset_pipeline::encode_png(big.width, big.height, &big.rgba).unwrap();
        std::fs::write(Path::new(&dir).join("viewport-lit.png"), png).unwrap();
    }
    let brightness = mean(&frame.rgba);
    assert!(
        (15.0..240.0).contains(&brightness),
        "mean {brightness}: too dark or blown out"
    );
    assert!(frame.has_ids());
    assert_eq!(frame.actor_at(80, 60), Some(box_a));
    let depth = frame.depth_at(80, 60).unwrap();
    let expected = camera.position.distance(target) - 0.5;
    assert!(
        (f64::from(depth) - expected).abs() < 0.6,
        "depth {depth}, about {expected}"
    );
    // The bottom of the view is floor; a marquee over everything finds several actors.
    assert_eq!(frame.actor_at(80, 118), Some(floor));
    let all = frame.actors_in([0, 0], [159, 119]);
    assert!(
        all.contains(&box_a) && all.contains(&floor) && all.len() >= 4,
        "{all:?}"
    );
    // Picking through the viewport's coordinates (a view twice the frame's size), with the
    // rules: the floor locked leaves the sky-and-floor corner empty.
    let none = std::collections::BTreeSet::new();
    let rules = PickRules {
        hidden: &none,
        locked: &none,
        open_prefab: None,
    };
    let size = [320.0, 240.0];
    let at = |point, rules: &PickRules<'_>| {
        picking::pick(&doc, Some(&frame), None, &camera, point, size, rules)
    };
    assert_eq!(at([160.0, 120.0], &rules), Some(box_a));
    let locked: std::collections::BTreeSet<u64> = [floor].into();
    let floor_locked = PickRules {
        locked: &locked,
        ..rules
    };
    assert_eq!(at([160.0, 236.0], &floor_locked), None);
    let boxed = picking::marquee(
        &doc,
        Some(&frame),
        &camera,
        [0.0, 0.0],
        [320.0, 240.0],
        size,
        &floor_locked,
    );
    assert!(
        boxed.contains(&box_a) && !boxed.contains(&floor),
        "{boxed:?}"
    );

    // Unlit and wireframe keep the IDs; the night preview is darker but the lamp still lights.
    for mode in [ViewMode::Unlit, ViewMode::Wireframe, ViewMode::Collision] {
        let frame = viewport.render(&camera, 160, 120, mode).unwrap();
        assert_eq!(frame.actor_at(80, 60), Some(box_a), "{mode:?}");
    }
    let night = ViewportOptions {
        preview: LightingPreview {
            hour: None,
            night: true,
        },
        ..ViewportOptions::default()
    };
    viewport.sync(&doc, &night);
    let lit = viewport.lit_by();
    assert!(lit.sun.is_none());
    assert!(lit.exposure > 0.0);
    // Seen from above, the first night frame is darker than the day at once: switching the
    // preview drops the day's history rather than blending it in.
    let above = Camera::looking_at(Vec3d::new(0.0, 16.0, 12.0), Vec3d::new(0.0, 0.0, 0.0));
    let frame = viewport.render(&above, 160, 120, ViewMode::Lit).unwrap();
    let dark = mean(&frame.rgba);
    viewport.sync(&doc, &ViewportOptions::default());
    let mut frame = viewport.render(&above, 160, 120, ViewMode::Lit).unwrap();
    for _ in 0..3 {
        frame = viewport.render(&above, 160, 120, ViewMode::Lit).unwrap();
    }
    let day = mean(&frame.rgba);
    viewport.sync(&doc, &night);
    let first = mean(
        &viewport
            .render(&above, 160, 120, ViewMode::Lit)
            .unwrap()
            .rgba,
    );
    assert!(
        dark > 2.0 && first < day * 0.6,
        "the lamp lights the night, darker than the day: {dark} then {first}, day {day}"
    );

    // Hiding an actor removes it from the image and the IDs.
    let hidden = ViewportOptions {
        hidden: [box_a].into_iter().collect(),
        ..ViewportOptions::default()
    };
    viewport.sync(&doc, &hidden);
    let frame = viewport.render(&camera, 160, 120, ViewMode::Lit).unwrap();
    assert_ne!(frame.actor_at(80, 60), Some(box_a));
}
