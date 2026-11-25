//! GAME-29: the engine's frame presentation driver. A windowed client's world gets a camera
//! view every rendered frame from `FramePresentationPlugin` alone; a world without it stays on
//! tick presentation.

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World};
use euc_gameplay::camera::{CameraRig, CameraView};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_input::{ActionMap, InputRuntime, LookLatch, PlayerSlot, ViewAngles};
use euc_kernel::{App, AppDesc, AppMode, FramePhase};
use euc_math::Quat;
use euc_physics::TickInterpolationPlugin;

const FRAME: f64 = 1.0 / 240.0;

fn harness() -> TraversalHarness {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    // The harness drives its player as a bot; the look player is a local human.
    let mut player = h.world.get::<PlayerController>(controller).unwrap().clone();
    player.kind = ControllerKind::LocalHuman;
    h.world.insert(controller, player).unwrap();
    // A few ticks, so the rig has a view before any frame.
    for _ in 0..4 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    h
}

fn tick_rate(h: &TraversalHarness) -> u32 {
    let dt = h
        .world
        .resource::<euc_physics::PhysicsWorld>()
        .unwrap()
        .desc()
        .tick_dt();
    (1.0 / dt).round() as u32
}

fn app() -> App {
    App::new(AppDesc {
        mode: AppMode::Test,
        ..AppDesc::default()
    })
    .unwrap()
}

/// An input runtime whose look player faced +X, has turned by `yaw`, and latched it.
fn input_turned(yaw: f32) -> Arc<Mutex<InputRuntime>> {
    let mut runtime = InputRuntime::new(ActionMap::new(&[]));
    let mut look = LookLatch::new(PlayerSlot(0), 0.001);
    look.set_view(ViewAngles {
        yaw: FACE_PLUS_X,
        pitch: 0.0,
    });
    look.add_turn(yaw, 0.0);
    look.latch(&[], 0);
    runtime.look = Some(look);
    Arc::new(Mutex::new(runtime))
}

fn view(world: &Arc<Mutex<World>>, rig: Entity) -> CameraView {
    *world.lock().unwrap().get::<CameraView>(rig).unwrap()
}

fn turn(from: Quat, to: Quat) -> f32 {
    let dot = (from.x * to.x + from.y * to.y + from.z * to.z + from.w * to.w).abs();
    2.0 * dot.min(1.0).acos()
}

#[test]
fn the_plugin_alone_presents_every_frame_with_the_latched_look() {
    let h = harness();
    let controller = h.controller;
    let world = Arc::new(Mutex::new(h.world));
    let before = view(&world, controller);
    let mut app = app();
    app.add_plugin(&FramePresentationPlugin::new(
        Arc::clone(&world),
        Some(input_turned(0.5)),
    ))
    .unwrap();
    assert_eq!(
        world.lock().unwrap().resource::<CameraPresentation>(),
        Some(&CameraPresentation::Frame)
    );
    assert!(app.plugins().contains(&"physics.tick_interpolation"));
    assert!(app.plugins().contains(&FRAME_PRESENTATION_PLUGIN));
    // No game code: the app's frames alone move the view to the latched look.
    app.step_frames(1, FRAME);
    let after = view(&world, controller);
    let turned = turn(before.rotation, after.rotation);
    assert!((turned - 0.5).abs() < 1e-3, "the view turned {turned} rad");
    // The pawn's simulation view did not move: presentation never feeds back.
    let pawn_view = world
        .lock()
        .unwrap()
        .get::<ControllerInput>(controller)
        .map(|i| i.0.look_yaw);
    assert_eq!(pawn_view, Some(FACE_PLUS_X));
}

#[test]
fn without_an_input_runtime_the_rigs_follow_the_tick_view() {
    let h = harness();
    let controller = h.controller;
    let world = Arc::new(Mutex::new(h.world));
    let before = view(&world, controller);
    let mut app = app();
    app.add_plugin(&FramePresentationPlugin::new(Arc::clone(&world), None))
        .unwrap();
    app.step_frames(4, FRAME);
    let after = view(&world, controller);
    // `acos` near 1 in f32 resolves about a milliradian.
    let turned = turn(before.rotation, after.rotation);
    assert!(turned < 5e-3, "the view turned {turned} rad");
}

#[test]
fn a_game_that_already_has_tick_interpolation_records_once() {
    let world = Arc::new(Mutex::new(harness().world));
    let mut app = app();
    app.add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
        .unwrap();
    app.add_plugin(&FramePresentationPlugin::new(Arc::clone(&world), None))
        .unwrap();
    let count = |app: &App, name: &str| {
        app.frame_loop()
            .callbacks()
            .filter(|(_, n)| *n == name)
            .count()
    };
    assert_eq!(count(&app, "physics.record_previous"), 1);
    assert_eq!(count(&app, "gameplay.record_presentation"), 1);
    assert_eq!(count(&app, "gameplay.present_cameras"), 1);
    assert!(app
        .frame_loop()
        .callbacks()
        .any(|(phase, name)| phase == FramePhase::LateLatch && name == "gameplay.present_cameras"));
    // The other order: the game's own plugin is refused as a duplicate, so still one record.
    let mut app = self::app();
    app.add_plugin(&FramePresentationPlugin::new(Arc::clone(&world), None))
        .unwrap();
    assert!(app
        .add_plugin(&TickInterpolationPlugin::new(Arc::clone(&world)))
        .is_err());
    assert_eq!(count(&app, "physics.record_previous"), 1);
    // And the frame driver itself installs once.
    assert!(app
        .add_plugin(&FramePresentationPlugin::new(Arc::clone(&world), None))
        .is_err());
    assert_eq!(count(&app, "gameplay.present_cameras"), 1);
}

