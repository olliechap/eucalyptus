use euc_kernel::{JobMode, JobSystem};
use euc_math::{Rng, StreamId, Vec2, Vec3};
use euc_renderer::Canvas2d;

use crate::tests::STRICT;
use crate::{Draw, IsoFrame, IsoImage, IsoProjection, Paint, Prim, Texel};

pub(crate) const RED: [u8; 4] = [200, 40, 40, 255];
pub(crate) const GREEN: [u8; 4] = [40, 200, 40, 255];
pub(crate) const BLUE: [u8; 4] = [40, 40, 200, 255];
pub(crate) const GREY: [u8; 4] = [128, 128, 128, 255];
pub(crate) const GOLD: [u8; 4] = [220, 180, 40, 255];
pub(crate) const WHITE: [u8; 4] = [240, 240, 240, 255];

/// FNV-1a over the frame's colour, depth bits, normals and paints.
pub(crate) fn hash(frame: &IsoFrame) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    for t in frame.texels() {
        t.color.iter().for_each(|b| eat(*b));
        t.depth.to_bits().to_le_bytes().iter().for_each(|b| eat(*b));
        t.normal.iter().for_each(|b| eat(*b as u8));
        t.paint.to_le_bytes().iter().for_each(|b| eat(*b));
    }
    h
}

pub(crate) fn ascii(frame: &IsoFrame, key: &[([u8; 4], char)]) -> Vec<String> {
    (0..frame.height())
        .map(|y| {
            (0..frame.width())
                .map(|x| {
                    let t = frame.texel(x, y).unwrap();
                    if t.is_empty() {
                        return '.';
                    }
                    key.iter()
                        .find(|(c, _)| *c == t.color)
                        .map_or('?', |(_, ch)| *ch)
                })
                .collect()
        })
        .collect()
}

pub(crate) fn person() -> IsoImage {
    // A 4 x 8 figure: a white head and a gold body, with holes beside the head.
    let mut rgba = Vec::new();
    for y in 0..8 {
        for x in 0..4 {
            let c = if y < 3 {
                if x == 0 || x == 3 {
                    [0, 0, 0, 0]
                } else {
                    WHITE
                }
            } else {
                GOLD
            };
            rgba.extend_from_slice(&c);
        }
    }
    IsoImage::new(4, 8, rgba).unwrap()
}

/// Every primitive kind on a ground slab, generated.
pub(crate) fn scene(image: &IsoImage) -> Vec<Draw<'_>> {
    let flat = Paint::Flat;
    vec![
        Draw {
            prim: Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.25),
                half: Vec3::new(4.0, 4.0, 0.25),
                yaw: 0.0,
            },
            paint: flat(GREY),
        },
        Draw {
            prim: Prim::Box {
                center: Vec3::new(-1.5, -1.0, 0.75),
                half: Vec3::new(1.0, 0.6, 0.75),
                yaw: 0.3,
            },
            paint: flat(RED),
        },
        Draw {
            prim: Prim::Roof {
                base: Vec3::new(-1.5, -1.0, 1.5),
                half: Vec2::new(1.1, 0.7),
                height: 0.8,
                yaw: 0.3,
            },
            paint: flat(BLUE),
        },
        Draw {
            prim: Prim::Sphere {
                center: Vec3::new(1.5, 1.0, 0.6),
                radius: 0.6,
            },
            paint: flat(GREEN),
        },
        Draw {
            prim: Prim::Cylinder {
                base: Vec3::new(2.0, -2.0, 0.0),
                radius: 0.4,
                height: 1.6,
            },
            paint: flat(GOLD),
        },
        Draw {
            prim: Prim::Capsule {
                a: Vec3::new(-2.5, 2.0, 0.3),
                b: Vec3::new(-0.5, 2.5, 0.3),
                radius: 0.3,
            },
            paint: flat(WHITE),
        },
        Draw {
            prim: Prim::Sprite {
                feet: Vec3::new(0.5, -0.5, 0.0),
                image,
                anchor: [2, 7],
            },
            paint: flat(WHITE),
        },
    ]
}

fn proj(w: u32, h: u32, ppm: f32) -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(w as f32 * 0.5, h as f32 * 0.5),
        ..IsoProjection::dimetric_2to1(ppm)
    }
}

#[test]
fn a_small_scene_matches_its_golden() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let was = euc_math::det::is_strict();
    euc_math::det::set_strict(true);
    let img = person();
    let mut frame = IsoFrame::new(48, 26);
    frame.draw(&proj(48, 26, 4.0), &scene(&img));
    euc_math::det::set_strict(was);
    let key = [
        (RED, 'r'),
        (GREEN, 'g'),
        (BLUE, 'b'),
        (GREY, '-'),
        (GOLD, 'o'),
        (WHITE, 'w'),
    ];
    let image = ascii(&frame, &key);
    let golden: [&str; 26] = GOLDEN_SMALL;
    assert_eq!(image, golden, "\n{}", image.join("\n"));
}

