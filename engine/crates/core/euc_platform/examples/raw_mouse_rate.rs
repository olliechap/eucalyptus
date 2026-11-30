//! Measures the raw mouse rate the input thread delivers, for PLAT-05's person check (the
//! Windows 1 kHz run). Not a ci test: it needs a real mouse.
//!
//! ```text
//! cargo run --release -p euc_platform --example raw_mouse_rate -- --secs 15
//! ```
//!
//! It opens a window, captures the cursor, starts [`RawInput`] with the raw input thread and
//! prints the active mouse backend. On Windows, a fallback to the window's events fails with
//! exit code 2 and prints `raw_mouse_error`. Move the mouse in circles and click each button a
//! few times. Every second it prints the events of that second; at the end (after `--secs`,
//! at most 120, or on Esc) it prints the peak and median rate over the seconds the mouse was
//! moving, the minimum, median and maximum gap between motion events from their `now_ns`
//! timestamps, the presses and releases of each button, and a `PASS` or `FAIL` line. The same
//! text goes to `raw_mouse_rate.log` in the working directory.
//!
//! Memory stays fixed: counters, one slot per second, and a gap histogram of fixed bins.
//!
//! A second counts as moving when the gaps under [`PAUSE_NS`] in it add up to at least a
//! quarter second, and its rate is its motion events over that moving time, so the seconds
//! where the mouse starts or stops do not pull the median down. Gaps of [`PAUSE_NS`] or more are
//! pauses, counted but kept out of the gap figures.

use std::fmt::Write as _;
use std::time::Duration;

// winit's clock: std's on native, the page's in a browser build.
use web_time::Instant;

use euc_platform::{
    now_ns, raw_from_device_event, raw_from_window_event, MouseBackend, MouseButton, RawInput,
    RawInputDesc, RawInputEvent, RawInputKind,
};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

/// The longest run, in seconds.
const MAX_SECS: u64 = 120;
/// A gap this long or longer is a pause, not part of the rate.
const PAUSE_NS: u64 = 50_000_000;
/// Gap histogram bins: 1 µs wide below 2 ms, then the last bin holds 2 ms to [`PAUSE_NS`].
const GAP_BIN_NS: u64 = 1_000;
const GAP_BINS: usize = 2_001;
/// A second counts as moving when this much of it was moving.
const MOVING_NS: u64 = 250_000_000;
/// The median rate a pass needs.
const PASS_RATE: f64 = 900.0;

#[derive(Clone, Copy, Default)]
struct Second {
    events: u64,
    moving_ns: u64,
}

struct Stats {
    seconds: [Second; MAX_SECS as usize],
    last_move_ns: Option<u64>,
    gaps: [u64; GAP_BINS],
    gap_min_ns: u64,
    gap_max_ns: u64,
    pauses: u64,
    presses: [u64; MouseButton::ALL.len()],
    releases: [u64; MouseButton::ALL.len()],
}

impl Stats {
    fn new() -> Self {
        Self {
            seconds: [Second::default(); MAX_SECS as usize],
            last_move_ns: None,
            gaps: [0; GAP_BINS],
            gap_min_ns: u64::MAX,
            gap_max_ns: 0,
            pauses: 0,
            presses: [0; MouseButton::ALL.len()],
            releases: [0; MouseButton::ALL.len()],
        }
    }

    fn add(&mut self, event: &RawInputEvent, start_ns: u64) {
        let second = (event.t_ns.saturating_sub(start_ns) / 1_000_000_000).min(MAX_SECS - 1);
        let slot = &mut self.seconds[second as usize];
        match event.kind {
            RawInputKind::MouseMove { .. } => {
                slot.events += 1;
                if let Some(last) = self.last_move_ns {
                    let gap = event.t_ns.saturating_sub(last);
                    if gap >= PAUSE_NS {
                        self.pauses += 1;
                    } else {
                        slot.moving_ns += gap;
                        self.gaps[((gap / GAP_BIN_NS) as usize).min(GAP_BINS - 1)] += 1;
                        self.gap_min_ns = self.gap_min_ns.min(gap);
                        self.gap_max_ns = self.gap_max_ns.max(gap);
                    }
                }
                self.last_move_ns = Some(event.t_ns);
            }
            RawInputKind::MouseButton { button, pressed } => {
                let i = button as usize;
                if pressed {
                    self.presses[i] += 1;
                } else {
                    self.releases[i] += 1;
                }
            }
            _ => {}
        }
    }

