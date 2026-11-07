use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use euc_math::{Quat, Vec2, Vec3};

use crate::tests::STRICT;
use crate::{
    blend_poses, rotation_about, Bone, BoneMask, BonePose, ClipPlayer, Draw, FigureClip,
    FigureError, FigurePlacement, IsoFrame, IsoProjection, Paint, Part, PartShape, Prim, Rig,
    MAX_LOOPS_PER_TICK,
};

fn close(a: Vec3, b: Vec3, what: &str) {
    assert!(
        (a - b).length() < 1e-5,
        "{what}: {a:?} is not {b:?} (off by {})",
        (a - b).length()
    );
}

/// A trunk standing on a 0.5 m post, an arm turned forward off its tip, and a hand offset 0.1 m
/// to the arm's side.
fn chain() -> Rig {
    let mut rig = Rig::new();
    let trunk = rig
        .add_bone(Bone::new(None, 1.0).with_offset(Vec3::new(0.0, 0.0, 0.5)))
        .unwrap();
    let arm = rig
        .add_bone(Bone::new(Some(trunk), 0.5).with_rest(rotation_about(Vec3::Y, FRAC_PI_2)))
        .unwrap();
    rig.add_bone(Bone::new(Some(arm), 0.25).with_offset(Vec3::new(0.0, 0.1, 0.0)))
        .unwrap();
    rig
}

fn posed(rig: &Rig, local: &[Quat], place: FigurePlacement) -> Vec<BonePose> {
    let mut out = Vec::new();
    rig.pose(local, place, &mut out);
    out
}

#[test]
fn a_rest_chain_poses_where_its_offsets_and_rests_put_it() {
    let rig = chain();
    let p = posed(&rig, &[], FigurePlacement::new(Vec3::ZERO, 0.0));
    close(p[0].root, Vec3::new(0.0, 0.0, 0.5), "trunk root");
    close(p[0].tip, Vec3::new(0.0, 0.0, 1.5), "trunk tip");
    // Turned +90 degrees about y, the arm's +z points along +x.
    close(p[1].root, Vec3::new(0.0, 0.0, 1.5), "arm root");
    close(p[1].tip, Vec3::new(0.5, 0.0, 1.5), "arm tip");
    close(p[2].root, Vec3::new(0.5, 0.1, 1.5), "hand root");
    close(p[2].tip, Vec3::new(0.75, 0.1, 1.5), "hand tip");
}

#[test]
fn turns_from_rest_carry_down_the_chain() {
    let rig = chain();
    // The trunk turns 90 degrees left; the hand bends 90 degrees about its own x.
    let local = [
        rotation_about(Vec3::Z, FRAC_PI_2),
        Quat::IDENTITY,
        rotation_about(Vec3::X, FRAC_PI_2),
    ];
    let p = posed(
        &rig,
        &local,
        FigurePlacement::new(Vec3::new(10.0, 20.0, 0.0), 0.0),
    );
    close(p[0].tip, Vec3::new(10.0, 20.0, 1.5), "trunk tip");
    // The arm now points along +y.
    close(p[1].tip, Vec3::new(10.0, 20.5, 1.5), "arm tip");
    // The arm's y axis is world -x, so the hand sits 0.1 m to -x of the arm's tip...
    close(p[2].root, Vec3::new(9.9, 20.5, 1.5), "hand root");
    // ...and, bent about its x, its +z goes to its parent's -y, which is world +x.
    close(p[2].tip, Vec3::new(10.15, 20.5, 1.5), "hand tip");
}

#[test]
fn a_clip_interpolates_its_keys_and_holds_past_them() {
    let rig = chain();
    let mut clip = FigureClip::new(1.0, false);
    clip.add_key(0, 0.25, Quat::IDENTITY);
    clip.add_key(0, 0.75, rotation_about(Vec3::Z, FRAC_PI_2));
    let mut local = Vec::new();
    let place = FigurePlacement::new(Vec3::ZERO, 0.0);
    let arm_tip = |local: &[Quat]| posed(&rig, local, place)[1].tip;
    for (t, angle) in [
        (0.0, 0.0),
        (0.25, 0.0),
        (0.5, FRAC_PI_4),
        (0.75, FRAC_PI_2),
        (5.0, FRAC_PI_2),
    ] {
        clip.sample(rig.bones().len(), t, &mut local);
        assert_eq!(local.len(), 3);
        assert_eq!(
            local[1],
            Quat::IDENTITY,
            "a bone without keys stays at rest"
        );
        let want = Vec3::new(0.5 * angle.cos(), 0.5 * angle.sin(), 1.5);
        close(arm_tip(&local), want, &format!("arm tip at {t} s"));
    }
}

