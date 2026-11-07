use euc_math::{HashRng, StreamId, Vec2, Vec3};
use euc_tilemap::ExploreMask;

use crate::frame_tests::{hash, person, BLUE, GOLD, GREEN, GREY, RED};
use crate::tests::STRICT;
use crate::{
    draw_explore_mask, ChunkCache, ChunkKey, Draw, IsoCamera, IsoFrame, IsoImage, IsoProjection,
    Paint, Prim,
};

pub(crate) const CHUNK: f32 = 4.0;

/// A chunk's generated scenery: its ground tile and a few props, some crossing its edges.
pub(crate) fn scenery<'a>(key: ChunkKey, img: &'a IsoImage, out: &mut Vec<Draw<'a>>) {
    let base = Vec2::new(key.x as f32 * CHUNK, key.y as f32 * CHUNK);
    let rng = HashRng::new(7);
    let cell = ((key.x as u32 as u64) << 32) | key.y as u32 as u64;
    let r = |i: u64| rng.f32(cell, i, StreamId::from_name("euc_iso.bake_tests"));
    let c = base + Vec2::new(CHUNK * 0.5, CHUNK * 0.5);
    out.push(Draw {
        prim: Prim::Box {
            center: Vec3::new(c.x, c.y, -0.25),
            half: Vec3::new(CHUNK * 0.5, CHUNK * 0.5, 0.25),
            yaw: 0.0,
        },
        paint: Paint::Flat(if (key.x + key.y) % 2 == 0 {
            GREY
        } else {
            GREEN
        }),
    });
    for i in 0..3u64 {
        // Props anywhere in the chunk, up to a metre past its edge.
        let p = base + Vec2::new(r(i * 4) * (CHUNK + 1.0), r(i * 4 + 1) * (CHUNK + 1.0));
        let s = 0.3 + r(i * 4 + 2) * 0.7;
        let prim = match i % 3 {
            0 => Prim::Box {
                center: Vec3::new(p.x, p.y, s),
                half: Vec3::new(s, s * 0.6, s),
                yaw: r(i * 4 + 3) * 3.0,
            },
            1 => Prim::Cylinder {
                base: Vec3::new(p.x, p.y, 0.0),
                radius: s * 0.5,
                height: s * 3.0,
            },
            _ => Prim::Sprite {
                feet: Vec3::new(p.x, p.y, 0.0),
                image: img,
                anchor: [2, 7],
            },
        };
        out.push(Draw {
            prim,
            paint: Paint::Flat([RED, BLUE, GOLD][i as usize]),
        });
    }
}

pub(crate) fn dynamic() -> Vec<Draw<'static>> {
    vec![
        Draw {
            prim: Prim::Sphere {
                center: Vec3::new(2.0, 3.0, 0.5),
                radius: 0.5,
            },
            paint: Paint::Flat(GOLD),
        },
        Draw {
            prim: Prim::Capsule {
                a: Vec3::new(5.0, 1.0, 0.3),
                b: Vec3::new(6.0, 2.5, 1.2),
                radius: 0.3,
            },
            paint: Paint::Flat(BLUE),
        },
    ]
}

pub(crate) const VIEW: [u32; 2] = [160, 96];

#[test]
fn a_baked_frame_equals_a_full_redraw_texel_for_texel() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    for (i, center) in [(0.0, 0.0), (37.0, 11.0), (-50.0, 63.0), (120.0, -40.0)]
        .into_iter()
        .enumerate()
    {
        cam.look_at_px(Vec2::new(center.0, center.1));
        let proj = cam.view_projection();
        let report = cache.update(&proj, VIEW, 1, |k, out| scenery(k, &img, out));
        if i == 0 {
            assert!(report.baked.len() > 4, "{report:?}");
        }
        let mut baked = IsoFrame::new(VIEW[0], VIEW[1]);
        cache.compose(&mut baked, &proj);
        baked.draw(&proj, &dynamic());

        let mut all = Vec::new();
        for key in cache.keys() {
            scenery(key, &img, &mut all);
        }
        all.extend(dynamic());
        let mut full = IsoFrame::new(VIEW[0], VIEW[1]);
        full.draw(&proj, &all);
        for (n, (a, b)) in baked.texels().iter().zip(full.texels()).enumerate() {
            assert_eq!(a, b, "view {i}, pixel ({}, {})", n % 160, n / 160);
        }
        assert!(baked.texels().iter().filter(|t| !t.is_empty()).count() > 160 * 96 / 2);
    }
    // A second update at the same place bakes nothing new.
    let proj = cam.view_projection();
    assert!(cache
        .update(&proj, VIEW, 1, |k, out| scenery(k, &img, out))
        .baked
        .is_empty());
}

