//! The pure-Rust half of the SDL gamepad backend (PLAT-10): no SDL types and no FFI, so every
//! part of it is tested with plain values and fake clocks.
//!
//! - [`SdlPadEvent`]: what `pad_sdl` reads from SDL, as plain Rust values.
//! - [`PadMapper`]: translates them into [`RawInputKind`]s on the [`crate::now_ns`] timeline,
//!   pairs each gyro sample with its accelerometer sample, and maps sensor times through a
//!   [`MotionClock`] per pad.
//! - [`pad_kind`]: the handheld and virtual-pad table.
//! - [`haptics_call`]: what a [`HapticsCommand`] asks of SDL.
//! - [`PadMsg`], [`PadSink`] and [`PadLink`]: the pad thread's ring, its backlog and the main
//!   thread's end of both, plus the haptics command ring the other way.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

use crate::input::{
    make_room_in, DeviceDesc, DeviceId, Edges, HapticsCommand, PadAxis, PadButton, QueuedEvent,
    RawInputEvent, RawInputKind, Room,
};
use crate::raw_mouse::{event_ring, EventConsumer, EventProducer, BACKLOG_LIMIT};

/// Haptics commands held between [`crate::RawInput::send_haptics`] and the pad thread. A full
/// ring refuses the next command.
pub(crate) const HAPTICS_RING: usize = 64;

/// One nanosecond-timeline second.
const SECOND_NS: u64 = 1_000_000_000;
/// A sample whose delivery offset exceeds the estimate by this much restarts it.
const RESTART_NS: i128 = 100_000_000;

// ---- What the backend reads ----

/// Which motion sensor a sample came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sensor {
    Gyro,
    Accel,
    Other,
}

/// One SDL gamepad event, as plain values. `t` is SDL's event time (`SDL_GetTicksNS`), `pad` the
/// SDL instance id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SdlPadEvent {
    Added {
        pad: u32,
    },
    Removed {
        pad: u32,
    },
    Button {
        pad: u32,
        t: u64,
        /// An `SDL_GamepadButton` value.
        button: i32,
        down: bool,
    },
    Axis {
        pad: u32,
        t: u64,
        /// An `SDL_GamepadAxis` value.
        axis: i32,
        value: i16,
    },
    Sensor {
        pad: u32,
        t: u64,
        sensor: Sensor,
        data: [f32; 3],
        /// The device's own sample time in nanoseconds, 0 when the pad has none.
        sensor_t: u64,
    },
}

/// `SDL_GamepadButton` values in order, from `SDL_gamepad.h` (`pad_sdl` asserts them).
pub(crate) const SDL_BUTTONS: [PadButton; 15] = [
    PadButton::South,
    PadButton::East,
    PadButton::West,
    PadButton::North,
    PadButton::Select,
    PadButton::Guide,
    PadButton::Start,
    PadButton::LeftStick,
    PadButton::RightStick,
    PadButton::LeftShoulder,
    PadButton::RightShoulder,
    PadButton::DPadUp,
    PadButton::DPadDown,
    PadButton::DPadLeft,
    PadButton::DPadRight,
];

/// `SDL_GamepadAxis` values in order, from `SDL_gamepad.h` (`pad_sdl` asserts them).
pub(crate) const SDL_AXES: [PadAxis; 6] = [
    PadAxis::LeftX,
    PadAxis::LeftY,
    PadAxis::RightX,
    PadAxis::RightY,
    PadAxis::LeftTrigger,
    PadAxis::RightTrigger,
];

fn sdl_button(button: i32) -> Option<PadButton> {
    usize::try_from(button)
        .ok()
        .and_then(|i| SDL_BUTTONS.get(i).copied())
}

fn sdl_axis(axis: i32) -> Option<PadAxis> {
    usize::try_from(axis)
        .ok()
        .and_then(|i| SDL_AXES.get(i).copied())
}

/// SDL's axis value as `PadAxis` wants it: sticks -1 to 1 with up positive (SDL's Y runs down),
/// triggers 0 to 1.
fn axis_value(axis: PadAxis, value: i16) -> f32 {
    let v = (f32::from(value) / 32767.0).clamp(-1.0, 1.0);
    match axis {
        PadAxis::LeftTrigger | PadAxis::RightTrigger => v.max(0.0),
        PadAxis::LeftY | PadAxis::RightY => -v,
        PadAxis::LeftX | PadAxis::RightX => v,
    }
}

// ---- Time ----

/// The pair of clock reads a poll takes back to back: SDL's ticks and [`crate::now_ns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PollClock {
    pub sdl_now: u64,
    pub read_ns: u64,
}

impl PollClock {
    /// An SDL time on the `now_ns` timeline, by its age at the poll. Never after the read.
    pub(crate) fn map(self, sdl_t: u64) -> u64 {
        self.read_ns
            .saturating_sub(self.sdl_now.saturating_sub(sdl_t))
    }
}

