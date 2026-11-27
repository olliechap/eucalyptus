//! GAME-23: the active view. The choice on the tick, blends by the table, cuts counted once,
//! blends continuous between ticks, and the choice and the tick's view bit-identical across runs.

use euc_ecs::{Entity, World};
use euc_gameplay_camera::*;
use euc_math::{DVec3, Quat, Vec3, WorldPos};

const TICK: f64 = 1.0 / 60.0;

fn entities(n: usize) -> Vec<Entity> {
    let mut world = World::new(euc_ecs::WorldDesc::default());
    (0..n).map(|_| world.spawn()).collect()
}

fn view_at(x: f64, yaw: f32, fov: f32) -> CameraView {
    CameraView {
        position: WorldPos(DVec3::new(x, 2.0, 0.0)),
        rotation: Quat::from_axis_angle(Vec3::UP, yaw),
        fov_deg: fov,
        mode: CameraMode::ThirdPerson,
    }
}

fn bits(v: &CameraView) -> [u64; 8] {
    let p = v.position.0;
    [
        p.x.to_bits(),
        p.y.to_bits(),
        p.z.to_bits(),
        u64::from(v.rotation.x.to_bits()),
        u64::from(v.rotation.y.to_bits()),
        u64::from(v.rotation.z.to_bits()),
        u64::from(v.rotation.w.to_bits()),
        u64::from(v.fov_deg.to_bits()),
    ]
}

fn gameplay() -> ViewCandidate {
    ViewCandidate::new(ViewKind::Gameplay)
}

fn cinematic() -> ViewCandidate {
    ViewCandidate::new(ViewKind::Cinematic)
}

#[test]
fn the_highest_priority_wins_whatever_the_order() {
    let e = entities(4);
    let mut c = vec![
        (e[0], gameplay()),
        (e[1], cinematic()),
        (e[2], cinematic()),
        (e[3], ViewCandidate::new(ViewKind::Photo)),
    ];
    c[3].1.enabled = false;
    let mut a = ViewArbiter::default();
    a.choose(&c, TICK);
    // Two cinematic cameras tie: the lower entity id wins.
    assert_eq!(a.active(), Some((e[1], ViewKind::Cinematic)));
    for order in [[3, 2, 1, 0], [2, 0, 3, 1]] {
        let shuffled: Vec<_> = order.iter().map(|&i| c[i]).collect();
        let mut b = ViewArbiter::default();
        b.choose(&shuffled, TICK);
        assert_eq!(b.active(), a.active());
    }
    // A priority set by the game beats the kind's.
    c[0].1.priority = 1000;
    a.choose(&c, TICK);
    assert_eq!(a.active(), Some((e[0], ViewKind::Gameplay)));
    // Nobody wants the view.
    for x in &mut c {
        x.1.enabled = false;
    }
    a.choose(&c, TICK);
    assert_eq!(a.active(), None);
    assert_eq!(a.resolve(a.time_s(), None, None), None);
}