#[test]
fn turning_the_facing_turns_every_posed_point_about_the_figure() {
    let rig = chain();
    let local = [
        rotation_about(Vec3::new(1.0, 2.0, 0.5), 0.7),
        rotation_about(Vec3::X, -0.4),
        rotation_about(Vec3::new(0.0, 1.0, 1.0), 1.1),
    ];
    let at = Vec3::new(3.0, -2.0, 0.25);
    let base = posed(&rig, &local, FigurePlacement::new(at, 0.0));
    for facing in [0.3, FRAC_PI_2, 2.0, PI, -1.3] {
        let turn = rotation_about(Vec3::Z, facing);
        let p = posed(&rig, &local, FigurePlacement::new(at, facing));
        for (i, (b, t)) in base.iter().zip(&p).enumerate() {
            close(
                t.root,
                at + turn.rotate(b.root - at),
                &format!("bone {i} root, facing {facing}"),
            );
            close(
                t.tip,
                at + turn.rotate(b.tip - at),
                &format!("bone {i} tip, facing {facing}"),
            );
        }
    }
}

#[test]
fn bad_bones_and_parts_are_refused() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.add_bone(Bone::new(Some(0), 1.0)),
        Err(FigureError::BadParent { parent: 0 })
    );
    assert_eq!(
        rig.add_bone(Bone::new(None, -1.0)),
        Err(FigureError::BadBone)
    );
    assert_eq!(
        rig.add_bone(Bone::new(None, 1.0).with_offset(Vec3::new(f32::NAN, 0.0, 0.0))),
        Err(FigureError::BadBone)
    );
    let paint = Paint::Flat([255; 4]);
    let part = Part {
        bone: 0,
        shape: PartShape::Limb { radius: 0.1 },
        paint,
    };
    assert_eq!(rig.add_part(part), Err(FigureError::NoSuchBone { bone: 0 }));
    assert_eq!(rig.add_bone(Bone::new(None, 1.0)), Ok(0));
    assert_eq!(rig.add_part(part), Ok(()));
}

const START: u32 = 1;
const LAND: u32 = 2;
const END: u32 = 3;

/// Plays `clip` with the steps `dts` and returns, for each fire, the id and the span of clip time
/// (unwrapped, from the first advance) its tick covered.
fn play(clip: &FigureClip, dts: impl Iterator<Item = f32>) -> Vec<(u32, f64, f64)> {
    let mut player = ClipPlayer::new();
    let mut fired = Vec::new();
    let mut out = Vec::new();
    let mut now = 0.0f64;
    for dt in dts {
        out.clear();
        player.advance(clip, dt, &mut out);
        let next = now + dt as f64;
        fired.extend(out.iter().map(|&id| (id, now, next)));
        now = next;
    }
    fired
}

fn steps(rate_hz: f32, seconds: f32) -> impl Iterator<Item = f32> {
    let n = (seconds * rate_hz).ceil() as usize;
    std::iter::repeat_n(1.0 / rate_hz, n)
}

/// Uneven steps: tiny, zero, long and frame-ish, cycled until `seconds` have passed.
fn irregular(seconds: f32) -> impl Iterator<Item = f32> {
    let pattern = [0.001, 0.05, 0.0, 0.016, 0.3, 0.0333, 0.7, 0.0071, 0.12, 0.2];
    let mut sum = 0.0;
    pattern.into_iter().cycle().take_while(move |dt| {
        let go = sum < seconds;
        sum += dt;
        go
    })
}

