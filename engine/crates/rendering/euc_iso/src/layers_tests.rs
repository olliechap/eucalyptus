//! ISO-08 (anchors and the under layer) and ISO-11 (cut-away and x-ray).

use euc_math::{Vec2, Vec3};
use euc_tilemap::ExploreMask;

use crate::frame_tests::{hash, BLUE, GOLD, GREY, RED};
use crate::tests::STRICT;
use crate::{
    bayer_threshold, draw_explore_mask, reveal_anchors, CutAway, Draw, IsoFrame, IsoProjection,
    Paint, Prim, XRay,
};

const FOG: [u8; 4] = [10, 10, 30, 255];
const PINK: [u8; 4] = [250, 60, 200, 255];
const W: u32 = 160;
const H: u32 = 96;

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

fn ground() -> Draw<'static> {
    Draw::new(
        Prim::Box {
            center: Vec3::new(0.0, 0.0, -0.25),
            half: Vec3::new(20.0, 20.0, 0.25),
            yaw: 0.0,
        },
        Paint::Flat(GREY),
    )
}

/// A house standing at `at`: a body and a roof, both anchored to `anchor` when given.
fn house(at: Vec2, anchor: Option<Vec2>) -> [Draw<'static>; 2] {
    let body = Draw::new(
        Prim::Box {
            center: Vec3::new(at.x, at.y, 0.75),
            half: Vec3::new(1.0, 1.0, 0.75),
            yaw: 0.0,
        },
        Paint::Flat(RED),
    );
    let roof = Draw::new(
        Prim::Roof {
            base: Vec3::new(at.x, at.y, 1.5),
            half: Vec2::new(1.2, 1.2),
            height: 1.0,
            yaw: 0.0,
        },
        Paint::Flat(BLUE),
    );
    match anchor {
        Some(a) => [body.with_anchor(a), roof.with_anchor(a)],
        None => [body, roof],
    }
}

fn colours(frame: &IsoFrame) -> Vec<[u8; 4]> {
    frame.texels().iter().map(|t| t.color).collect()
}

fn count(frame: &IsoFrame, c: [u8; 4]) -> usize {
    frame.texels().iter().filter(|t| t.color == c).count()
}

fn seen_disc(radius: f32) -> ExploreMask {
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, radius, 1.0);
    mask
}

#[test]
fn texels_carry_their_draws_anchor() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let a = Vec2::new(3.0, -2.0);
    let mut frame = IsoFrame::new(W, H);
    let [body, roof] = house(Vec2::ZERO, Some(a));
    frame.draw(&proj(), &[ground(), body, roof]);
    for t in frame.texels() {
        match t.color {
            RED | BLUE => assert_eq!(t.anchor, Some(a)),
            _ => assert_eq!(t.anchor, None),
        }
    }
    assert!(count(&frame, BLUE) > 50);
}

#[test]
fn the_under_layer_keeps_the_nearest_surface_of_another_object() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let a = Vec2::new(0.0, 0.0);
    let [body, roof] = house(Vec2::ZERO, Some(a));
    let mut frame = IsoFrame::with_under_layer(W, H);
    assert!(frame.has_under_layer());
    frame.draw(&proj(), &[ground(), body, roof]);
    let under = frame.under().unwrap();
    // Under the house, anchored as one object, lies the ground, never its own body.
    let mut house_pixels = 0;
    for (t, u) in frame.texels().iter().zip(under) {
        if t.color == RED || t.color == BLUE {
            house_pixels += 1;
            assert_eq!(u.color, GREY, "{t:?} over {u:?}");
            assert!(u.depth < t.depth);
        } else {
            assert!(u.is_empty(), "nothing under bare ground: {u:?}");
        }
    }
    assert!(house_pixels > 100);
    // Unanchored, the roof's under texel is the body where the body is behind it.
    let [body, roof] = house(Vec2::ZERO, None);
    let mut loose = IsoFrame::with_under_layer(W, H);
    loose.draw(&proj(), &[ground(), body, roof]);
    let under = loose.under().unwrap();
    assert!(loose
        .texels()
        .iter()
        .zip(under)
        .any(|(t, u)| t.color == BLUE && u.color == RED));
    // In any draw order the layers come out the same.
    let mut reversed = IsoFrame::with_under_layer(W, H);
    let [body, roof] = house(Vec2::ZERO, Some(a));
    reversed.draw(&proj(), &[roof, body, ground()]);
    assert_eq!(reversed.texels(), frame.texels());
    assert_eq!(reversed.under(), frame.under());
    // A frame without the layer draws exactly as before.
    let mut plain = IsoFrame::new(W, H);
    plain.draw(&proj(), &[ground(), body, roof]);
    assert_eq!(hash(&plain), hash(&frame));
    assert!(plain.under().is_none());
}

