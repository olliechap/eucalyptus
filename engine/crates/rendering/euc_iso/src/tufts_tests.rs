//! ISO-36: bending and reaching sway, a gust that rolls across, and grass tufts grown from the
//! baked ground, on the CPU chunk cache.

use euc_math::{Vec2, Vec3};

use crate::bake::SwayMotion;
use crate::bake_tests::{CHUNK, VIEW};
use crate::frame_tests::{hash, GOLD, GREEN, GREY, RED};
use crate::tests::STRICT;
use crate::{
    sway_level, sway_offset, ChunkCache, ChunkKey, Draw, GroundPaint, GroundSample, Gust, IsoFrame,
    IsoProjection, Paint, Prim, Sway, SwayShape, Texel, Tufts,
};

const SAND: [u8; 4] = [200, 180, 120, 255];
const PINK: [u8; 4] = [250, 60, 200, 255];

fn iso() -> IsoProjection {
    IsoProjection::dimetric_2to1(12.0)
}

fn view_proj() -> IsoProjection {
    IsoProjection {
        origin: Vec2::new(80.0, 48.0),
        ..iso()
    }
}

fn sand(_: GroundSample) -> Option<GroundPaint> {
    Some(GroundPaint::still(Paint::Flat(SAND)))
}

pub(crate) fn tufts(amplitude: u8, height: [u8; 2], bloom_share: f32) -> Tufts {
    Tufts {
        share: 0.3,
        height,
        bloom_share,
        amplitude,
        seed: 7,
        blade: Paint::Flat(GREEN),
        bloom: Paint::Flat(PINK),
    }
}

/// One tall post in chunk (0, 0) swaying as `sway`.
fn post(key: ChunkKey, out: &mut Vec<Draw<'static>>, sway: Sway) {
    if key == (ChunkKey { x: 0, y: 0 }) {
        out.push(
            Draw::new(
                Prim::Box {
                    center: Vec3::new(2.0, 2.0, 1.25),
                    half: Vec3::new(0.25, 0.25, 1.25),
                    yaw: 0.0,
                },
                Paint::Flat(RED),
            )
            .with_sway(sway),
        );
    }
}

fn compose(cache: &mut ChunkCache, proj: &IsoProjection) -> IsoFrame {
    let mut frame = IsoFrame::new(VIEW[0], VIEW[1]);
    cache.compose(&mut frame, proj);
    frame
}

/// The pixels of `color` in each row of `frame`, as sorted x lists by row.
fn columns(frame: &IsoFrame, color: [u8; 4]) -> Vec<Vec<i32>> {
    let w = frame.width() as usize;
    frame
        .texels()
        .chunks(w)
        .map(|row| {
            row.iter()
                .enumerate()
                .filter(|(_, t)| !t.is_empty() && t.color == color)
                .map(|(x, _)| x as i32)
                .collect()
        })
        .collect()
}

#[test]
fn bend_levels_scale_the_offset_by_height() {
    // Levels: 0 at and below the base, the amplitude at and above the top.
    assert_eq!(sway_level(0, 10, 3), 0);
    assert_eq!(sway_level(-4, 10, 3), 0);
    assert_eq!(sway_level(10, 10, 3), 3);
    assert_eq!(sway_level(40, 10, 3), 3);
    assert_eq!(sway_level(5, 10, 3), 2);
    assert_eq!(sway_level(1, 10, 3), 0);
    assert_eq!(sway_level(3, 0, 2), 2);
    // Shift moves every level by the whole offset; Bend scales it; Reach adds y.
    let shift = Sway::new(0, 2);
    let bend = Sway::bend(0, 2);
    for step in 0..8 {
        let o = sway_offset(0, step, 2);
        assert_eq!(shift.offset_at(step, 0), [o, 0]);
        assert_eq!(bend.offset_at(step, 0), [0, 0]);
        assert_eq!(bend.offset_at(step, 2), [o, 0]);
        assert_eq!(bend.offset_at(step, 1)[0], o.signum() * ((o.abs() + 1) / 2));
    }
    assert_eq!(Sway::default().shape, SwayShape::Shift);
    // Runs by height agree with the level of every row, base 40 and top 20.
    for a in 0..5u8 {
        let m = SwayMotion::by_height(Sway::bend(0, a), 40, 20);
        assert_eq!(m.runs.first().map(|r| r.rows[0]), Some(i32::MIN));
        assert_eq!(m.runs.last().map(|r| r.rows[1]), Some(i32::MAX));
        assert!(m.runs.windows(2).all(|w| w[0].rows[1] == w[1].rows[0]));
        for row in 0..60 {
            let run = m.runs.iter().find(|r| r.rows[0] <= row && row < r.rows[1]);
            assert_eq!(
                run.map(|r| r.level),
                Some(sway_level(40 - row, 20, a)),
                "amplitude {a}, row {row}"
            );
        }
    }
}

