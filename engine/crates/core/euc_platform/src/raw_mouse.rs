//! The raw input thread (PLAT-05): mouse motion, buttons and the wheel read from the OS at the
//! device's rate on a thread of their own, timestamped on the [`crate::now_ns`] timeline.
//!
//! The thread hands events to the game through a single-producer single-consumer ring of
//! atomics ([`event_ring`]), so it takes no lock the main thread holds. [`crate::RawInput::pump`]
//! moves them into the main ring. When the ring is full the thread keeps its events in a
//! backlog of its own, where motion coalesces and presses never do, and retries on its next
//! wake. The backlog is allocated once at full size and the backends keep their buffers, so
//! the event path never allocates (the global allocator's leak sampling takes a lock); the one
//! step that does is evdev's hot-plug rescan every two seconds.
//!
//! Events count only while the game owns the mouse: the cursor is captured and the window has
//! focus. Both backends read in the background, so without focus they are dropped.
//!
//! Backends: Linux reads evdev (`/dev/input/event*`, with the kernel's own event times),
//! Windows reads Raw Input on a message-only window (stamped as it reads). Elsewhere, or when
//! the backend cannot start (no permission to read `/dev/input`, say), there is no thread and
//! the app keeps feeding winit's device events; [`crate::RawInput::mouse_backend`] reports which
//! is active and [`crate::RawInput::raw_mouse_error`] why.

use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;

use crate::input::{merge_motion, same_motion, RawInputEvent, RawInputKind};
use crate::MouseButton;

/// Where mouse input comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseBackend {
    /// No raw input thread: the app pushes winit's window and device events.
    Window,
    /// Linux evdev on the raw input thread.
    Evdev,
    /// Windows Raw Input on the raw input thread.
    WindowsRawInput,
    /// A test source on the raw input thread.
    Test,
}

impl MouseBackend {
    pub fn name(self) -> &'static str {
        match self {
            MouseBackend::Window => "window",
            MouseBackend::Evdev => "evdev",
            MouseBackend::WindowsRawInput => "raw_input",
            MouseBackend::Test => "test",
        }
    }
}

/// Events the raw input thread holds back while the ring is full, beyond which the oldest is
/// lost (and counted). At 8 kHz it is half a second of presses with no drain at all.
pub const BACKLOG_LIMIT: usize = 4096;

// ---- Windows Raw Input mouse packets ----

/// `RAWMOUSE.usButtonFlags` bits, from `winuser.h`: down and up for each of five buttons.
const RI_BUTTONS: [(u16, u16, MouseButton); 5] = [
    (0x0001, 0x0002, MouseButton::Left),
    (0x0004, 0x0008, MouseButton::Right),
    (0x0010, 0x0020, MouseButton::Middle),
    (0x0040, 0x0080, MouseButton::Back),
    (0x0100, 0x0200, MouseButton::Forward),
];
const RI_MOUSE_WHEEL: u16 = 0x0400;
const RI_MOUSE_HWHEEL: u16 = 0x0800;
/// `RAWMOUSE.usFlags`: `lLastX`/`lLastY` are absolute (remote desktop, tablets), not counts.
const MOUSE_MOVE_ABSOLUTE: u16 = 0x0001;
/// One wheel notch in `usButtonData`.
const WHEEL_DELTA: f32 = 120.0;

/// The raw input kinds in one Raw Input mouse packet, in order: motion, then button changes,
/// then the wheel. Absolute motion is not raw counts and is left to the window's events.
pub fn decode_raw_mouse(
    move_flags: u16,
    button_flags: u16,
    button_data: u16,
    last_x: i32,
    last_y: i32,
    out: &mut impl FnMut(RawInputKind),
) {
    if move_flags & MOUSE_MOVE_ABSOLUTE == 0 && (last_x != 0 || last_y != 0) {
        out(RawInputKind::MouseMove {
            dx: last_x as f32,
            dy: last_y as f32,
        });
    }
    for (down, up, button) in RI_BUTTONS {
        if button_flags & down != 0 {
            out(RawInputKind::MouseButton {
                button,
                pressed: true,
            });
        }
        if button_flags & up != 0 {
            out(RawInputKind::MouseButton {
                button,
                pressed: false,
            });
        }
    }
    let notches = f32::from(button_data as i16) / WHEEL_DELTA;
    if button_flags & RI_MOUSE_WHEEL != 0 {
        out(RawInputKind::MouseWheel {
            dx: 0.0,
            dy: notches,
        });
    }
    if button_flags & RI_MOUSE_HWHEEL != 0 {
        out(RawInputKind::MouseWheel {
            dx: notches,
            dy: 0.0,
        });
    }
}

