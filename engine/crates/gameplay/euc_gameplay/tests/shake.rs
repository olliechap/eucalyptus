//! GAME-30: camera shake is a cosmetic layer, a function of presentation time.

use euc_ecs::Event;
use euc_gameplay::camera::{
    CameraFeel, CameraRig, CameraView, Kick, Shake, ShakeSettings, TallScreen,
};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;

const TICK: f32 = 1.0 / 60.0;

#[derive(Clone, Copy, Debug)]
struct Boom {
    on: Option<euc_ecs::Entity>,
}

impl Event for Boom {}

fn shake() -> Shake {
    Shake {
        rotation_deg: 3.0,
        translation_m: 0.05,
        duration_s: 0.6,
        seed: 11,
        ..Shake::default()
    }
}

fn harness(frame: bool) -> TraversalHarness {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    if frame {
        h.world.insert_resource(CameraPresentation::Frame);
    }
    let mut triggers = ShakeTriggers::default();
    triggers.on::<Boom>(|b| {
        Some(ShakeAt {
            target: b.on,
            shake: shake(),
        })
    });
    h.world.insert_resource(triggers);
    h
}

fn view(h: &TraversalHarness) -> CameraView {
    *h.world.get::<CameraView>(h.controller).unwrap()
}

fn shakes(h: &TraversalHarness) -> usize {
    h.world.get::<CameraRig>(h.controller).unwrap().shakes.len()
}

/// Sends one `Boom` and steps until a rig has started its shake.
fn boom(h: &mut TraversalHarness, on: Option<euc_ecs::Entity>) {
    h.world.send_event(Boom { on });
    h.step(MoveIntent::idle_at(0.0));
    h.step(MoveIntent::idle_at(0.0));
}

fn close(a: CameraView, b: CameraView) -> f32 {
    let q = [
        a.rotation.w - b.rotation.w,
        a.rotation.x - b.rotation.x,
        a.rotation.y - b.rotation.y,
        a.rotation.z - b.rotation.z,
    ];
    let r = q.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    r.max(a.position.relative_to(b.position).length())
}

#[test]
fn presents_at_60_and_240_hz_show_the_same_shake() {
    let mut at_60 = harness(true);
    let mut at_240 = harness(true);
    let mut still = harness(true);
    for h in [&mut at_60, &mut at_240] {
        boom(h, None);
        assert_eq!(shakes(h), 1);
    }
    for _ in 0..2 {
        still.step(MoveIntent::idle_at(0.0));
    }
    let mut moved = false;
    for i in 0..45 {
        present_cameras(&mut at_60.world, TICK, None);
        for _ in 0..4 {
            present_cameras(&mut at_240.world, TICK / 4.0, None);
        }
        present_cameras(&mut still.world, TICK, None);
        let (a, b) = (view(&at_60), view(&at_240));
        assert!(close(a, b) < 1e-5, "frame {i}: {a:?} {b:?}");
        moved |= close(a, view(&still)) > 1e-3;
    }
    assert!(moved, "the shake shows");
    // It is over after its 0.6 s, and the rig drops it.
    assert_eq!(shakes(&at_60), 0);
    assert!(close(view(&at_60), view(&still)) < 1e-6);
}

#[test]
fn shake_never_reaches_movement_or_input() {
    let mut plain = harness(false);
    let mut shaken = harness(false);
    let intents = [
        MoveIntent::forward_at(0.0),
        MoveIntent::forward_at(0.4).with_sprint(),
        MoveIntent::forward_at(FACE_PLUS_X).with_jump(),
        MoveIntent::idle_at(-0.7).with_crouch(),
    ];
    let mut differs = false;
    for i in 0..160 {
        let intent = intents[(i / 30) % intents.len()];
        if i % 10 == 0 {
            shaken.world.send_event(Boom { on: None });
        }
        let a = plain.step(intent);
        let b = shaken.step(intent);
        assert_eq!(a, b, "tick {i}");
        let pa = plain.world.get::<PawnInput>(plain.pawn).unwrap().0;
        let pb = shaken.world.get::<PawnInput>(shaken.pawn).unwrap().0;
        assert_eq!(pa, pb, "tick {i}");
        differs |= close(view(&plain), view(&shaken)) > 1e-3;
    }
    assert!(differs, "the shaken camera moved");
    assert_eq!(plain.position().0, shaken.position().0);
}

#[test]
fn scale_zero_and_reduced_motion_give_none() {
    for settings in [
        ShakeSettings {
            scale: 0.0,
            reduced_motion: false,
        },
        ShakeSettings {
            scale: 1.0,
            reduced_motion: true,
        },
    ] {
        let mut plain = harness(false);
        let mut shaken = harness(false);
        shaken.world.insert_resource(settings);
        for i in 0..30 {
            if i % 5 == 0 {
                shaken.world.send_event(Boom { on: None });
            }
            plain.step(MoveIntent::forward_at(0.2));
            shaken.step(MoveIntent::forward_at(0.2));
            assert_eq!(view(&plain), view(&shaken), "tick {i}");
        }
        assert!(shakes(&shaken) > 0, "shakes run, drawn at 0");
    }
}