#[test]
fn bend_keeps_the_base_still_and_moves_the_top() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let sway = Sway::bend(0, 2);
    let mut cache = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, |k, out| post(k, out, sway));
    let rest = columns(&compose(&mut cache, &proj), RED);
    let drawn: Vec<usize> = (0..rest.len()).filter(|&y| !rest[y].is_empty()).collect();
    let (top, bottom) = (drawn[0], drawn[drawn.len() - 1]);
    // The post's base stands at this row: from there down nothing moves.
    let base = proj.world_to_screen(Vec3::new(2.0, 2.0, 0.0)).y.floor() as usize;
    assert!(top + 20 < base && base < bottom, "{top} {base} {bottom}");
    let mut moved = false;
    for step in 0..8 {
        cache.set_flutter_step(step);
        let now = columns(&compose(&mut cache, &proj), RED);
        let o = sway_offset(0, step, 2);
        for y in base..=bottom {
            assert_eq!(now[y], rest[y], "step {step}, row {y} below the base moved");
        }
        // The top rows move by the whole offset, rows halfway by about half of it.
        let shifted: Vec<i32> = rest[top].iter().map(|x| x + o).collect();
        assert_eq!(now[top], shifted, "step {step}");
        let mid = (top + base) / 2;
        let half = o.signum() * ((o.abs() + 1) / 2);
        let shifted: Vec<i32> = rest[mid].iter().map(|x| x + half).collect();
        assert_eq!(now[mid], shifted, "step {step}, row {mid}");
        // No row of the post is left empty: it bends without tearing.
        assert!((top..=bottom).all(|y| !now[y].is_empty()));
        moved |= now != rest;
    }
    assert!(moved);
}

#[test]
fn reach_grows_with_height() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // Over a period, the farthest a level moves in x and in y grows with the level.
    let reach = Sway::reach(3, 4);
    let most = |level: u8| {
        (0..16).fold([0, 0], |m, step| {
            let [dx, dy] = reach.offset_at(step, level);
            [m[0].max(dx.abs()), m[1].max(dy.abs())]
        })
    };
    let spans: Vec<[i32; 2]> = (0..=4).map(most).collect();
    assert_eq!(spans[0], [0, 0]);
    assert_eq!(spans[4], [4, 2]);
    assert!(spans
        .windows(2)
        .all(|w| w[0][0] <= w[1][0] && w[0][1] <= w[1][1]));
    // y runs a quarter period behind x: at the top, y is at its most where x passes 0.
    for step in 0..16 {
        let [dx, dy] = reach.offset_at(step, 4);
        if dx == 0 {
            assert_eq!(dy.abs(), 2, "step {step}");
        }
    }
    // In a baked chunk the post's top rises and sinks while its base stays.
    let proj = view_proj();
    let mut cache = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, |k, out| post(k, out, Sway::reach(0, 4)));
    cache.set_reduced_motion(true);
    let rest = columns(&compose(&mut cache, &proj), RED);
    cache.set_reduced_motion(false);
    let first = |c: &[Vec<i32>]| c.iter().position(|r| !r.is_empty());
    let last = |c: &[Vec<i32>]| c.iter().rposition(|r| !r.is_empty());
    let mut tops = Vec::new();
    for step in 0..16 {
        cache.set_flutter_step(step);
        let now = columns(&compose(&mut cache, &proj), RED);
        assert_eq!(last(&now), last(&rest), "step {step}: the base moved");
        let [_, dy] = Sway::reach(0, 4).offset_at(step, 4);
        let top = first(&now).map(|t| t as i32);
        assert_eq!(top, first(&rest).map(|t| t as i32 + dy), "step {step}");
        tops.push(top);
    }
    assert!(tops.iter().any(|t| *t != tops[0]));
}

