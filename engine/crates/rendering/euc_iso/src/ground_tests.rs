//! ISO-10: the ground pass.

use euc_math::{Vec2, Vec3};

use crate::frame_tests::{BLUE, GOLD, GREEN, GREY, RED};
use crate::tests::STRICT;
use crate::{
    Draw, GroundImage, GroundPaint, GroundSample, IsoFrame, IsoImage, IsoProjection, Paint,
    Palette, Prim, Ramp, Sun, Texel,
};

const W: u32 = 160;
const H: u32 = 96;

fn proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    }
}

/// Grass and dirt in metre squares, and water west of x = -2, which is animated.
fn terrain(g: GroundSample) -> Option<GroundPaint> {
    if g.world.x < -2.0 {
        return Some(GroundPaint::animated(Paint::Flat(BLUE)));
    }
    let cell = g.world.x.floor() as i32 + g.world.y.floor() as i32;
    Some(GroundPaint::still(Paint::Flat(if cell % 2 == 0 {
        GREEN
    } else {
        GOLD
    })))
}

#[test]
fn the_ground_pass_fills_depth_and_colour_from_the_callback() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let p = proj();
    let basis = p.basis();
    let mut frame = IsoFrame::new(W, H);
    let mut calls = 0;
    frame.draw_ground(&p, 0.0, |g| {
        calls += 1;
        terrain(g)
    });
    assert_eq!(calls, W * H);
    for y in 0..H {
        for x in 0..W {
            let t = frame.texel(x, y).unwrap();
            let g = basis.screen_to_plane(Vec2::new(x as f32 + 0.5, y as f32 + 0.5), 0.0);
            assert_eq!(t.depth, basis.depth(Vec3::new(g.x, g.y, 0.0)));
            assert_eq!(t.normal, [0, 0, 127]);
            let want = terrain(GroundSample {
                world: g,
                pixel: [x as i32 - 80, y as i32 - 48],
            })
            .unwrap();
            assert_eq!(t.color, want.paint.color(), "({x}, {y})");
            assert_eq!(t.flags & Texel::ANIMATED != 0, want.animated);
        }
    }
    // `None` leaves pixels empty, and a raised plane is nearer.
    let mut holes = IsoFrame::new(W, H);
    holes.draw_ground(&p, 0.0, |g| {
        (g.world.y > 0.0).then_some(GroundPaint::still(Paint::Flat(GREY)))
    });
    let n = holes.texels().iter().filter(|t| t.is_empty()).count();
    assert!(n > 1000 && n < (W * H) as usize - 1000, "{n}");
    let mut raised = IsoFrame::new(W, H);
    raised.draw_ground(&p, 0.5, terrain);
    assert!(raised.texel(80, 48).unwrap().depth > frame.texel(80, 48).unwrap().depth);
}

#[test]
fn primitives_draw_over_the_ground_and_the_ground_stays_behind() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let p = proj();
    let props = [
        Draw::new(
            Prim::Box {
                center: Vec3::new(1.0, 1.0, 0.6),
                half: Vec3::new(0.5, 0.5, 0.6),
                yaw: 0.3,
            },
            Paint::Flat(RED),
        ),
        Draw::new(
            Prim::Sphere {
                center: Vec3::new(-1.0, 2.0, 0.8),
                radius: 0.5,
            },
            Paint::Flat(GREY),
        ),
    ];
    let mut first = IsoFrame::new(W, H);
    first.draw_ground(&p, 0.0, terrain);
    first.draw(&p, &props);
    let mut after = IsoFrame::new(W, H);
    after.draw(&p, &props);
    after.draw_ground(&p, 0.0, terrain);
    // The ground is the floor under everything, drawn before or after.
    assert_eq!(first.texels(), after.texels());
    let mut alone = IsoFrame::new(W, H);
    alone.draw(&p, &props);
    for (a, f) in alone.texels().iter().zip(first.texels()) {
        if !a.is_empty() {
            assert_eq!(a, f);
        } else {
            assert_eq!(f.normal, [0, 0, 127]);
        }
    }
    assert!(first.texels().iter().all(|t| !t.is_empty()));
}

