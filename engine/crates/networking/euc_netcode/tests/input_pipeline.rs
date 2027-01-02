//! NETC-02: input sending and the server jitter buffer.
//!
//! Most tests use a per-tick model: one step is one server tick, the client predicts `lead`
//! ticks ahead and sends one message a step, each message arrives `delay` ticks later (or is
//! lost), and the server receives what arrived, takes the tick and builds a report, which reaches
//! the client `delay` ticks later. `clock_sync_closes_the_loop` instead runs NETC-01's clock
//! controller against this buffer over a link in simulated seconds. Nothing reads a wall clock.

use euc_input::{ActionEdge, AimAssistDelta, InputFrame, InputFrameFlags, InputSchema, SubTick};
use euc_kernel::TickClock;
use euc_math::{Rng, StreamId};
use euc_netcode::{
    decode_input_message, decode_input_message_with_views, netcode_channels, ClockSync,
    ClockSyncConfig, FrameClaims, InputBufferConfig, InputHistory, InputSender, NetcodeChannels,
    NetcodeError, PredictedStep, ReceiveOutcome, ServerInputBuffer, ServerTimingReport, ShotClaim,
    TakenInput, INPUT_CHANNEL, INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION,
    MAX_CLAIMS_PER_FRAME, MAX_MESSAGES_PER_TICK, MAX_ORIGIN_CM, MAX_SENT_FRAMES, MAX_VIEW_LAG,
    MAX_WIRE_TICK, TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION,
};
use euc_transport::wire::PACKET_OVERHEAD;
use euc_transport::{Channel, ChannelDesc, ChannelLayout, TransportStats, MAX_MESSAGE_BYTES};

/// A shooter-like schema: 12 buttons, two 8-bit move axes.
fn typical_schema() -> InputSchema {
    let buttons = [
        "fire", "aim", "jump", "crouch", "sprint", "reload", "use", "melee", "grenade", "next",
        "prev", "ping",
    ];
    InputSchema::new(&buttons, &[("move_x", 8), ("move_y", 8)]).unwrap()
}

/// A frame that changes every tick the way play does: the view turns, the move axes drift and
/// fire toggles now and then.
fn play_frame(tick: u64, schema: &InputSchema) -> InputFrame {
    let mut f = InputFrame::new(tick, schema.axes().len());
    let t = tick as f32;
    f.view.yaw = (t * 0.013).sin() * 3.0;
    f.view.pitch = (t * 0.007).cos() * 0.5;
    f.axes[0] = (t * 0.05).sin();
    f.axes[1] = if (tick / 20).is_multiple_of(2) {
        1.0
    } else {
        0.0
    };
    f.set_button(0, (tick / 7).is_multiple_of(3));
    if tick.is_multiple_of(7) {
        f.edges.push(ActionEdge {
            button: 0,
            pressed: (tick / 7).is_multiple_of(3),
            sub_tick: SubTick((tick.wrapping_mul(37) % 256) as u8),
        });
    }
    f.quantized(schema)
}

fn buffer(schema: &InputSchema) -> ServerInputBuffer {
    ServerInputBuffer::new(InputBufferConfig::default(), schema).unwrap()
}

fn message(frames: &[InputFrame], schema: &InputSchema) -> Vec<u8> {
    let mut history = InputHistory::new(64);
    for f in frames {
        history.push(f.clone()).unwrap();
    }
    let mut out = Vec::new();
    InputSender::new(frames.len() as u8)
        .encode(&history, &TransportStats::default(), schema, &mut out)
        .unwrap();
    out
}

/// A message written straight from the codec, for ticks the history refuses.
/// One frame's message written by hand (no tick checks): the count, the frame, no view lag.
fn raw_message(frame: &InputFrame, schema: &InputSchema) -> Vec<u8> {
    let mut buf = [0u8; 2048];
    let mut w = euc_transport::BitWriter::new(&mut buf);
    w.write_bits(1, 4).unwrap();
    frame.write(None, &mut w, schema).unwrap();
    // No view lag, no claims.
    w.write_bool(false).unwrap();
    w.write_bool(false).unwrap();
    let n = w.finish();
    buf[..n].to_vec()
}

fn loss(ratio: f32) -> TransportStats {
    TransportStats {
        loss_ratio: ratio,
        ..TransportStats::default()
    }
}

/// The per-tick model.
struct TickModel {
    schema: InputSchema,
    lead: u64,
    delay: u64,
    history: InputHistory,
    sender: InputSender,
    server: ServerInputBuffer,
    /// (arrival step, bytes)
    in_flight: Vec<(u64, Vec<u8>)>,
    reports: Vec<(u64, ServerTimingReport)>,
    taken: Vec<TakenInput>,
    step: u64,
    /// Taps `melee` for one tick every this many ticks (NETC-33's scenario).
    tap_every: Option<u64>,
}

/// The button NETC-33's scenario taps.
const TAP: u8 = 7;

impl TickModel {
    fn new(lead: u64, delay: u64) -> Self {
        let schema = typical_schema();
        Self {
            server: buffer(&schema),
            schema,
            lead,
            delay,
            history: InputHistory::new(128),
            sender: InputSender::new(6),
            in_flight: Vec::new(),
            reports: Vec::new(),
            taken: Vec::new(),
            step: 100,
            tap_every: None,
        }
    }

    /// One server tick. The client's message this step is lost when `lost` is true.
    fn tick(&mut self, lost: bool) {
        let t = self.step;
        // The client: reports that arrived, then this step's frame and message.
        let (arrived, rest): (Vec<_>, Vec<_>) =
            self.reports.drain(..).partition(|(at, _)| *at <= t);
        self.reports = rest;
        for (_, report) in arrived {
            self.history.ack_through(report.last_input_tick_applied);
        }
        let mut frame = play_frame(t + self.lead, &self.schema);
        if let Some(every) = self.tap_every {
            // A one-tick tap of `melee`.
            frame.set_button(TAP, (t + self.lead).is_multiple_of(every));
        }
        self.history.push(frame).unwrap();
        let mut bytes = Vec::new();
        self.sender
            .encode(
                &self.history,
                &TransportStats::default(),
                &self.schema,
                &mut bytes,
            )
            .unwrap();
        if !lost {
            self.in_flight.push((t + self.delay, bytes));
        }
        // The server: arrivals, then the tick, then the report.
        let (arrived, rest): (Vec<_>, Vec<_>) =
            self.in_flight.drain(..).partition(|(at, _)| *at <= t);
        self.in_flight = rest;
        for (at, bytes) in arrived {
            self.server.receive(&bytes, at as f64, t);
        }
        self.taken.push(self.server.take(t).unwrap());
        let report = self.server.timing_report(t);
        self.reports.push((t + self.delay, report));
        self.step += 1;
    }
}

#[test]
fn five_lost_packets_still_deliver_every_tick() {
    for burst_at in 120..126 {
        // A 1-tick margin: the burst's frames arrive after their ticks ran.
        let mut m = TickModel::new(3, 2);
        while m.step < 200 {
            let lost = (burst_at..burst_at + 5).contains(&m.step);
            m.tick(lost);
        }
        let stats = *m.server.stats();
        // Every tick the server took after the first arrival is real, or synthesised and then
        // reached by its late frame: no tick's frame was lost on the way.
        let first_real = m
            .taken
            .iter()
            .position(|t| matches!(t, TakenInput::Real(_)))
            .unwrap();
        let synthesized_after = m.taken[first_real..]
            .iter()
            .filter(|t| matches!(t, TakenInput::Synthesized(_)))
            .count() as u64;
        assert!(synthesized_after > 0, "the burst's ticks ran without input");
        assert_eq!(
            stats.late, synthesized_after,
            "burst at {burst_at}: each synthesised tick's frame arrived, counted once"
        );
        assert!(m.server.target_ticks() > 0.5, "the target rose");

        // A 6-tick margin: every tick is real.
        let mut m = TickModel::new(8, 2);
        while m.step < 200 {
            let lost = (burst_at..burst_at + 5).contains(&m.step);
            m.tick(lost);
        }
        let first_real = m
            .taken
            .iter()
            .position(|t| matches!(t, TakenInput::Real(_)))
            .unwrap();
        assert!(
            m.taken[first_real..]
                .iter()
                .all(|t| matches!(t, TakenInput::Real(_))),
            "burst at {burst_at}: every tick real with a 6-tick margin"
        );
        assert_eq!(m.server.stats().late, 0);
    }
}