#[test]
fn a_shake_aimed_at_a_pawn_moves_only_rigs_that_frame_it() {
    let mut h = harness(false);
    let pawn = h.pawn;
    boom(&mut h, Some(pawn));
    assert_eq!(shakes(&h), 1, "the controller's rig frames its pawn");
    let other = h.world.spawn();
    boom(&mut h, Some(other));
    assert_eq!(shakes(&h), 1, "no rig frames that entity");
    let controller = h.controller;
    boom(&mut h, Some(controller));
    assert_eq!(shakes(&h), 2, "the rig's own entity");
}

/// GAME-54 (`reviews/p4m-b15-plan-ruling.md` G1): a frame whose follow fails, here because the
/// rig's target was despawned, leaves the rig as it was, its running shake and its state
/// included, on the tick's path and on the presented frame's.
#[test]
fn a_rig_whose_target_is_gone_keeps_its_shakes() {
    for frame in [false, true] {
        let mut h = harness(frame);
        let target = h.world.spawn();
        let at = *h.world.get::<euc_physics::WorldTransform>(h.pawn).unwrap();
        h.world.insert(target, at).unwrap();
        let controller = h.controller;
        h.world.get_mut::<CameraRig>(controller).unwrap().target = Some(target);
        let mut presenter = FramePresenter::new();
        boom(&mut h, Some(target));
        presenter.present(&mut h.world, TICK, None);
        assert_eq!(shakes(&h), 1, "the rig frames its target (frames: {frame})");
        let before = h.world.get::<CameraRig>(controller).unwrap().clone();
        assert!(before.started);
        h.world.despawn(target).unwrap();
        for _ in 0..4 {
            h.step(MoveIntent::idle_at(0.0));
            presenter.present(&mut h.world, TICK, None);
        }
        let after = h.world.get::<CameraRig>(controller).unwrap();
        assert_eq!(*after, before, "frames: {frame}");
    }
}

/// GAME-70: a rig with feel on, whose game kicks the view at each `Boom`.
fn feeling(feel: CameraFeel) -> TraversalHarness {
    let mut h = harness(true);
    let mut kicks = ShakeTriggers::default();
    kicks.kick_on::<Boom>(|b| {
        Some(KickAt {
            target: b.on,
            kick: Kick {
                pitch_deg: 3.0,
                ..Kick::default()
            },
        })
    });
    h.world.insert_resource(kicks);
    let rig = h.world.get_mut::<CameraRig>(h.controller).unwrap();
    rig.params.feel = feel;
    h
}

/// The most the view differs from a rig with no feel over half a second after a `Boom`.
fn most_kicked(on_pawn: bool, feel: CameraFeel, settings: ShakeSettings) -> f32 {
    let (mut a, mut b) = (feeling(feel), feeling(CameraFeel::default()));
    for h in [&mut a, &mut b] {
        h.world.insert_resource(settings);
        let on = if on_pawn { h.pawn } else { h.world.spawn() };
        present_cameras(&mut h.world, TICK, None);
        boom(h, Some(on));
    }
    (0..30).fold(0.0, |most: f32, _| {
        present_cameras(&mut a.world, TICK, None);
        present_cameras(&mut b.world, TICK, None);
        most.max(close(view(&a), view(&b)))
    })
}

#[test]
fn an_event_kicks_the_view_of_the_pawn_it_names() {
    let normal = ShakeSettings::default();
    let on = CameraFeel::shooter();
    assert!(most_kicked(true, on, normal) > 0.01);
    assert_eq!(most_kicked(false, on, normal), 0.0, "someone else's shot");
    assert_eq!(most_kicked(true, CameraFeel::default(), normal), 0.0);
    let reduced = ShakeSettings {
        reduced_motion: true,
        ..normal
    };
    assert_eq!(most_kicked(true, on, reduced), 0.0);
}

#[test]
fn feel_reads_the_pawns_motion_and_never_reaches_it() {
    let mut plain = feeling(CameraFeel::default());
    let mut feel = feeling(CameraFeel::shooter());
    let mut dipped = 0.0f32;
    let mut widest = 0.0f32;
    for i in 0..240 {
        let intent = match i {
            60 => MoveIntent::forward_at(FACE_PLUS_X).with_jump(),
            _ if i < 60 => MoveIntent::forward_at(FACE_PLUS_X).with_sprint(),
            _ => MoveIntent::idle_at(FACE_PLUS_X),
        };
        if i % 20 == 0 {
            feel.world.send_event(Boom { on: None });
        }
        assert_eq!(plain.step(intent), feel.step(intent), "tick {i}");
        present_cameras(&mut plain.world, TICK, None);
        present_cameras(&mut feel.world, TICK, None);
        let (a, b) = (view(&plain), view(&feel));
        if i > 60 {
            dipped = dipped.max(a.position.relative_to(b.position).y);
        }
        widest = widest.max(b.fov_deg - a.fov_deg);
    }
    assert!(dipped > 0.005, "the landing shows: {dipped}");
    assert!(widest > 0.5, "running shows: {widest}");
}

#[test]
fn the_games_screen_shape_reaches_the_rig() {
    let mut h = feeling(CameraFeel {
        tall_screen: Some(TallScreen::default()),
        ..CameraFeel::default()
    });
    present_cameras(&mut h.world, TICK, None);
    let wide = view(&h).fov_deg;
    h.world.insert_resource(ViewAspect(9.0 / 19.5));
    present_cameras(&mut h.world, TICK, None);
    assert!(view(&h).fov_deg > wide);
}