/// A row of posts along x, all with the same own phase.
fn fence_of_posts(key: ChunkKey, out: &mut Vec<Draw<'static>>) {
    if key.y != 0 {
        return;
    }
    for i in 0..4 {
        let x = key.x as f32 * CHUNK + i as f32 + 0.5;
        out.push(
            Draw::new(
                Prim::Box {
                    center: Vec3::new(x, 1.0, 0.8),
                    half: Vec3::new(0.15, 0.15, 0.8),
                    yaw: 0.0,
                },
                Paint::Flat(GOLD),
            )
            .with_sway(Sway::new(0, 2)),
        );
    }
}

#[test]
fn a_gust_rolls_across() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    // A wave four metres long along +x: with an amplitude of 2 (eight steps a cycle), a point
    // half a metre further along lags one step, and one a wavelength further is in phase.
    let gust = Gust::new(Vec2::new(3.0, 0.0), 4.0);
    let at = |x: f32, y: f32| gust.phase_at(Vec2::new(x, y), 2);
    for x in [0.0f32, 1.25, -3.0, 7.5] {
        for step in 0..16u32 {
            let here = sway_offset(at(x, 0.0), step, 2);
            assert_eq!(sway_offset(at(x + 0.5, 9.0), step + 1, 2), here, "x {x}");
            assert_eq!(sway_offset(at(x + 4.0, -2.0), step, 2), here, "x {x}");
        }
    }
    assert_eq!(
        Gust::new(Vec2::ZERO, 4.0).phase_at(Vec2::new(3.0, 1.0), 2),
        0
    );
    assert_eq!(gust.phase_at(Vec2::new(3.0, 1.0), 0), 0);
    let sway = gust.sway_at(Sway::bend(5, 2), Vec2::new(0.5, 0.0));
    assert_eq!(
        (sway.phase, sway.shape),
        ((5 + at(0.5, 0.0)) % 8, SwayShape::Bend)
    );
    // In a cache: posts that sway together without a gust move apart with one, and setting a
    // different gust drops what is baked.
    let proj = view_proj();
    let mut cache = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    cache.update(&proj, VIEW, 0, fence_of_posts);
    let calm: Vec<u64> = (0..8)
        .map(|s| {
            cache.set_flutter_step(s);
            hash(&compose(&mut cache, &proj))
        })
        .collect();
    cache.set_gust(Some(Gust::new(Vec2::new(1.0, 0.0), 2.0)));
    assert!(cache.keys().next().is_none());
    assert_eq!(cache.gust(), Some(Gust::new(Vec2::new(1.0, 0.0), 2.0)));
    cache.update(&proj, VIEW, 0, fence_of_posts);
    cache.set_gust(Some(Gust::new(Vec2::new(1.0, 0.0), 2.0)));
    assert!(
        cache.keys().next().is_some(),
        "the same gust keeps the chunks"
    );
    let windy: Vec<u64> = (0..8)
        .map(|s| {
            cache.set_flutter_step(s);
            hash(&compose(&mut cache, &proj))
        })
        .collect();
    assert_ne!(calm, windy);
    // Without a gust every post's top moves alike; with it, at some step two posts' tops are
    // apart by a different amount than at rest.
    let top_row = proj.world_to_screen(Vec3::new(0.5, 1.0, 1.6)).y.floor() as usize + 1;
    let mut rest = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    rest.update(&proj, VIEW, 0, fence_of_posts);
    let still = columns(&compose(&mut rest, &proj), GOLD)[top_row].clone();
    assert!(!still.is_empty());
    let mut spread = false;
    for step in 0..8 {
        cache.set_flutter_step(step);
        let now = columns(&compose(&mut cache, &proj), GOLD)[top_row].clone();
        spread |= now.len() == still.len()
            && now
                .iter()
                .zip(&still)
                .map(|(a, b)| a - b)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                > 1;
    }
    assert!(spread, "the posts' tops never moved apart");
}