#[test]
fn out_of_window_inputs_are_dropped() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    // max_lead_ticks is 18 at 300 ms and 60 Hz.
    b.take(100).unwrap();
    let far = message(
        &[play_frame(101 + 18, &schema), play_frame(101 + 19, &schema)],
        &schema,
    );
    assert_eq!(
        b.receive(&far, 101.0, 101),
        ReceiveOutcome::Accepted { kept: 1 }
    );
    assert_eq!(b.stats().dropped_out_of_window, 1);
    // Only the in-window frame gave the margin sample: 119 − 101.
    let report = b.timing_report(100);
    assert_eq!(report.input_buffer_occupancy_ticks, Some(18.0));
    assert_eq!(report.inputs_dropped, 1);

    // A message that is only far-future frames gives no margin sample.
    let mut b = buffer(&schema);
    b.take(100).unwrap();
    let far = message(&[play_frame(500, &schema)], &schema);
    b.receive(&far, 101.0, 101);
    assert_eq!(b.timing_report(100).input_buffer_occupancy_ticks, None);
    for tick in 101..=130 {
        assert!(matches!(b.take(tick).unwrap(), TakenInput::Synthesized(_)));
    }

    // Frames at or below the last taken tick never replace it.
    let mut b = buffer(&schema);
    let mut real = play_frame(100, &schema);
    real.set_button(3, true);
    b.receive(&message(&[real.clone()], &schema), 99.0, 100);
    assert_eq!(b.take(100).unwrap(), TakenInput::Real(real));
    let other = play_frame(100, &schema);
    b.receive(&message(&[other], &schema), 100.5, 101);
    assert_eq!(b.stats().duplicates, 1);
    assert_eq!(b.stats().late, 0);
}

#[test]
fn hostile_client_cannot_break_the_buffer() {
    let schema = typical_schema();
    // Forged SYNTHESIZED and BOT flags are cleared and counted apart (BEH-10: only the
    // server's seats make bot frames); other client flags stay.
    let mut b = buffer(&schema);
    let mut forged = play_frame(10, &schema);
    forged.flags = InputFrameFlags(
        InputFrameFlags::SYNTHESIZED | InputFrameFlags::BOT | InputFrameFlags::RECORDED,
    );
    b.receive(&message(&[forged], &schema), 9.0, 10);
    assert_eq!(b.stats().forged_flags, 1);
    assert_eq!(b.stats().bot_flags, 1);
    match b.take(10).unwrap() {
        TakenInput::Real(f) => {
            assert_eq!(f.flags, InputFrameFlags(InputFrameFlags::RECORDED));
            assert!(!f.flags.contains(InputFrameFlags::BOT));
        }
        other => panic!("{other:?}"),
    }

    // 100 messages in one tick: 4 decoded, 96 flooded; the count resets at take.
    let mut b = buffer(&schema);
    b.take(10).unwrap();
    let one = message(&[play_frame(11, &schema)], &schema);
    for _ in 0..100 {
        b.receive(&one, 10.5, 11);
    }
    assert_eq!(b.stats().flooded, 100 - u64::from(MAX_MESSAGES_PER_TICK));
    assert_eq!(b.stats().duplicates, u64::from(MAX_MESSAGES_PER_TICK) - 1);
    b.take(11).unwrap();
    assert_eq!(
        b.receive(&one, 11.5, 12),
        ReceiveOutcome::Accepted { kept: 0 }
    );

    // Traced: each event carries its datagram's receive time, and a take keeps at most
    // MAX_FLOODED_TRACE_PER_TICK flooded events while the count stays exact (NETC-25, M13).
    let mut b = buffer(&schema);
    b.set_trace(true);
    b.take(10).unwrap();
    for i in 0..100u64 {
        b.set_trace_received_us(1_000 + i);
        b.receive(&one, 10.5, 11);
    }
    let mut trace = Vec::new();
    b.drain_trace(&mut trace);
    let flooded: Vec<u64> = trace
        .iter()
        .filter_map(|e| match *e {
            euc_netcode::InputTraceEvent::Flooded { received_us, .. } => Some(received_us),
            _ => None,
        })
        .collect();
    let first = u64::from(MAX_MESSAGES_PER_TICK);
    assert_eq!(
        flooded,
        (1_000 + first..1_000 + first + u64::from(euc_netcode::MAX_FLOODED_TRACE_PER_TICK))
            .collect::<Vec<_>>()
    );
    assert_eq!(b.stats().flooded, 100 - first);
    assert!(matches!(
        trace[0],
        euc_netcode::InputTraceEvent::Message {
            newest: 11,
            received_us: 1_000,
            ..
        }
    ));
    // The cap on events resets at the take.
    b.take(11).unwrap();
    for _ in 0..(first + 2) {
        b.receive(&one, 11.5, 12);
    }
    trace.clear();
    b.drain_trace(&mut trace);
    assert_eq!(
        trace
            .iter()
            .filter(|e| matches!(e, euc_netcode::InputTraceEvent::Flooded { .. }))
            .count(),
        2
    );

    // Random bytes: malformed, never a panic.
    let mut b = buffer(&schema);
    let mut rng = Rng::stream(2, StreamId(7));
    for _ in 0..2000 {
        let len = rng.range_u32(0..64) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        b.receive(&bytes, 1.0, 1);
        b.take(b.stats().real + b.stats().synthesized + 1).unwrap();
    }
    assert!(b.stats().malformed > 0);

    // Ticks near the top: out of window, no overflow.
    let mut b = buffer(&schema);
    for tick in [MAX_WIRE_TICK - 1, MAX_WIRE_TICK, u64::MAX - 1] {
        let bytes = raw_message(&play_frame(tick, &schema), &schema);
        b.receive(&bytes, 5.0, 5);
    }
    assert_eq!(b.stats().dropped_out_of_window, 3);
    // A server near the top of the wire range keeps working.
    let top = MAX_WIRE_TICK - 3;
    b.take(top).unwrap();
    let bytes = message(&[play_frame(top + 1, &schema)], &schema);
    assert_eq!(
        b.receive(&bytes, top as f64, top + 1),
        ReceiveOutcome::Accepted { kept: 1 }
    );

    // A non-consecutive take is refused and changes nothing.
    let mut b = buffer(&schema);
    b.take(10).unwrap();
    assert_eq!(
        b.take(12),
        Err(NetcodeError::NonConsecutiveTake {
            expected: 11,
            got: 12
        })
    );
    assert_eq!(
        b.take(10).unwrap_err(),
        NetcodeError::NonConsecutiveTake {
            expected: 11,
            got: 10
        }
    );
    assert!(b.take(11).is_ok());

    // The window never outgrows the ring: with take far behind the server tick, frames past
    // last_taken + ring_len are dropped, and none is lost to a shared slot.
    let mut b = buffer(&schema);
    b.take(10).unwrap();
    let frames: Vec<InputFrame> = (35..=46).map(|t| play_frame(t, &schema)).collect();
    b.receive(&message(&frames, &schema), 1000.0, 1000);
    // The ring is 32 slots: ticks 11..=42 fit, 43..=46 are dropped.
    assert_eq!(b.stats().dropped_out_of_window, 4);
    for tick in 11..=42 {
        let taken = b.take(tick).unwrap();
        assert_eq!(
            matches!(taken, TakenInput::Real(_)),
            tick >= 35,
            "tick {tick}"
        );
        assert_eq!(taken.frame().tick, tick);
    }
}

#[test]
fn redundant_repeats_are_deduplicated() {
    let mut m = TickModel::new(4, 2);
    while m.step < 300 {
        m.tick(false);
    }
    let first_real = m
        .taken
        .iter()
        .position(|t| matches!(t, TakenInput::Real(_)))
        .unwrap();
    assert!(m.taken[first_real..]
        .iter()
        .all(|t| matches!(t, TakenInput::Real(_))));
    let stats = m.server.stats();
    assert!(stats.duplicates > 0, "redundant copies arrived");
    assert_eq!(stats.late, 0);
    assert_eq!(stats.real as usize, m.taken.len() - first_real);
}

#[test]
fn late_input_is_counted_once_not_applied() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    b.take(10).unwrap();
    // Tick 11 runs without its frame.
    assert!(matches!(b.take(11).unwrap(), TakenInput::Synthesized(_)));
    let late = message(&[play_frame(11, &schema), play_frame(12, &schema)], &schema);
    for _ in 0..3 {
        b.receive(&late, 11.5, 12);
    }
    assert_eq!(
        b.stats().late,
        1,
        "one late tick, counted once over three copies"
    );
    assert_eq!(b.timing_report(11).inputs_late, 1);
    // Tick 12's frame was in time.
    assert!(matches!(b.take(12).unwrap(), TakenInput::Real(_)));
    // The late tick's frame was never applied: the report's last applied tick skips it.
    assert_eq!(b.timing_report(12).last_input_tick_applied, 12);
}

/// NETC-64: a held stick falls as far in a second of lost input at 30 Hz as at 60.
#[test]
fn a_lost_players_axes_fall_as_fast_at_every_rate() {
    let schema = typical_schema();
    let after = |tick_hz: u32| {
        let config = InputBufferConfig {
            tick_hz,
            ..InputBufferConfig::default()
        };
        let mut b = ServerInputBuffer::new(config, &schema).unwrap();
        let mut real = InputFrame::new(1, 2);
        real.axes = vec![1.0, 1.0];
        b.receive(&message(&[real.quantized(&schema)], &schema), 0.5, 1);
        b.take(1).unwrap();
        let ticks = u64::from(tick_hz / 15);
        let last = (2..2 + ticks).map(|t| b.take(t).unwrap()).last().unwrap();
        last.frame().axes[0]
    };
    let (slow, fast) = (after(30), after(60));
    assert!(fast < 0.35 && (slow - fast).abs() < 0.02, "{slow} {fast}");
}