/// Each marker fired the right number of times, each time in a tick that covered one of its
/// crossings (unwrapped time `k * duration + marker`).
fn check(fired: &[(u32, f64, f64)], id: u32, at: f64, duration: f64, want: usize, what: &str) {
    let mine: Vec<_> = fired.iter().filter(|f| f.0 == id).collect();
    assert_eq!(
        mine.len(),
        want,
        "{what}: marker {id} fired {} times",
        mine.len()
    );
    for (k, (_, from, to)) in mine.iter().enumerate() {
        let cross = k as f64 * duration + at;
        assert!(
            *from <= cross + 1e-4 && cross <= *to + 1e-4,
            "{what}: marker {id} crossing {k} at {cross} fired in a tick over ({from}, {to}]"
        );
    }
}

#[test]
fn looping_notifies_fire_once_per_crossing_at_any_frame_rate() {
    let mut clip = FigureClip::new(1.0, true);
    clip.add_notify(0.0, START);
    clip.add_notify(0.4, LAND);
    clip.add_notify(1.0, END);
    // 2.7 s: three starts (0, 1, 2), three landings (0.4, 1.4, 2.4), two ends (1, 2).
    let runs: Vec<(&str, Vec<f32>)> = vec![
        ("30 Hz", steps(30.0, 2.7).collect()),
        ("60 Hz", steps(60.0, 2.7).collect()),
        ("144 Hz", steps(144.0, 2.7).collect()),
        ("irregular", irregular(2.7).collect()),
    ];
    for (what, dts) in runs {
        let fired = play(&clip, dts.into_iter());
        // The start marker is first crossed at 0, the end marker at 1.
        check(&fired, START, 0.0, 1.0, 3, what);
        check(&fired, LAND, 0.4, 1.0, 3, what);
        check(&fired, END, 1.0, 1.0, 2, what);
        // In time order: each wrap fires the end before the next start.
        let order: Vec<u32> = fired.iter().map(|f| f.0).collect();
        assert_eq!(
            order,
            [START, LAND, END, START, LAND, END, START, LAND],
            "{what}"
        );
    }
}

#[test]
fn a_step_that_lands_on_a_marker_fires_it_once() {
    let mut clip = FigureClip::new(1.0, true);
    clip.add_notify(0.5, LAND);
    clip.add_notify(0.0, START);
    let mut player = ClipPlayer::new();
    let mut out = Vec::new();
    for _ in 0..8 {
        player.advance(&clip, 0.25, &mut out);
    }
    // Starts at 0, 1 and 2 (the cursor lands on 2 exactly); landings at 0.5 and 1.5.
    assert_eq!(out, [START, LAND, START, LAND, START]);
    assert_eq!(player.time_s(), 0.0);
}

#[test]
fn a_long_step_clamps_the_loops_it_crosses() {
    let mut clip = FigureClip::new(1.0, true);
    clip.add_notify(0.4, LAND);
    let mut player = ClipPlayer::new();
    let mut out = Vec::new();
    player.advance(&clip, 0.1, &mut out);
    assert!(out.is_empty());
    player.advance(&clip, 10.0, &mut out);
    assert_eq!(out.len(), MAX_LOOPS_PER_TICK as usize);
    assert!((player.time_s() - 0.1).abs() < 1e-5, "{}", player.time_s());
}

#[test]
fn a_clip_that_does_not_loop_fires_its_end_once() {
    let mut clip = FigureClip::new(1.0, false);
    clip.add_notify(0.0, START);
    clip.add_notify(0.4, LAND);
    // Clamped into the clip, at its end.
    clip.add_notify(5.0, END);
    assert_eq!(clip.notifies()[2].time_s, 1.0);
    let runs: Vec<(&str, Vec<f32>)> = vec![
        ("30 Hz", steps(30.0, 2.5).collect()),
        ("60 Hz", steps(60.0, 2.5).collect()),
        ("144 Hz", steps(144.0, 2.5).collect()),
        ("irregular", irregular(2.5).collect()),
    ];
    for (what, dts) in runs {
        let fired = play(&clip, dts.into_iter());
        check(&fired, START, 0.0, 1.0, 1, what);
        check(&fired, LAND, 0.4, 1.0, 1, what);
        check(&fired, END, 1.0, 1.0, 1, what);
    }
    let mut player = ClipPlayer::new();
    let mut out = Vec::new();
    player.advance(&clip, 3.0, &mut out);
    assert_eq!(out, [START, LAND, END]);
    assert!(player.finished(&clip));
    assert_eq!(player.time_s(), 1.0);
    out.clear();
    player.advance(&clip, 1.0, &mut out);
    player.advance(&clip, f32::NAN, &mut out);
    player.advance(&clip, -1.0, &mut out);
    assert!(out.is_empty());
    player.restart();
    player.advance(&clip, 0.0, &mut out);
    assert_eq!(out, [START], "a restart fires the start again");
}