// ---- The single-producer single-consumer ring ----

struct Slots<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    mask: usize,
    /// The next slot the consumer reads. Only the consumer stores it.
    head: AtomicUsize,
    /// The next slot the producer writes. Only the producer stores it.
    tail: AtomicUsize,
}

// SAFETY: a slot is written only by the one producer while it is outside `head..tail`, and
// read only by the one consumer while it is inside; the release stores of `tail` and `head`
// and the acquire loads of them order those accesses. `T` is `Copy`, so a slot never needs
// dropping, and `Send`, so its values may cross to the consumer's thread.
unsafe impl<T: Copy + Send> Sync for Slots<T> {}
// SAFETY: as above; the slots hold plain `Copy + Send` data.
unsafe impl<T: Copy + Send> Send for Slots<T> {}

/// The writing end of an [`event_ring`]. Not `Clone`: there is one producer.
pub struct EventProducer<T: Copy = RawInputEvent>(Arc<Slots<T>>);

/// The reading end of an [`event_ring`]. Not `Clone`: there is one consumer.
pub struct EventConsumer<T: Copy = RawInputEvent>(Arc<Slots<T>>);

/// A lock-free ring of at least `capacity` values (rounded up to a power of two) with one
/// producer and one consumer. The raw input thread's mouse events, the pad thread's messages and
/// the haptics commands to the pad thread each use one (PLAT-10).
pub fn event_ring<T: Copy + Send>(capacity: usize) -> (EventProducer<T>, EventConsumer<T>) {
    let size = capacity.max(2).next_power_of_two();
    let slots = (0..size)
        .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
        .collect();
    let ring = Arc::new(Slots {
        slots,
        mask: size - 1,
        head: AtomicUsize::new(0),
        tail: AtomicUsize::new(0),
    });
    (EventProducer(ring.clone()), EventConsumer(ring))
}

impl<T: Copy> EventProducer<T> {
    /// Adds `event`, or gives it back when the ring is full.
    pub fn push(&mut self, event: T) -> Result<(), T> {
        let ring = &*self.0;
        let tail = ring.tail.load(Ordering::Relaxed);
        let head = ring.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) > ring.mask {
            return Err(event);
        }
        // SAFETY: `tail - head <= mask`, so slot `tail` is outside `head..tail` and the
        // consumer does not read it until the store below publishes it.
        unsafe { (*ring.slots[tail & ring.mask].get()).write(event) };
        ring.tail.store(tail.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    pub fn capacity(&self) -> usize {
        self.0.mask + 1
    }
}

impl<T: Copy> EventConsumer<T> {
    /// The oldest event, if any.
    pub fn pop(&mut self) -> Option<T> {
        let ring = &*self.0;
        let head = ring.head.load(Ordering::Relaxed);
        let tail = ring.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: `head != tail`, so the producer wrote slot `head` and published it with the
        // release store of `tail` this acquire load saw; it does not write it again until the
        // store below hands it back.
        let event = unsafe { (*ring.slots[head & ring.mask].get()).assume_init() };
        ring.head.store(head.wrapping_add(1), Ordering::Release);
        Some(event)
    }