/// Ground everywhere, sand, and tufts with it; `post` swaying when given.
fn grassy(cache: &mut ChunkCache, proj: &IsoProjection, sway: Option<Sway>) {
    cache.update_with_ground(
        proj,
        VIEW,
        1,
        |k, out| {
            if let Some(s) = sway {
                post(k, out, s);
            }
        },
        sand,
    );
}

#[test]
fn tufts_are_the_same_every_bake() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let make = || ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(1, [1, 3], 0.2));
    let mut cache = make();
    grassy(&mut cache, &proj, None);
    cache.set_flutter_step(3);
    let first = compose(&mut cache, &proj);
    let blades = first.texels().iter().filter(|t| t.color == GREEN).count();
    let blooms = first.texels().iter().filter(|t| t.color == PINK).count();
    let ground = first.texels().iter().filter(|t| t.color == SAND).count();
    assert!(blades > 400 && blooms > 40, "{blades} {blooms}");
    assert!(ground > blades, "{ground} {blades}");
    // Baked again: the same grass.
    cache.clear();
    grassy(&mut cache, &proj, None);
    assert_eq!(compose(&mut cache, &proj).texels(), first.texels());
    // Baked from elsewhere first, so other chunks are baked in another order: the same grass,
    // across every chunk edge.
    let mut other = make();
    let far = IsoProjection {
        origin: Vec2::new(10.0, 90.0),
        ..iso()
    };
    grassy(&mut other, &far, None);
    grassy(&mut other, &proj, None);
    other.set_flutter_step(3);
    assert_eq!(compose(&mut other, &proj).texels(), first.texels());
    // Another seed grows other grass; no tufts, none.
    let mut reseeded = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(Tufts {
        seed: 8,
        ..tufts(1, [1, 3], 0.2)
    });
    grassy(&mut reseeded, &proj, None);
    reseeded.set_flutter_step(3);
    assert_ne!(compose(&mut reseeded, &proj).texels(), first.texels());
    let mut bare = ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX);
    grassy(&mut bare, &proj, None);
    assert!(compose(&mut bare, &proj)
        .texels()
        .iter()
        .all(|t| t.color == SAND || t.is_empty()));
    assert!(bare.tufts().is_none() && make().tufts().is_some());
}

#[test]
fn blade_bases_never_move() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    // Blades three pixels tall sway a pixel at the tip: the lowest pixel of each stays.
    let mut cache =
        ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(1, [3, 3], 0.0));
    grassy(&mut cache, &proj, None);
    cache.set_reduced_motion(true);
    let rest = compose(&mut cache, &proj);
    cache.set_reduced_motion(false);
    let w = VIEW[0] as usize;
    let t = rest.texels();
    let blade = |t: &Texel| t.color == GREEN;
    // Blade pixels standing on sand: the foot of a blade.
    let feet: Vec<usize> = (0..t.len() - w)
        .filter(|&i| blade(&t[i]) && t[i + w].color == SAND)
        .collect();
    assert!(feet.len() > 100, "{}", feet.len());
    let mut moved = 0;
    for step in 0..4 {
        cache.set_flutter_step(step);
        let now = compose(&mut cache, &proj);
        for &i in &feet {
            assert!(blade(&now.texels()[i]), "step {step}: a foot at {i} moved");
        }
        // Sand only ever turns to blade where a tip swings over it, never to anything else.
        for (a, b) in t.iter().zip(now.texels()) {
            if a.color == SAND && b.color != SAND {
                assert!(blade(b));
            }
        }
        moved += now.texels().iter().zip(t).filter(|(a, b)| a != b).count();
    }
    assert!(moved > 100, "the tips never moved: {moved}");
}