const SKIN: [u8; 4] = [230, 180, 140, 255];
const CLOTH: [u8; 4] = [40, 80, 200, 255];
const STEEL: [u8; 4] = [200, 200, 210, 255];

/// A small swordsman: legs, a body, a head, and a sword arm held forward.
fn swordsman() -> Rig {
    let mut rig = Rig::new();
    let down = rotation_about(Vec3::X, PI);
    let hips = rig
        .add_bone(Bone::new(None, 0.6).with_offset(Vec3::new(0.0, 0.0, 0.8)))
        .unwrap();
    let part = |rig: &mut Rig, bone, shape, color| {
        rig.add_part(Part {
            bone,
            shape,
            paint: Paint::Flat(color),
        })
        .unwrap()
    };
    for side in [-0.15, 0.15] {
        let leg = rig
            .add_bone(
                Bone::new(Some(hips), 0.75)
                    .with_offset(Vec3::new(0.0, side, -0.6))
                    .with_rest(down),
            )
            .unwrap();
        part(&mut rig, leg, PartShape::Limb { radius: 0.1 }, CLOTH);
    }
    part(&mut rig, hips, PartShape::Limb { radius: 0.22 }, CLOTH);
    let head = rig.add_bone(Bone::new(Some(hips), 0.3)).unwrap();
    part(
        &mut rig,
        head,
        PartShape::Sphere {
            center: Vec3::new(0.0, 0.0, 0.18),
            radius: 0.18,
        },
        SKIN,
    );
    let arm = rig
        .add_bone(
            Bone::new(Some(hips), 0.5)
                .with_offset(Vec3::new(0.0, -0.3, -0.1))
                .with_rest(rotation_about(Vec3::Y, FRAC_PI_2)),
        )
        .unwrap();
    part(&mut rig, arm, PartShape::Limb { radius: 0.07 }, SKIN);
    part(
        &mut rig,
        arm,
        PartShape::Capsule {
            a: Vec3::new(0.0, 0.0, 0.5),
            b: Vec3::new(0.0, 0.0, 1.3),
            radius: 0.04,
        },
        STEEL,
    );
    part(
        &mut rig,
        hips,
        PartShape::Box {
            center: Vec3::new(-0.2, 0.0, 0.3),
            half: Vec3::new(0.05, 0.2, 0.25),
        },
        CLOTH,
    );
    rig
}

fn swing() -> FigureClip {
    let mut clip = FigureClip::new(0.6, true);
    let arm = 4;
    clip.add_key(arm, 0.0, rotation_about(Vec3::X, 0.0));
    clip.add_key(arm, 0.3, rotation_about(Vec3::Y, -1.0));
    clip.add_key(arm, 0.6, rotation_about(Vec3::X, 0.0));
    clip.add_notify(0.3, LAND);
    clip
}

fn render(rig: &Rig, facing: f32) -> (Vec<Draw<'static>>, IsoFrame) {
    let mut draws = Vec::new();
    rig.draw_clip(
        &swing(),
        0.15,
        FigurePlacement::new(Vec3::new(0.0, 0.0, 0.0), facing),
        &mut draws,
    );
    let mut frame = IsoFrame::new(64, 64);
    let proj = IsoProjection {
        origin: Vec2::new(32.0, 44.0),
        ..IsoProjection::dimetric_2to1(16.0)
    };
    frame.draw(&proj, &draws);
    (draws, frame)
}