#[test]
fn slot_n_looks_through_the_nth_local_humans_rig() {
    let mut h = harness();
    let first = h.controller;
    assert_eq!(look_rig(&h.world, PlayerSlot(0)), Some(first));
    assert_eq!(look_rig(&h.world, PlayerSlot(1)), None);
    // A controller without a rig has no look rig.
    h.world.remove::<CameraRig>(first).unwrap();
    assert_eq!(look_rig(&h.world, PlayerSlot(0)), None);
}

#[test]
fn headless_worlds_stay_on_tick_presentation() {
    // The world `gameplay_run_scenario`, the bots and every determinism run step: no frame
    // driver, so no `Frame`, and the camera moves once a tick.
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    assert_eq!(h.world.resource::<CameraPresentation>(), None);
    for _ in 0..240 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    assert_eq!(h.world.resource::<CameraPresentation>(), None);
    // Nothing counts ticks there, so nothing can warn.
    assert_eq!(h.world.resource::<PresentWatch>(), None);
}

#[test]
fn frame_mode_with_no_presenter_warns_once_after_a_second() {
    let mut h = harness();
    h.world.insert_resource(CameraPresentation::Frame);
    let rate = tick_rate(&h);
    for _ in 0..rate - 1 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let watch = *h.world.resource::<PresentWatch>().unwrap();
    assert_eq!(watch.ticks_without_present, rate - 1);
    assert!(!watch.warned);
    h.step(MoveIntent::idle_at(FACE_PLUS_X));
    assert!(h.world.resource::<PresentWatch>().unwrap().warned);
    // Once: a present later does not re-arm it.
    present_frame(&mut h.world, 1.0 / 60.0, None);
    let watch = *h.world.resource::<PresentWatch>().unwrap();
    assert_eq!(watch.ticks_without_present, 0);
    assert!(watch.warned);
}

#[test]
fn a_presenting_client_never_warns() {
    let mut h = harness();
    h.world.insert_resource(CameraPresentation::Frame);
    // A slow client: one frame every 30 ticks, for five seconds of ticks.
    for tick in 0..5 * tick_rate(&h) {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
        if tick % 30 == 29 {
            present_frame(&mut h.world, 0.25, None);
        }
    }
    let watch = *h.world.resource::<PresentWatch>().unwrap();
    assert!(!watch.warned);
    assert!(watch.ticks_without_present < 30);
}

/// GAME-52: a shake settings change published to the plugin's feed is drawn on the next frame,
/// with no game code writing `ShakeSettings`.
#[test]
fn a_published_shake_setting_reaches_the_next_frame() {
    use euc_gameplay::camera::{Shake, ShakeSettings};
    // Two twin worlds, one with a running shake.
    let worlds: Vec<(Arc<Mutex<World>>, Entity)> = (0..2)
        .map(|_| {
            let h = harness();
            (Arc::new(Mutex::new(h.world)), h.controller)
        })
        .collect();
    let mut apps = Vec::new();
    let mut feeds = Vec::new();
    for (i, (world, rig)) in worlds.iter().enumerate() {
        if i == 0 {
            let mut w = world.lock().unwrap();
            let r = w.get_mut::<CameraRig>(*rig).unwrap();
            r.start_shake(
                Shake {
                    rotation_deg: 3.0,
                    translation_m: 0.05,
                    duration_s: 10.0,
                    seed: 11,
                    ..Shake::default()
                },
                0.0,
            );
        }
        let plugin = FramePresentationPlugin::new(Arc::clone(world), None);
        feeds.push(plugin.shake_settings());
        let mut app = app();
        app.add_plugin(&plugin).unwrap();
        apps.push(app);
    }
    let frame = |apps: &mut Vec<App>| {
        for app in apps.iter_mut() {
            app.step_frames(1, FRAME);
        }
    };
    // Nothing published: the resource is left to the game, and shakes draw at scale 1.
    frame(&mut apps);
    assert!(worlds[0]
        .0
        .lock()
        .unwrap()
        .resource::<ShakeSettings>()
        .is_none());
    let (a, b) = (
        view(&worlds[0].0, worlds[0].1),
        view(&worlds[1].0, worlds[1].1),
    );
    assert_ne!(a.rotation, b.rotation, "the shake should turn the view");
    // The player turns shake off: the next frame draws none.
    feeds[0].publish(ShakeSettings {
        scale: 0.0,
        reduced_motion: false,
    });
    frame(&mut apps);
    assert_eq!(
        worlds[0].0.lock().unwrap().resource::<ShakeSettings>(),
        Some(&ShakeSettings {
            scale: 0.0,
            reduced_motion: false,
        })
    );
    let (a, b) = (
        view(&worlds[0].0, worlds[0].1),
        view(&worlds[1].0, worlds[1].1),
    );
    assert_eq!(
        a, b,
        "a published scale of 0 draws no shake on the next frame"
    );
    // Reduced motion from a settings lookup, as a client's settings listener publishes it.
    feeds[0].publish(ShakeSettings::default());
    frame(&mut apps);
    assert_ne!(
        view(&worlds[0].0, worlds[0].1),
        view(&worlds[1].0, worlds[1].1)
    );
    feeds[0].publish_from(&|key| {
        (key == euc_gameplay::camera::REDUCED_MOTION_KEY)
            .then_some(euc_reflect::settings::SettingValue::Bool(true))
    });
    frame(&mut apps);
    assert_eq!(
        view(&worlds[0].0, worlds[0].1),
        view(&worlds[1].0, worlds[1].1)
    );
}