/// Maps one pad connection's sensor times onto SDL's clock: the offset is the smallest
/// `timestamp − sensor_timestamp` of the last two seconds, kept as the minima of two one-second
/// buckets, so it follows drift, allocates nothing, and favours the least-delayed sample.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MotionClock {
    previous: Option<i128>,
    current: Option<i128>,
    bucket_start: u64,
    last_sensor: Option<u64>,
    last_t_ns: Option<u64>,
    /// The estimate restarted since [`MotionClock::take_restart`] last looked.
    restarted: bool,
}

impl MotionClock {
    /// The `now_ns` time of a sample with SDL event time `t` and device time `sensor_t` (0 when
    /// the pad has none: the event time is used). Strictly after the previous sample's time,
    /// and otherwise no later than the poll's read.
    pub(crate) fn map(&mut self, t: u64, sensor_t: u64, clock: PollClock) -> u64 {
        let sdl_t = if sensor_t == 0 {
            t
        } else {
            self.sensor_to_sdl(t, sensor_t)
        };
        let mut t_ns = clock.map(sdl_t).min(clock.read_ns);
        if let Some(last) = self.last_t_ns
            && t_ns <= last
        {
            t_ns = last + 1;
        }
        self.last_t_ns = Some(t_ns);
        t_ns
    }

    fn sensor_to_sdl(&mut self, t: u64, sensor_t: u64) -> u64 {
        let offset = i128::from(t) - i128::from(sensor_t);
        let estimate = self.estimate();
        let reset = self.last_sensor.is_some_and(|last| sensor_t <= last)
            || estimate.is_some_and(|e| offset > e + RESTART_NS);
        self.restarted |= reset;
        if reset || self.current.is_none() {
            self.previous = None;
            self.current = Some(offset);
            self.bucket_start = t;
        } else if t.saturating_sub(self.bucket_start) >= SECOND_NS {
            self.previous = self.current;
            self.current = Some(offset);
            self.bucket_start = t;
        } else {
            self.current = self.current.map(|c| c.min(offset));
        }
        self.last_sensor = Some(sensor_t);
        let estimate = self.estimate().unwrap_or(offset);
        u64::try_from((i128::from(sensor_t) + estimate).max(0)).unwrap_or(u64::MAX)
    }

    /// True once after the estimate restarts on a backward or delayed device time.
    pub(crate) fn take_restart(&mut self) -> bool {
        std::mem::take(&mut self.restarted)
    }

    fn estimate(&self) -> Option<i128> {
        match (self.previous, self.current) {
            (Some(p), Some(c)) => Some(p.min(c)),
            (p, c) => p.or(c),
        }
    }
}

// ---- Translation ----

/// Per-pad state the translation keeps between polls.
#[derive(Clone, Copy, Debug, Default)]
struct PadState {
    clock: MotionClock,
    /// The latest accelerometer sample and its device time.
    accel: Option<([f32; 3], u64)>,
}

/// Translates a poll's [`SdlPadEvent`]s into raw input kinds with their times. Holds one entry
/// per open pad; nothing on the event path allocates once a pad is open.
#[derive(Default)]
pub(crate) struct PadMapper {
    pads: BTreeMap<u32, PadState>,
}

impl PadMapper {
    /// A new connection starts a new clock estimate.
    pub(crate) fn open(&mut self, pad: u32) {
        self.pads.insert(pad, PadState::default());
    }

    pub(crate) fn close(&mut self, pad: u32) {
        self.pads.remove(&pad);
    }

    /// Calls `out(pad, t_ns, kind)` for each raw input event in one poll's `events`, in order.
    /// A gyro sample becomes a `PadMotion` carrying the accelerometer sample with the same device
    /// time in this poll, whichever SDL queued first, else the latest earlier one; an
    /// accelerometer sample alone pushes nothing. `Added` and `Removed` are left to the caller.
    pub(crate) fn translate(
        &mut self,
        events: &[SdlPadEvent],
        clock: PollClock,
        out: &mut impl FnMut(u32, u64, RawInputKind),
    ) {
        for (i, event) in events.iter().enumerate() {
            match *event {
                SdlPadEvent::Added { .. } | SdlPadEvent::Removed { .. } => {}
                SdlPadEvent::Button {
                    pad,
                    t,
                    button,
                    down,
                } => {
                    if let Some(button) = sdl_button(button) {
                        out(
                            pad,
                            clock.map(t),
                            RawInputKind::PadButton {
                                button,
                                pressed: down,
                            },
                        );
                    }
                }
                SdlPadEvent::Axis {
                    pad,
                    t,
                    axis,
                    value,
                } => {
                    if let Some(axis) = sdl_axis(axis) {
                        out(
                            pad,
                            clock.map(t),
                            RawInputKind::PadAxis {
                                axis,
                                value: axis_value(axis, value),
                            },
                        );
                    }
                }
                SdlPadEvent::Sensor {
                    pad,
                    t,
                    sensor: Sensor::Gyro,
                    data,
                    sensor_t,
                } => {
                    let Some(state) = self.pads.get_mut(&pad) else {
                        continue;
                    };
                    let accel = paired_accel(events, i, pad, sensor_t, state.accel);
                    let t_ns = state.clock.map(t, sensor_t, clock);
                    if state.clock.take_restart() {
                        // The kept accelerometer sample's device time belongs to the old timeline;
                        // left in place, it would block newer samples until the new times pass it.
                        state.accel = None;
                    }
                    out(
                        pad,
                        t_ns,
                        RawInputKind::PadMotion {
                            gyro: data,
                            accel: accel.unwrap_or([0.0; 3]),
                        },
                    );
                }
                SdlPadEvent::Sensor { .. } => {}
            }
        }
        // Keep each pad's latest accelerometer sample for the next poll's gyro samples.
        for event in events {
            if let SdlPadEvent::Sensor {
                pad,
                sensor: Sensor::Accel,
                data,
                sensor_t,
                ..
            } = *event
                && let Some(state) = self.pads.get_mut(&pad)
                && state.accel.is_none_or(|(_, last)| sensor_t >= last)
            {
                state.accel = Some((data, sensor_t));
            }
        }
    }
}