#[test]
fn missing_input_is_synthesised_and_flagged() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    // Before any real frame: an empty flagged frame.
    match b.take(1).unwrap() {
        TakenInput::Synthesized(f) => {
            assert_eq!(f, {
                let mut e = InputFrame::new(1, 2);
                e.flags = InputFrameFlags(InputFrameFlags::SYNTHESIZED);
                e.quantized(&schema)
            });
        }
        other => panic!("{other:?}"),
    }
    let mut real = InputFrame::new(2, 2);
    real.axes = vec![1.0, -0.5];
    real.set_button(4, true);
    real.view.yaw = 1.25;
    real.view.pitch = -0.25;
    real.edges.push(ActionEdge {
        button: 4,
        pressed: true,
        sub_tick: SubTick(9),
    });
    real.aim_assist = AimAssistDelta {
        yaw: 0.01,
        pitch: 0.0,
        target: Some(3),
    };
    let real = real.quantized(&schema);
    b.receive(&message(std::slice::from_ref(&real), &schema), 1.5, 2);
    assert_eq!(b.take(2).unwrap(), TakenInput::Real(real.clone()));
    let mut expected_axes = real.axes.clone();
    for tick in 3..10 {
        let TakenInput::Synthesized(f) = b.take(tick).unwrap() else {
            panic!("tick {tick} real");
        };
        let expected_axes_before = expected_axes.clone();
        for a in &mut expected_axes {
            *a *= 0.75;
        }
        let mut want = real.clone();
        want.tick = tick;
        want.edges.clear();
        want.aim_assist = AimAssistDelta::default();
        want.axes = expected_axes.clone();
        want.flags = InputFrameFlags(InputFrameFlags::SYNTHESIZED);
        let mut want = want.quantized(&schema);
        for (a, before) in want.axes.iter_mut().zip(&expected_axes_before) {
            if *a != 0.0 && *a == *before {
                *a = 0.0;
            }
        }
        expected_axes = want.axes.clone();
        assert_eq!(f, want, "tick {tick}");
        assert_eq!(f.buttons, real.buttons);
        assert_eq!(f.view, real.view);
        assert_eq!(b.stats().synthesized_streak, (tick - 2) as u32);
    }
    assert_eq!(b.stats().longest_synthesized_streak, 7);
    // A real frame resets the streak.
    b.receive(&message(&[play_frame(10, &schema)], &schema), 9.5, 10);
    assert!(matches!(b.take(10).unwrap(), TakenInput::Real(_)));
    assert_eq!(b.stats().synthesized_streak, 0);
    assert_eq!(b.stats().longest_synthesized_streak, 7);
    // The synthesised frames are values the wire carries: each survives a round trip.
    let mut b = buffer(&schema);
    b.receive(&message(std::slice::from_ref(&real), &schema), 1.5, 2);
    b.take(2).unwrap();
    for tick in 3..20 {
        let f = b.take(tick).unwrap().frame().clone();
        let mut clean = f.clone();
        clean.flags = InputFrameFlags(0);
        let back = decode_input_message(&message(&[clean.clone()], &schema), &schema).unwrap();
        assert_eq!(back[0], clean);
    }
    // Held axes reach exactly zero within 32 synthesised ticks, not one quantisation step.
    let mut b = buffer(&schema);
    b.receive(&message(std::slice::from_ref(&real), &schema), 1.5, 2);
    b.take(2).unwrap();
    let mut zero_at = None;
    for tick in 3..=34 {
        let f = b.take(tick).unwrap().frame().clone();
        if zero_at.is_none() && f.axes.iter().all(|a| *a == 0.0) {
            zero_at = Some(tick - 2);
        }
        if zero_at.is_some() {
            assert!(
                f.axes.iter().all(|a| *a == 0.0),
                "tick {tick}: {:?}",
                f.axes
            );
        }
    }
    let zero_at = zero_at.expect("axes still not zero after 32 synthesised ticks");
    println!("synthesised axes from 1.0 reach zero after {zero_at} ticks");
}

/// Feeds one message a tick with the given margin noise, and returns the target after each take.
fn targets(schema: &InputSchema, ticks: u64, noise: impl Fn(u64) -> f64) -> Vec<f32> {
    let mut b = buffer(schema);
    let mut out = Vec::new();
    for t in 1..=ticks {
        let frame = play_frame(t + 2, schema);
        b.receive(&message(&[frame], schema), (t + 1) as f64 + noise(t), t);
        b.take(t).unwrap();
        out.push(b.target_ticks());
    }
    out
}

#[test]
fn target_adapts_to_jitter() {
    let schema = typical_schema();
    let fall = 1.0 / 480.0 + 1e-6;
    // No jitter: slides from 1.0 to 0.5, never faster than 1/8 tick per second.
    let steady = targets(&schema, 600, |_| 0.0);
    for pair in steady.windows(2) {
        assert!(pair[0] - pair[1] <= fall, "{} -> {}", pair[0], pair[1]);
    }
    assert!((steady[0] - 1.0).abs() < 0.01);
    assert_eq!(*steady.last().unwrap(), 0.5);
    // σ = 4 ms (0.24 tick) of Normal jitter settles inside 0.8 to 1.3.
    let mut rng = Rng::stream(3, StreamId(9));
    let normal: Vec<f64> = (0..3000)
        .map(|_| ((0..12).map(|_| rng.f64()).sum::<f64>() - 6.0) * 0.24)
        .collect();
    let jittery = targets(&schema, 3000, |t| normal[t as usize - 1]);
    let late = &jittery[1200..];
    let (lo, hi) = late
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let mut sorted = late.to_vec();
    sorted.sort_by(f32::total_cmp);
    let (p1, p50, p99) = (
        sorted[sorted.len() / 100],
        sorted[sorted.len() / 2],
        sorted[sorted.len() * 99 / 100],
    );
    println!("σ = 4 ms: target {lo:.2} to {hi:.2}, p1 {p1:.2}, median {p50:.2}, p99 {p99:.2}");
    // It rises at once and falls slowly, so it sits a little above 0.5 + 2.26σ (1.04).
    assert!(p1 >= 0.8 && p99 <= 1.35, "p1 {p1:.2}, p99 {p99:.3}");
    assert!(lo >= 0.8 && hi <= 1.4, "target {lo:.2} to {hi:.2}");

    // A 5-tick late burst raises it at once, and the bump halves in 10 s.
    let mut b = buffer(&schema);
    for t in 1..=1000 {
        b.receive(
            &message(&[play_frame(t + 2, &schema)], &schema),
            (t + 1) as f64,
            t,
        );
        b.take(t).unwrap();
    }
    let before = b.target_ticks();
    assert_eq!(before, 0.5);
    // Ticks 1001 and 1002 were already buffered; 1003 to 1007 run without input.
    for t in 1001..=1002 {
        assert!(matches!(b.take(t).unwrap(), TakenInput::Real(_)));
    }
    for t in 1003..=1007 {
        assert!(matches!(b.take(t).unwrap(), TakenInput::Synthesized(_)));
    }
    let frames: Vec<InputFrame> = (1003..=1008).map(|t| play_frame(t, &schema)).collect();
    b.receive(&message(&frames, &schema), 1007.5, 1008);
    assert_eq!(b.stats().late, 5);
    b.take(1008).unwrap();
    let raised = b.target_ticks();
    assert!(raised >= 0.5 + 1.25, "raised to {raised}");
    // 600 ticks on, the bump has halved once.
    for t in 1009..=1608 {
        b.receive(
            &message(&[play_frame(t + 1, &schema)], &schema),
            t as f64,
            t,
        );
        b.take(t).unwrap();
    }
    let later = b.target_ticks();
    println!("late burst: target {before:.2} -> {raised:.2}, 10 s later {later:.2}");
    assert!(later < raised && later >= 0.5 + 0.625 - 0.05, "{later}");
    // Always inside 0.5 to 3, even under a flood of late ticks.
    let mut b = buffer(&schema);
    for t in 1..=2000u64 {
        if t % 2 == 0 {
            b.receive(
                &message(
                    &[play_frame(t - 1, &schema), play_frame(t, &schema)],
                    &schema,
                ),
                t as f64,
                t,
            );
        }
        b.take(t).unwrap();
        assert!((0.5..=3.0).contains(&b.target_ticks()));
    }
}