#[test]
fn animated_ground_repaints_without_tracing_again() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let p = proj();
    let mut frame = IsoFrame::new(W, H);
    frame.draw_ground(&p, 0.0, terrain);
    let before = frame.texels().to_vec();
    let water = before
        .iter()
        .filter(|t| t.flags & Texel::ANIMATED != 0)
        .count();
    assert!(water > 500, "{water}");
    // A ripple: the colour moves with time along the world.
    let t = 3;
    let n = frame.repaint_animated(&p, |g| {
        let wave = (g.world.y * 2.0).floor() as i32 + t;
        Some(Paint::Flat(if wave % 3 == 0 {
            [90, 160, 230, 255]
        } else {
            BLUE
        }))
    });
    assert_eq!(n as usize, water);
    let mut changed = 0;
    for (a, b) in before.iter().zip(frame.texels()) {
        assert_eq!(a.depth, b.depth);
        assert_eq!(a.normal, b.normal);
        if a.flags & Texel::ANIMATED == 0 {
            assert_eq!(a, b);
        } else if a.color != b.color {
            changed += 1;
        }
    }
    assert!(changed > 50, "{changed}");
}

#[test]
fn ground_patterns_stay_fixed_to_the_world_as_the_camera_scrolls() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let checker = |g: GroundSample| {
        Some(GroundPaint::still(Paint::Flat(
            if (g.pixel[0] + g.pixel[1]).rem_euclid(2) == 0 {
                RED
            } else {
                GREEN
            },
        )))
    };
    let p = proj();
    let mut a = IsoFrame::new(W, H);
    a.draw_ground(&p, 0.0, checker);
    let (dx, dy) = (5i32, -3i32);
    let moved = IsoProjection {
        origin: p.origin + Vec2::new(dx as f32, dy as f32),
        ..p
    };
    let mut b = IsoFrame::new(W, H);
    b.draw_ground(&moved, 0.0, checker);
    for y in 10..H - 10 {
        for x in 10..W - 10 {
            let ta = a.texel(x, y).unwrap();
            let tb = b
                .texel((x as i32 + dx) as u32, (y as i32 + dy) as u32)
                .unwrap();
            assert_eq!(ta.color, tb.color, "({x}, {y})");
        }
    }
}

#[test]
fn a_ground_image_samples_world_space_and_wraps() {
    let rgba = [RED, GREEN, BLUE, GOLD].concat();
    let image = IsoImage::new(2, 2, rgba).unwrap();
    let mut g = GroundImage {
        image: &image,
        origin: Vec2::new(1.0, 1.0),
        metres_per_texel: 0.5,
        wrap: false,
    };
    assert_eq!(g.sample(Vec2::new(1.1, 1.1)), Some(RED));
    assert_eq!(g.sample(Vec2::new(1.6, 1.1)), Some(GREEN));
    assert_eq!(g.sample(Vec2::new(1.1, 1.6)), Some(BLUE));
    assert_eq!(g.sample(Vec2::new(1.9, 1.9)), Some(GOLD));
    assert_eq!(g.sample(Vec2::new(2.1, 1.1)), None);
    assert_eq!(g.sample(Vec2::new(0.9, 1.1)), None);
    g.wrap = true;
    assert_eq!(g.sample(Vec2::new(2.1, 1.1)), Some(RED));
    assert_eq!(g.sample(Vec2::new(0.9, 1.1)), Some(GREEN));
    assert_eq!(g.sample(Vec2::new(-1.4, -0.4)), Some(GOLD));
}

#[test]
fn ramp_ground_shades_like_a_surface_facing_up() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let p = proj();
    let mut palette = Palette::default();
    let id = palette.add(
        Ramp::new(vec![
            [10, 10, 10, 255],
            [100, 100, 100, 255],
            [200, 200, 200, 255],
        ])
        .unwrap(),
    );
    let mut ground = IsoFrame::new(W, H);
    ground.draw_ground(&p, 0.0, |_| Some(GroundPaint::still(Paint::Ramp(id))));
    let mut slab = IsoFrame::new(W, H);
    slab.draw(
        &p,
        &[Draw::new(
            Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.5),
                half: Vec3::new(40.0, 40.0, 0.5),
                yaw: 0.0,
            },
            Paint::Ramp(id),
        )],
    );
    let shading = crate::IsoShading::default();
    let sun = Sun::default();
    ground.shade(&p, &palette, &sun, &shading);
    slab.shade(&p, &palette, &sun, &shading);
    for (a, b) in ground.texels().iter().zip(slab.texels()) {
        assert_eq!(a.color, b.color);
    }
}