// A grey ground slab; a red house with a blue roof; a green ball; a gold post; a white
// capsule lying down; a sprite with a white head and a gold body in front of the house.
const GOLDEN_SMALL: [&str; 26] = [
    "....................bb..........................",
    "...................bbbb.........................",
    "..................bbbbbb--......................",
    "...................bbbbbb---....................",
    "..................-rbbbbbb----..................",
    "................---rrbbbbbb-----................",
    "..............-----rrrbbrww-------..............",
    "............-------rrrrrrww-------ooo...........",
    "..........---------rrrrrrww-------ooo-..........",
    "........------------rrrroooo------ooo---........",
    "......----ww---------rrroooo------ooo-----......",
    "....------www---------r-oooo------ooo-------....",
    "..---------wwww---------gggo------ooo---------..",
    ".-----------wwww-------ggggg------ooo----------.",
    ".------------wwww------ggggg-------------------.",
    "...-----------ww-------ggggg-----------------...",
    ".....-------------------ggg----------------.....",
    ".......----------------------------------.......",
    ".........------------------------------.........",
    "...........--------------------------...........",
    ".............----------------------.............",
    "...............------------------...............",
    ".................--------------.................",
    "...................----------...................",
    ".....................------.....................",
    ".......................--.......................",
];

#[test]
fn analytic_surfaces_have_the_right_depth_and_normal() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = IsoProjection {
        origin: Vec2::new(20.0, 20.0),
        ..IsoProjection::top_down(10.0)
    };
    let mut frame = IsoFrame::new(40, 40);
    frame.draw(
        &proj,
        &[Draw {
            prim: Prim::Sphere {
                center: Vec3::new(0.0, 0.0, 1.0),
                radius: 1.0,
            },
            paint: Paint::Flat(RED),
        }],
    );
    // The centre pixel sees the top of the sphere, facing up.
    let t = frame.texel(20, 20).unwrap();
    assert!((t.depth - 2.0).abs() < 0.01, "{t:?}");
    assert!(t.normal().z > 0.99);
    // The rim, 9 px out (0.9 m), faces mostly sideways.
    let t = frame.texel(29, 20).unwrap();
    assert!(t.normal().x > 0.8, "{t:?}");
    assert!(frame.texel(31, 20).unwrap().is_empty());

    let centred = IsoProjection {
        origin: Vec2::new(20.0, 20.0),
        ..IsoProjection::dimetric_2to1(10.0)
    };
    frame.clear();
    frame.draw(
        &centred,
        &[Draw {
            prim: Prim::Box {
                center: Vec3::ZERO,
                half: Vec3::new(1.0, 1.0, 1.0),
                yaw: 0.0,
            },
            paint: Paint::Flat(RED),
        }],
    );
    let p = centred.world_to_screen(Vec3::new(0.0, 0.0, 1.0));
    let t = frame.texel(p.x as u32, p.y as u32).unwrap();
    assert_eq!(t.normal, [0, 0, 127]);
    assert!(
        (t.depth - centred.depth(Vec3::new(0.0, 0.0, 1.0))).abs() < 0.1,
        "{t:?}"
    );
}

#[test]
fn overlapping_primitives_sort_per_pixel() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = proj(64, 48, 6.0);
    // Two long boxes crossing through each other: each is in front over part of the overlap.
    let a = Draw {
        prim: Prim::Box {
            center: Vec3::new(0.0, 0.0, 0.5),
            half: Vec3::new(3.0, 0.4, 0.5),
            yaw: 0.2,
        },
        paint: Paint::Flat(RED),
    };
    let b = Draw {
        prim: Prim::Box {
            center: Vec3::new(0.0, 0.0, 0.5),
            half: Vec3::new(0.4, 3.0, 0.8),
            yaw: -0.1,
        },
        paint: Paint::Flat(BLUE),
    };
    let alone = |d: Draw| {
        let mut f = IsoFrame::new(64, 48);
        f.draw(&proj, &[d]);
        f
    };
    let (fa, fb) = (alone(a), alone(b));
    let mut ab = IsoFrame::new(64, 48);
    ab.draw(&proj, &[a, b]);
    let mut ba = IsoFrame::new(64, 48);
    ba.draw(&proj, &[b]);
    ba.draw(&proj, &[a]);
    let (mut red_front, mut blue_front) = (0, 0);
    for ((ta, tb), (x, y)) in fa
        .texels()
        .iter()
        .zip(fb.texels())
        .zip(ab.texels().iter().zip(ba.texels()))
    {
        let want = if ta.depth >= tb.depth { ta } else { tb };
        assert_eq!(x, want);
        assert_eq!(y.color, want.color);
        if !ta.is_empty() && !tb.is_empty() {
            if ta.depth > tb.depth {
                red_front += 1;
            } else {
                blue_front += 1;
            }
        }
    }
    assert!(
        red_front > 10 && blue_front > 10,
        "{red_front} {blue_front}"
    );
}