#[test]
fn timing_report_matches_netc01() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    b.take(50).unwrap();
    let report = b.timing_report(50);
    assert_eq!(report.input_buffer_occupancy_ticks, None);
    assert_eq!(report.last_input_tick_applied, 0, "no real frame yet");
    // The newest kept arrival's margin, unrounded.
    b.receive(&message(&[play_frame(52, &schema)], &schema), 50.3, 51);
    b.receive(&message(&[play_frame(53, &schema)], &schema), 50.9, 51);
    b.take(51).unwrap();
    let report = b.timing_report(51);
    let margin = report.input_buffer_occupancy_ticks.unwrap();
    assert!((margin - 2.1).abs() < 1e-5, "{margin}");
    assert_eq!(report.input_buffer_target_ticks, b.target_ticks());
    assert!(report.last_input_tick_applied <= report.server_tick);
    // The margin is consumed by the report.
    assert_eq!(b.timing_report(51).input_buffer_occupancy_ticks, None);
    b.take(52).unwrap();
    assert_eq!(b.timing_report(52).last_input_tick_applied, 52);
    // The counts wrap at u16.
    let mut b = buffer(&schema);
    b.take(0).unwrap();
    let far = message(&[play_frame(1_000_000, &schema)], &schema);
    for i in 0..70_000u64 {
        b.receive(&far, 0.0, i / 4);
        if i % 4 == 3 {
            b.take(i / 4 + 1).unwrap();
        }
    }
    let report = b.timing_report(b.stats().real + b.stats().synthesized);
    assert_eq!(b.stats().dropped_out_of_window, 70_000);
    assert_eq!(report.inputs_dropped, (70_000u64 % 65_536) as u16);
    // Round trip through the owner slot's codec.
    let mut bytes = Vec::new();
    report.to_bytes(&mut bytes);
    let back = ServerTimingReport::from_bytes(&bytes).unwrap();
    assert_eq!(back.inputs_dropped, report.inputs_dropped);
    assert_eq!(back.server_tick, report.server_tick);
}

// ---------- the closed loop ----------

const FRAME_S: f64 = 1.0 / 240.0;
const HZ: f64 = 60.0;

struct Loop {
    quantised: bool,
    t: f64,
    rng: Rng,
    schema: InputSchema,
    clock: TickClock,
    sync: ClockSync,
    history: InputHistory,
    sender: InputSender,
    server: ServerInputBuffer,
    server_tick: u64,
    stats: TransportStats,
    has_sample: bool,
    /// (arrival time, bytes)
    inputs: Vec<(f64, Vec<u8>)>,
    reports: Vec<(f64, ServerTimingReport)>,
    steps: Vec<PredictedStep>,
    /// (server tick time, taken was synthesised, after the first real)
    taken: Vec<(f64, bool)>,
    seen_real: bool,
    dilations: Vec<f32>,
}

impl Loop {
    fn new(quantised: bool) -> Self {
        let schema = typical_schema();
        Self {
            quantised,
            t: 0.0,
            rng: Rng::stream(5, StreamId(2)),
            clock: TickClock::new(60).unwrap(),
            sync: ClockSync::new(ClockSyncConfig::default()).unwrap(),
            history: InputHistory::new(128),
            sender: InputSender::new(6),
            server: buffer(&schema),
            schema,
            server_tick: 0,
            stats: TransportStats::default(),
            has_sample: false,
            inputs: Vec::new(),
            reports: Vec::new(),
            steps: Vec::new(),
            taken: Vec::new(),
            seen_real: false,
            dilations: Vec::new(),
        }
    }

    /// 80 ms RTT, split evenly, with σ = 4 ms Normal jitter on each one-way trip.
    fn one_way(&mut self) -> f64 {
        let n: f64 = (0..12).map(|_| self.rng.f64()).sum::<f64>() - 6.0;
        (0.04 + n * 0.004).max(0.001)
    }

    fn frame(&mut self) {
        self.t += FRAME_S;
        let t = self.t;
        // The server: each tick boundary crossed polls the arrivals, takes the tick, reports.
        while (self.server_tick + 1) as f64 / HZ <= t {
            self.server_tick += 1;
            let tick = self.server_tick;
            let now = tick as f64 / HZ;
            self.inputs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n = self.inputs.partition_point(|(at, _)| *at <= now);
            for (at, bytes) in self.inputs.drain(..n).collect::<Vec<_>>() {
                // Exact: the fractional tick at arrival. Quantised: transport stamps every
                // datagram with the poll's time, which is this tick.
                let arrival = if self.quantised { tick as f64 } else { at * HZ };
                self.server.receive(&bytes, arrival, tick);
            }
            let taken = self.server.take(tick).unwrap();
            let synthesized = matches!(taken, TakenInput::Synthesized(_));
            if !synthesized {
                self.seen_real = true;
            }
            if self.seen_real {
                self.taken.push((now, synthesized));
            }
            let report = self.server.timing_report(tick);
            let mut bytes = Vec::new();
            report.to_bytes(&mut bytes);
            let at = now + self.one_way();
            self.reports
                .push((at, ServerTimingReport::from_bytes(&bytes).unwrap()));
        }
        // The client: reports with RFC 6298 stats, then its kernel ticks.
        self.reports.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = self.reports.partition_point(|(at, _)| *at <= t);
        for (_, report) in self.reports.drain(..n).collect::<Vec<_>>() {
            let sample = 80.0f32;
            if self.has_sample {
                self.stats.rttvar_ms =
                    0.75 * self.stats.rttvar_ms + 0.25 * (self.stats.srtt_ms - sample).abs();
                self.stats.srtt_ms = 0.875 * self.stats.srtt_ms + 0.125 * sample;
            } else {
                self.stats.srtt_ms = sample;
                self.stats.rttvar_ms = sample / 2.0;
                self.has_sample = true;
            }
            self.sync.on_server_report(&report, &self.stats);
            self.history.ack_through(report.last_input_tick_applied);
        }
        let ticks = self.clock.advance(FRAME_S);
        for _ in 0..ticks {
            let step = self.sync.advance();
            if let PredictedStep::Step { tick } | PredictedStep::Resync { tick } = step {
                self.history.push(play_frame(tick, &self.schema)).unwrap();
                let mut bytes = Vec::new();
                self.sender
                    .encode(&self.history, &self.stats, &self.schema, &mut bytes)
                    .unwrap();
                let at = t + self.one_way();
                self.inputs.push((at, bytes));
            }
            self.steps.push(step);
        }
        self.dilations.push(self.sync.apply(&mut self.clock) as f32);
    }
}

#[test]
fn clock_sync_closes_the_loop() {
    for quantised in [false, true] {
        let mut sim = Loop::new(quantised);
        while sim.t < 20.0 {
            sim.frame();
        }
        let label = if quantised { "quantised" } else { "exact" };
        let first = sim.taken.first().map(|x| x.0).unwrap();
        let last_synth = sim
            .taken
            .iter()
            .filter(|(_, s)| *s)
            .map(|(at, _)| *at)
            .fold(first, f64::max);
        let connect = last_synth - first;
        let resyncs = sim
            .steps
            .iter()
            .filter(|s| matches!(s, PredictedStep::Resync { .. }))
            .count();
        let holds = sim
            .steps
            .iter()
            .filter(|s| **s == PredictedStep::Hold)
            .count();
        // Holds before the first report are the clock waiting; count those after connect.
        let first_resync = sim
            .steps
            .iter()
            .position(|s| matches!(s, PredictedStep::Resync { .. }))
            .unwrap();
        let holds_after = sim.steps[first_resync..]
            .iter()
            .filter(|s| **s == PredictedStep::Hold)
            .count();
        let at_one = sim.dilations[sim.dilations.len() / 4..]
            .iter()
            .filter(|d| **d == 1.0)
            .count() as f64
            / (sim.dilations.len() * 3 / 4) as f64;
        println!(
            "{label} arrivals: connected in {connect:.2} s, {} late, {:.0}% of frames at 1.0, \
             target {:.2}, {holds} holds",
            sim.server.stats().late,
            at_one * 100.0,
            sim.server.target_ticks()
        );
        assert_eq!(resyncs, 1, "{label}: connect is the only resync");
        assert_eq!(holds_after, 0, "{label}: no hold after connect");
        assert!(connect <= 2.0, "{label}: connect took {connect:.2} s");
        let steady_late = sim
            .taken
            .iter()
            .filter(|(at, s)| *s && *at > first + 2.0)
            .count();
        assert_eq!(steady_late, 0, "{label}: synthesised ticks in steady state");
    }
}

// ---------- the sender and the history ----------

#[test]
fn sender_sends_only_unacked_frames() {
    let schema = typical_schema();
    let mut h = InputHistory::new(64);
    for t in 10..=20 {
        h.push(play_frame(t, &schema)).unwrap();
    }
    let sender = InputSender::new(6);
    let ticks = |h: &InputHistory| {
        let mut out = Vec::new();
        let n = sender
            .encode(h, &TransportStats::default(), &schema, &mut out)
            .unwrap();
        let frames = decode_input_message(&out, &schema).unwrap();
        assert_eq!(frames.len(), n);
        frames.iter().map(|f| f.tick).collect::<Vec<_>>()
    };
    assert_eq!(ticks(&h), vec![15, 16, 17, 18, 19, 20]);
    h.ack_through(17);
    assert_eq!(ticks(&h), vec![18, 19, 20]);
    h.ack_through(20);
    assert_eq!(ticks(&h), vec![20], "always the newest");
    // An empty history writes nothing.
    let mut out = Vec::new();
    assert_eq!(
        sender
            .encode(
                &InputHistory::new(16),
                &TransportStats::default(),
                &schema,
                &mut out
            )
            .unwrap(),
        0
    );
    assert!(out.is_empty());
    // A skip (a resync) leaves a gap the message does not fill.
    let mut h = InputHistory::new(64);
    h.push(play_frame(10, &schema)).unwrap();
    h.push(play_frame(30, &schema)).unwrap();
    assert_eq!(ticks(&h), vec![30]);
}