#[test]
fn blend_rules_match_the_most_specific_first() {
    let half = ViewBlend::new(0.5, BlendCurve::Linear);
    let one = ViewBlend::new(1.0, BlendCurve::EaseIn);
    let two = ViewBlend::new(2.0, BlendCurve::EaseOut);
    let table = ViewBlends {
        default: ViewBlend::new(0.25, BlendCurve::SmoothStep),
        rules: vec![
            BlendRule {
                from: Some(ViewKind::Gameplay),
                to: None,
                blend: two,
            },
            BlendRule {
                from: None,
                to: Some(ViewKind::Cinematic),
                blend: one,
            },
            BlendRule {
                from: Some(ViewKind::Gameplay),
                to: Some(ViewKind::Cinematic),
                blend: half,
            },
        ],
    };
    assert!(table.validate().is_ok());
    use ViewKind::*;
    assert_eq!(table.find(Gameplay, Cinematic), half);
    assert_eq!(table.find(Replay, Cinematic), one);
    assert_eq!(table.find(Gameplay, Replay), two);
    assert_eq!(table.find(Replay, Spectator), table.default);
    // The engine's defaults: photo mode cuts both ways, anything else smooths over 0.5 s.
    let d = ViewBlends::default();
    assert!(d.find(Gameplay, Photo).is_cut());
    assert!(d.find(Photo, Cinematic).is_cut());
    assert_eq!(d.find(Gameplay, Cinematic), ViewBlend::default());
    // Blends are data: the table round-trips, and a partial one fills in defaults.
    let json = serde_json::to_string(&table).unwrap();
    assert_eq!(serde_json::from_str::<ViewBlends>(&json).unwrap(), table);
    let partial: ViewBlends =
        serde_json::from_str(r#"{"rules":[{"to":"Photo","blend":{"duration_s":0.0}}]}"#).unwrap();
    assert_eq!(partial.default, ViewBlend::default());
    assert!(partial.find(Gameplay, Photo).is_cut());
    let bad = ViewBlends {
        default: ViewBlend::new(f32::NAN, BlendCurve::Linear),
        rules: vec![],
    };
    assert!(bad.validate().is_err());
}

#[test]
fn curves_are_exact_at_the_ends_and_cuts_weigh_one() {
    for curve in [
        BlendCurve::Linear,
        BlendCurve::SmoothStep,
        BlendCurve::EaseIn,
        BlendCurve::EaseOut,
    ] {
        assert_eq!(curve.eval(0.0), 0.0);
        assert_eq!(curve.eval(-1.0), 0.0);
        assert_eq!(curve.eval(1.0), 1.0);
        assert_eq!(curve.eval(7.0), 1.0);
        assert_eq!(curve.eval(f32::NAN), 1.0);
        let mut last = 0.0;
        for i in 1..=100 {
            let w = curve.eval(i as f32 / 100.0);
            assert!(w >= last, "{curve:?} goes back at {i}");
            last = w;
        }
    }
    assert_eq!(ViewBlend::CUT.weight(0.0), 1.0);
    assert_eq!(ViewBlend::new(-1.0, BlendCurve::Linear).weight(0.0), 1.0);
    assert_eq!(ViewBlend::new(1.0, BlendCurve::Linear).weight(0.25), 0.25);
    let a = view_at(0.0, 0.0, 70.0);
    let b = view_at(10.0, 1.0, 50.0);
    assert_eq!(bits(&mix(&a, &b, 0.0)), bits(&a));
    assert_eq!(bits(&mix(&a, &b, 1.0)), bits(&b));
}

/// A rig view that moves along +x every tick, and a still cinematic view.
fn rig_view(tick: u32) -> CameraView {
    view_at(f64::from(tick) * 0.1, 0.0, 70.0)
}

fn cine_view() -> CameraView {
    view_at(20.0, 2.0, 40.0)
}

#[test]
fn a_switch_blends_from_the_moving_view_by_the_table_and_ends() {
    let e = entities(2);
    let (rig, cine) = (e[0], e[1]);
    let mut a = ViewArbiter::new(ViewBlends {
        default: ViewBlend::new(0.5, BlendCurve::Linear),
        rules: vec![],
    });
    let mut c = vec![(rig, gameplay()), (cine, cinematic())];
    c[1].1.enabled = false;
    let mut cuts = Vec::new();
    for t in 0..5 {
        a.choose(&c, TICK);
        let v = a.resolve(a.time_s(), Some((rig_view(t), 0)), None).unwrap();
        assert_eq!(v.view, rig_view(t));
        assert_eq!(v.source, rig);
        cuts.push(v.cuts);
    }
    // The first view is a cut (nothing was drawn before it); none after.
    assert_eq!(cuts, [1, 1, 1, 1, 1]);
    c[1].1.enabled = true;
    let mut weights = Vec::new();
    for t in 5..40 {
        a.choose(&c, TICK);
        let blending_from = a.blend().map(|b| b.from);
        let v = a
            .resolve(
                a.time_s(),
                Some((cine_view(), 0)),
                blending_from.flatten().map(|_| (rig_view(t), 0)),
            )
            .unwrap();
        assert_eq!(v.source, cine);
        assert_eq!(v.cuts, 1, "a blend is never a cut");
        match v.blend {
            Some((from, w)) => {
                assert_eq!(from, Some(rig));
                // The outgoing rig keeps moving: the view is the mix of its live view.
                assert_eq!(bits(&v.view), bits(&mix(&rig_view(t), &cine_view(), w)));
                weights.push(w);
            }
            None => assert_eq!(bits(&v.view), bits(&cine_view())),
        }
    }
    // Half a second of 60 Hz ticks: weight 0 on the switch tick, then 1/30 a tick, done at 30.
    assert_eq!(weights.len(), 30);
    assert_eq!(weights[0], 0.0);
    for (i, w) in weights.iter().enumerate() {
        assert!((w - i as f32 / 30.0).abs() < 1e-5, "{i}: {w}");
    }
    assert_eq!(a.blend(), None);
}

#[test]
fn a_cut_switch_counts_one_cut_and_photo_mode_cuts() {
    let e = entities(2);
    let mut a = ViewArbiter::default();
    let mut c = vec![
        (e[0], gameplay()),
        (e[1], ViewCandidate::new(ViewKind::Photo)),
    ];
    c[1].1.enabled = false;
    a.choose(&c, TICK);
    let first = a
        .resolve(a.time_s(), Some((rig_view(0), 0)), None)
        .unwrap()
        .cuts;
    c[1].1.enabled = true;
    a.choose(&c, TICK);
    assert_eq!(a.blend(), None);
    let photo = a.resolve(a.time_s(), Some((cine_view(), 0)), None).unwrap();
    assert_eq!(photo.cuts, first + 1);
    assert_eq!(photo.view, cine_view());
    // A cut switch to a camera with no view yet holds the last view and counts the cut on the
    // frame that draws the new one.
    let held = a.resolve(a.time_s(), None, None).unwrap();
    assert_eq!((held.view, held.cuts), (photo.view, photo.cuts));
    c[1].1.enabled = false;
    a.choose(&c, TICK);
    c[1].1.enabled = true;
    a.choose(&c, TICK);
    // Two cut switches with nothing drawn between them are one cut drawn.
    let held = a.resolve(a.time_s(), None, None).unwrap();
    assert_eq!(held.cuts, photo.cuts);
    let photo = a.resolve(a.time_s(), Some((cine_view(), 0)), None).unwrap();
    assert_eq!(photo.cuts, held.cuts + 1);
    // Drawn again (another frame, another tick): no new cut.
    let again = a.resolve(a.time_s(), Some((cine_view(), 0)), None).unwrap();
    assert_eq!(again.cuts, photo.cuts);
    a.choose(&c, TICK);
    let again = a.resolve(a.time_s(), Some((cine_view(), 0)), None).unwrap();
    assert_eq!(again.cuts, photo.cuts);
    // A blend_in on the candidate wins over the table.
    c[1].1.enabled = false;
    c[0].1.blend_in = Some(ViewBlend::new(1.0, BlendCurve::Linear));
    a.choose(&c, TICK);
    assert_eq!(
        a.blend().unwrap().blend,
        ViewBlend::new(1.0, BlendCurve::Linear)
    );
    // The drawer's side.
    let mut seen = None;
    assert!(!again.cut_since(&mut seen));
    assert!(!again.cut_since(&mut seen));
    let next = ActiveView {
        cuts: again.cuts.wrapping_add(1),
        ..again
    };
    assert!(next.cut_since(&mut seen));
    assert!(!next.cut_since(&mut seen));
}

#[test]
fn a_snap_of_the_drawn_camera_counts_once_and_drops_a_blend_into_it() {
    let e = entities(2);
    let (rig, cine) = (e[0], e[1]);
    let mut a = ViewArbiter::default();
    let mut c = vec![(rig, gameplay()), (cine, cinematic())];
    a.choose(&c, TICK);
    let start = a
        .resolve(a.time_s(), Some((cine_view(), 0)), None)
        .unwrap()
        .cuts;
    // The cinematic camera cuts (a sequence's hard cut bumps its candidate's count).
    let cut_view = view_at(-30.0, -1.0, 60.0);
    let v = a.resolve(a.time_s(), Some((cut_view, 1)), None).unwrap();
    assert_eq!(v.cuts, start + 1);
    // Every later frame and tick with the same count is no cut.
    for _ in 0..3 {
        let v = a.resolve(a.time_s(), Some((cut_view, 1)), None).unwrap();
        assert_eq!(v.cuts, start + 1);
        a.choose(&c, TICK);
    }
    // Back to the rig with a blend; halfway, the rig snaps (a respawn).
    c[1].1.enabled = false;
    a.choose(&c, TICK);
    let mut last = None;
    for t in 0..10 {
        a.choose(&c, TICK);
        last = a.resolve(a.time_s(), Some((rig_view(t), 4)), Some((cut_view, 1)));
    }
    let mid = last.unwrap();
    assert!(mid.blend.is_some());
    assert_eq!(mid.cuts, start + 1);
    a.choose(&c, TICK);
    let snapped = view_at(500.0, 0.3, 70.0);
    let v = a
        .resolve(a.time_s(), Some((snapped, 5)), Some((cut_view, 1)))
        .unwrap();
    assert_eq!(v.cuts, start + 2);
    assert_eq!(v.blend, None, "the blend is dropped");
    assert_eq!(bits(&v.view), bits(&snapped));
    a.choose(&c, TICK);
    let v = a
        .resolve(a.time_s(), Some((snapped, 5)), Some((cut_view, 1)))
        .unwrap();
    assert_eq!((v.cuts, v.blend), (start + 2, None));
    assert_eq!(bits(&v.view), bits(&snapped));
}

#[test]
fn an_outgoing_camera_that_cuts_or_goes_is_held_at_its_last_view() {
    let e = entities(2);
    let (rig, cine) = (e[0], e[1]);
    let mut a = ViewArbiter::new(ViewBlends {
        default: ViewBlend::new(1.0, BlendCurve::Linear),
        rules: vec![],
    });
    let mut c = vec![(rig, gameplay()), (cine, cinematic())];
    c[1].1.enabled = false;
    a.choose(&c, TICK);
    a.resolve(a.time_s(), Some((rig_view(0), 0)), None);
    c[1].1.enabled = true;
    for t in 1..10 {
        a.choose(&c, TICK);
        a.resolve(a.time_s(), Some((cine_view(), 0)), Some((rig_view(t), 0)));
    }
    // The rig blending out teleports: the blend keeps mixing from its last view before.
    a.choose(&c, TICK);
    let w = a.blend().unwrap().weight_at(a.time_s());
    let v = a
        .resolve(
            a.time_s(),
            Some((cine_view(), 0)),
            Some((view_at(900.0, 0.0, 70.0), 1)),
        )
        .unwrap();
    let cuts = v.cuts;
    assert_eq!(bits(&v.view), bits(&mix(&rig_view(9), &cine_view(), w)));
    // And keeps doing so, even once it is back to its old count, or gone.
    a.choose(&c, TICK);
    let w = a.blend().unwrap().weight_at(a.time_s());
    let v = a
        .resolve(a.time_s(), Some((cine_view(), 0)), Some((rig_view(11), 0)))
        .unwrap();
    assert_eq!(bits(&v.view), bits(&mix(&rig_view(9), &cine_view(), w)));
    a.choose(&c, TICK);
    let w = a.blend().unwrap().weight_at(a.time_s());
    let v = a.resolve(a.time_s(), Some((cine_view(), 0)), None).unwrap();
    assert_eq!(bits(&v.view), bits(&mix(&rig_view(9), &cine_view(), w)));
    assert_eq!(v.cuts, cuts, "the outgoing camera's cut is not the view's");
}

#[test]
fn an_interrupted_blend_starts_from_the_mix_it_reached() {
    let e = entities(3);
    let mut a = ViewArbiter::new(ViewBlends {
        default: ViewBlend::new(0.5, BlendCurve::SmoothStep),
        rules: vec![],
    });
    let mut c = vec![
        (e[0], gameplay()),
        (e[1], cinematic()),
        (e[2], ViewCandidate::new(ViewKind::Replay)),
    ];
    c[1].1.enabled = false;
    c[2].1.enabled = false;
    let views = [rig_view(0), cine_view(), view_at(-8.0, -2.5, 90.0)];
    let resolve = |a: &mut ViewArbiter| {
        let to = a.active().map(|(e, _)| e.index() as usize);
        let from = a.blend().and_then(|b| b.from).map(|e| e.index() as usize);
        a.resolve(
            a.time_s(),
            to.map(|i| (views[i], 0)),
            from.map(|i| (views[i], 0)),
        )
        .unwrap()
    };
    a.choose(&c, TICK);
    resolve(&mut a);
    c[1].1.enabled = true;
    let mut last = None;
    for _ in 0..12 {
        a.choose(&c, TICK);
        last = Some(resolve(&mut a));
    }
    let reached = last.unwrap().view;
    // Higher than gameplay, lower than cinematic: turn cinematic off so replay wins mid-blend.
    c[1].1.enabled = false;
    c[2].1.enabled = true;
    a.choose(&c, TICK);
    let b = a.blend().unwrap();
    assert_eq!(
        b.from, None,
        "an interrupting blend has no one camera to blend from"
    );
    let v = resolve(&mut a);
    // Weight 0 on the switch tick: exactly the mix it had reached, so no jump.
    assert_eq!(bits(&v.view), bits(&reached));
    for _ in 0..40 {
        a.choose(&c, TICK);
        resolve(&mut a);
    }
    assert_eq!(bits(&resolve(&mut a).view), bits(&views[2]));
}

#[test]
fn a_blend_moves_every_frame_between_ticks_and_is_the_ticks_at_alpha_one() {
    let e = entities(2);
    let blends = ViewBlends {
        default: ViewBlend::new(0.25, BlendCurve::SmoothStep),
        rules: vec![],
    };
    let mut c = vec![(e[0], gameplay()), (e[1], cinematic())];
    c[1].1.enabled = false;
    let mut by_tick = ViewArbiter::new(blends.clone());
    let mut by_frame = ViewArbiter::new(blends);
    let rig = view_at(0.0, 0.0, 70.0);
    let mut drawn = Vec::new();
    for t in 0..30 {
        if t == 3 {
            c[1].1.enabled = true;
        }
        by_tick.choose(&c, TICK);
        by_frame.choose(&c, TICK);
        let from = |a: &ViewArbiter| a.blend().and_then(|b| b.from).map(|_| (rig, 0));
        let to = if t >= 3 { cine_view() } else { rig };
        let tick = by_tick
            .resolve(by_tick.time_s(), Some((to, 0)), from(&by_tick))
            .unwrap();
        let mut frame = None;
        for k in 1..=4 {
            let alpha = k as f32 / 4.0;
            let at = by_frame.drawn_time(Some(alpha));
            frame = by_frame.resolve(at, Some((to, 0)), from(&by_frame));
            drawn.push(frame.unwrap().view.fov_deg);
        }
        // At alpha 1 the frame draws the tick's view, bit for bit.
        assert_eq!(bits(&frame.unwrap().view), bits(&tick.view), "tick {t}");
    }
    // The field of view goes 70 → 40 without a step back and never jumps more than a frame's
    // worth of the steepest part of the curve.
    for w in drawn.windows(2) {
        assert!(w[1] <= w[0]);
        assert!(w[0] - w[1] < 30.0 * 1.5 / (0.25 * 240.0) + 1e-3, "{w:?}");
    }
    assert_eq!(*drawn.last().unwrap(), 40.0);
}

/// A seeded schedule of candidates switching on and off, run twice: the same choices, blends
/// and views to the bit.
#[test]
fn two_runs_choose_and_blend_bit_identically() {
    let run = |reverse: bool| {
        let e = entities(5);
        let kinds = [
            ViewKind::Gameplay,
            ViewKind::Spectator,
            ViewKind::Replay,
            ViewKind::Cinematic,
            ViewKind::Custom(7),
        ];
        let mut c: Vec<_> = e
            .iter()
            .zip(kinds)
            .map(|(&e, k)| (e, ViewCandidate::new(k).with_priority(k.default_priority())))
            .collect();
        c[4].1.priority = 50;
        let mut a = ViewArbiter::default();
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut out = Vec::new();
        for t in 0..600u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            if state.is_multiple_of(11) {
                let i = (state >> 8) as usize % c.len();
                c[i].1.enabled = !c[i].1.enabled;
            }
            if state.is_multiple_of(97) {
                c[0].1.cut();
            }
            let mut given = c.clone();
            if reverse {
                given.reverse();
            }
            a.choose(&given, TICK);
            let view = |e: Entity| {
                let i = e.index() as usize;
                let x = f64::from(t) * 0.05 * (i as f64 + 1.0);
                (
                    view_at(x, i as f32 * 0.7, 50.0 + i as f32 * 5.0),
                    c[i].1.cuts,
                )
            };
            let to = a.active().map(|(e, _)| view(e));
            let from = a.blend().and_then(|b| b.from).map(view);
            let v = a.resolve(a.time_s(), to, from);
            out.push((
                a.active().map(|(e, k)| (e.to_bits(), k)),
                a.blend()
                    .map(|b| (b.from.map(|e| e.to_bits()), b.started_s.to_bits())),
                v.map(|v| (bits(&v.view), v.cuts)),
            ));
        }
        out
    };
    let first = run(false);
    assert_eq!(first, run(false));
    assert_eq!(first, run(true));
    let switches = first.windows(2).filter(|w| w[0].0 != w[1].0).count();
    assert!(switches > 10, "the schedule switches the view: {switches}");
}

#[test]
fn looking_at_faces_the_target() {
    let from = WorldPos(DVec3::new(1.0, 2.0, 3.0));
    for target in [
        WorldPos(DVec3::new(10.0, 2.0, 3.0)),
        WorldPos(DVec3::new(1.0, 5.0, -7.0)),
        WorldPos(DVec3::new(-4.0, -1.0, 8.0)),
    ] {
        let v = CameraView::looking_at(from, target, 45.0);
        let forward = v.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
        let want = target.relative_to(from).normalize_or_zero();
        assert!((forward - want).length() < 1e-5, "{forward:?} vs {want:?}");
        assert_eq!(v.fov_deg, 45.0);
    }
    let up = CameraView::looking_at(from, WorldPos(DVec3::new(1.0, 9.0, 3.0)), 45.0);
    let forward = up.rotation.rotate(Vec3::new(0.0, 0.0, -1.0));
    assert!((forward - Vec3::UP).length() < 1e-5);
    let same = CameraView::looking_at(from, from, 45.0);
    assert_eq!(same.rotation, Quat::IDENTITY);
}