#[test]
fn both_layers_draw_the_same_in_every_kernel_mode() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = crate::frame_tests::person();
    let mut draws = crate::frame_tests::scene(&img);
    for (i, d) in draws.iter_mut().enumerate() {
        if i % 2 == 1 {
            *d = d.with_anchor(Vec2::new(i as f32, 0.0));
        }
    }
    let p = proj();
    let mut reference = IsoFrame::with_under_layer(W, H);
    reference.draw(&p, &draws);
    assert!(reference.under().unwrap().iter().any(|t| !t.is_empty()));
    for mode in [
        euc_kernel::JobMode::Normal,
        euc_kernel::JobMode::Deterministic {
            single_thread: false,
        },
        euc_kernel::JobMode::Shuffle { seed: 7 },
    ] {
        let jobs = euc_kernel::JobSystem::with_mode(4, mode);
        let mut frame = IsoFrame::with_under_layer(W, H);
        frame.draw_parallel(&jobs, &p, &draws);
        assert_eq!(frame.texels(), reference.texels(), "{mode:?}");
        assert_eq!(frame.under(), reference.under(), "{mode:?}");
    }
}

#[test]
fn a_roof_anchored_to_unseen_ground_hides_whole_and_the_ground_behind_shows() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // The ground around the house is seen; the ground its anchor stands for is not.
    let mask = seen_disc(8.0);
    let [body, roof] = house(Vec2::ZERO, Some(Vec2::new(14.0, 14.0)));
    let mut frame = IsoFrame::with_under_layer(W, H);
    frame.draw(&proj(), &[ground(), body, roof]);
    let house_pixels = count(&frame, RED) + count(&frame, BLUE);
    assert!(house_pixels > 100);
    let fell = reveal_anchors(&mut frame, &proj(), &mask);
    assert_eq!(fell as usize, house_pixels);
    draw_explore_mask(&mut frame, &proj(), &mask, FOG);
    // No slice of the house is left, and the seen ground behind it shows, not fog.
    assert_eq!(count(&frame, RED) + count(&frame, BLUE), 0);
    let mut bare = IsoFrame::new(W, H);
    bare.draw(&proj(), &[ground()]);
    draw_explore_mask(&mut bare, &proj(), &mask, FOG);
    assert_eq!(colours(&frame), colours(&bare));
}

#[test]
fn an_anchored_house_on_seen_ground_shows_whole() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // The house straddles the edge of the seen disc; its anchor is well inside it.
    let mask = seen_disc(4.0);
    let at = Vec2::new(3.5, 0.0);
    let mut frame = IsoFrame::with_under_layer(W, H);
    let [body, roof] = house(at, Some(Vec2::new(2.0, 0.0)));
    frame.draw(&proj(), &[ground(), body, roof]);
    let house_pixels = count(&frame, RED) + count(&frame, BLUE);
    assert_eq!(reveal_anchors(&mut frame, &proj(), &mask), 0);
    draw_explore_mask(&mut frame, &proj(), &mask, FOG);
    assert_eq!(count(&frame, RED) + count(&frame, BLUE), house_pixels);
    // Unanchored, the same house is fogged in slices by its own world points.
    let mut sliced = IsoFrame::new(W, H);
    let [body, roof] = house(at, None);
    sliced.draw(&proj(), &[ground(), body, roof]);
    draw_explore_mask(&mut sliced, &proj(), &mask, FOG);
    let left = count(&sliced, RED) + count(&sliced, BLUE);
    assert!(left > 0 && left < house_pixels, "{left} of {house_pixels}");
}

#[test]
fn without_an_under_layer_an_unseen_anchored_object_fogs_whole() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let mask = seen_disc(8.0);
    let [body, roof] = house(Vec2::ZERO, Some(Vec2::new(14.0, 14.0)));
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&proj(), &[ground(), body, roof]);
    let was_house: Vec<bool> = frame
        .texels()
        .iter()
        .map(|t| t.color == RED || t.color == BLUE)
        .collect();
    assert_eq!(reveal_anchors(&mut frame, &proj(), &mask), 0);
    draw_explore_mask(&mut frame, &proj(), &mask, FOG);
    for (t, house) in frame.texels().iter().zip(was_house) {
        if house {
            assert_eq!(t.color, FOG);
        }
    }
    // The seen ground around it still shows.
    assert!(count(&frame, GREY) > 100);
}

/// A player sphere behind a tall block, on the ground, and the player's pixel and depth.
fn cut_scene() -> (Vec<Draw<'static>>, Vec2, f32) {
    let player = Vec3::new(0.0, 0.0, 0.5);
    let draws = vec![
        ground(),
        Draw::new(
            Prim::Sphere {
                center: player,
                radius: 0.5,
            },
            Paint::Flat(GOLD),
        ),
        // Toward the camera from the player, standing in front of it on the screen.
        Draw::new(
            Prim::Box {
                center: Vec3::new(1.5, 1.5, 1.5),
                half: Vec3::new(1.0, 1.0, 1.5),
                yaw: 0.0,
            },
            Paint::Flat(BLUE),
        ),
    ];
    let p = proj();
    (draws, p.world_to_screen(player), p.depth(player))
}