    /// Events waiting.
    pub fn len(&self) -> usize {
        let ring = &*self.0;
        ring.tail
            .load(Ordering::Acquire)
            .wrapping_sub(ring.head.load(Ordering::Acquire))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

// ---- The thread's side ----

/// State the main thread and the raw input thread share, all atomics.
#[derive(Default)]
pub(crate) struct RawShared {
    stop: AtomicBool,
    /// Events count only while the game owns the mouse (the cursor is captured and the
    /// window has focus).
    pub(crate) active: AtomicBool,
    /// Buttons down as read, whether they counted or not, bit `button as u8`. It and `active` are
    /// read and written in one order (`SeqCst`): the thread notes a button, then looks whether it
    /// counts, and the game sets `active`, then looks here, so one of them sees the button.
    down: AtomicU8,
    coalesced: AtomicU64,
    dropped: AtomicU64,
    read: AtomicU64,
}

/// Where a backend puts what it reads: the ring, or the backlog while the ring is full.
pub struct RawSink {
    ring: EventProducer,
    backlog: VecDeque<RawInputEvent>,
    shared: Arc<RawShared>,
}

impl RawSink {
    /// The backlog is allocated once, full size, so the thread never allocates for it again.
    pub(crate) fn new(ring: EventProducer, shared: Arc<RawShared>) -> Self {
        Self {
            ring,
            backlog: VecDeque::with_capacity(BACKLOG_LIMIT),
            shared,
        }
    }

    /// Adds one event read from a device. While the game does not own the mouse it is dropped.
    pub fn offer(&mut self, event: RawInputEvent) {
        self.shared.read.fetch_add(1, Ordering::Relaxed);
        if let RawInputKind::MouseButton { button, pressed } = event.kind {
            let bit = 1 << button as u8;
            if pressed {
                self.shared.down.fetch_or(bit, Ordering::SeqCst);
            } else {
                self.shared.down.fetch_and(!bit, Ordering::SeqCst);
            }
        }
        if !self.shared.active.load(Ordering::SeqCst) {
            return;
        }
        self.flush();
        if self.backlog.is_empty() {
            match self.ring.push(event) {
                Ok(()) => return,
                Err(event) => self.backlog.push_back(event),
            }
            return;
        }
        // Behind a backlog, in order. Motion merges into the newest queued event of its
        // control, keeping the later time; presses never merge.
        if event.kind.is_motion()
            && let Some(latest) = self
                .backlog
                .iter_mut()
                .rev()
                .find(|queued| same_motion(queued, &event))
        {
            let mut merged = event;
            merge_motion(latest, &mut merged);
            *latest = merged;
            self.shared.coalesced.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if self.backlog.len() >= BACKLOG_LIMIT {
            self.backlog.pop_front();
            self.shared.dropped.fetch_add(1, Ordering::Relaxed);
        }
        self.backlog.push_back(event);
    }

    /// Moves what the backlog holds into the ring, as far as it fits.
    pub fn flush(&mut self) {
        while let Some(event) = self.backlog.pop_front() {
            if let Err(event) = self.ring.push(event) {
                self.backlog.push_front(event);
                return;
            }
        }
    }

    /// Events held back for a full ring.
    pub fn backlog(&self) -> usize {
        self.backlog.len()
    }

    fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::Relaxed)
    }
}

/// A backend the raw input thread runs.
pub trait RawSource {
    /// Waits up to `timeout_ms` for device input and offers what it read to `sink`.
    fn read(&mut self, sink: &mut RawSink, timeout_ms: u32);
}

/// Opens a backend on the raw input thread (Windows' message-only window must belong to the
/// thread that reads it).
pub type RawOpener = Box<dyn FnOnce() -> Result<Box<dyn RawSource>, String> + Send>;

/// The raw input thread: its ring's reading end and the shared flags.
pub struct RawMouseThread {
    consumer: EventConsumer,
    shared: Arc<RawShared>,
    backend: MouseBackend,
    handle: Option<JoinHandle<()>>,
}

/// Wake at least this often to see the stop flag.
const IDLE_WAKE_MS: u32 = 50;
/// While a backlog waits for room, wake this often to flush it.
const BACKLOG_WAKE_MS: u32 = 2;

impl RawMouseThread {
    /// Starts the OS backend for this platform, or says why there is none.
    pub fn spawn(capacity: usize) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            Self::spawn_with(
                MouseBackend::Evdev,
                capacity,
                Box::new(|| crate::raw_mouse_evdev::Evdev::open().map(|s| Box::new(s) as _)),
            )
        }
        #[cfg(windows)]
        {
            Self::spawn_with(
                MouseBackend::WindowsRawInput,
                capacity,
                Box::new(|| {
                    crate::raw_mouse_windows::WindowsRawInput::open().map(|s| Box::new(s) as _)
                }),
            )
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = capacity;
            Err("no raw mouse backend on this OS yet (IOHID is not built)".into())
        }
    }