#[test]
fn reduced_motion_holds_tufts_still() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let frames = |reduced: bool| {
        let mut cache =
            ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(2, [1, 3], 0.2));
        cache.set_gust(Some(Gust::new(Vec2::new(1.0, 1.0), 3.0)));
        cache.set_reduced_motion(reduced);
        grassy(&mut cache, &proj, Some(Sway::reach(1, 3)));
        [0.0, 0.25, 0.5, 0.75]
            .map(|t| {
                cache.set_flutter_time(t);
                hash(&compose(&mut cache, &proj))
            })
            .to_vec()
    };
    let moving = frames(false);
    assert!(moving.windows(2).any(|w| w[0] != w[1]), "{moving:?}");
    let held = frames(true);
    // At rest: the same scene with no sway at all.
    let mut still =
        ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(0, [1, 3], 0.2));
    grassy(&mut still, &proj, Some(Sway::reach(1, 0)));
    let rest = hash(&compose(&mut still, &proj));
    assert!(held.iter().all(|h| *h == rest), "{held:?} {rest:#x}");
    assert_ne!(moving, held);
}

#[test]
fn tufts_grow_only_on_baked_ground_and_stay_in_front_of_what_stands_behind() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let proj = view_proj();
    let mut cache =
        ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(1, [2, 3], 0.0));
    // Without the ground pass there is nothing to grow from.
    cache.update(&proj, VIEW, 1, |k, out| post(k, out, Sway::new(0, 0)));
    assert!(compose(&mut cache, &proj)
        .texels()
        .iter()
        .all(|t| t.color != GREEN));
    // With it, a post covers the grass behind it and the grass in front of it covers the post.
    let mut cache =
        ChunkCache::new(iso(), CHUNK, 3.0, usize::MAX).with_tufts(tufts(1, [2, 3], 0.0));
    cache.update_with_ground(
        &proj,
        VIEW,
        1,
        |k, out| {
            if k == (ChunkKey { x: 0, y: 0 }) {
                out.push(Draw::new(
                    Prim::Box {
                        center: Vec3::new(2.0, 2.0, 0.5),
                        half: Vec3::new(1.0, 1.0, 0.5),
                        yaw: 0.0,
                    },
                    Paint::Flat(GREY),
                ));
            }
        },
        sand,
    );
    let frame = compose(&mut cache, &proj);
    let mut live = IsoFrame::new(VIEW[0], VIEW[1]);
    live.draw_ground(&proj, 0.0, sand);
    live.draw(
        &proj,
        &[Draw::new(
            Prim::Box {
                center: Vec3::new(2.0, 2.0, 0.5),
                half: Vec3::new(1.0, 1.0, 0.5),
                yaw: 0.0,
            },
            Paint::Flat(GREY),
        )],
    );
    // Every block pixel is block or a blade, every blade on the block is at its bottom edge.
    let w = VIEW[0] as usize;
    let mut over = 0;
    for (i, (b, l)) in frame.texels().iter().zip(live.texels()).enumerate() {
        if l.color == GREY && b.color != GREY {
            assert_eq!(b.color, GREEN);
            // A blade over the block stands on the ground just below it.
            let below = (1..=3).any(|k| {
                live.texels()
                    .get(i + k * w)
                    .is_some_and(|t| t.color == SAND)
            });
            assert!(below, "a blade at {i} drawn over the block");
            over += 1;
        }
    }
    assert!(over > 0, "no blade stood in front of the block");
}