/// The accelerometer sample for the gyro sample at `events[at]`: the one with equal device time
/// in this poll, else the latest earlier one (in this poll or kept from an earlier one).
fn paired_accel(
    events: &[SdlPadEvent],
    at: usize,
    pad: u32,
    sensor_t: u64,
    kept: Option<([f32; 3], u64)>,
) -> Option<[f32; 3]> {
    let mut best = kept.filter(|(_, t)| *t <= sensor_t);
    for (i, event) in events.iter().enumerate() {
        let SdlPadEvent::Sensor {
            pad: p,
            sensor: Sensor::Accel,
            data,
            sensor_t: t,
            ..
        } = *event
        else {
            continue;
        };
        if p != pad {
            continue;
        }
        if t == sensor_t && sensor_t != 0 {
            return Some(data);
        }
        // Without device times, only samples queued before the gyro count as earlier.
        let earlier = if sensor_t == 0 { i < at } else { t < sensor_t };
        if earlier && best.is_none_or(|(_, b)| t >= b) {
            best = Some((data, t));
        }
    }
    best.map(|(data, _)| data)
}

// ---- Devices ----

/// What the vendor and product table says about a pad.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PadKind {
    /// A handheld's built-in controls, for `input.gyro.mode` automatic.
    pub handheld: bool,
    /// A remapped virtual pad (Steam Input): callers read it, not the hardware under it.
    pub virtual_device: bool,
}

/// The handheld and virtual-pad table, by USB vendor and product. Handhelds are added when a
/// person verifies one.
pub(crate) fn pad_kind(vendor: u16, product: u16) -> PadKind {
    match (vendor, product) {
        // Steam Deck built-in controls.
        (0x28DE, 0x1205) => PadKind {
            handheld: true,
            virtual_device: false,
        },
        // Steam Input's virtual pad: it sends no motion.
        (0x28DE, 0x11FF) => PadKind {
            handheld: false,
            virtual_device: true,
        },
        _ => PadKind::default(),
    }
}

// ---- Haptics ----

/// What one haptics command asks of SDL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HapticsCall {
    /// `SDL_RumbleGamepad(low, high, duration_ms)`.
    Rumble { low: u16, high: u16, ms: u32 },
    /// `SDL_RumbleGamepadTriggers(left, right, duration_ms)`.
    Triggers { left: u16, right: u16, ms: u32 },
}

fn strength(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 65535.0).round() as u16
}

/// The SDL calls for `cmd`, in order. `Stop` stops both sets of motors; a trigger effect is
/// PLAT-12's and asks nothing yet.
pub(crate) fn haptics_call(cmd: HapticsCommand) -> [Option<HapticsCall>; 2] {
    match cmd {
        HapticsCommand::Rumble {
            low,
            high,
            duration_ms,
        } => [
            Some(HapticsCall::Rumble {
                low: strength(low),
                high: strength(high),
                ms: duration_ms,
            }),
            None,
        ],
        HapticsCommand::TriggerRumble {
            left,
            right,
            duration_ms,
        } => [
            Some(HapticsCall::Triggers {
                left: strength(left),
                right: strength(right),
                ms: duration_ms,
            }),
            None,
        ],
        HapticsCommand::Stop => [
            Some(HapticsCall::Rumble {
                low: 0,
                high: 0,
                ms: 0,
            }),
            Some(HapticsCall::Triggers {
                left: 0,
                right: 0,
                ms: 0,
            }),
        ],
        HapticsCommand::TriggerEffect { .. } => [None, None],
    }
}

// ---- The pad thread's ring ----

/// What the pad thread hands the main thread. `pad` is the SDL instance id; `pump` maps it to a
/// [`DeviceId`]. A `Connected` follows its [`DeviceDesc`] on the side channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PadMsg {
    Event {
        pad: u32,
        t_ns: u64,
        kind: RawInputKind,
    },
    Connected {
        pad: u32,
    },
    Disconnected {
        pad: u32,
    },
}