#[test]
fn cut_near_dithers_only_nearer_texels_inside_the_ellipse() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let (draws, center, depth) = cut_scene();
    let p = proj();
    let mut frame = IsoFrame::with_under_layer(W, H);
    frame.draw(&p, &draws);
    let before = frame.texels().to_vec();
    let radii = Vec2::new(14.0, 10.0);
    let cut = frame.cut_near(&p, center, radii, depth);
    assert!(cut > 20, "{cut}");
    let origin = [80, 48];
    let mut changed = 0;
    for (i, (a, b)) in before.iter().zip(frame.texels()).enumerate() {
        let (x, y) = (i as u32 % W, i as u32 / W);
        let dx = (x as f32 + 0.5 - center.x) / radii.x;
        let dy = (y as f32 + 0.5 - center.y) / radii.y;
        let inside = dx * dx + dy * dy <= 1.0;
        let checker = bayer_threshold(x, y, origin) < 0.5;
        let should = inside && checker && a.color == BLUE && a.depth > depth;
        if should {
            changed += 1;
            assert_ne!(b.color, BLUE, "({x}, {y}) should be cut");
            assert!(b.depth < a.depth);
        } else {
            assert_eq!(a, b, "({x}, {y}) should stay");
        }
    }
    assert_eq!(changed, cut as usize);
    // The block keeps every other pixel inside the ellipse, and the ground is never cut.
    assert!(frame.texels().iter().any(|t| t.color == BLUE));
    // The player shows through the cut.
    assert!(frame
        .texels()
        .iter()
        .zip(&before)
        .any(|(b, a)| a.color == BLUE && b.color == GOLD));
}

#[test]
fn a_cut_away_follows_its_density_and_needs_no_under_layer() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let (draws, center, depth) = cut_scene();
    let p = proj();
    let mut full = CutAway::new(center, Vec2::new(14.0, 10.0), depth);
    full.density = 1.0;
    let mut a = IsoFrame::with_under_layer(W, H);
    a.draw(&p, &draws);
    let all = a.cut_away(&p, &full);
    let mut b = IsoFrame::with_under_layer(W, H);
    b.draw(&p, &draws);
    let half = b.cut_near(&p, center, Vec2::new(14.0, 10.0), depth);
    assert!(all > half && half > 0, "{all} {half}");
    // Without an under layer the cut pixels empty.
    let mut c = IsoFrame::new(W, H);
    c.draw(&p, &draws);
    let empties = c.texels().iter().filter(|t| t.is_empty()).count();
    let n = c.cut_near(&p, center, Vec2::new(14.0, 10.0), depth);
    assert_eq!(n, half);
    assert_eq!(
        c.texels().iter().filter(|t| t.is_empty()).count(),
        empties + n as usize
    );
    // The setting sets the density.
    let mut s = CutAway::new(center, Vec2::ONE, depth);
    assert!(s.apply_setting(
        crate::CUT_AWAY_DENSITY,
        &euc_reflect::settings::SettingValue::Float(0.75)
    ));
    assert_eq!(s.density, 0.75);
    assert!(!s.apply_setting(
        "iso.dither",
        &euc_reflect::settings::SettingValue::Bool(true)
    ));
}

#[test]
fn xray_draws_only_occluded_pixels_on_a_checker() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let (mut draws, _, _) = cut_scene();
    // A thinner post in front, so the figure is partly hidden and partly seen.
    draws[2] = Draw::new(
        Prim::Box {
            center: Vec3::new(1.2, 1.2, 1.5),
            half: Vec3::new(0.25, 0.25, 1.5),
            yaw: 0.0,
        },
        Paint::Flat(BLUE),
    );
    let p = proj();
    let figure = &draws[1..2];
    let mut frame = IsoFrame::new(W, H);
    frame.draw(&p, &draws);
    let before = frame.texels().to_vec();
    let mut alone = IsoFrame::new(W, H);
    alone.draw(&p, figure);
    let xray = XRay::new(PINK);
    let marked = frame.xray(&p, figure, &xray);
    assert!(marked > 10, "{marked}");
    let mut hidden = 0;
    for (i, ((a, b), s)) in before
        .iter()
        .zip(frame.texels())
        .zip(alone.texels())
        .enumerate()
    {
        let (x, y) = (i as u32 % W, i as u32 / W);
        let occluded = !s.is_empty() && a.depth > s.depth + xray.slack;
        hidden += occluded as usize;
        let expect = occluded && bayer_threshold(x, y, [80, 48]) < 0.5;
        if expect {
            assert_eq!(b.color, PINK, "({x}, {y})");
            assert_eq!(b.depth, a.depth);
        } else {
            assert_eq!(a, b, "({x}, {y})");
        }
    }
    assert!(hidden > marked as usize, "{hidden} {marked}");
    // The figure's own visible pixels are never marked.
    assert!(frame.texels().iter().any(|t| t.color == GOLD));
    // A second x-ray reuses the scratch buffer and gives the same frame from the same input.
    let mut again = IsoFrame::new(W, H);
    again.draw(&p, &draws);
    again.xray(&p, figure, &xray);
    again.xray(&p, &[], &xray);
    assert_eq!(colours(&again), colours(&frame));
}