#[test]
fn sprites_are_hidden_row_by_row_behind_a_wall() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let proj = proj(40, 40, 8.0);
    // A low wall nearer the camera than the sprite's feet hides its legs, not its head.
    let toward = proj.basis().toward_camera();
    let wall_at = Vec3::new(toward.x, toward.y, 0.0).normalize_or_zero() * 0.6;
    let mut frame = IsoFrame::new(40, 40);
    frame.draw(
        &proj,
        &[
            Draw {
                prim: Prim::Sprite {
                    feet: Vec3::ZERO,
                    image: &img,
                    anchor: [2, 7],
                },
                paint: Paint::Flat(WHITE),
            },
            Draw {
                prim: Prim::Box {
                    center: wall_at + Vec3::new(0.0, 0.0, 0.15),
                    half: Vec3::new(1.0, 1.0, 0.15),
                    yaw: proj.yaw,
                },
                paint: Paint::Flat(GREY),
            },
        ],
    );
    let key = [(WHITE, 'w'), (GOLD, 'o'), (GREY, '-')];
    let image = ascii(&frame, &key);
    let joined = image.join("\n");
    assert!(joined.contains('w'), "{joined}");
    // The feet' row is covered by the wall.
    let feet = proj.world_to_screen(Vec3::ZERO);
    let row = &image[feet.y as usize];
    assert!(!row.contains('o'), "{joined}");
    // Holes beside the head show what is behind (nothing here).
    let head = &image[feet.y as usize - 7];
    assert!(head.contains(".ww."), "{joined}");
}

#[test]
fn every_kernel_mode_draws_the_same_frame() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let draws = scene(&img);
    let proj = proj(160, 90, 12.0);
    let mut reference = IsoFrame::new(160, 90);
    reference.draw(&proj, &draws);
    for mode in [
        JobMode::Normal,
        JobMode::Deterministic {
            single_thread: false,
        },
        JobMode::Deterministic {
            single_thread: true,
        },
        JobMode::Shuffle { seed: 7 },
    ] {
        let jobs = JobSystem::with_mode(4, mode);
        let mut frame = IsoFrame::new(160, 90);
        frame.draw_parallel(&jobs, &proj, &draws);
        assert_eq!(hash(&frame), hash(&reference), "{mode:?}");
    }
}

#[test]
fn a_generated_scene_matches_its_hash_golden() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let was = euc_math::det::is_strict();
    euc_math::det::set_strict(true);
    let img = person();
    let mut frame = IsoFrame::new(160, 90);
    frame.draw(&proj(160, 90, 12.0), &scene(&img));
    euc_math::det::set_strict(was);
    assert_eq!(hash(&frame), 0x7755_50ae_ade1_c21b, "{:#x}", hash(&frame));
}

/// 500 generated primitives over a 480 × 270 frame.
pub(crate) fn crowd(seed: u64) -> Vec<Draw<'static>> {
    let mut rng = Rng::stream(seed, StreamId::from_name("euc_iso.crowd"));
    let mut out = Vec::with_capacity(500);
    let colours = [RED, GREEN, BLUE, GREY, GOLD, WHITE];
    for i in 0..500 {
        let p = Vec3::new(rng.f32() * 30.0 - 15.0, rng.f32() * 30.0 - 15.0, 0.0);
        let s = 0.3 + rng.f32() * 0.9;
        let prim = match i % 5 {
            0 => Prim::Box {
                center: p + Vec3::new(0.0, 0.0, s),
                half: Vec3::new(s, s * 0.7, s),
                yaw: rng.f32() * 3.0,
            },
            1 => Prim::Sphere {
                center: p + Vec3::new(0.0, 0.0, s),
                radius: s,
            },
            2 => Prim::Cylinder {
                base: p,
                radius: s * 0.6,
                height: s * 2.5,
            },
            3 => Prim::Capsule {
                a: p + Vec3::new(0.0, 0.0, s),
                b: p + Vec3::new(s * 1.5, s, s * 2.0),
                radius: s * 0.4,
            },
            _ => Prim::Roof {
                base: p,
                half: Vec2::new(s, s * 0.8),
                height: s,
                yaw: rng.f32() * 3.0,
            },
        };
        out.push(Draw {
            prim,
            paint: Paint::Flat(colours[i % colours.len()]),
        });
    }
    out
}

#[test]
fn a_crowd_frame_draws_most_of_the_canvas() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let jobs = JobSystem::new(4);
    let mut frame = IsoFrame::new(480, 270);
    frame.draw_parallel(&jobs, &proj(480, 270, 12.0), &crowd(1));
    let drawn = frame.texels().iter().filter(|t| !t.is_empty()).count();
    assert!(drawn > 480 * 270 / 3, "{drawn}");
}

#[test]
fn upload_writes_a_streaming_texture_of_the_frame_size() {
    let canvas = Canvas2d::default();
    let mut frame = IsoFrame::new(16, 8);
    let tex = canvas.create_streaming_texture(16, 8).unwrap();
    frame.upload(&canvas, tex).unwrap();
    let wrong = canvas.create_streaming_texture(8, 8).unwrap();
    assert!(frame.upload(&canvas, wrong).is_err());
    assert_eq!(frame.rgba().len(), 16 * 8 * 4);
    assert!(frame.texels().iter().all(|t| *t == Texel::EMPTY));
}
