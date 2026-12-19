//! Hold assists and timing leniency (INPUT-11) through the public API with simulated platform
//! events.

use euc_input::*;
use euc_math::{BitReader, BitWriter, Rng, StreamId};
use euc_platform::{DeviceId, KeyCode, PadButton, RawInputEvent, RawInputKind};

const MS: u64 = 1_000_000;
const P0: PlayerSlot = PlayerSlot(0);
const TICK_NS: u64 = 1_000_000_000 / 60;

const AIM: InputAction = InputAction::button("play.aim").holdable();
const OPEN: InputAction = InputAction::button("play.open").holdable();
const CHARGE: InputAction = InputAction::button("play.charge").holdable();
const JUMP: InputAction = InputAction::button("play.jump");
const MOVE: InputAction = InputAction::axis2d("play.move");
const ACCEPT: InputAction = InputAction::button("ui.accept").local();

fn actions() -> Vec<InputAction> {
    vec![AIM, OPEN, CHARGE, JUMP, MOVE, ACCEPT]
}

fn play() -> InputContext {
    InputContext::new("play", 0)
        .bind(Binding::new(
            AIM.id,
            Control::Key(KeyCode::ShiftLeft),
            Trigger::Down,
        ))
        .bind(Binding::new(
            AIM.id,
            Control::Gamepad(PadButton::LeftStick),
            Trigger::Down,
        ))
        .bind(Binding::new(
            OPEN.id,
            Control::Key(KeyCode::E),
            Trigger::Hold { secs: 0.4 },
        ))
        .bind(Binding::new(
            CHARGE.id,
            Control::Key(KeyCode::C),
            Trigger::Down,
        ))
        .bind(Binding::new(
            JUMP.id,
            Control::Key(KeyCode::Space),
            Trigger::Down,
        ))
}

fn menu() -> InputContext {
    InputContext::new("menu", 100)
        .consuming(ConsumePolicy::All)
        .bind(Binding::new(
            ACCEPT.id,
            Control::Key(KeyCode::Enter),
            Trigger::Pressed,
        ))
}

fn map() -> ActionMap {
    let mut map = ActionMap::new(&actions());
    map.push_context(play());
    map
}

fn key(t_ns: u64, key: KeyCode, pressed: bool) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::KEYBOARD,
        t_ns,
        kind: RawInputKind::Key {
            key,
            pressed,
            repeat: false,
        },
    }
}

fn pad(t_ns: u64, button: PadButton, pressed: bool) -> RawInputEvent {
    RawInputEvent {
        device: DeviceId::FIRST_PAD,
        t_ns,
        kind: RawInputKind::PadButton { button, pressed },
    }
}

/// Samples `map` every `step_ns` up to `end_ns`, delivering each event in the sample whose
/// span holds it, and returns `(now, state)` of `action` after each sample.
fn drive(
    map: &mut ActionMap,
    events: &[RawInputEvent],
    step_ns: u64,
    end_ns: u64,
    action: ActionId,
) -> Vec<(u64, ActionState)> {
    let mut out = Vec::new();
    let mut now = 0;
    while now < end_ns {
        let last = now;
        now += step_ns;
        let slice: Vec<RawInputEvent> = events
            .iter()
            .copied()
            .filter(|e| e.t_ns > last && e.t_ns <= now)
            .collect();
        map.process(P0, &slice, now);
        out.push((now, map.state(P0, action)));
    }
    out
}

fn first_where(
    states: &[(u64, ActionState)],
    from: u64,
    f: impl Fn(&ActionState) -> bool,
) -> Option<(u64, ActionState)> {
    states.iter().find(|(now, s)| *now >= from && f(s)).copied()
}

fn down(s: &ActionState) -> bool {
    s.value == ActionValue::Button(true)
}

