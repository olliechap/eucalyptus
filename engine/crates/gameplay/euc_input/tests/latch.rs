//! Late-latched look (INPUT-02): motion after the tick reaches the camera, then the next tick,
//! and never the actions early.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_input::*;
use euc_kernel::{App, AppDesc, LatencyPoint};
use euc_platform::{DeviceId, RawInput, RawInputEvent, RawInputKind};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);
const LOOK: InputAction = InputAction::axis2d("look");
const SCALE: f32 = 0.001;

fn mouse(t_ns: u64, dx: f32, dy: f32) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::MOUSE,
        t_ns,
        kind: RawInputKind::MouseMove { dx, dy },
    }
}

fn runtime() -> InputRuntime {
    let mut map = ActionMap::new(&[LOOK]);
    map.push_context(InputContext::new("play", 0).bind(Binding::new(
        LOOK.id,
        Control::MouseDelta,
        Trigger::Down,
    )));
    let mut runtime = InputRuntime::new(map);
    runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
    runtime.look = Some(LookLatch::new(P0, SCALE));
    runtime
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-5
}

#[test]
fn angle_sampled_after_the_tick_reaches_the_view() {
    let mut input = runtime();
    let mut raw = RawInput::headless();
    raw.push(mouse(MS, 100.0, 0.0));
    input.sample(&mut raw, 2 * MS);
    let frames = input.assemble_frames(1, 0, 8 * MS);
    assert!(close(frames[0].1.view.yaw, -0.1), "{:?}", frames[0].1.view);

    // Motion after the tick's input cut-off, still in the ring at the latch.
    raw.push(mouse(3 * MS, 50.0, -20.0));
    let digest = input.map.digest();
    let latched = input.late_latch(&mut raw, 4 * MS).unwrap();
    assert!(close(latched.view.yaw, -0.15), "{latched:?}");
    assert!(
        close(latched.view.pitch, 0.02),
        "mouse up looks up: {latched:?}"
    );
    assert_eq!(latched.oldest_event_ns, Some(3 * MS));
    assert_eq!(latched.at_ns, 4 * MS);
    // The latch changed only the view.
    assert_eq!(raw.pending(), 1, "the motion stays for the next sample");
    assert_eq!(input.map.digest(), digest, "no action saw it early");
    assert!(close(input.look.as_ref().unwrap().tick_view().yaw, -0.1));

    // The next tick carries what the camera showed, once.
    input.sample(&mut raw, 5 * MS);
    let frames = input.assemble_frames(2, 8 * MS, 8 * MS);
    assert!(close(frames[0].1.view.yaw, -0.15), "{:?}", frames[0].1.view);
    assert!(close(frames[0].1.view.pitch, 0.02));
    let latched = input.late_latch(&mut raw, 6 * MS).unwrap();
    assert!(
        close(latched.view.yaw, -0.15),
        "no double count: {latched:?}"
    );
    assert_eq!(latched.oldest_event_ns, None);

    // With input.late_latch off, the camera waits for the sample.
    input.look.as_mut().unwrap().enabled = false;
    raw.push(mouse(7 * MS, 10.0, 0.0));
    let latched = input.late_latch(&mut raw, 8 * MS).unwrap();
    assert!(close(latched.view.yaw, -0.15));
}

#[test]
fn markers_in_order() {
    let mut app = App::new(AppDesc {
        tick_rate: 60,
        ..AppDesc::default()
    })
    .unwrap();
    let now = Arc::new(AtomicU64::new(0));
    let clock = Arc::clone(&now);
    app.set_latency_clock(move || clock.fetch_add(100, Ordering::Relaxed));
    let runtime = Arc::new(Mutex::new(runtime()));
    let raw = Arc::new(Mutex::new(RawInput::headless()));
    app.add_plugin(&InputPlugin::new(
        Arc::clone(&runtime),
        Arc::clone(&raw),
        InputClock::Simulated,
    ))
    .unwrap();
    raw.lock().unwrap().push(mouse(MS, 200.0, 0.0));
    app.frame_loop_mut().mark(LatencyPoint::InputSample, 0);
    now.store(1_000, Ordering::Relaxed);
    app.step_frames(1, 1.0 / 60.0);
    app.frame_loop_mut().mark(LatencyPoint::RenderSubmit, 5_000);
    app.frame_loop_mut().mark(LatencyPoint::Present, 6_000);
    app.frame_loop_mut().mark(LatencyPoint::GpuDone, 7_000);

    let markers = *app.frame_loop().last_markers();
    let times: Vec<u64> = LatencyPoint::ALL
        .iter()
        .map(|p| {
            markers
                .get(*p)
                .unwrap_or_else(|| panic!("{p:?} not marked"))
        })
        .collect();
    assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
    assert!(markers
        .between(LatencyPoint::InputSample, LatencyPoint::LateLatch)
        .is_some());

    // The plugin latched in the frame: the camera has the sampled motion.
    let latched = runtime.lock().unwrap().look.as_ref().unwrap().latched();
    assert!(close(latched.view.yaw, -0.2), "{latched:?}");
    assert!(latched.at_ns > 0);
}

