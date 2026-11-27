//! GAME-23: the active view through gameplay's systems. `gameplay.view` chooses on the tick, the
//! view blends from the pawn's rig to another camera and back, a snap of the followed pawn is one
//! cut on the first frame that draws it (REND-28's rule), and the view never reaches movement.

use euc_ecs::Entity;
use euc_gameplay::camera::{
    ActiveView, BlendCurve, CameraRig, CameraView, ViewArbiter, ViewBlend, ViewBlends,
    ViewCandidate, ViewKind,
};
use euc_gameplay::harness::TraversalHarness;
use euc_gameplay::*;
use euc_math::{DVec3, WorldPos};
use euc_physics::{publish_tick_alpha, record_previous, PreviousTransform, WorldTransform};

const TICK: f32 = 1.0 / 60.0;

fn walk() -> MoveIntent {
    MoveIntent {
        move_axis: euc_math::Vec2::new(0.0, 1.0),
        ..MoveIntent::default()
    }
}

/// A pawn with its rig on the controller as a gameplay candidate, and a still second camera,
/// off, as a cinematic one. Linear 0.5 s blends.
fn harness(arbiter: bool) -> (TraversalHarness, Entity) {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    h.world
        .insert(controller, ViewCandidate::new(ViewKind::Gameplay))
        .unwrap();
    let cine = h.world.spawn();
    h.world
        .insert(
            cine,
            CameraView::looking_at(
                WorldPos(DVec3::new(5.0, 6.0, -5.0)),
                WorldPos(DVec3::new(0.0, 0.0, 0.0)),
                40.0,
            ),
        )
        .unwrap();
    h.world
        .insert(
            cine,
            ViewCandidate {
                enabled: false,
                ..ViewCandidate::new(ViewKind::Cinematic)
            },
        )
        .unwrap();
    if arbiter {
        h.world.insert_resource(ViewArbiter::new(ViewBlends {
            default: ViewBlend::new(0.5, BlendCurve::Linear),
            rules: vec![],
        }));
    }
    (h, cine)
}

fn active(h: &TraversalHarness) -> ActiveView {
    *h.world.resource::<ActiveView>().unwrap()
}

fn set_enabled(h: &mut TraversalHarness, e: Entity, on: bool) {
    h.world.get_mut::<ViewCandidate>(e).unwrap().enabled = on;
}

#[test]
fn the_view_blends_from_the_rig_to_a_camera_and_back_on_the_tick() {
    let (mut h, cine) = harness(true);
    let rig = h.controller;
    for _ in 0..5 {
        h.step(walk());
        let a = active(&h);
        assert_eq!(a.source, rig);
        assert_eq!(a.view, *h.world.get::<CameraView>(rig).unwrap());
    }
    let cuts = active(&h).cuts;
    set_enabled(&mut h, cine, true);
    let cine_view = *h.world.get::<CameraView>(cine).unwrap();
    let mut weights = Vec::new();
    for _ in 0..35 {
        h.step(walk());
        let a = active(&h);
        assert_eq!(a.source, cine);
        assert_eq!(a.cuts, cuts, "a blend is no cut");
        if let Some((from, w)) = a.blend {
            assert_eq!(from, Some(rig));
            // The rig keeps following the walking pawn while the view blends out of it.
            let live = *h.world.get::<CameraView>(rig).unwrap();
            assert_eq!(a.view, camera::mix(&live, &cine_view, w));
            weights.push(w);
        } else {
            assert_eq!(a.view, cine_view);
        }
    }
    assert_eq!(weights.len(), 30);
    assert_eq!(weights[0], 0.0);
    set_enabled(&mut h, cine, false);
    for _ in 0..31 {
        h.step(walk());
    }
    let a = active(&h);
    assert_eq!((a.source, a.blend, a.cuts), (rig, None, cuts));
    assert_eq!(a.view, *h.world.get::<CameraView>(rig).unwrap());
}

#[test]
fn a_snapped_pawn_is_one_cut_on_the_first_frame_that_draws_it() {
    let (mut h, _) = harness(true);
    let (rig, pawn) = (h.controller, h.pawn);
    h.world.insert_resource(CameraPresentation::Frame);
    assert!(PreviousTransform::track(&mut h.world, pawn));
    let tick = |h: &mut TraversalHarness| {
        record_previous(&mut h.world);
        record_presentation(&mut h.world);
        h.step(walk());
    };
    let frames = |h: &mut TraversalHarness| -> Vec<u32> {
        (1..=4)
            .map(|k| {
                let ran = u32::from(k == 1);
                publish_tick_alpha(&mut h.world, k as f32 / 4.0, ran, ran);
                present_cameras(&mut h.world, TICK / 4.0, None);
                active(h).cuts
            })
            .collect()
    };
    for _ in 0..3 {
        tick(&mut h);
        frames(&mut h);
    }
    let before = active(&h).cuts;
    let rig_cuts = h.world.get::<CameraRig>(rig).unwrap().cuts;
    // A respawn: the pawn moves across the map and snaps.
    tick(&mut h);
    let t = *h.world.get::<WorldTransform>(pawn).unwrap();
    h.world
        .insert(
            pawn,
            WorldTransform {
                position: t.position.offset(euc_math::Vec3::new(40.0, 0.0, 0.0)),
                ..t
            },
        )
        .unwrap();
    PreviousTransform::snap(&mut h.world, pawn);
    assert_eq!(frames(&mut h), [before + 1; 4]);
    assert_eq!(h.world.get::<CameraRig>(rig).unwrap().cuts, rig_cuts + 1);
    // The next tick records over the snap; nothing more is a cut.
    tick(&mut h);
    assert_eq!(frames(&mut h), [before + 1; 4]);
    // A two-tick frame that records over a snap before anything draws it still cuts once.
    tick(&mut h);
    PreviousTransform::snap(&mut h.world, pawn);
    tick(&mut h);
    assert_eq!(frames(&mut h), [before + 2; 4]);
}

/// Two worlds with the same inputs and switches give the same views to the bit, and a world
/// with the arbiter moves its pawn exactly as one without.
#[test]
fn the_view_is_deterministic_and_never_reaches_movement() {
    let run = |arbiter: bool| {
        let (mut h, cine) = harness(arbiter);
        let mut views = Vec::new();
        let mut trace = Vec::new();
        for t in 0..240u32 {
            if t % 50 == 20 {
                let on = h.world.get::<ViewCandidate>(cine).unwrap().enabled;
                set_enabled(&mut h, cine, !on);
            }
            let mut intent = walk();
            intent.look_yaw = t as f32 * 0.01;
            h.step(intent);
            if arbiter {
                let a = active(&h);
                let p = a.view.position.0;
                views.push((
                    p.x.to_bits(),
                    p.y.to_bits(),
                    p.z.to_bits(),
                    a.view.rotation.w.to_bits(),
                    a.view.fov_deg.to_bits(),
                    a.cuts,
                ));
            }
            let p = h.world.get::<WorldTransform>(h.pawn).unwrap().position.0;
            let input = *h.world.get::<PawnInput>(h.pawn).unwrap();
            trace.push((
                p.x.to_bits(),
                p.y.to_bits(),
                p.z.to_bits(),
                format!("{input:?}"),
            ));
        }
        (views, trace)
    };
    let (views, trace) = run(true);
    assert_eq!(run(true), (views.clone(), trace.clone()));
    assert_eq!(run(false).1, trace);
    assert!(views.windows(2).any(|w| w[0] != w[1]));
}