#[test]
fn assists_fire_at_the_same_real_time_at_any_rate() {
    for hz in [30u64, 60, 128] {
        let step = 1_000_000_000 / hz;
        // Toggle: on at the first press, off at the second, whatever the samples.
        let mut m = map();
        assert!(m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle)));
        let events = [
            key(5 * MS, KeyCode::ShiftLeft, true),
            key(50 * MS, KeyCode::ShiftLeft, false),
            key(1_003 * MS, KeyCode::ShiftLeft, true),
            key(1_040 * MS, KeyCode::ShiftLeft, false),
        ];
        let states = drive(&mut m, &events, step, 1_500 * MS, AIM.id);
        let (on_at, on) = first_where(&states, 0, down).unwrap();
        assert!(on_at >= 5 * MS && on_at < 5 * MS + step, "{hz} Hz");
        assert_eq!(on.pressed_ns, Some(5 * MS));
        assert!(states
            .iter()
            .filter(|(now, _)| *now >= on_at && *now < 1_003 * MS)
            .all(|(_, s)| down(s)));
        let (off_at, off) = first_where(&states, on_at, |s| !down(s)).unwrap();
        assert!(
            off_at >= 1_003 * MS && off_at < 1_003 * MS + step,
            "{hz} Hz"
        );
        assert_eq!(off.released_ns, Some(1_003 * MS));

        // Repeated presses: on from the first press until the window after the last release.
        let mut m = map();
        assert!(m.set_hold_assist(P0, AIM.id, Some(HoldAssist::RepeatedPress)));
        let events = [
            key(5 * MS, KeyCode::ShiftLeft, true),
            key(105 * MS, KeyCode::ShiftLeft, false),
            key(400 * MS, KeyCode::ShiftLeft, true),
            key(450 * MS, KeyCode::ShiftLeft, false),
        ];
        let states = drive(&mut m, &events, step, 1_500 * MS, AIM.id);
        let (on_at, _) = first_where(&states, 0, down).unwrap();
        assert!(on_at < 5 * MS + step);
        let (off_at, off) = first_where(&states, on_at, |s| !down(s)).unwrap();
        assert!(off_at >= 950 * MS && off_at < 950 * MS + step, "{hz} Hz");
        assert_eq!(off.released_ns, Some(950 * MS));

        // `Hold { secs: 0.4 }` under repeated presses: tapped, not held, it still fires 0.4 s
        // after the first press.
        let mut m = map();
        assert!(m.set_hold_assist(P0, OPEN.id, Some(HoldAssist::RepeatedPress)));
        let events = [
            key(5 * MS, KeyCode::E, true),
            key(100 * MS, KeyCode::E, false),
            key(300 * MS, KeyCode::E, true),
            key(350 * MS, KeyCode::E, false),
        ];
        let states = drive(&mut m, &events, step, 1_000 * MS, OPEN.id);
        let (fired_at, _) = first_where(&states, 0, |s| s.phase == ActionPhase::Triggered).unwrap();
        assert!(
            fired_at >= 405 * MS && fired_at < 405 * MS + step,
            "{hz} Hz: {fired_at}"
        );
        // Without the assist the same presses never fire it.
        let mut plain = map();
        let states = drive(&mut plain, &events, step, 1_000 * MS, OPEN.id);
        assert!(states
            .iter()
            .all(|(_, s)| s.phase != ActionPhase::Triggered));
    }
}

#[test]
fn two_bindings_share_one_toggle() {
    let mut m = map();
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle));
    m.process(P0, &[key(MS, KeyCode::ShiftLeft, true)], 10 * MS);
    m.process(P0, &[key(15 * MS, KeyCode::ShiftLeft, false)], 20 * MS);
    assert!(m.pressed(P0, AIM.id) && m.assisted(P0, AIM.id));
    // L3 turns off what Shift turned on.
    m.process(P0, &[pad(25 * MS, PadButton::LeftStick, true)], 30 * MS);
    assert!(!m.pressed(P0, AIM.id));
    assert_eq!(m.state(P0, AIM.id).released_ns, Some(25 * MS));
    m.process(P0, &[pad(35 * MS, PadButton::LeftStick, false)], 40 * MS);
    assert!(!m.pressed(P0, AIM.id) && !m.assisted(P0, AIM.id));
}