#[test]
fn gyro_and_flick_stick_turn_the_tick_and_the_camera() {
    let mut input = runtime();
    let pad = DeviceId(2);
    input.devices.handle(&euc_platform::DeviceEvent::Added(
        euc_platform::DeviceInfo {
            id: pad,
            name: "pad".into(),
            kind: euc_platform::DeviceKind::Gamepad,
            virtual_device: true,
            rumble: false,
            motion: false,
            handheld: false,
            make: euc_platform::PadMake::default(),
        },
    ));
    let motion = |t_ns, yaw_rate: f32| RawInputEvent {
        device: pad,
        t_ns,
        kind: RawInputKind::PadMotion {
            gyro: [0.0, yaw_rate, 0.0],
            accel: [0.0, 9.81, 0.0],
        },
    };
    // Off by default: turning the pad does nothing.
    let mut raw = RawInput::headless();
    raw.push(motion(MS, -1.0));
    raw.push(motion(2 * MS, -1.0));
    input.sample(&mut raw, 3 * MS);
    let frames = input.assemble_frames(1, 0, 8 * MS);
    assert_eq!(frames[0].1.view.yaw, 0.0);

    input.gyro.settings = GyroSettings {
        mode: GyroMode::On,
        flick_stick: true,
        flick_time_ms: 0,
        ..GyroSettings::default()
    };
    // Turning right at 1 rad/s from the last sample at 2 ms to 20 ms, and a flick a quarter
    // turn left.
    for i in 0..=10 {
        raw.push(motion((10 + i) * MS, -1.0));
    }
    raw.push(RawInputEvent {
        device: pad,
        t_ns: 21 * MS,
        kind: RawInputKind::PadAxis {
            axis: euc_platform::PadAxis::RightX,
            value: -1.0,
        },
    });
    input.sample(&mut raw, 22 * MS);
    // Yaw grows to the left.
    let want = std::f32::consts::FRAC_PI_2 - 0.018;
    let latched = input.late_latch(&mut raw, 23 * MS).unwrap();
    assert!(close(latched.view.yaw, want), "{latched:?}");
    let frames = input.assemble_frames(2, 8 * MS, 8 * MS);
    assert!(close(frames[0].1.view.yaw, want), "{:?}", frames[0].1.view);
    assert_eq!(frames[0].1.view.pitch, 0.0);
}

/// A target dead ahead that strafes: any assist the pipeline gives on a stick would follow it.
struct Ahead;
impl AimAssist for Ahead {
    fn targets(&self, _: PlayerSlot, _: ViewAngles, out: &mut Vec<AimTarget>) {
        out.push(AimTarget {
            offset: euc_math::Vec3::new(0.2, 0.0, -10.0),
            velocity: euc_math::Vec3::new(3.0, 0.0, 0.0),
            net_id: 7,
            visible: true,
            priority: 1.0,
        });
    }
}