#[test]
fn redundancy_rises_with_loss() {
    let s = InputSender::new(6);
    assert_eq!(s.redundancy(&loss(0.0)), 6);
    assert_eq!(s.redundancy(&loss(0.05)), 7);
    assert_eq!(s.redundancy(&loss(0.3)), 12);
    assert_eq!(s.redundancy(&loss(1.0)), 12);
    assert_eq!(s.redundancy(&loss(f32::NAN)), 6);
    assert_eq!(s.redundancy(&loss(-1.0)), 6);
    assert_eq!(s.redundancy(&loss(f32::INFINITY)), 6);
    assert_eq!(InputSender::new(0).redundancy(&loss(0.0)), 1);
    assert_eq!(
        InputSender::new(200).redundancy(&loss(0.0)),
        MAX_SENT_FRAMES
    );
}

#[test]
fn history_ack_never_moves_back() {
    let mut h = InputHistory::new(16);
    assert_eq!(h.acked_through(), None);
    h.ack_through(10);
    h.ack_through(4);
    assert_eq!(h.acked_through(), Some(10));
    h.ack_through(11);
    assert_eq!(h.acked_through(), Some(11));
}

#[test]
fn upstream_bytes_per_second() {
    let schema = typical_schema();
    for ratio in [0.0f32, 0.05, 0.3] {
        let stats = loss(ratio);
        let sender = InputSender::new(6);
        let mut h = InputHistory::new(128);
        let mut bytes = 0usize;
        let ticks = 600u64;
        for t in 1..=ticks {
            h.push(play_frame(t, &schema)).unwrap();
            // The ack runs one 80 ms round trip (5 ticks) behind.
            if t > 5 {
                h.ack_through(t - 5);
            }
            let mut out = Vec::new();
            sender.encode(&h, &stats, &schema, &mut out).unwrap();
            bytes += out.len() + PACKET_OVERHEAD + 3;
        }
        let kb_per_s = bytes as f64 / (ticks as f64 / HZ) / 1000.0;
        println!(
            "{:.0}% loss: redundancy {}, {kb_per_s:.2} KB/s upstream at 60 Hz",
            ratio * 100.0,
            sender.redundancy(&stats)
        );
        if ratio <= 0.05 {
            assert!(kb_per_s <= 8.0, "{kb_per_s:.2} KB/s");
        }
    }
}

#[test]
fn worst_case_message_fits_the_mtu_floor() {
    let buttons: Vec<String> = (0..64).map(|i| format!("b{i}")).collect();
    let names: Vec<&str> = buttons.iter().map(String::as_str).collect();
    let axis_names: Vec<String> = (0..16).map(|i| format!("a{i}")).collect();
    let axes: Vec<(&str, u8)> = axis_names.iter().map(|n| (n.as_str(), 16)).collect();
    let schema = InputSchema::new(&names, &axes).unwrap();
    let first = MAX_WIRE_TICK - 1 - (MAX_SENT_FRAMES as u64 - 1);
    let mut h = InputHistory::new(64);
    for i in 0..MAX_SENT_FRAMES as u64 {
        let mut f = InputFrame::new(first + i, 16);
        // Every field at its widest, and different from the frame before.
        f.buttons = if i % 2 == 0 {
            u64::MAX
        } else {
            0x5555_5555_5555_5555
        };
        f.axes = (0..16)
            .map(|a| if (a + i) % 2 == 0 { -0.999 } else { 0.777 })
            .collect();
        f.edges = (0..3)
            .map(|e| ActionEdge {
                button: 63 - e,
                pressed: true,
                sub_tick: SubTick(255),
            })
            .collect();
        f.view.yaw = 3.0;
        f.view.pitch = 1.5;
        f.aim_assist = AimAssistDelta {
            yaw: 0.04,
            pitch: -0.04,
            // The widest net id (INPUT_FRAME_VERSION 3), and not the frame before's, so it is
            // sent whole.
            target: Some(u32::MAX - (i % 2) as u32),
        };
        f.flags = InputFrameFlags(0xf & !InputFrameFlags::SYNTHESIZED);
        // The largest view lag the wire carries, and a frame full of the largest claims.
        let tick = f.tick;
        h.push_with_view(f, Some(MAX_VIEW_LAG)).unwrap();
        let mut claims = FrameClaims::default();
        for _ in 0..MAX_CLAIMS_PER_FRAME {
            claims.push(ShotClaim {
                slot: 7,
                shot: 255,
                target: Some(euc_replication::NetEntity::from_bits(u32::MAX)),
                zone: 7,
                origin_cm: [-MAX_ORIGIN_CM; 3],
            });
        }
        assert!(h.set_claims(tick, claims));
    }
    let mut out = Vec::new();
    let sent = InputSender::new(12)
        .encode_since(&h, &TransportStats::default(), &schema, None, &mut out)
        .unwrap();
    assert_eq!(sent.frames, MAX_SENT_FRAMES);
    let limit = 1000 - PACKET_OVERHEAD - 8;
    assert_eq!(limit, euc_netcode::MAX_INPUT_SEND_BYTES);
    println!(
        "12 frames of the largest schema: {} bytes (limit {limit}), {} claims given up",
        out.len(),
        sent.claims_dropped
    );
    assert!(out.len() <= limit);
    // Every frame carries its claims since NETC-55, so the widest case gives up the oldest
    // frames' claims to fit, counted; the newest frames keep theirs.
    assert!(sent.claims_dropped > 0);
    let decoded = decode_input_message_with_views(&out, &schema).unwrap();
    assert_eq!(decoded.len(), 12);
    let newest = decoded.iter().max_by_key(|(f, _)| f.tick).unwrap();
    assert_eq!(newest.1.claims.as_slice().len(), MAX_CLAIMS_PER_FRAME);
}

#[test]
fn layout_carries_the_schemas() {
    let schema = typical_schema();
    let layout = netcode_channels(ChannelLayout::builder(), &schema)
        .build()
        .unwrap();
    let ch = NetcodeChannels::from_layout(&layout, &schema).unwrap();
    assert_eq!(layout.id(INPUT_CHANNEL), Some(ch.input));
    let names: Vec<&str> = layout.schemas().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "euc.input",
            INPUT_MESSAGE_SCHEMA_NAME,
            TIMING_REPORT_SCHEMA_NAME
        ]
    );
    // Another input schema moves the layout hash.
    let other = InputSchema::new(&["fire"], &[]).unwrap();
    let other_layout = netcode_channels(ChannelLayout::builder(), &other)
        .build()
        .unwrap();
    assert_ne!(layout.layout_hash(), other_layout.layout_hash());
    // from_layout refuses every half-registered or different layout.
    let refuse = |layout: ChannelLayout, why: &str| {
        assert_eq!(
            NetcodeChannels::from_layout(&layout, &schema).unwrap_err(),
            NetcodeError::Layout(match why {
                "no input channel" => "no input channel",
                "not Unreliable" => "the input channel is not Unreliable",
                "max" => "the input channel has another max_message_bytes",
                "no euc.input" => "no euc.input schema",
                "other euc.input" => "euc.input is another input schema",
                "no message" => "no euc.netcode.input schema",
                "message version" => "euc.netcode.input is another version",
                "no timing" => "no euc.netcode.timing schema",
                "timing version" => "euc.netcode.timing is another version",
                _ => unreachable!(),
            })
        );
    };
    let full = |b: euc_transport::ChannelLayoutBuilder| {
        b.schema("euc.input", schema.hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)
    };
    refuse(
        full(ChannelLayout::builder().channel("other", Channel::Unreliable, 0))
            .build()
            .unwrap(),
        "no input channel",
    );
    refuse(
        full(ChannelLayout::builder().channel(INPUT_CHANNEL, Channel::Sequenced, 4))
            .build()
            .unwrap(),
        "not Unreliable",
    );
    refuse(
        full(ChannelLayout::builder().desc(ChannelDesc {
            name: INPUT_CHANNEL.to_string(),
            kind: Channel::Unreliable,
            priority: 4,
            weight: 1,
            max_message_bytes: MAX_MESSAGE_BYTES - 1,
        }))
        .build()
        .unwrap(),
        "max",
    );
    let channel = || ChannelLayout::builder().channel(INPUT_CHANNEL, Channel::Unreliable, 9);
    refuse(
        channel()
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)
            .build()
            .unwrap(),
        "no euc.input",
    );
    refuse(
        channel()
            .schema("euc.input", other.hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)
            .build()
            .unwrap(),
        "other euc.input",
    );
    refuse(
        channel()
            .schema("euc.input", schema.hash())
            .schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)
            .build()
            .unwrap(),
        "no message",
    );
    refuse(
        channel()
            .schema("euc.input", schema.hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, 1)
            .schema(TIMING_REPORT_SCHEMA_NAME, TIMING_REPORT_SCHEMA_VERSION)
            .build()
            .unwrap(),
        "message version",
    );
    refuse(
        channel()
            .schema("euc.input", schema.hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .build()
            .unwrap(),
        "no timing",
    );
    refuse(
        channel()
            .schema("euc.input", schema.hash())
            .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
            .schema(TIMING_REPORT_SCHEMA_NAME, 4)
            .build()
            .unwrap(),
        "timing version",
    );
    // Builds from before NETC-32's hit confirms (1) and NETC-54's dropped ticks (2).
    for old in [1, 2] {
        refuse(
            channel()
                .schema("euc.input", schema.hash())
                .schema(INPUT_MESSAGE_SCHEMA_NAME, INPUT_MESSAGE_SCHEMA_VERSION)
                .schema(TIMING_REPORT_SCHEMA_NAME, old)
                .build()
                .unwrap(),
            "timing version",
        );
    }
    // A game's own priority is accepted.
    assert!(NetcodeChannels::from_layout(&full(channel()).build().unwrap(), &schema).is_ok());
}