#[test]
fn only_holdable_button_actions_take_an_assist() {
    let mut m = map();
    assert!(!m.set_hold_assist(P0, JUMP.id, Some(HoldAssist::Toggle)));
    assert!(!m.set_hold_assist(P0, MOVE.id, Some(HoldAssist::Toggle)));
    assert!(!m.set_hold_assist(P0, ActionId::from_name("nope"), Some(HoldAssist::Toggle)));
    // An axis marked holdable still takes none.
    const AXIS: InputAction = InputAction::axis1d("play.throttle").holdable();
    m.add_actions(&[AXIS]);
    assert!(!m.set_hold_assist(P0, AXIS.id, Some(HoldAssist::Toggle)));
    // The player's default reaches holdable buttons only.
    m.set_default_tuning(InputTuning {
        access: AccessTuning {
            hold_assist: HoldAssist::Toggle,
            ..AccessTuning::default()
        },
        ..InputTuning::default()
    });
    assert_eq!(m.hold_assist(P0, AIM.id), HoldAssist::Toggle);
    assert_eq!(m.hold_assist(P0, JUMP.id), HoldAssist::Off);
    assert_eq!(m.hold_assist(P0, AXIS.id), HoldAssist::Off);
    // A choice for one action beats the default; `None` goes back to it.
    assert!(m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Off)));
    assert_eq!(m.hold_assist(P0, AIM.id), HoldAssist::Off);
    assert!(m.set_hold_assist(P0, AIM.id, None));
    assert_eq!(m.hold_assist(P0, AIM.id), HoldAssist::Toggle);
    // Jump still follows the key, the toggled charge stays on.
    m.process(
        P0,
        &[
            key(MS, KeyCode::Space, true),
            key(2 * MS, KeyCode::C, true),
            key(5 * MS, KeyCode::Space, false),
            key(6 * MS, KeyCode::C, false),
        ],
        10 * MS,
    );
    m.process(P0, &[], 20 * MS);
    assert!(!m.pressed(P0, JUMP.id));
    assert!(m.pressed(P0, CHARGE.id));
}

#[test]
fn a_consuming_context_cancels_a_toggle() {
    let mut m = map();
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle));
    m.process(P0, &[key(MS, KeyCode::ShiftLeft, true)], 10 * MS);
    m.process(P0, &[key(15 * MS, KeyCode::ShiftLeft, false)], 20 * MS);
    assert!(m.pressed(P0, AIM.id));
    m.push_context(menu());
    m.process(P0, &[], 30 * MS);
    let state = m.state(P0, AIM.id);
    assert_eq!(state.phase, ActionPhase::Canceled);
    assert!(!m.pressed(P0, AIM.id) && !m.assisted(P0, AIM.id));
    assert_eq!(state.released_ns, Some(30 * MS));
    // Back to play: the toggle stays off until the next press.
    m.pop_context();
    m.process(P0, &[], 40 * MS);
    assert!(!m.pressed(P0, AIM.id));
    m.process(P0, &[key(45 * MS, KeyCode::ShiftLeft, true)], 50 * MS);
    assert!(m.pressed(P0, AIM.id));
}

#[test]
fn focus_loss_releases_do_not_clear_a_toggle() {
    // The window lost focus while Shift was down: platform pushes a release.
    let mut m = map();
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle));
    m.process(P0, &[key(MS, KeyCode::ShiftLeft, true)], 10 * MS);
    m.process(P0, &[key(500 * MS, KeyCode::ShiftLeft, false)], 510 * MS);
    m.process(P0, &[], 2_000 * MS);
    assert!(m.pressed(P0, AIM.id));
    // A repeated-press hold ends one window after the release.
    let mut m = map();
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::RepeatedPress));
    m.process(P0, &[key(MS, KeyCode::ShiftLeft, true)], 10 * MS);
    m.process(P0, &[key(500 * MS, KeyCode::ShiftLeft, false)], 510 * MS);
    m.process(P0, &[], 999 * MS);
    assert!(m.pressed(P0, AIM.id));
    m.process(P0, &[], 1_001 * MS);
    assert!(!m.pressed(P0, AIM.id));
    assert_eq!(m.state(P0, AIM.id).released_ns, Some(1_000 * MS));
}