/// INPUT-17: aim assist runs on every frame `assemble_frames` builds, with the frame's own
/// look, and mouse look never gets any.
#[test]
fn assembled_frames_run_aim_assist_each_tick() {
    let mut input = runtime();
    let settings = AimAssistSettings::from_settings(|_| None);
    input.assist = Some(AimAssistRunner::new(settings, Arc::new(Ahead)));
    let mut raw = RawInput::headless();
    for tick in 1..=3u64 {
        raw.push(mouse(tick * 8 * MS - MS, 100.0, 0.0));
        input.sample(&mut raw, tick * 8 * MS);
        let frames = input.assemble_frames(tick, (tick - 1) * 8 * MS, 8 * MS);
        assert_eq!(
            frames[0].1.aim_assist,
            AimAssistDelta::default(),
            "mouse look: no assist"
        );
    }
    let trace = input.assist.as_ref().unwrap().trace(P0, 10);
    assert_eq!(trace.iter().map(|r| r.tick).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(trace.iter().all(|r| r.source == LookSource::Mouse));
    // The second tick's look is the turn since the first frame's view.
    assert!(trace[1].moving);
    assert_eq!(trace[1].step.target, None);
}

/// INPUT-17 review C2 and C4: a gamepad player through `assemble_frames`. The frame carries the
/// pad's device kind, so assist holds the target; holding only a non-move axis (an aim trigger)
/// gives no rotation; the move stick does; and tier Off gives none.
#[test]
fn a_gamepad_frame_gets_assist_only_while_moving_or_looking() {
    const MOVE: InputAction = InputAction::axis2d("move");
    const AIM: InputAction = InputAction::axis1d("aim");
    let mut map = ActionMap::new(&[MOVE, LOOK, AIM]);
    map.push_context(
        InputContext::new("play", 0)
            .bind(Binding::new(
                MOVE.id,
                Control::PadStick(euc_platform::Side::Left),
                Trigger::Down,
            ))
            .bind(Binding::new(LOOK.id, Control::MouseDelta, Trigger::Down))
            .bind(Binding::new(
                AIM.id,
                Control::PadTrigger(euc_platform::Side::Left),
                Trigger::Down,
            )),
    );
    let mut input = InputRuntime::new(map);
    let assembler = InputFrameAssembler::from_map(&input.map, 8).unwrap();
    let aim_axis = assembler.axes_of(AIM.id).unwrap().0;
    let settings = AimAssistSettings::from_settings(|_| None);
    let runner = AimAssistRunner::new(settings, Arc::new(Ahead))
        .with_motion_actions(&assembler, &[MOVE.id, LOOK.id]);
    assert_eq!(runner.motion_axes().len(), 4, "move and look, x and y");
    assert!(!runner.motion_axes().contains(&aim_axis));
    input.frames = Some(assembler);
    input.look = Some(LookLatch::new(P0, SCALE));
    input.assist = Some(runner);
    let pad = DeviceId(2);
    input.devices.handle(&euc_platform::DeviceEvent::Added(
        euc_platform::DeviceInfo {
            id: pad,
            name: "pad".into(),
            kind: euc_platform::DeviceKind::Gamepad,
            virtual_device: true,
            rumble: false,
            motion: false,
            handheld: false,
            make: euc_platform::PadMake::default(),
        },
    ));
    let axis = |t_ns, axis, value| RawInputEvent {
        device: pad,
        t_ns,
        kind: RawInputKind::PadAxis { axis, value },
    };
    let mut raw = RawInput::headless();
    let tick = |input: &mut InputRuntime, raw: &mut RawInput, tick: u64| {
        input.sample(raw, tick * 8 * MS);
        let frames = input.assemble_frames(tick, (tick - 1) * 8 * MS, 8 * MS);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].1.device_kind, euc_platform::DeviceKind::Gamepad);
        frames[0].1.clone()
    };

    // Tick 1: only the aim trigger is held. The target is held, but a still player gets no
    // rotation and no slowdown of a look they did not make.
    raw.push(axis(MS, euc_platform::PadAxis::LeftTrigger, 1.0));
    let frame = tick(&mut input, &mut raw, 1);
    assert!(frame.axes[aim_axis] > 0.5, "{:?}", frame.axes);
    assert_eq!(frame.aim_assist.yaw, 0.0);
    assert_eq!(frame.aim_assist.pitch, 0.0);
    let row = input.assist.as_ref().unwrap().trace(P0, 1)[0];
    assert_eq!(row.source, LookSource::Stick);
    assert!(!row.moving, "an aim trigger is not moving");
    assert_eq!(row.step.target, Some(7));
    assert_eq!(row.step.rotation, ViewAngles::default());

    // Tick 2: the move stick as well. Rotation follows the target, which stays held.
    raw.push(axis(9 * MS, euc_platform::PadAxis::LeftX, 1.0));
    let frame = tick(&mut input, &mut raw, 2);
    assert!(frame.aim_assist.yaw != 0.0, "{:?}", frame.aim_assist);
    assert!(frame.aim_assist.yaw.abs() <= AIM_ASSIST_MAX_RAD);
    let row = input.assist.as_ref().unwrap().trace(P0, 1)[0];
    assert!(row.moving);
    assert_eq!(row.step.target, Some(7));

    // Tick 3: tier Off, still moving: no assist at all.
    input.assist.as_mut().unwrap().settings.tier = AssistTier::Off;
    let frame = tick(&mut input, &mut raw, 3);
    assert_eq!(frame.aim_assist, AimAssistDelta::default());
    let row = input.assist.as_ref().unwrap().trace(P0, 1)[0];
    assert!(row.moving);
    assert_eq!(row.step.target, None);
}