    /// Starts a thread that runs whatever `open` returns, and waits for it to open.
    pub fn spawn_with(
        backend: MouseBackend,
        capacity: usize,
        open: RawOpener,
    ) -> Result<Self, String> {
        let (producer, consumer) = event_ring(capacity);
        let shared = Arc::new(RawShared::default());
        let (opened_tx, opened_rx) = mpsc::channel();
        let thread_shared = shared.clone();
        let handle = std::thread::Builder::new()
            .name("euc-raw-input".into())
            .spawn(move || {
                // PLAT-20: an overflow on this thread is reported too.
                let _ = crate::guard_current_thread();
                let mut source = match open() {
                    Ok(source) => {
                        let _ = opened_tx.send(Ok(()));
                        source
                    }
                    Err(err) => {
                        let _ = opened_tx.send(Err(err));
                        return;
                    }
                };
                let mut sink = RawSink::new(producer, thread_shared);
                while !sink.stopping() {
                    let wait = if sink.backlog() > 0 {
                        BACKLOG_WAKE_MS
                    } else {
                        IDLE_WAKE_MS
                    };
                    source.read(&mut sink, wait);
                    sink.flush();
                }
            })
            .map_err(|err| format!("could not start the raw input thread: {err}"))?;
        match opened_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                consumer,
                shared,
                backend,
                handle: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err("the raw input thread stopped while opening".into())
            }
        }
    }

    pub fn backend(&self) -> MouseBackend {
        self.backend
    }

    /// Whether events count: on while the game owns the mouse.
    pub fn set_active(&self, active: bool) {
        self.shared.active.store(active, Ordering::SeqCst);
    }

    /// The buttons down now, bit `button as u8`, whether or not their presses counted. On Windows
    /// the system says: the thread may have missed a release (a prompt on the secure desktop).
    pub fn buttons_down(&self) -> u8 {
        #[cfg(windows)]
        if self.backend == MouseBackend::WindowsRawInput {
            return crate::raw_mouse_windows::buttons_down();
        }
        self.shared.down.load(Ordering::SeqCst)
    }

    pub fn active(&self) -> bool {
        self.shared.active.load(Ordering::Relaxed)
    }

    /// The next event the thread read.
    pub fn pop(&mut self) -> Option<RawInputEvent> {
        self.consumer.pop()
    }

    /// Motion merged and presses lost in the thread's backlog.
    pub fn backlog_stats(&self) -> (u64, u64) {
        (
            self.shared.coalesced.load(Ordering::Relaxed),
            self.shared.dropped.load(Ordering::Relaxed),
        )
    }

    /// Events in the ring, waiting for [`Self::pop`].
    pub fn pending(&self) -> usize {
        self.consumer.len()
    }

    /// Events read from devices, counted or not.
    pub fn read_count(&self) -> u64 {
        self.shared.read.load(Ordering::Relaxed)
    }
}

impl Drop for RawMouseThread {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::input::DeviceId;
    use crate::KeyCode;

    #[test]
    fn raw_mouse_packets_decode_in_order() {
        let mut out = Vec::new();
        // Relative motion, left down, right up and a notch towards the user.
        decode_raw_mouse(
            0,
            0x0001 | 0x0008 | 0x0400,
            (-120i16) as u16,
            3,
            -4,
            &mut |k| out.push(k),
        );
        assert_eq!(
            out,
            [
                RawInputKind::MouseMove { dx: 3.0, dy: -4.0 },
                RawInputKind::MouseButton {
                    button: MouseButton::Left,
                    pressed: true
                },
                RawInputKind::MouseButton {
                    button: MouseButton::Right,
                    pressed: false
                },
                RawInputKind::MouseWheel { dx: 0.0, dy: -1.0 },
            ]
        );
        out.clear();
        // Absolute motion is not counts; side buttons and the horizontal wheel.
        decode_raw_mouse(1, 0x0040 | 0x0200 | 0x0800, 240, 30_000, 20_000, &mut |k| {
            out.push(k)
        });
        assert_eq!(
            out,
            [
                RawInputKind::MouseButton {
                    button: MouseButton::Back,
                    pressed: true
                },
                RawInputKind::MouseButton {
                    button: MouseButton::Forward,
                    pressed: false
                },
                RawInputKind::MouseWheel { dx: 2.0, dy: 0.0 },
            ]
        );
    }