#[test]
fn release_assists_clears_at_the_next_sample() {
    let mut m = map();
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle));
    m.set_hold_assist(P0, CHARGE.id, Some(HoldAssist::RepeatedPress));
    m.process(
        P0,
        &[
            key(MS, KeyCode::ShiftLeft, true),
            key(2 * MS, KeyCode::ShiftLeft, false),
            key(3 * MS, KeyCode::C, true),
        ],
        10 * MS,
    );
    assert!(m.pressed(P0, AIM.id) && m.pressed(P0, CHARGE.id));
    m.release_assists(P0);
    // Nothing changes until the next sample.
    assert!(m.pressed(P0, AIM.id));
    m.process(P0, &[], 20 * MS);
    for action in [AIM.id, CHARGE.id] {
        let state = m.state(P0, action);
        assert_eq!(state.phase, ActionPhase::Canceled);
        assert_eq!(state.released_ns, Some(20 * MS));
        assert!(!m.assisted(P0, action));
    }
    m.process(P0, &[], 30 * MS);
    assert!(!m.pressed(P0, AIM.id) && !m.pressed(P0, CHARGE.id));
    // The next press latches again.
    m.process(P0, &[key(35 * MS, KeyCode::ShiftLeft, true)], 40 * MS);
    assert!(m.pressed(P0, AIM.id));
    // Changing the assist in force clears it too.
    m.set_hold_assist(P0, AIM.id, Some(HoldAssist::RepeatedPress));
    m.process(P0, &[key(45 * MS, KeyCode::ShiftLeft, false)], 50 * MS);
    assert_eq!(m.state(P0, AIM.id).phase, ActionPhase::Canceled);
}

#[test]
fn a_charge_grows_under_a_toggle() {
    let mut m = map();
    m.set_hold_assist(P0, CHARGE.id, Some(HoldAssist::Toggle));
    m.process(P0, &[key(10 * MS, KeyCode::C, true)], 20 * MS);
    m.process(P0, &[key(30 * MS, KeyCode::C, false)], 40 * MS);
    let mut last = 0.0;
    for k in 1..=10u64 {
        m.process(P0, &[], 40 * MS + k * 100 * MS);
        let held = m.state(P0, CHARGE.id).held_secs;
        assert!(held > last, "{held} after {last}");
        last = held;
    }
    assert!((last - 1.03).abs() < 1e-3, "{last}");
    m.process(P0, &[key(1_100 * MS, KeyCode::C, true)], 1_110 * MS);
    assert_eq!(m.state(P0, CHARGE.id).phase, ActionPhase::Completed);
}

fn runtime(assists: bool) -> InputRuntime {
    let mut m = map();
    if assists {
        m.set_hold_assist(P0, AIM.id, Some(HoldAssist::Toggle));
        m.set_hold_assist(P0, OPEN.id, Some(HoldAssist::RepeatedPress));
        m.set_hold_assist(P0, CHARGE.id, Some(HoldAssist::RepeatedPress));
    }
    let mut runtime = InputRuntime::new(m);
    runtime.frames = Some(InputFrameAssembler::from_map(&runtime.map, 8).unwrap());
    runtime
}

/// Random key play on the bound keys, one sample every 1/90 s.
fn samples(seed: u64, count: u64) -> Vec<(u64, Vec<RawInputEvent>)> {
    const KEYS: [KeyCode; 4] = [KeyCode::ShiftLeft, KeyCode::E, KeyCode::C, KeyCode::Space];
    let mut rng = Rng::stream(seed, StreamId::from_name("input.access"));
    let frame_ns = 1_000_000_000 / 90;
    let mut down = [false; 4];
    (1..=count)
        .map(|k| {
            let mut events = Vec::new();
            for _ in 0..rng.next_u32() % 3 {
                let t = (k - 1) * frame_ns + 1 + u64::from(rng.next_u32()) % frame_ns;
                let i = (rng.next_u32() % 4) as usize;
                down[i] = !down[i];
                events.push(key(t, KEYS[i], down[i]));
            }
            events.sort_by_key(|e| e.t_ns);
            (k * frame_ns, events)
        })
        .collect()
}