// ---------- the codec ----------

#[test]
fn codec_round_trips_and_refuses() {
    let schema = typical_schema();
    let frames: Vec<InputFrame> = (40..46).map(|t| play_frame(t, &schema)).collect();
    let bytes = message(&frames, &schema);
    assert_eq!(decode_input_message(&bytes, &schema).unwrap(), frames);
    println!("a typical 6-frame message: {} bytes", bytes.len());
    assert!(bytes.len() <= 64, "{} bytes", bytes.len());
    // Every refusal.
    let malformed = |b: &[u8]| {
        matches!(
            decode_input_message(b, &schema),
            Err(NetcodeError::MalformedInput(_))
        )
    };
    assert!(malformed(&[]), "empty");
    assert!(malformed(&[0]), "no frames");
    assert!(malformed(&bytes[..bytes.len() - 1]), "truncated");
    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(
        decode_input_message(&extra, &schema),
        Err(NetcodeError::MalformedInput("bytes after the frames"))
    );
    // A set padding bit: find a message with padding and set its last bit.
    let mut padded = None;
    for n in 1..=6 {
        let b = message(&frames[..n], &schema);
        let mut set = b.clone();
        *set.last_mut().unwrap() |= 0x80;
        if set != b && decode_input_message(&set, &schema).is_err() {
            padded = Some(set);
            break;
        }
    }
    let set = padded.expect("a message with padding");
    assert!(malformed(&set));
    // Another schema refuses or decodes without panicking.
    let other = InputSchema::new(&["fire"], &[("x", 4)]).unwrap();
    let _ = decode_input_message(&bytes, &other);
    // Seeded random buffers, and every 1- and 2-byte input, never panic.
    let mut rng = Rng::stream(1, StreamId(4));
    for _ in 0..10_000 {
        let len = rng.range_u32(0..96) as usize;
        let buf: Vec<u8> = (0..len).map(|_| rng.next_u32() as u8).collect();
        let _ = decode_input_message(&buf, &schema);
    }
    for a in 0..=255u8 {
        let _ = decode_input_message(&[a], &schema);
        for b in 0..=255u8 {
            let _ = decode_input_message(&[a, b], &schema);
        }
    }
}

#[test]
fn same_arrivals_same_outputs() {
    let run = || {
        let mut m = TickModel::new(3, 2);
        let mut rng = Rng::stream(8, StreamId(3));
        let mut reports = Vec::new();
        while m.step < 400 {
            m.tick(rng.chance(0.2));
            reports.push(m.server.timing_report(m.step - 1));
        }
        (m.taken, reports, *m.server.stats())
    };
    let (a, b) = (run(), run());
    assert_eq!(a.0, b.0);
    assert_eq!(a.1, b.1);
    assert_eq!(a.2, b.2);
}

#[test]
fn an_older_frame_fills_a_hole_behind_a_held_one() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    b.take(10).unwrap();
    // Ticks 11 and 13 are held, 12 is missing.
    b.receive(&message(&[play_frame(11, &schema)], &schema), 10.2, 11);
    b.receive(&message(&[play_frame(13, &schema)], &schema), 10.4, 11);
    // [14, 13 (held), 12 (missing)], newest first on the wire: 12 is filled.
    let frames: Vec<InputFrame> = (12..=14).map(|t| play_frame(t, &schema)).collect();
    assert_eq!(
        b.receive(&message(&frames, &schema), 10.6, 11),
        ReceiveOutcome::Accepted { kept: 2 }
    );
    for tick in 11..=14 {
        assert!(
            matches!(b.take(tick).unwrap(), TakenInput::Real(_)),
            "tick {tick}"
        );
    }
}

#[test]
fn older_copies_are_not_decoded() {
    let schema = typical_schema();
    let frames: Vec<InputFrame> = (20..26).map(|t| play_frame(t, &schema)).collect();
    // A trailing byte the decoder refuses only when it reads the whole message.
    let mut junk = message(&frames, &schema);
    junk.push(0xff);
    // A buffer that holds 20 to 24 needs only 25: it stops there and never sees the junk.
    let mut b = buffer(&schema);
    b.receive(&message(&[play_frame(19, &schema)], &schema), 18.5, 19);
    b.take(19).unwrap();
    b.receive(&message(&frames[..5], &schema), 19.5, 20);
    assert_eq!(
        b.receive(&junk, 19.6, 20),
        ReceiveOutcome::Accepted { kept: 1 }
    );
    assert_eq!(
        b.stats().duplicates,
        0,
        "only tick 25 was looked at, none of the held copies"
    );
    // With tick 20 missing and the message only reaching 21, every frame is still useful: it
    // reads to the end, refuses the junk, and keeps nothing.
    let later: Vec<InputFrame> = (21..27).map(|t| play_frame(t, &schema)).collect();
    let mut junk = message(&later, &schema);
    junk.push(0xff);
    let mut b = buffer(&schema);
    b.receive(&message(&[play_frame(19, &schema)], &schema), 18.5, 19);
    b.take(19).unwrap();
    assert_eq!(b.receive(&junk, 19.6, 20), ReceiveOutcome::Malformed);
    assert!(matches!(b.take(20).unwrap(), TakenInput::Synthesized(_)));
    assert!(matches!(b.take(21).unwrap(), TakenInput::Synthesized(_)));
    // A synthesised tick not yet counted late keeps decoding going down to it.
    let mut b = buffer(&schema);
    b.receive(&message(&[play_frame(19, &schema)], &schema), 18.5, 19);
    b.take(19).unwrap();
    assert!(matches!(b.take(20).unwrap(), TakenInput::Synthesized(_)));
    b.receive(&message(&frames[1..5], &schema), 20.5, 21);
    b.receive(&message(&frames, &schema), 20.6, 21);
    assert_eq!(
        b.stats().late,
        1,
        "tick 20 reached through the held 21 to 24"
    );
}

#[test]
fn a_claim_sent_three_times_is_taken_once() {
    let schema = typical_schema();
    let mut h = InputHistory::new(64);
    let mut b = buffer(&schema);
    let claim = ShotClaim {
        slot: 1,
        shot: 9,
        target: euc_replication::NetEntity::new(40, 2),
        zone: 1,
        origin_cm: [10, 160, -5],
    };
    let sender = InputSender::new(3);
    let mut taken = Vec::new();
    for tick in 10..16u64 {
        h.push(play_frame(tick, &schema)).unwrap();
        if tick == 10 {
            let mut c = FrameClaims::default();
            c.push(claim);
            h.set_claims(tick, c);
        }
        let mut out = Vec::new();
        sender
            .encode(&h, &TransportStats::default(), &schema, &mut out)
            .unwrap();
        // The messages for ticks 10 to 12 all carry tick 10's claim.
        let carried = decode_input_message_with_views(&out, &schema)
            .unwrap()
            .iter()
            .filter(|(f, e)| f.tick == 10 && e.claims.as_slice() == [claim])
            .count();
        assert_eq!(carried, usize::from(tick <= 12), "message for tick {tick}");
        // The first message is lost; the claim comes in the next two, a duplicate the second
        // time.
        if tick != 10 {
            b.receive(&out, tick as f64 - 1.0, tick - 1);
        }
        if tick >= 12 {
            b.take(tick - 2).unwrap();
            taken.extend(b.taken_claims().as_slice().iter().copied());
        }
    }
    assert_eq!(taken, vec![claim], "one claim, once");
}

#[test]
fn a_claim_arriving_late_joins_its_stored_frame() {
    let schema = typical_schema();
    let mut h = InputHistory::new(64);
    let mut b = buffer(&schema);
    let claim = ShotClaim {
        slot: 0,
        shot: 3,
        target: None,
        zone: 0,
        origin_cm: [0, 150, 0],
    };
    let sender = InputSender::new(6);
    let mut messages = Vec::new();
    for tick in 10..15u64 {
        h.push(play_frame(tick, &schema)).unwrap();
        if tick == 10 {
            let mut c = FrameClaims::default();
            c.push(claim);
            h.set_claims(tick, c);
        }
        let mut out = Vec::new();
        sender
            .encode(&h, &TransportStats::default(), &schema, &mut out)
            .unwrap();
        messages.push(out);
    }
    // Tick 14's message holds frame 10, and since NETC-55 its claim too, and arrives first;
    // tick 11's, with the claim again, arrives after: the claim is taken once.
    b.receive(&messages[4], 9.0, 9);
    b.receive(&messages[1], 9.0, 9);
    b.take(10).unwrap();
    assert_eq!(b.taken_claims().as_slice(), [claim]);
}