#[test]
fn a_figure_draws_into_a_frame_and_differs_by_facing() {
    let _guard = STRICT.lock().unwrap_or_else(|e| e.into_inner());
    let rig = swordsman();
    assert_eq!(rig.parts().len(), 7);
    let (draws, frame) = render(&rig, 0.0);
    assert_eq!(draws.len(), rig.parts().len());
    assert!(matches!(draws[0].prim, Prim::Capsule { .. }));
    let covered = |f: &IsoFrame| f.texels().iter().filter(|t| !t.is_empty()).count();
    let colors = |f: &IsoFrame| {
        let mut seen: Vec<[u8; 4]> = f
            .texels()
            .iter()
            .filter(|t| !t.is_empty())
            .map(|t| t.color)
            .collect();
        seen.sort();
        seen.dedup();
        seen
    };
    assert!(covered(&frame) > 150, "{} pixels", covered(&frame));
    assert_eq!(colors(&frame), {
        let mut c = vec![SKIN, CLOTH, STEEL];
        c.sort();
        c
    });
    for facing in [FRAC_PI_2, PI, -FRAC_PI_2, 0.8] {
        let (turned, turned_frame) = render(&rig, facing);
        assert_ne!(draws, turned, "facing {facing}");
        assert!(covered(&turned_frame) > 150, "facing {facing}");
        let differ = frame
            .texels()
            .iter()
            .zip(turned_frame.texels())
            .filter(|(a, b)| a.color != b.color)
            .count();
        assert!(differ > 10, "facing {facing}: {differ} pixels differ");
    }
}

fn bits(q: Quat) -> [u32; 4] {
    [q.x.to_bits(), q.y.to_bits(), q.z.to_bits(), q.w.to_bits()]
}

/// A trunk with two legs and two arms, each arm with a hand.
fn walker() -> (Rig, [u16; 7]) {
    let mut rig = Rig::new();
    let trunk = rig.add_bone(Bone::new(None, 0.6)).unwrap();
    let leg_l = rig.add_bone(Bone::new(None, 0.5)).unwrap();
    let leg_r = rig.add_bone(Bone::new(None, 0.5)).unwrap();
    let arm_l = rig.add_bone(Bone::new(Some(trunk), 0.4)).unwrap();
    let hand_l = rig.add_bone(Bone::new(Some(arm_l), 0.1)).unwrap();
    let arm_r = rig.add_bone(Bone::new(Some(trunk), 0.4)).unwrap();
    let hand_r = rig.add_bone(Bone::new(Some(arm_r), 0.1)).unwrap();
    (rig, [trunk, leg_l, leg_r, arm_l, hand_l, arm_r, hand_r])
}

#[test]
fn a_bone_mask_holds_its_bones_and_a_subtree() {
    let (rig, [trunk, leg_l, _, arm_l, hand_l, arm_r, hand_r]) = walker();
    let arms = rig.subtree_mask(arm_l).union(rig.subtree_mask(arm_r));
    for b in [arm_l, hand_l, arm_r, hand_r] {
        assert!(arms.contains(b));
    }
    assert!(!arms.contains(trunk) && !arms.contains(leg_l));
    let upper = rig.subtree_mask(trunk);
    assert_eq!(upper, BoneMask::of(&[trunk, arm_l, hand_l, arm_r, hand_r]));
    assert_eq!(rig.subtree_mask(99), BoneMask::NONE);
    assert!(BoneMask::ALL.contains(255) && !BoneMask::ALL.contains(256));
    assert!(upper.inverse().contains(leg_l));
    let mut m = BoneMask::of(&[3, 70, 200]);
    m.remove(70);
    assert!(m.contains(3) && !m.contains(70) && m.contains(200));
}