impl QueuedEvent for PadMsg {
    fn event(&self) -> Option<RawInputEvent> {
        match *self {
            PadMsg::Event { pad, t_ns, kind } => Some(RawInputEvent {
                device: DeviceId(pad),
                t_ns,
                kind,
            }),
            _ => None,
        }
    }

    fn set_event(&mut self, event: RawInputEvent) {
        if let PadMsg::Event { t_ns, kind, .. } = self {
            *t_ns = event.t_ns;
            *kind = event.kind;
        }
    }
}

/// Counters the pad thread's backlog keeps, read by the main thread.
#[derive(Default)]
pub(crate) struct PadShared {
    pub(crate) stop: AtomicBool,
    coalesced: AtomicU64,
    dropped: AtomicU64,
    motion_dropped: AtomicU64,
}

/// The pad thread's end: the message ring and its backlog, the device side channel, and the
/// haptics commands from the main thread.
pub(crate) struct PadSink {
    ring: EventProducer<PadMsg>,
    backlog: VecDeque<PadMsg>,
    /// Device messages in the backlog, which never count against its limit.
    backlog_devices: usize,
    descs: mpsc::Sender<(u32, DeviceDesc)>,
    pub(crate) haptics: EventConsumer<(u32, HapticsCommand)>,
    pub(crate) shared: Arc<PadShared>,
}

/// The main thread's end of a [`PadSink`].
pub(crate) struct PadLink {
    ring: EventConsumer<PadMsg>,
    descs: mpsc::Receiver<(u32, DeviceDesc)>,
    haptics: EventProducer<(u32, HapticsCommand)>,
    pub(crate) shared: Arc<PadShared>,
    /// The pad thread, stopped and joined when the link drops.
    pub(crate) thread: Option<PadJoin>,
}

/// Stops and joins the pad thread when dropped; the thread shuts its backend down first.
pub(crate) struct PadJoin {
    handle: Option<JoinHandle<()>>,
    shared: Arc<PadShared>,
}

impl PadJoin {
    pub(crate) fn new(handle: JoinHandle<()>, shared: Arc<PadShared>) -> Self {
        Self {
            handle: Some(handle),
            shared,
        }
    }
}

impl Drop for PadJoin {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// A connected pair: the sink goes to the pad thread, the link stays with [`crate::RawInput`].
pub(crate) fn pad_channel(capacity: usize) -> (PadSink, PadLink) {
    let (ring, consumer) = event_ring(capacity);
    let (haptics_tx, haptics_rx) = event_ring(HAPTICS_RING);
    let (descs_tx, descs_rx) = mpsc::channel();
    let shared = Arc::new(PadShared::default());
    (
        PadSink {
            ring,
            // Room for a full backlog of events plus the device messages that never drop.
            backlog: VecDeque::with_capacity(BACKLOG_LIMIT + 64),
            backlog_devices: 0,
            descs: descs_tx,
            haptics: haptics_rx,
            shared: shared.clone(),
        },
        PadLink {
            ring: consumer,
            descs: descs_rx,
            haptics: haptics_tx,
            shared,
            thread: None,
        },
    )
}

impl PadSink {
    /// A pad connected: its description first, then its `Connected` in order with its events.
    pub(crate) fn connect(&mut self, pad: u32, desc: DeviceDesc) {
        let _ = self.descs.send((pad, desc));
        self.offer(PadMsg::Connected { pad });
    }