/// Feeds samples, assembling every tick that ends by each sample.
fn run(
    runtime: &mut InputRuntime,
    samples: &[(u64, Vec<RawInputEvent>)],
) -> Vec<(PlayerSlot, InputFrame)> {
    let mut out = Vec::new();
    let mut tick = 0;
    for (now, events) in samples {
        runtime.feed(&[], events, *now);
        while (tick + 1) * TICK_NS <= *now {
            out.extend(runtime.assemble_frames(tick, tick * TICK_NS, TICK_NS));
            tick += 1;
        }
    }
    out
}

#[test]
fn assisted_frames_carry_the_accessibility_flag() {
    let flag = |f: &InputFrame| f.flags.contains(InputFrameFlags::ACCESSIBILITY_TOGGLE);
    let shift = |t, pressed| key(t, KeyCode::ShiftLeft, pressed);
    let play = vec![
        (10 * MS, vec![]),
        (20 * MS, vec![shift(18 * MS, true)]),
        (40 * MS, vec![shift(30 * MS, false)]),
        (60 * MS, vec![]),
        (80 * MS, vec![shift(70 * MS, true)]),
        (120 * MS, vec![shift(85 * MS, false)]),
    ];
    let mut assisted = runtime(true);
    let frames = run(&mut assisted, &play);
    let flags: Vec<bool> = frames.iter().map(|(_, f)| flag(f)).collect();
    // A frame carries the flag when the toggle held aim at a sample observed since the
    // previous frame: the samples at 20, 40 and 60 ms (frames 0 to 2). The sample at 80 ms
    // turned it off, and frames 3 to 6 follow samples where it was off.
    assert_eq!(flags, [true, true, true, false, false, false, false]);
    // Before any assisted sample, frames carry no flag.
    let mut early = runtime(true);
    let first = run(&mut early, &[(10 * MS, vec![]), (17 * MS, vec![])]);
    assert_eq!(first.len(), 1);
    assert!(!flag(&first[0].1));
    // The same play without the assist never sets it.
    let mut plain = runtime(false);
    assert!(run(&mut plain, &play).iter().all(|(_, f)| !flag(f)));

    // The flag survives the codec.
    let schema = assisted.frames.as_ref().unwrap().schema().clone();
    let mut prev: Option<InputFrame> = None;
    for (_, frame) in &frames {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        frame.write(prev.as_ref(), &mut w, &schema).unwrap();
        let used = w.finish();
        let back =
            InputFrame::read(prev.as_ref(), &mut BitReader::new(&buf[..used]), &schema).unwrap();
        assert_eq!(back, frame.quantized(&schema));
        assert_eq!(flag(&back), flag(frame));
        prev = Some(back);
    }
}

#[test]
fn raw_replay_with_assists_is_bit_identical() {
    let play = samples(11, 600);
    let mut live = runtime(true);
    live.recorder.start(11, 0);
    let mut digests = Vec::new();
    let mut assisted_samples = 0;
    for (now, events) in &play {
        live.feed(&[], events, *now);
        digests.push(live.map.digest());
        assisted_samples += usize::from(live.map.assisted(P0, AIM.id));
    }
    assert!(assisted_samples > 0, "the play used the toggle");
    let recording = InputRecording::decode(&live.recorder.stop().unwrap().encode()).unwrap();
    for _ in 0..2 {
        let mut again = runtime(true);
        assert_eq!(again.replay(&recording), digests);
    }
    // The assists are map configuration: without them the replay diverges.
    assert_ne!(runtime(false).replay(&recording), digests);
}