/// NETC-25: a frame whose own message was lost and that redundancy delivered in the next one is
/// counted `recovered`, and each take reports its frame's arrival margin (none when
/// synthesised).
#[test]
fn a_frame_redundancy_delivered_is_counted_and_its_margin_reported() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    let frames: Vec<InputFrame> = (10..14).map(|t| play_frame(t, &schema)).collect();
    // Tick 10 arrives on its own 1.5 ticks early; 11's message is lost; 12's carries 11 and 12.
    b.receive(&message(&frames[..1], &schema), 8.5, 9);
    b.receive(&message(&frames[..3], &schema), 10.25, 10);
    assert_eq!(b.stats().recovered, 1, "{:?}", b.stats());
    b.take(10).unwrap();
    assert_eq!(b.taken_margin(), Some(1.5));
    b.take(11).unwrap();
    assert_eq!(b.taken_margin(), Some(0.75));
    b.take(12).unwrap();
    assert_eq!(b.taken_margin(), Some(1.75));
    // 13 never arrives: synthesised, no margin.
    b.take(13).unwrap();
    assert_eq!(b.taken_margin(), None);
    assert_eq!(b.stats().synthesized, 1);
    assert!(b.jitter_ticks() >= 0.0 && b.late_bump_ticks() == 0.0);
}

/// NETC-25's scripted loss: a client sends one message a tick, its newest frame `tick` with one
/// claim (shot = the tick's low byte), redundancy 6, from tick 95; the message for `tick`
/// arrives at server time `tick - margin` unless `lost(tick)`. The server takes ticks 90 to 119
/// and receives what has arrived before each take (ticks 90 to 94 run synthesised). Returns each take (tick, real, first place, claim shots) with
/// the buffer and its arrival trace.
#[allow(clippy::type_complexity)]
fn scripted_loss(
    margin: f64,
    lost: impl Fn(u64) -> bool,
) -> (
    Vec<(u64, bool, Option<u8>, Vec<u8>)>,
    ServerInputBuffer,
    Vec<euc_netcode::InputTraceEvent>,
) {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    b.set_trace(true);
    let mut h = InputHistory::new(64);
    let sender = InputSender::new(6);
    let mut in_flight: Vec<(f64, Vec<u8>)> = Vec::new();
    for tick in 95..120 {
        h.push(play_frame(tick, &schema)).unwrap();
        let mut c = FrameClaims::default();
        c.push(ShotClaim {
            slot: 0,
            shot: tick as u8,
            ..ShotClaim::default()
        });
        assert!(h.set_claims(tick, c));
        let mut bytes = Vec::new();
        sender
            .encode(&h, &TransportStats::default(), &schema, &mut bytes)
            .unwrap();
        if !lost(tick) {
            in_flight.push((tick as f64 - margin, bytes));
        }
    }
    in_flight.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut takes = Vec::new();
    let mut trace = Vec::new();
    let mut next = 0;
    // Takes from 90, so the first messages arrive one a tick (under the per-tick cap); ticks 90
    // to 94 have no frame and run synthesised. Takes from 100 are returned.
    for t in 90..120u64 {
        while next < in_flight.len() && in_flight[next].0 <= t as f64 {
            b.receive(&in_flight[next].1, in_flight[next].0, t);
            next += 1;
        }
        let taken = b.take(t).unwrap();
        if t < 100 {
            continue;
        }
        takes.push((
            t,
            matches!(taken, TakenInput::Real(_)),
            b.taken_first_index(),
            b.taken_claims().as_slice().iter().map(|c| c.shot).collect(),
        ));
    }
    // What arrives after the last take still counts as late.
    while next < in_flight.len() {
        b.receive(&in_flight[next].1, in_flight[next].0, 120);
        next += 1;
    }
    b.drain_trace(&mut trace);
    (takes, b, trace)
}

fn late_events(trace: &[euc_netcode::InputTraceEvent]) -> Vec<(u64, u8, bool)> {
    trace
        .iter()
        .filter_map(|e| match *e {
            euc_netcode::InputTraceEvent::Late {
                tick,
                index,
                claims,
                ..
            } => Some((tick, index, claims)),
            _ => None,
        })
        .collect()
}

#[test]
fn with_no_loss_every_frame_is_real_newest_and_claimed() {
    let (takes, b, trace) = scripted_loss(0.5, |_| false);
    for (t, real, place, shots) in &takes {
        assert!(*real, "tick {t}");
        assert_eq!(*place, Some(0), "tick {t}");
        assert_eq!(shots, &[*t as u8], "tick {t}");
    }
    assert_eq!(
        (b.stats().recovered, b.stats().late, b.stats().synthesized),
        (0, 0, 5)
    );
    assert!(late_events(&trace).is_empty());
}

#[test]
fn one_lost_message_inside_a_one_interval_margin_is_recovered_in_time() {
    // The margin covers one send interval: message 106 brings 105 at 104.5, in time.
    let (takes, b, trace) = scripted_loss(1.5, |t| t == 105);
    let t105 = &takes[5];
    assert_eq!((t105.0, t105.1, t105.2), (105, true, Some(1)));
    assert_eq!(t105.3, vec![105u8], "the claim survives the recovered copy");
    assert_eq!((b.stats().recovered, b.stats().late), (1, 0));
    assert!(late_events(&trace).is_empty());
}

#[test]
fn one_lost_message_under_a_one_interval_margin_is_late_with_its_claim() {
    // Margin 0.5: message 106 brings 105 at 105.5, after its take. Tick 105 runs synthesised,
    // with no claim; its frame is counted late, carrying the claim (place 1).
    let (takes, b, trace) = scripted_loss(0.5, |t| t == 105);
    let t105 = &takes[5];
    assert_eq!((t105.1, t105.2, t105.3.len()), (false, None, 0));
    assert_eq!((b.stats().synthesized, b.stats().late), (5 + 1, 1));
    assert_eq!(late_events(&trace), vec![(105, 1, true)]);
}

#[test]
fn a_double_burst_is_late_by_two_intervals() {
    let (takes, b, trace) = scripted_loss(1.5, |t| t == 105 || t == 106);
    // 106 comes in 107's message at 105.5: in time, place 1. 105 comes at place 2, late.
    assert_eq!((takes[5].1, takes[6].1, takes[6].2), (false, true, Some(1)));
    assert_eq!(late_events(&trace), vec![(105, 2, true)]);
    assert_eq!((b.stats().recovered, b.stats().late), (1, 1));
}

/// NETC-55 (the NETC-43 addendum's G3 seed 1, client 2, shot 5): a burst of three lost
/// messages after a firing tick under a margin of 3.5. 105 first arrives in 108's message at
/// place 3, before its take, so its tick runs on the real frame, and since every carried frame
/// keeps its claims the claim comes with it. Before NETC-55 claims rode only on a message's
/// newest three frames, and the tick ran real with no claim (NETC-25 C5).
#[test]
fn a_frame_recovered_after_three_lost_messages_runs_real_with_its_claim() {
    let (takes, b, trace) = scripted_loss(3.5, |t| (105..=107).contains(&t));
    let t105 = &takes[5];
    assert_eq!((t105.1, t105.2), (true, Some(3)));
    assert_eq!(t105.3, vec![105u8], "the claim rides with its frame");
    // 106 and 107 came at places 2 and 1, with their claims.
    assert_eq!((takes[6].2, takes[6].3.clone()), (Some(2), vec![106u8]));
    assert_eq!((takes[7].2, takes[7].3.clone()), (Some(1), vec![107u8]));
    assert_eq!((b.stats().recovered, b.stats().late), (3, 0));
    // The trace shows the gap: no message with newest 105 to 107.
    let newest: Vec<u64> = trace
        .iter()
        .filter_map(|e| match *e {
            euc_netcode::InputTraceEvent::Message { newest, .. } => Some(newest),
            _ => None,
        })
        .collect();
    assert!(newest.contains(&104) && newest.contains(&108));
    assert!(!(105..=107).any(|t| newest.contains(&t)));
    // Each claim was taken once: the copies in later messages are the buffer's repeats.
    let shots: Vec<u8> = takes.iter().flat_map(|t| t.3.clone()).collect();
    let mut unique = shots.clone();
    unique.dedup();
    assert_eq!(shots, unique);
}

/// NETC-55: the deepest loss redundancy recovers, `redundancy() - 1` (5 at the sender's 6)
/// messages after a firing tick under a margin of 5.5: 105 arrives in 110's message at place
/// 5, the oldest frame it carries, before its take, with its claim.
#[test]
fn a_frame_recovered_at_the_last_place_its_message_holds_keeps_its_claim() {
    let (takes, b, _) = scripted_loss(5.5, |t| (105..=109).contains(&t));
    let t105 = &takes[5];
    assert_eq!((t105.0, t105.1, t105.2), (105, true, Some(5)));
    assert_eq!(t105.3, vec![105u8]);
    for (k, take) in takes[5..10].iter().enumerate() {
        assert_eq!(take.3, vec![105 + k as u8], "tick {}", take.0);
    }
    assert_eq!((b.stats().recovered, b.stats().late), (5, 0));
}