#[test]
fn blend_with_a_mask_takes_masked_bones_from_a_and_the_rest_from_b() {
    let a: Vec<Quat> = (0..6)
        .map(|i| rotation_about(Vec3::new(1.0, i as f32, 0.5), 0.3 + i as f32 * 0.4))
        .collect();
    let b: Vec<Quat> = (0..6)
        .map(|i| rotation_about(Vec3::new(0.2, 1.0, i as f32), -0.7 + i as f32 * 0.2))
        .collect();
    let mask = BoneMask::of(&[1, 3, 4]);
    let mut out = Vec::new();
    // The ends are exact.
    blend_poses(&a, &b, 1.0, &mask, &mut out);
    for i in 0..6 {
        let want = if mask.contains(i as u16) { a[i] } else { b[i] };
        assert_eq!(bits(out[i]), bits(want), "bone {i} at 1");
    }
    blend_poses(&a, &b, 0.0, &mask, &mut out);
    assert!(out.iter().zip(&b).all(|(o, q)| bits(*o) == bits(*q)));
    blend_poses(&a, &b, 1.5, &mask, &mut out);
    assert_eq!(bits(out[3]), bits(a[3]));
    blend_poses(&a, &b, -1.0, &mask, &mut out);
    assert_eq!(bits(out[3]), bits(b[3]));
    // Between, masked bones turn between the two and the rest keep b.
    blend_poses(&a, &b, 0.5, &mask, &mut out);
    for i in 0..6 {
        if mask.contains(i as u16) {
            let p = Vec3::new(0.3, -0.2, 1.0);
            let (pa, pb, po) = (a[i].rotate(p), b[i].rotate(p), out[i].rotate(p));
            assert!((po - pa).length() < (pb - pa).length(), "bone {i}");
            assert!((po - pb).length() < (pb - pa).length(), "bone {i}");
        } else {
            assert_eq!(bits(out[i]), bits(b[i]));
        }
    }
    // A shorter pose is the identity past its end.
    blend_poses(&a[..2], &b, 1.0, &BoneMask::ALL, &mut out);
    assert_eq!(out.len(), 6);
    assert_eq!(bits(out[4]), bits(Quat::IDENTITY));
}

#[test]
fn a_clip_drives_the_arms_while_code_drives_the_legs() {
    let (rig, [_, leg_l, leg_r, arm_l, hand_l, arm_r, _]) = walker();
    // A keyed reload: the left arm swings up and its hand turns.
    let mut clip = FigureClip::new(1.0, false);
    clip.add_key(arm_l, 0.0, Quat::IDENTITY);
    clip.add_key(arm_l, 1.0, rotation_about(Vec3::Y, -FRAC_PI_2));
    clip.add_key(hand_l, 0.0, rotation_about(Vec3::X, 0.4));
    clip.add_key(leg_l, 0.0, rotation_about(Vec3::Y, 1.0));
    let arms = rig.subtree_mask(arm_l).union(rig.subtree_mask(arm_r));
    let n = rig.bones().len();
    for (step, time) in [0.0f32, 0.35, 0.5, 1.0].into_iter().enumerate() {
        // Procedural legs and a swing on every bone.
        let swing = step as f32 * 0.3 - 0.4;
        let procedural: Vec<Quat> = (0..n)
            .map(|i| rotation_about(Vec3::Y, swing * if i % 2 == 0 { 1.0 } else { -1.0 }))
            .collect();
        let mut sampled = Vec::new();
        clip.sample(n, time, &mut sampled);
        for weight in [0.0, 0.3, 1.0] {
            let mut want = Vec::new();
            blend_poses(&sampled, &procedural, weight, &arms, &mut want);
            let mut over = procedural.clone();
            clip.sample_over(time, weight, &arms, &mut over);
            let w: Vec<_> = want.iter().map(|q| bits(*q)).collect();
            let o: Vec<_> = over.iter().map(|q| bits(*q)).collect();
            assert_eq!(o, w, "time {time}, weight {weight}");
            // The legs stay the code's even where the clip keys them.
            for leg in [leg_l, leg_r] {
                assert_eq!(bits(over[leg as usize]), bits(procedural[leg as usize]));
            }
            if weight == 1.0 {
                assert_eq!(bits(over[arm_l as usize]), bits(sampled[arm_l as usize]));
                // A masked bone the clip does not key takes its rest.
                assert_eq!(bits(over[arm_r as usize]), bits(Quat::IDENTITY));
            }
        }
        // The blended pose poses the rig: the legs where the code put them.
        let mut over = procedural.clone();
        clip.sample_over(time, 1.0, &arms, &mut over);
        let place = FigurePlacement::new(Vec3::ZERO, 0.3);
        let blended = posed(&rig, &over, place);
        let code = posed(&rig, &procedural, place);
        close(
            blended[leg_l as usize].tip,
            code[leg_l as usize].tip,
            "left leg",
        );
        close(
            blended[leg_r as usize].tip,
            code[leg_r as usize].tip,
            "right leg",
        );
    }
}