#[test]
fn chunks_bake_once_and_evict_under_the_budget() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let img = person();
    let iso = IsoProjection::dimetric_2to1(12.0);
    let mut cam = IsoCamera::new(iso, Vec2::new(VIEW[0] as f32, VIEW[1] as f32));
    // Measure the cache at one view, then set a budget of about three views' worth.
    let mut probe = ChunkCache::new(iso, CHUNK, 2.0, usize::MAX);
    probe.update(&cam.view_projection(), VIEW, 0, |k, out| {
        scenery(k, &img, out)
    });
    let budget = probe.bytes() * 3;
    let mut cache = ChunkCache::new(iso, CHUNK, 2.0, budget);
    let mut bakes = std::collections::BTreeMap::<ChunkKey, u32>::new();
    let mut evicted_total = 0;
    for step in 0..40 {
        cam.look_at_px(Vec2::new(step as f32 * 40.0, 0.0));
        let proj = cam.view_projection();
        let near = cache.chunks_near(&proj, VIEW, 0);
        let report = cache.update(&proj, VIEW, 0, |k, out| scenery(k, &img, out));
        for k in &report.baked {
            *bakes.entry(*k).or_default() += 1;
        }
        for k in &report.evicted {
            assert!(
                near.binary_search(k).is_err(),
                "evicted a chunk in view: {k:?}"
            );
        }
        evicted_total += report.evicted.len();
        assert!(
            report.bytes <= budget,
            "step {step}: {} > {budget}",
            report.bytes
        );
        assert_eq!(report.bytes, cache.bytes());
        for k in near {
            assert!(cache.is_baked(k));
        }
    }
    assert!(evicted_total > 10, "{evicted_total}");
    // Scrolling one way, nothing is baked twice.
    assert!(bakes.values().all(|n| *n == 1), "{bakes:?}");
    // Going back bakes the evicted chunks again.
    cam.look_at_px(Vec2::ZERO);
    let report = cache.update(&cam.view_projection(), VIEW, 0, |k, out| {
        scenery(k, &img, out)
    });
    assert!(!report.baked.is_empty());
}

#[test]
fn an_exploration_mask_hides_unseen_ground() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..IsoProjection::dimetric_2to1(12.0)
    };
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    frame.draw(
        &proj,
        &[Draw {
            prim: Prim::Box {
                center: Vec3::new(0.0, 0.0, -0.25),
                half: Vec3::new(20.0, 20.0, 0.25),
                yaw: 0.0,
            },
            paint: Paint::Flat(GREY),
        }],
    );
    let mut mask = ExploreMask::new(0.5, 16).unwrap();
    mask.reveal_circle(Vec2::ZERO, 3.0, 1.0);
    const FOG: [u8; 4] = [10, 10, 30, 255];
    let before = hash(&frame);
    draw_explore_mask(&mut frame, &proj, &mask, FOG);
    assert_ne!(hash(&frame), before);
    let at = |p: Vec2| {
        let s = proj.world_to_screen(Vec3::new(p.x, p.y, 0.0));
        frame.texel(s.x as u32, s.y as u32).unwrap().color
    };
    // Seen ground shows, unseen is fog, and the falloff ring dithers between them.
    assert_eq!(at(Vec2::new(0.3, 0.2)), GREY);
    assert_eq!(at(Vec2::new(1.5, -1.0)), GREY);
    assert_eq!(at(Vec2::new(4.0, 0.0)), FOG);
    assert_eq!(at(Vec2::new(-3.0, -3.0)), FOG);
    let ring: Vec<[u8; 4]> = (0..64)
        .map(|i| {
            let a = i as f32 / 64.0 * std::f32::consts::TAU;
            at(Vec2::new(a.cos(), a.sin()) * 2.5)
        })
        .collect();
    assert!(ring.contains(&GREY) && ring.contains(&FOG), "{ring:?}");
}