    /// The median gap's bin, as its lower edge in nanoseconds.
    fn gap_median_ns(&self) -> Option<u64> {
        let total: u64 = self.gaps.iter().sum();
        if total == 0 {
            return None;
        }
        let mut seen = 0;
        for (bin, &count) in self.gaps.iter().enumerate() {
            seen += count;
            if seen * 2 >= total {
                return Some(bin as u64 * GAP_BIN_NS);
            }
        }
        None
    }
}

struct App {
    secs: u64,
    input: Option<RawInput>,
    window: Option<Window>,
    start: Option<(Instant, u64)>,
    printed_seconds: u64,
    stats: Stats,
    log: String,
    drained: Vec<RawInputEvent>,
    finished: bool,
    exit_code: i32,
}

impl App {
    fn say(&mut self, line: &str) {
        println!("{line}");
        self.log.push_str(line);
        self.log.push('\n');
    }

    fn drain(&mut self) {
        let (Some(input), Some((_, start_ns))) = (self.input.as_mut(), self.start) else {
            return;
        };
        input.pump();
        self.drained.clear();
        input.drain_until(u64::MAX, &mut self.drained);
        for event in &self.drained {
            self.stats.add(event, start_ns);
        }
    }

    fn print_finished_seconds(&mut self, elapsed: Duration) {
        while self.printed_seconds < elapsed.as_secs().min(self.secs) {
            let s = self.stats.seconds[self.printed_seconds as usize];
            let line = format!(
                "second {:>3}: {:>5} motion events, moving {:>4} ms",
                self.printed_seconds + 1,
                s.events,
                s.moving_ns / 1_000_000
            );
            self.say(&line);
            self.printed_seconds += 1;
        }
    }