#[test]
fn frame_recording_of_assisted_play_replays_exactly() {
    let play = samples(5, 600);
    let mut live = runtime(true);
    let schema = live.frames.as_ref().unwrap().schema().clone();
    let mut recorder = InputFrameRecorder::new();
    recorder.start(&[P0], &schema, 5, 0);
    let frames = run(&mut live, &play);
    assert!(frames
        .iter()
        .any(|(_, f)| f.flags.contains(InputFrameFlags::ACCESSIBILITY_TOGGLE)));
    // Recordings hold frames as the wire quantises them.
    for (player, frame) in &frames {
        recorder.record(*player, &frame.quantized(&schema));
    }
    let recording = recorder.stop().unwrap();
    let decoded =
        InputFrameRecording::decode(&recording.encode(&schema).unwrap(), &schema).unwrap();
    assert_eq!(InputFrameRecording::diff(&recording, &decoded), None);
    // A second run of the same play records the same frames.
    let mut again = runtime(true);
    let mut recorder = InputFrameRecorder::new();
    recorder.start(&[P0], &schema, 5, 0);
    for (player, frame) in run(&mut again, &play) {
        recorder.record(player, &frame.quantized(&schema));
    }
    assert_eq!(
        InputFrameRecording::diff(&decoded, &recorder.stop().unwrap()),
        None
    );
}

#[test]
fn leniency_stretches_the_default_buffer_window_only() {
    let mut m = map();
    m.set_default_tuning(InputTuning {
        buffer_secs_default: 0.1,
        access: AccessTuning {
            timing_leniency: 2.0,
            ..AccessTuning::default()
        },
        ..InputTuning::default()
    });
    m.process(P0, &[key(10 * MS, KeyCode::Space, true)], 20 * MS);
    m.process(P0, &[], 160 * MS);
    // 150 ms old: past an explicit 0.1 s window, inside the default 0.1 s × 2.
    assert_eq!(m.consume_buffered(P0, JUMP.id, 0.1), None);
    assert_eq!(m.consume_buffered(P0, JUMP.id, 0.0), Some(10 * MS));
}

#[test]
fn a_lenient_tap_stops_under_the_hold_on_its_key() {
    const USE: InputAction = InputAction::button("play.use");
    const THROW: InputAction = InputAction::button("play.throw");
    let lenient = |m: &mut ActionMap| {
        m.set_default_tuning(InputTuning {
            access: AccessTuning {
                timing_leniency: 3.0,
                ..AccessTuning::default()
            },
            ..InputTuning::default()
        })
    };
    let fired = |held_ms: u64, with_leniency: bool| {
        let mut m = ActionMap::new(&[USE, THROW]);
        m.push_context(
            InputContext::new("play", 0)
                .bind(Binding::new(
                    USE.id,
                    Control::Key(KeyCode::Q),
                    Trigger::Tap { max_secs: 0.2 },
                ))
                .bind(Binding::new(
                    THROW.id,
                    Control::Key(KeyCode::Q),
                    Trigger::Hold { secs: 0.3 },
                )),
        );
        if with_leniency {
            lenient(&mut m);
        }
        let (mut tap, mut hold) = (false, false);
        let release = (10 + held_ms) * MS;
        for (now, events) in [
            (20 * MS, vec![key(10 * MS, KeyCode::Q, true)]),
            (release - MS, vec![]),
            (release + MS, vec![key(release, KeyCode::Q, false)]),
        ] {
            m.process(P0, &events, now);
            tap |= m.triggered(P0, USE.id);
            hold |= m.triggered(P0, THROW.id);
        }
        (tap, hold)
    };
    // 0.25 s: too long for the tap at 1, a tap at 3.
    assert_eq!(fired(250, false), (false, false));
    assert_eq!(fired(250, true), (true, false));
    // At and past the hold, only the hold fires, even though 0.2 × 3 would reach 0.6 s.
    assert!(!fired(300, true).0);
    assert!(fired(299, true).0, "the tap reaches 1 ms under the hold");
    assert_eq!(fired(400, true), (false, true));
}
