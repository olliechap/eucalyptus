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
    assert!(close(frames[0].1.view.yaw, 0.1), "{:?}", frames[0].1.view);

    // Motion after the tick's input cut-off, still in the ring at the latch.
    raw.push(mouse(3 * MS, 50.0, -20.0));
    let digest = input.map.digest();
    let latched = input.late_latch(&mut raw, 4 * MS).unwrap();
    assert!(close(latched.view.yaw, 0.15), "{latched:?}");
    assert!(
        close(latched.view.pitch, 0.02),
        "mouse up looks up: {latched:?}"
    );
    assert_eq!(latched.oldest_event_ns, Some(3 * MS));
    assert_eq!(latched.at_ns, 4 * MS);
    // The latch changed only the view.
    assert_eq!(raw.pending(), 1, "the motion stays for the next sample");
    assert_eq!(input.map.digest(), digest, "no action saw it early");
    assert!(close(input.look.as_ref().unwrap().tick_view().yaw, 0.1));

    // The next tick carries what the camera showed, once.
    input.sample(&mut raw, 5 * MS);
    let frames = input.assemble_frames(2, 8 * MS, 8 * MS);
    assert!(close(frames[0].1.view.yaw, 0.15), "{:?}", frames[0].1.view);
    assert!(close(frames[0].1.view.pitch, 0.02));
    let latched = input.late_latch(&mut raw, 6 * MS).unwrap();
    assert!(
        close(latched.view.yaw, 0.15),
        "no double count: {latched:?}"
    );
    assert_eq!(latched.oldest_event_ns, None);

    // With input.late_latch off, the camera waits for the sample.
    input.look.as_mut().unwrap().enabled = false;
    raw.push(mouse(7 * MS, 10.0, 0.0));
    let latched = input.late_latch(&mut raw, 8 * MS).unwrap();
    assert!(close(latched.view.yaw, 0.15));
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
    assert!(close(latched.view.yaw, 0.2), "{latched:?}");
    assert!(latched.at_ns > 0);
}