    fn finish(&mut self, event_loop: &ActiveEventLoop) {
        if std::mem::replace(&mut self.finished, true) {
            return;
        }
        if let Some(input) = self.input.as_mut() {
            // Releases for any button still down, before the last drain.
            input.set_mouse_captured(false);
        }
        self.drain();
        if let Some((start, _)) = self.start {
            self.print_finished_seconds(start.elapsed() + Duration::from_secs(1));
        }
        let mut rates: Vec<f64> = self
            .stats
            .seconds
            .iter()
            .filter(|s| s.moving_ns >= MOVING_NS)
            .map(|s| s.events as f64 * 1e9 / s.moving_ns as f64)
            .collect();
        rates.sort_by(f64::total_cmp);
        let mut out = String::new();
        let _ = writeln!(out, "==== RESULTS ====");
        let median = if rates.is_empty() {
            None
        } else {
            let m = rates.len() / 2;
            Some(if rates.len() % 2 == 1 {
                rates[m]
            } else {
                (rates[m - 1] + rates[m]) / 2.0
            })
        };
        let backend = self
            .input
            .as_ref()
            .map_or(MouseBackend::Window, RawInput::mouse_backend);
        let _ = writeln!(out, "backend: {}", backend.name());
        let _ = writeln!(out, "moving seconds: {}", rates.len());
        match (rates.last(), median) {
            (Some(peak), Some(median)) => {
                let _ = writeln!(out, "rate: peak {peak:.0}/s, median {median:.0}/s");
            }
            _ => {
                let _ = writeln!(out, "rate: no moving second");
            }
        }
        match self.stats.gap_median_ns() {
            Some(median) => {
                let _ = writeln!(
                    out,
                    "gap: min {:.3} ms, median {:.3} ms, max {:.3} ms ({} pauses of 50 ms or more left out)",
                    self.stats.gap_min_ns as f64 / 1e6,
                    median as f64 / 1e6,
                    self.stats.gap_max_ns as f64 / 1e6,
                    self.stats.pauses
                );
            }
            None => {
                let _ = writeln!(out, "gap: no motion events");
            }
        }
        let mut unbalanced = Vec::new();
        for (i, button) in MouseButton::ALL.iter().enumerate() {
            let (p, r) = (self.stats.presses[i], self.stats.releases[i]);
            let _ = writeln!(out, "button {button:?}: {p} presses, {r} releases");
            if p != r {
                unbalanced.push(format!("{button:?} {p} presses, {r} releases"));
            }
        }
        if let Some(input) = self.input.as_ref() {
            let ring = input.stats();
            let _ = writeln!(
                out,
                "ring: {} coalesced, {} dropped",
                ring.coalesced, ring.dropped
            );
        }
        let mut reasons = Vec::new();
        match median {
            Some(m) if m >= PASS_RATE => {}
            Some(m) => reasons.push(format!("median rate {m:.0}/s is under {PASS_RATE:.0}/s")),
            None => reasons.push("the mouse did not move for a quarter second".into()),
        }
        if !unbalanced.is_empty() {
            reasons.push(format!(
                "presses differ from releases: {}",
                unbalanced.join("; ")
            ));
        }
        if reasons.is_empty() {
            let _ = writeln!(out, "PASS");
        } else {
            let _ = writeln!(out, "FAIL: {}", reasons.join("; "));
            self.exit_code = 1;
        }
        for line in out.lines() {
            self.say(line);
        }
        if let Err(err) = std::fs::write("raw_mouse_rate.log", &self.log) {
            eprintln!("could not write raw_mouse_rate.log: {err}");
        }
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("raw_mouse_rate: move the mouse, click each button, Esc ends");
        let window = match event_loop.create_window(attributes) {
            Ok(window) => window,
            Err(err) => {
                self.say(&format!("could not open a window: {err}"));
                self.exit_code = 2;
                event_loop.exit();
                return;
            }
        };
        let _ = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
        window.set_cursor_visible(false);
        window.focus_window();
        let mut input = RawInput::new(RawInputDesc {
            raw_mouse: true,
            ..RawInputDesc::default()
        });
        input.set_mouse_captured(true);
        let backend = input.mouse_backend();
        self.say(&format!("backend: {}", backend.name()));
        if let Some(err) = input.raw_mouse_error() {
            self.say(&format!("raw_mouse_error: {err}"));
        }
        if cfg!(windows) && backend == MouseBackend::Window {
            self.say("FAIL: the raw input thread did not start; this is the window fallback");
            let _ = std::fs::write("raw_mouse_rate.log", &self.log);
            self.exit_code = 2;
            event_loop.exit();
            return;
        }
        self.say(&format!(
            "Move the mouse in circles and click each button; {} s, or Esc to stop.",
            self.secs
        ));
        self.input = Some(input);
        self.window = Some(window);
        self.start = Some((Instant::now(), now_ns()));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let t_ns = now_ns();
        match &event {
            WindowEvent::CloseRequested => return self.finish(event_loop),
            WindowEvent::KeyboardInput { event: key, .. }
                if key.physical_key == PhysicalKey::Code(KeyCode::Escape)
                    && key.state == ElementState::Pressed =>
            {
                return self.finish(event_loop);
            }
            WindowEvent::Focused(focused) => {
                if let Some(input) = self.input.as_mut() {
                    input.set_window_focused(*focused);
                }
            }
            _ => {}
        }
        // The window's mouse events count only when the raw input thread does not own the mouse.
        if let Some(input) = self.input.as_mut()
            && !input.raw_mouse_owns_mouse()
            && let Some(raw) = raw_from_window_event(&event, t_ns)
            && matches!(raw.kind, RawInputKind::MouseButton { .. })
        {
            input.push(raw);
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let Some(input) = self.input.as_mut()
            && !input.raw_mouse_owns_mouse()
            && let Some(raw) = raw_from_device_event(&event, now_ns())
        {
            input.push(raw);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some((start, _)) = self.start.filter(|_| !self.finished) else {
            return;
        };
        self.drain();
        let elapsed = start.elapsed();
        self.print_finished_seconds(elapsed);
        if elapsed.as_secs() >= self.secs {
            return self.finish(event_loop);
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(1),
        ));
    }
}

fn main() {
    let mut secs = 15;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (
            arg.as_str(),
            args.next().and_then(|v| v.parse::<u64>().ok()),
        ) {
            ("--secs", Some(value)) => secs = value.clamp(1, MAX_SECS),
            _ => {
                eprintln!("usage: raw_mouse_rate [--secs N]   (N at most {MAX_SECS})");
                std::process::exit(2);
            }
        }
    }
    let event_loop = match EventLoop::new() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!("could not start the event loop: {err}");
            std::process::exit(2);
        }
    };
    let mut app = App {
        secs,
        input: None,
        window: None,
        start: None,
        printed_seconds: 0,
        stats: Stats::new(),
        log: String::new(),
        drained: Vec::with_capacity(16_384),
        finished: false,
        exit_code: 0,
    };
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("event loop: {err}");
        std::process::exit(2);
    }
    std::process::exit(app.exit_code);
}