    /// Adds one message: to the ring, or behind the backlog while there is one. Pads deliver
    /// whatever has focus, so there is no ownership gate. A full backlog chooses what to lose as
    /// the main ring does; device messages are never lost.
    pub(crate) fn offer(&mut self, msg: PadMsg) {
        self.flush();
        if self.backlog.is_empty() {
            if let Err(msg) = self.ring.push(msg) {
                if !matches!(msg, PadMsg::Event { .. }) {
                    self.backlog_devices += 1;
                }
                self.backlog.push_back(msg);
            }
            return;
        }
        if let Some(event) = msg.event()
            && self.backlog_events() >= BACKLOG_LIMIT
        {
            match make_room_in(&mut self.backlog, &event, Edges::Drop) {
                Room::Coalesced => {
                    self.shared.coalesced.fetch_add(1, Ordering::Relaxed);
                }
                Room::IncomingMerged => {
                    self.shared.coalesced.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                Room::MotionDropped => {
                    self.shared.motion_dropped.fetch_add(1, Ordering::Relaxed);
                }
                Room::IncomingMotionDropped => {
                    self.shared.motion_dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                Room::Dropped => {
                    self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                }
                Room::OnlyEdges => unreachable!("`Edges::Drop` always drops"),
            }
        }
        if !matches!(msg, PadMsg::Event { .. }) {
            self.backlog_devices += 1;
        }
        self.backlog.push_back(msg);
    }

    fn backlog_events(&self) -> usize {
        self.backlog.len() - self.backlog_devices
    }

    /// Moves what the backlog holds into the ring, as far as it fits.
    pub(crate) fn flush(&mut self) {
        while let Some(msg) = self.backlog.pop_front() {
            if let Err(msg) = self.ring.push(msg) {
                self.backlog.push_front(msg);
                return;
            }
            if !matches!(msg, PadMsg::Event { .. }) {
                self.backlog_devices -= 1;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn backlog(&self) -> usize {
        self.backlog.len()
    }

    pub(crate) fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::Relaxed)
    }
}

impl PadLink {
    pub(crate) fn pop(&mut self) -> Option<PadMsg> {
        self.ring.pop()
    }

    /// The description sent for `pad` just before its `Connected`.
    pub(crate) fn desc_for(&mut self, pad: u32) -> Option<DeviceDesc> {
        while let Ok((p, desc)) = self.descs.try_recv() {
            if p == pad {
                return Some(desc);
            }
        }
        None
    }

    /// Queues a haptics command for the pad thread, or gives it back when the ring is full.
    pub(crate) fn send_haptics(
        &mut self,
        pad: u32,
        cmd: HapticsCommand,
    ) -> Result<(), (u32, HapticsCommand)> {
        self.haptics.push((pad, cmd))
    }

    /// The backlog's motion merged, presses lost and `PadMotion` samples lost.
    pub(crate) fn backlog_stats(&self) -> (u64, u64, u64) {
        (
            self.shared.coalesced.load(Ordering::Relaxed),
            self.shared.dropped.load(Ordering::Relaxed),
            self.shared.motion_dropped.load(Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn clock(sdl_now: u64, read_ns: u64) -> PollClock {
        PollClock { sdl_now, read_ns }
    }

    fn collect(
        mapper: &mut PadMapper,
        events: &[SdlPadEvent],
        clock: PollClock,
    ) -> Vec<(u32, u64, RawInputKind)> {
        let mut out = Vec::new();
        mapper.translate(events, clock, &mut |pad, t, kind| out.push((pad, t, kind)));
        out
    }

    fn sensor(pad: u32, t: u64, sensor: Sensor, v: f32, sensor_t: u64) -> SdlPadEvent {
        SdlPadEvent::Sensor {
            pad,
            t,
            sensor,
            data: [v, v, v],
            sensor_t,
        }
    }

    #[test]
    fn pad_events_translate() {
        let mut mapper = PadMapper::default();
        mapper.open(7);
        // SDL time 900 is 100 ns before the poll's read at SDL 1000, now_ns 50_000.
        let events = [
            SdlPadEvent::Button {
                pad: 7,
                t: 900,
                button: 0,
                down: true,
            },
            SdlPadEvent::Button {
                pad: 7,
                t: 910,
                button: 14,
                down: false,
            },
            SdlPadEvent::Button {
                pad: 7,
                t: 910,
                button: 20,
                down: true,
            },
            SdlPadEvent::Axis {
                pad: 7,
                t: 920,
                axis: 1,
                value: 32767,
            },
            SdlPadEvent::Axis {
                pad: 7,
                t: 930,
                axis: 0,
                value: -32768,
            },
            SdlPadEvent::Axis {
                pad: 7,
                t: 940,
                axis: 5,
                value: 16384,
            },
            SdlPadEvent::Button {
                pad: 7,
                t: 950,
                button: 4,
                down: true,
            },
        ];
        let out = collect(&mut mapper, &events, clock(1000, 50_000));
        assert_eq!(
            out,
            [
                (
                    7,
                    49_900,
                    RawInputKind::PadButton {
                        button: PadButton::South,
                        pressed: true
                    }
                ),
                (
                    7,
                    49_910,
                    RawInputKind::PadButton {
                        button: PadButton::DPadRight,
                        pressed: false
                    }
                ),
                // The touchpad button (20) is not a `PadButton`.
                (
                    7,
                    49_920,
                    RawInputKind::PadAxis {
                        axis: PadAxis::LeftY,
                        value: -1.0
                    }
                ),
                (
                    7,
                    49_930,
                    RawInputKind::PadAxis {
                        axis: PadAxis::LeftX,
                        value: -1.0
                    }
                ),
                (
                    7,
                    49_940,
                    RawInputKind::PadAxis {
                        axis: PadAxis::RightTrigger,
                        value: 16384.0 / 32767.0
                    }
                ),
                (
                    7,
                    49_950,
                    RawInputKind::PadButton {
                        button: PadButton::Select,
                        pressed: true
                    }
                ),
            ]
        );
    }

    #[test]
    fn gyro_and_accel_pair_into_one_sample() {
        let mut mapper = PadMapper::default();
        mapper.open(1);
        let c = clock(10 * MS, 10 * MS);
        // Accel alone pushes nothing.
        assert!(collect(
            &mut mapper,
            &[sensor(1, 5 * MS, Sensor::Accel, 9.0, 4 * MS)],
            c
        )
        .is_empty());
        let out = collect(
            &mut mapper,
            &[
                sensor(1, 6 * MS, Sensor::Accel, 1.0, 5 * MS),
                sensor(1, 7 * MS, Sensor::Gyro, 0.5, 6 * MS),
            ],
            c,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.5; 3],
                accel: [1.0; 3]
            },
            "the latest accel at or before the gyro sample"
        );
        // The next poll's gyro uses the kept accel.
        let out = collect(
            &mut mapper,
            &[sensor(1, 8 * MS, Sensor::Gyro, 0.25, 7 * MS)],
            c,
        );
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.25; 3],
                accel: [1.0; 3]
            }
        );
        // Another pad's accel is not this pad's.
        let out = collect(
            &mut mapper,
            &[
                sensor(2, 8 * MS, Sensor::Accel, 3.0, 8 * MS),
                sensor(1, 9 * MS, Sensor::Gyro, 0.1, 8 * MS),
            ],
            c,
        );
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.1; 3],
                accel: [1.0; 3]
            }
        );
    }

    #[test]
    fn a_clock_restart_drops_the_kept_accel() {
        let mut mapper = PadMapper::default();
        mapper.open(1);
        let c = clock(10 * MS, 10 * MS);
        collect(
            &mut mapper,
            &[
                sensor(1, 6 * MS, Sensor::Accel, 1.0, 900 * MS),
                sensor(1, 6 * MS, Sensor::Gyro, 0.5, 900 * MS),
            ],
            c,
        );
        // The device clock jumps back: this poll pairs by equal time as always.
        let out = collect(
            &mut mapper,
            &[
                sensor(1, 7 * MS, Sensor::Accel, 2.0, MS),
                sensor(1, 7 * MS, Sensor::Gyro, 0.25, MS),
            ],
            c,
        );
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.25; 3],
                accel: [2.0; 3]
            }
        );
        // The next poll's gyro, with no accel of its own, gets the new timeline's accel, not zero.
        let out = collect(
            &mut mapper,
            &[sensor(1, 8 * MS, Sensor::Gyro, 0.125, 2 * MS)],
            c,
        );
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.125; 3],
                accel: [2.0; 3]
            }
        );
    }

    #[test]
    fn gyro_and_accel_pair_in_either_order() {
        let mut mapper = PadMapper::default();
        mapper.open(1);
        let c = clock(10 * MS, 10 * MS);
        let out = collect(
            &mut mapper,
            &[
                sensor(1, 6 * MS, Sensor::Accel, 1.0, 5 * MS),
                // This report's gyro is queued before its accel.
                sensor(1, 7 * MS, Sensor::Gyro, 0.5, 6 * MS),
                sensor(1, 7 * MS, Sensor::Accel, 2.0, 6 * MS),
                sensor(1, 8 * MS, Sensor::Accel, 3.0, 7 * MS),
                sensor(1, 8 * MS, Sensor::Gyro, 0.25, 7 * MS),
            ],
            c,
        );
        let accels: Vec<_> = out
            .iter()
            .map(|(_, _, kind)| match kind {
                RawInputKind::PadMotion { accel, .. } => accel[0],
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(accels, [2.0, 3.0]);
    }

    /// A small xorshift, so the jitter is the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Runs `seconds` of 1 kHz samples through a [`MotionClock`]. `sdl_of(true_ns)` is SDL's clock
    /// and `device_of(true_ns)` the device's; `now_ns` is the true time. Calls `check` with each
    /// sample's true time, its mapped time and the poll's read time.
    fn run_clock(
        seconds: u64,
        sdl_of: impl Fn(u64) -> u64,
        device_of: impl Fn(u64) -> u64,
        mut check: impl FnMut(u64, u64, u64),
    ) {
        let mut clock = MotionClock::default();
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let start = 5 * SECOND_NS;
        for i in 0..seconds * 1000 {
            let true_t = start + i * MS;
            // Delivery: 2 ms fixed plus up to 1.5 ms of jitter; read 0.2 ms after delivery.
            let delivered = true_t + 2 * MS + rng.next() % (3 * MS / 2);
            let read = delivered + 200_000;
            let poll = PollClock {
                sdl_now: sdl_of(read),
                read_ns: read,
            };
            let t_ns = clock.map(sdl_of(delivered), device_of(true_t), poll);
            check(true_t, t_ns, read);
        }
    }

    #[test]
    fn device_times_map_onto_now_ns() {
        // A device clock 100 ppm fast with its own epoch: times are strictly increasing, no later
        // than the read, and within the jitter of the true time once two seconds are in.
        let mut last = 0;
        let mut worst = 0u64;
        run_clock(
            30,
            |t| t + 777,
            |t| 12_345 * MS + t + t / 10_000,
            |true_t, t_ns, read| {
                assert!(t_ns > last, "strictly increasing");
                assert!(t_ns <= read, "no later than the read");
                last = t_ns;
                if true_t > 7 * SECOND_NS {
                    worst = worst.max(t_ns.abs_diff(true_t + 2 * MS));
                }
            },
        );
        assert!(
            worst < MS,
            "follows the drift within a millisecond: {worst}"
        );

        // A backwards jump of the device clock: times stay within 2 ms of the true time, with no
        // run of 1 ns steps.
        let mut clock = MotionClock::default();
        let mut last = 0;
        let mut run = 0;
        for i in 0..4000u64 {
            let true_t = 5 * SECOND_NS + i * MS;
            let device = if i < 2000 {
                true_t
            } else {
                true_t - 3 * SECOND_NS
            };
            let delivered = true_t + 2 * MS;
            let poll = PollClock {
                sdl_now: delivered,
                read_ns: delivered,
            };
            let t_ns = clock.map(delivered, device, poll);
            assert!(t_ns > last);
            assert!(
                t_ns.abs_diff(true_t) <= 2 * MS,
                "sample {i}: {t_ns} vs {true_t}"
            );
            run = if t_ns == last + 1 { run + 1 } else { 0 };
            assert!(run < 3, "a run of 1 ns steps at sample {i}");
            last = t_ns;
        }

        // A 500 ppm slew between SDL's clock and now_ns over an hour: the error stays under 1 ms.
        let mut worst = 0u64;
        run_clock(
            3600,
            |t| t - t / 2000,
            |t| t + 99 * SECOND_NS,
            |true_t, t_ns, _| {
                if true_t > 7 * SECOND_NS {
                    worst = worst.max(t_ns.abs_diff(true_t + 2 * MS));
                }
            },
        );
        assert!(
            worst < MS,
            "a slewed clock stays within a millisecond: {worst}"
        );
    }

    #[test]
    fn a_zero_sensor_timestamp_uses_the_event_time() {
        let mut mapper = PadMapper::default();
        mapper.open(3);
        let out = collect(
            &mut mapper,
            &[
                sensor(3, 4000, Sensor::Accel, 1.0, 0),
                sensor(3, 4500, Sensor::Gyro, 0.5, 0),
            ],
            clock(5000, 90_000),
        );
        assert_eq!(out[0].1, 89_500);
        assert_eq!(
            out[0].2,
            RawInputKind::PadMotion {
                gyro: [0.5; 3],
                accel: [1.0; 3]
            }
        );
    }

    #[test]
    fn the_handheld_table_names_the_deck() {
        assert_eq!(
            pad_kind(0x28DE, 0x1205),
            PadKind {
                handheld: true,
                virtual_device: false
            }
        );
        assert_eq!(
            pad_kind(0x28DE, 0x11FF),
            PadKind {
                handheld: false,
                virtual_device: true
            }
        );
        // An Xbox Series pad is neither.
        assert_eq!(pad_kind(0x045E, 0x0B12), PadKind::default());
    }

    #[test]
    fn haptics_map_to_sdl_arguments() {
        assert_eq!(
            haptics_call(HapticsCommand::Rumble {
                low: 1.0,
                high: 0.5,
                duration_ms: 250
            }),
            [
                Some(HapticsCall::Rumble {
                    low: 0xFFFF,
                    high: 0x8000,
                    ms: 250
                }),
                None
            ]
        );
        assert_eq!(
            haptics_call(HapticsCommand::TriggerRumble {
                left: 2.0,
                right: -1.0,
                duration_ms: 40
            }),
            [
                Some(HapticsCall::Triggers {
                    left: 0xFFFF,
                    right: 0,
                    ms: 40
                }),
                None
            ]
        );
        assert_eq!(
            haptics_call(HapticsCommand::Stop),
            [
                Some(HapticsCall::Rumble {
                    low: 0,
                    high: 0,
                    ms: 0
                }),
                Some(HapticsCall::Triggers {
                    left: 0,
                    right: 0,
                    ms: 0
                })
            ]
        );
        assert_eq!(
            haptics_call(HapticsCommand::TriggerEffect {
                side: crate::input::Side::Left,
                effect: crate::input::PadTriggerEffect::Off
            }),
            [None, None]
        );
    }

    fn press(pad: u32, t_ns: u64, pressed: bool) -> PadMsg {
        PadMsg::Event {
            pad,
            t_ns,
            kind: RawInputKind::PadButton {
                button: PadButton::South,
                pressed,
            },
        }
    }

    fn motion(pad: u32, t_ns: u64, v: f32) -> PadMsg {
        PadMsg::Event {
            pad,
            t_ns,
            kind: RawInputKind::PadMotion {
                gyro: [v; 3],
                accel: [0.0; 3],
            },
        }
    }

    #[test]
    fn the_pad_backlog_keeps_presses() {
        // Random bursts of presses, stick motion and gyro samples offered faster than a slow
        // consumer drains a small ring: every press arrives in order, device messages are never
        // lost, and gyro samples are what goes.
        let cases = if cfg!(miri) { 2 } else { 16 };
        for case in 0..cases {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ case);
            let (mut sink, mut link) = pad_channel(8);
            let mut sent = Vec::new();
            let mut got = Vec::new();
            let mut connects = 0;
            let mut connected = 0;
            let mut t = 0u64;
            let drain = |link: &mut PadLink, budget: usize, got: &mut Vec<_>, c: &mut u32| {
                for _ in 0..budget {
                    match link.pop() {
                        Some(PadMsg::Event {
                            t_ns,
                            kind: RawInputKind::PadButton { pressed, .. },
                            ..
                        }) => got.push((t_ns, pressed)),
                        Some(PadMsg::Connected { .. }) => *c += 1,
                        Some(_) => {}
                        None => break,
                    }
                }
            };
            for _ in 0..400 {
                let burst = 1 + rng.next() % 64;
                for _ in 0..burst {
                    t += 1;
                    match rng.next() % 10 {
                        0 => {
                            let pressed = rng.next().is_multiple_of(2);
                            sent.push((t, pressed));
                            sink.offer(press(1, t, pressed));
                        }
                        1 => sink.offer(PadMsg::Event {
                            pad: 1,
                            t_ns: t,
                            kind: RawInputKind::PadAxis {
                                axis: PadAxis::LeftX,
                                value: 0.5,
                            },
                        }),
                        2 if rng.next().is_multiple_of(50) => {
                            connects += 1;
                            sink.offer(PadMsg::Connected { pad: 9 });
                        }
                        _ => sink.offer(motion(1, t, 1.0)),
                    }
                }
                sink.flush();
                drain(
                    &mut link,
                    (rng.next() % 6) as usize,
                    &mut got,
                    &mut connected,
                );
            }
            while sink.backlog() > 0 || !link.ring.is_empty() {
                sink.flush();
                drain(&mut link, usize::MAX, &mut got, &mut connected);
            }
            assert_eq!(got, sent, "case {case}");
            assert_eq!(connected, connects, "case {case}");
            let (_, dropped, motion_dropped) = link.backlog_stats();
            assert_eq!(dropped, 0, "case {case}");
            assert!(motion_dropped > 0, "case {case}");
        }
    }

    #[test]
    fn device_messages_are_never_lost() {
        let (mut sink, mut link) = pad_channel(2);
        // Two fit in the ring and `BACKLOG_LIMIT` in the backlog: ten presses are lost.
        for t in 0..(BACKLOG_LIMIT as u64 + 12) {
            sink.offer(press(1, t, true));
        }
        sink.offer(PadMsg::Disconnected { pad: 1 });
        let mut last = None;
        while sink.backlog() > 0 || !link.ring.is_empty() {
            sink.flush();
            while let Some(msg) = link.pop() {
                last = Some(msg);
            }
        }
        assert_eq!(last, Some(PadMsg::Disconnected { pad: 1 }));
        assert_eq!(link.backlog_stats().1, 10);
    }

    /// The pad thread's event path allocates nothing once a pad is open: translation, pairing,
    /// the clock, and the sink with its backlog in use.
    #[cfg(target_os = "linux")]
    #[test]
    fn mapping_allocates_nothing() {
        use crate::raw_mouse_evdev::tests::count;
        let mut mapper = PadMapper::default();
        mapper.open(1);
        let (mut sink, mut link) = pad_channel(4);
        let mut events = Vec::with_capacity(64);
        let mut backlog = 0;
        let mut allocs = 0;
        for round in 0..50u64 {
            events.clear();
            for i in 0..16u64 {
                let t = (round * 16 + i + 1) * MS;
                events.push(sensor(1, t + MS, Sensor::Accel, 1.0, t));
                events.push(sensor(1, t + MS, Sensor::Gyro, 0.5, t));
                events.push(SdlPadEvent::Button {
                    pad: 1,
                    t: t + MS,
                    button: (i % 15) as i32,
                    down: i % 2 == 0,
                });
                events.push(SdlPadEvent::Axis {
                    pad: 1,
                    t: t + MS,
                    axis: 2,
                    value: i as i16,
                });
            }
            let poll = clock((round * 16 + 18) * MS, (round * 16 + 18) * MS);
            let before = count::allocations();
            mapper.translate(&events, poll, &mut |pad, t_ns, kind| {
                sink.offer(PadMsg::Event { pad, t_ns, kind })
            });
            backlog = backlog.max(sink.backlog());
            sink.flush();
            allocs += count::allocations() - before;
            while link.pop().is_some() {}
        }
        assert!(backlog > 4, "the backlog was not used");
        assert_eq!(allocs, 0, "the pad event path allocated {allocs} times");
    }

    #[test]
    fn the_haptics_ring_carries_commands_in_order() {
        let (mut sink, mut link) = pad_channel(8);
        let a = HapticsCommand::Rumble {
            low: 1.0,
            high: 0.0,
            duration_ms: 10,
        };
        link.send_haptics(4, a).unwrap();
        link.send_haptics(5, HapticsCommand::Stop).unwrap();
        assert_eq!(sink.haptics.pop(), Some((4, a)));
        assert_eq!(sink.haptics.pop(), Some((5, HapticsCommand::Stop)));
        assert_eq!(sink.haptics.pop(), None);
    }
}