/// A message of `frames`, each frame's claims the shot bytes `claims` gives for its tick.
fn message_with_claims(
    frames: &[InputFrame],
    claims: impl Fn(u64) -> Vec<u8>,
    schema: &InputSchema,
) -> Vec<u8> {
    let mut history = InputHistory::new(64);
    for f in frames {
        history.push(f.clone()).unwrap();
    }
    for f in frames {
        let mut c = FrameClaims::default();
        for shot in claims(f.tick) {
            c.push(ShotClaim {
                slot: 0,
                shot,
                target: None,
                zone: 0,
                origin_cm: [0, 0, 150],
            });
        }
        history.set_claims(f.tick, c);
    }
    let mut out = Vec::new();
    InputSender::new(frames.len() as u8)
        .encode(&history, &TransportStats::default(), schema, &mut out)
        .unwrap();
    out
}

/// NETC-25 PR 2 (the #509 review's Q5): the buffer hands over a late frame's claims only for a
/// tick that ran synthesised, once for the transport's identical copies, and flags a copy with
/// different claims `repeat`.
#[test]
fn late_claims_are_handed_over_for_synthesised_ticks_only() {
    let schema = typical_schema();
    let mut b = buffer(&schema);
    let frames: Vec<InputFrame> = (10..=12).map(|t| play_frame(t, &schema)).collect();
    // Tick 10 runs real, 11 synthesised.
    b.receive(&message(&frames[..1], &schema), 9.5, 10);
    assert!(matches!(b.take(10).unwrap(), TakenInput::Real(_)));
    assert!(matches!(b.take(11).unwrap(), TakenInput::Synthesized(_)));
    // A message carrying 10, 11 and 12, each with a claim, arrives after 11's take.
    let msg = message_with_claims(&frames, |t| vec![t as u8], &schema);
    b.receive(&msg, 11.5, 12);
    let mut out = Vec::new();
    b.drain_late_claims(&mut out);
    let got: Vec<(u64, bool)> = out.iter().map(|l| (l.tick, l.repeat)).collect();
    assert_eq!(got, vec![(11, false)], "only the synthesised tick's claims");
    assert_eq!(out[0].claims.as_slice()[0].shot, 11);
    // A late copy of the real tick 10 alone, with a claim: never handed over (10 ran real).
    let ten = message_with_claims(&frames[..1], |t| vec![t as u8], &schema);
    b.receive(&ten, 11.55, 12);
    out.clear();
    b.drain_late_claims(&mut out);
    assert!(
        out.is_empty(),
        "a real tick's claims were handed over: {out:?}"
    );
    // The same message again (the transport's redundancy): nothing more.
    b.receive(&msg, 11.6, 12);
    out.clear();
    b.drain_late_claims(&mut out);
    assert!(out.is_empty(), "{out:?}");
    // A copy of 10 and 11 with different claims for 11, on the next tick:
    // handed over, flagged `repeat`.
    assert!(matches!(b.take(12).unwrap(), TakenInput::Real(_)));
    let other = message_with_claims(&frames[..2], |t| vec![t as u8, 99], &schema);
    b.receive(&other, 12.5, 13);
    out.clear();
    b.drain_late_claims(&mut out);
    let got: Vec<(u64, bool)> = out.iter().map(|l| (l.tick, l.repeat)).collect();
    assert_eq!(got, vec![(11, true)]);
}

/// NETC-33: one-tick taps at 1% loss, counted as the game sees them (a button going down in
/// the frames the server hands out), with and without the tap counts. Without them, a tap whose
/// tick ran on a synthesised frame is lost; with them, it is applied when real input returns.
fn taps_seen(lead: u64, delay: u64, bursty: bool, counted: bool, ticks: u64) -> (u64, u64) {
    const EVERY: u64 = 11;
    let mut m = TickModel::new(lead, delay);
    m.tap_every = Some(EVERY);
    if counted {
        m.schema = m.schema.clone().with_taps(&["melee"]).unwrap();
        m.server = buffer(&m.schema);
        m.history.set_tap_buttons(m.schema.tap_mask());
    }
    let mut rng = Rng::stream(33, StreamId(u64::from(bursty)));
    // Bursty: Gilbert-Elliott, 1% overall, bursts of 4 on average.
    let mut bad = false;
    for _ in 0..ticks {
        let lost = if bursty {
            bad = if bad {
                rng.f64() < 0.75
            } else {
                rng.f64() < 0.01 / 4.0 / 0.99
            };
            bad
        } else {
            rng.f64() < 0.01
        };
        m.tick(lost);
    }
    let (mut made, mut seen, mut down) = (0u64, 0u64, false);
    for (i, taken) in m.taken.iter().enumerate() {
        let tick = 100 + i as u64;
        if tick >= 200 && tick.is_multiple_of(EVERY) {
            made += 1;
        }
        let now = taken.frame().button(TAP);
        if tick >= 200 && now && !down {
            seen += 1;
        }
        down = now;
    }
    (made, seen)
}

#[test]
fn tap_counts_recover_taps_lost_to_bursty_loss() {
    let (made, seen) = taps_seen(3, 1, true, false, 40_000);
    assert!(
        seen < made,
        "bursty loss lost no taps without counts: the test proves nothing"
    );
    let (made, seen) = taps_seen(3, 1, true, true, 40_000);
    assert_eq!(seen, made, "with tap counts every tap is seen");
}

/// NETC-33's data: prints, per (lead, delay) and loss pattern, the taps made and lost with and
/// without tap counts over 200,000 ticks.
#[test]
#[ignore = "NETC-33 measurement"]
fn one_tick_taps_at_one_percent_loss() {
    for (lead, delay) in [(2, 1), (3, 1), (4, 2), (6, 4)] {
        for bursty in [false, true] {
            for counted in [false, true] {
                let (made, seen) = taps_seen(lead, delay, bursty, counted, 200_000);
                println!(
                    "NETC-33 lead {lead} delay {delay} {} {}: {} of {made} taps lost",
                    if bursty { "bursty" } else { "iid" },
                    if counted { "with counts" } else { "without" },
                    made.saturating_sub(seen)
                );
            }
        }
    }
}

#[test]
fn tap_counts_change_nothing_for_a_schema_without_taps() {
    let plain = typical_schema();
    let tapped = plain.clone().with_taps(&["melee", "jump"]).unwrap();
    assert_eq!(plain.tap_mask(), 0);
    assert_ne!(
        plain.hash(),
        tapped.hash(),
        "both ends must agree on the taps"
    );
    assert!(plain.clone().with_taps(&["nope"]).is_err());
    // Without taps a frame's bytes are as before: counts set by hand are not written.
    let mut f = play_frame(500, &plain);
    let before = raw_message(&f, &plain);
    f.tap_counts = 0xf;
    assert_eq!(raw_message(&f, &plain), before);
}

#[test]
fn tap_counts_survive_the_wire_and_wrap() {
    let schema = typical_schema().with_taps(&["melee", "jump"]).unwrap();
    let mut history = InputHistory::new(64);
    history.set_tap_buttons(schema.tap_mask());
    let mut presses = 0u64;
    for tick in 100..140u64 {
        let mut f = play_frame(tick, &schema);
        let down = tick.is_multiple_of(2);
        f.set_button(TAP, down);
        presses += u64::from(down);
        history.push(f).unwrap();
    }
    let newest = history.get(139).unwrap().clone();
    assert_eq!(
        newest.tap_count(TAP, schema.tap_mask()),
        Some((presses % 16) as u8)
    );
    assert!(newest.tap_count(2, schema.tap_mask()).is_some());
    assert_eq!(newest.tap_count(0, schema.tap_mask()), None);
    let bytes = message(
        &[history.get(138).unwrap().clone(), newest.clone()],
        &schema,
    );
    let frames = decode_input_message(&bytes, &schema).unwrap();
    assert_eq!(frames.last().unwrap().tap_counts, newest.tap_counts);
}

#[test]
fn forged_tap_counts_are_held_to_the_run() {
    let schema = typical_schema().with_taps(&["melee"]).unwrap();
    let mut b = buffer(&schema);
    let mut f = play_frame(100, &schema);
    f.tap_counts = 0;
    b.receive(&raw_message(&f, &schema), 100.0, 99);
    assert!(matches!(b.take(100).unwrap(), TakenInput::Real(_)));
    // Two ticks synthesised, then a frame claiming 9 presses: at most one is applied.
    for t in 101..103 {
        assert!(matches!(b.take(t).unwrap(), TakenInput::Synthesized(_)));
    }
    let mut f = play_frame(103, &schema);
    f.set_button(TAP, false);
    f.tap_counts = 9;
    b.receive(&raw_message(&f, &schema), 103.0, 102);
    let taken = b.take(103).unwrap();
    assert!(taken.frame().button(TAP), "the recovered press is applied");
    assert_eq!(b.stats().recovered_taps, 1);
    assert_eq!(b.stats().tap_overflow, 8);
}