    fn mv(t_ns: u64, dx: f32) -> RawInputEvent {
        RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns,
            kind: RawInputKind::MouseMove { dx, dy: -dx },
        }
    }

    fn click(t_ns: u64, pressed: bool) -> RawInputEvent {
        RawInputEvent {
            device: DeviceId::MOUSE,
            t_ns,
            kind: RawInputKind::MouseButton {
                button: MouseButton::Left,
                pressed,
            },
        }
    }

    fn sink(capacity: usize) -> (RawSink, EventConsumer) {
        let (ring, consumer) = event_ring(capacity);
        let shared = Arc::new(RawShared::default());
        shared.active.store(true, Ordering::Relaxed);
        (
            RawSink {
                ring,
                backlog: VecDeque::with_capacity(BACKLOG_LIMIT),
                shared,
            },
            consumer,
        )
    }

    #[test]
    fn ring_is_fifo_and_refuses_when_full() {
        let (mut p, mut c) = event_ring(3);
        assert_eq!(p.capacity(), 4);
        for t in 0..4 {
            p.push(mv(t, 1.0)).unwrap();
        }
        assert!(p.push(mv(9, 1.0)).is_err());
        assert_eq!(c.len(), 4);
        for t in 0..4 {
            assert_eq!(c.pop().unwrap().t_ns, t);
        }
        assert!(c.pop().is_none());
        // Wraps around.
        for t in 10..14 {
            p.push(mv(t, 1.0)).unwrap();
        }
        assert_eq!(c.pop().unwrap().t_ns, 10);
    }

    #[test]
    fn ring_crosses_threads_in_order() {
        let (mut p, mut c) = event_ring(64);
        let n = if cfg!(miri) { 500 } else { 100_000 };
        let producer = std::thread::spawn(move || {
            for t in 0..n {
                let mut event = mv(t, 1.0);
                while let Err(back) = p.push(event) {
                    event = back;
                    std::hint::spin_loop();
                }
            }
        });
        let mut next = 0;
        while next < n {
            if let Some(event) = c.pop() {
                assert_eq!(event.t_ns, next);
                next += 1;
            } else {
                std::hint::spin_loop();
            }
        }
        producer.join().unwrap();
    }

    /// A small xorshift, so the bursts are the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn ring_never_coalesces_buttons() {
        // Random bursts of motion and clicks offered faster than a slow consumer drains a
        // small ring: every click arrives, in order, and the motion's sum is kept.
        let cases = if cfg!(miri) { 2 } else { 200 };
        for case in 0..cases {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ case);
            let (mut sink, mut consumer) = sink(8);
            let mut sent_clicks = Vec::new();
            let mut sent_dx = 0.0f64;
            let mut got_clicks = Vec::new();
            let mut got_dx = 0.0f64;
            let mut t = 0u64;
            let mut drain = |consumer: &mut EventConsumer, budget: usize| {
                for _ in 0..budget {
                    let Some(event) = consumer.pop() else { break };
                    match event.kind {
                        RawInputKind::MouseMove { dx, dy } => {
                            assert_eq!(dx, -dy, "the axes merged together");
                            got_dx += f64::from(dx);
                        }
                        RawInputKind::MouseButton { pressed, .. } => {
                            got_clicks.push((event.t_ns, pressed))
                        }
                        _ => unreachable!(),
                    }
                }
            };
            for _ in 0..64 {
                let burst = 1 + rng.next() % 64;
                for _ in 0..burst {
                    t += 1;
                    if rng.next().is_multiple_of(5) {
                        let pressed = rng.next().is_multiple_of(2);
                        sent_clicks.push((t, pressed));
                        sink.offer(click(t, pressed));
                    } else {
                        let dx = (rng.next() % 7) as f32 - 3.0;
                        sent_dx += f64::from(dx);
                        sink.offer(mv(t, dx));
                    }
                }
                sink.flush();
                drain(&mut consumer, (rng.next() % 6) as usize);
            }
            while sink.backlog() > 0 || !consumer.is_empty() {
                sink.flush();
                drain(&mut consumer, usize::MAX);
            }
            assert_eq!(got_clicks, sent_clicks, "case {case}");
            assert_eq!(got_dx, sent_dx, "case {case}");
            assert_eq!(sink.shared.dropped.load(Ordering::Relaxed), 0);
            assert!(sink.shared.coalesced.load(Ordering::Relaxed) > 0);
        }
    }

    /// PLAT-19's done-when: key presses, releases and repeats offered in bursts faster than a
    /// slow consumer drains a small ring, between motion, all arrive in order; only the motion
    /// merges. Any reader of keys hands them over this way, so the rule holds before one exists.
    #[test]
    fn ring_never_coalesces_keys() {
        let keys = [
            KeyCode::W,
            KeyCode::A,
            KeyCode::S,
            KeyCode::D,
            KeyCode::Space,
        ];
        let cases = if cfg!(miri) { 2 } else { 200 };
        for case in 0..cases {
            let mut rng = Rng(0x2545_f491_4f6c_dd1d ^ case);
            let (mut sink, mut consumer) = sink(8);
            let mut sent_keys = Vec::new();
            let mut sent_dx = 0.0f64;
            let mut got_keys = Vec::new();
            let mut got_dx = 0.0f64;
            let mut t = 0u64;
            let mut drain = |consumer: &mut EventConsumer, budget: usize| {
                for _ in 0..budget {
                    let Some(event) = consumer.pop() else { break };
                    match event.kind {
                        RawInputKind::MouseMove { dx, .. } => got_dx += f64::from(dx),
                        RawInputKind::Key {
                            key,
                            pressed,
                            repeat,
                        } => got_keys.push((event.t_ns, key, pressed, repeat)),
                        _ => unreachable!(),
                    }
                }
            };
            for _ in 0..64 {
                let burst = 1 + rng.next() % 64;
                for _ in 0..burst {
                    t += 1;
                    if rng.next().is_multiple_of(3) {
                        let key = keys[(rng.next() % keys.len() as u64) as usize];
                        let (pressed, repeat) = match rng.next() % 3 {
                            0 => (true, false),
                            1 => (true, true),
                            _ => (false, false),
                        };
                        sent_keys.push((t, key, pressed, repeat));
                        sink.offer(RawInputEvent {
                            device: DeviceId::KEYBOARD,
                            t_ns: t,
                            kind: RawInputKind::Key {
                                key,
                                pressed,
                                repeat,
                            },
                        });
                    } else {
                        let dx = (rng.next() % 7) as f32 - 3.0;
                        sent_dx += f64::from(dx);
                        sink.offer(mv(t, dx));
                    }
                }
                sink.flush();
                drain(&mut consumer, (rng.next() % 6) as usize);
            }
            while sink.backlog() > 0 || !consumer.is_empty() {
                sink.flush();
                drain(&mut consumer, usize::MAX);
            }
            assert_eq!(got_keys, sent_keys, "case {case}");
            assert_eq!(got_dx, sent_dx, "case {case}");
            assert_eq!(sink.shared.dropped.load(Ordering::Relaxed), 0);
            assert!(sink.shared.coalesced.load(Ordering::Relaxed) > 0);
        }
    }

    #[test]
    fn inactive_events_are_dropped() {
        let (mut sink, mut consumer) = sink(8);
        sink.shared.active.store(false, Ordering::Relaxed);
        sink.offer(click(1, true));
        assert!(consumer.pop().is_none());
        assert_eq!(sink.shared.read.load(Ordering::Relaxed), 1);
    }

    /// A source that replays a script, a step per wake.
    pub(crate) struct Script(pub Arc<Mutex<VecDeque<RawInputEvent>>>);

    impl RawSource for Script {
        fn read(&mut self, sink: &mut RawSink, timeout_ms: u32) {
            let next = self.0.lock().unwrap().pop_front();
            match next {
                Some(event) => sink.offer(event),
                None => std::thread::sleep(std::time::Duration::from_millis(u64::from(
                    timeout_ms.min(1),
                ))),
            }
        }
    }

    #[test]
    fn thread_reports_open_errors_and_delivers_events() {
        let err = RawMouseThread::spawn_with(
            MouseBackend::Test,
            16,
            Box::new(|| Err("no devices".to_string())),
        );
        assert_eq!(err.err().as_deref(), Some("no devices"));

        let script = Arc::new(Mutex::new(VecDeque::new()));
        let source = Script(script.clone());
        let mut thread = RawMouseThread::spawn_with(
            MouseBackend::Test,
            16,
            Box::new(move || Ok(Box::new(source) as Box<dyn RawSource>)),
        )
        .unwrap();
        thread.set_active(true);
        script.lock().unwrap().extend([click(1, true), mv(2, 1.0)]);
        let mut got = Vec::new();
        for _ in 0..2000 {
            got.extend(thread.pop());
            if got.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(got, [click(1, true), mv(2, 1.0)]);
        assert_eq!(thread.backend(), MouseBackend::Test);
    }
}
