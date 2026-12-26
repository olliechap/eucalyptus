//! The SDL3 gamepad backend (PLAT-10) and its thread, `euc-pad-input`. Linux and Windows; macOS
//! is PLAT-13.
//!
//! SDL is initialised, pumped and shut down on this thread only: SDL treats the thread that
//! initialises its events subsystem as the one that pumps them, and the main thread never calls
//! SDL. At most one SDL backend runs per process. The thread polls every millisecond while a pad
//! is open (every 50 ms otherwise, for hot-plug and the stop flag), drains SDL's whole event queue
//! each poll so it never fills, translates the gamepad events through [`crate::pad_map`], and
//! hands them to the main thread through its own ring ([`PadSink`]). Haptics commands come back
//! through a second ring and are run here.
//!
//! Every `unsafe` block of the backend is in this file. Everything that can be tested without
//! SDL is in `pad_map`.

use std::ffi::{c_char, CStr};
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sdl3_sys::events::{
    SDL_Event, SDL_EventType, SDL_PeepEvents, SDL_PumpEvents, SDL_EVENT_FIRST,
    SDL_EVENT_GAMEPAD_ADDED, SDL_EVENT_GAMEPAD_AXIS_MOTION, SDL_EVENT_GAMEPAD_BUTTON_DOWN,
    SDL_EVENT_GAMEPAD_BUTTON_UP, SDL_EVENT_GAMEPAD_REMOVED, SDL_EVENT_GAMEPAD_SENSOR_UPDATE,
    SDL_EVENT_LAST, SDL_GETEVENT,
};
use sdl3_sys::gamepad::{
    SDL_CloseGamepad, SDL_Gamepad, SDL_GamepadAxis, SDL_GamepadButton, SDL_GamepadHasSensor,
    SDL_GamepadType, SDL_GetGamepadName, SDL_GetGamepadPath, SDL_GetGamepadProduct,
    SDL_GetGamepadProperties, SDL_GetGamepadSerial, SDL_GetGamepadType, SDL_GetGamepadVendor,
    SDL_OpenGamepad, SDL_RumbleGamepad, SDL_RumbleGamepadTriggers, SDL_SetGamepadSensorEnabled,
    SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN,
};
use sdl3_sys::init::{SDL_Init, SDL_Quit, SDL_INIT_GAMEPAD, SDL_INIT_SENSOR};
use sdl3_sys::joystick::SDL_JoystickID;
use sdl3_sys::properties::SDL_GetBooleanProperty;
use sdl3_sys::sensor::{SDL_SensorType, SDL_SENSOR_ACCEL, SDL_SENSOR_GYRO};
use sdl3_sys::timer::SDL_GetTicksNS;

use crate::input::{now_ns, DeviceDesc, DeviceKind, HapticsCommand, PadMake, RawInputKind};
use crate::pad_map::{
    haptics_call, pad_channel, pad_kind, HapticsCall, PadJoin, PadLink, PadMapper, PadMsg, PadSink,
    PollClock, SdlPadEvent, Sensor, SDL_AXES, SDL_BUTTONS,
};

// `pad_map` names SDL's buttons and axes by value; these are the values `SDL_gamepad.h` gives.
const _: () = {
    assert!(SDL_GamepadButton::SOUTH.0 == 0);
    assert!(SDL_GamepadButton::BACK.0 == 4);
    assert!(SDL_GamepadButton::START.0 == 6);
    assert!(SDL_GamepadButton::RIGHT_SHOULDER.0 == 10);
    assert!(SDL_GamepadButton::DPAD_RIGHT.0 == 14);
    assert!(SDL_BUTTONS.len() == 15);
    assert!(SDL_GamepadAxis::LEFTX.0 == 0);
    assert!(SDL_GamepadAxis::RIGHT_TRIGGER.0 == 5);
    assert!(SDL_AXES.len() == 6);
};

/// Taken while an SDL backend is open in this process, released after `SDL_Quit`.
static SDL_OWNED: AtomicBool = AtomicBool::new(false);

/// Events read from SDL per `SDL_PeepEvents` call; the loop repeats until the queue is empty.
const PEEP_BATCH: usize = 64;
/// The poll period while a pad is open: SDL turns pad state into events at up to 1 kHz.
const POLL: Duration = Duration::from_millis(1);
/// The wake period with no pad open, for hot-plug and the stop flag.
const IDLE_POLL: Duration = Duration::from_millis(50);

/// Starts the pad thread and SDL on it, and waits for SDL to initialise. Fails when another SDL
/// backend is open in this process or SDL cannot start.
pub(crate) fn start(capacity: usize) -> Result<PadLink, String> {
    if SDL_OWNED.swap(true, Ordering::AcqRel) {
        return Err("SDL gamepads are already open in this process".into());
    }
    let (sink, mut link) = pad_channel(capacity);
    let (opened_tx, opened_rx) = mpsc::channel();
    let handle = crate::spawn_guarded(
        std::thread::Builder::new().name("euc-pad-input".into()),
        move || run(sink, opened_tx),
    );
    let handle = match handle {
        Ok(handle) => handle,
        Err(err) => {
            SDL_OWNED.store(false, Ordering::Release);
            return Err(format!("could not start the pad thread: {err}"));
        }
    };
    match opened_rx.recv() {
        Ok(Ok(())) => {
            link.thread = Some(PadJoin::new(handle, link.shared.clone()));
            Ok(link)
        }
        Ok(Err(err)) => {
            let _ = handle.join();
            Err(err)
        }
        Err(_) => {
            let _ = handle.join();
            Err("the pad thread stopped while opening".into())
        }
    }
}

/// SDL's last error, for the thread's open result.
fn sdl_error() -> String {
    let err = sdl3_sys::error::SDL_GetError();
    if err.is_null() {
        return "unknown SDL error".into();
    }
    // SAFETY: SDL returns a NUL-terminated string it owns, valid until the next SDL call on
    // this thread; it is copied before any.
    unsafe { CStr::from_ptr(err) }
        .to_string_lossy()
        .into_owned()
}

/// Copies an SDL string that may be null.
///
/// # Safety
/// `text` is null or a NUL-terminated string valid for the call.
unsafe fn sdl_string(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: the caller's contract.
    let text = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    (!text.is_empty()).then_some(text)
}

/// One open pad.
struct OpenPad {
    instance: u32,
    pad: *mut SDL_Gamepad,
}

/// The pad thread's body: SDL from `SDL_Init` to `SDL_Quit`.
fn run(mut sink: PadSink, opened: mpsc::Sender<Result<(), String>>) {
    #[cfg(windows)]
    let _mmcss = crate::raw_mouse_windows::MmcssGames::join();
    #[cfg(windows)]
    // SAFETY: both strings are NUL-terminated literals; set before `SDL_Init` on the thread
    // that will own SDL. SDL 3.4's default, set explicitly: device detection and raw input
    // messages run on SDL's own helper thread, which this thread never calls into.
    unsafe {
        sdl3_sys::hints::SDL_SetHint(sdl3_sys::hints::SDL_HINT_JOYSTICK_THREAD, c"1".as_ptr());
    }
    // SDL would catch SIGINT and SIGTERM and turn them into a quit event of its own, which
    // nothing here reads, so Ctrl-C and a system shutdown would not end the game (PLAT-48).
    // SAFETY: both strings are NUL-terminated literals; set before `SDL_Init` on the thread that
    // will own SDL.
    unsafe {
        sdl3_sys::hints::SDL_SetHint(sdl3_sys::hints::SDL_HINT_NO_SIGNAL_HANDLERS, c"1".as_ptr());
    }
    // SAFETY: called once on this thread, which owns SDL until `SDL_Quit` below; `SDL_OWNED`
    // keeps any other thread of the process from initialising it meanwhile.
    if !unsafe { SDL_Init(SDL_INIT_GAMEPAD | SDL_INIT_SENSOR) } {
        let err = format!("SDL could not start its gamepad subsystem: {}", sdl_error());
        // SAFETY: SDL_Quit is safe after a failed SDL_Init and cleans up what it started.
        unsafe { SDL_Quit() };
        SDL_OWNED.store(false, Ordering::Release);
        let _ = opened.send(Err(err));
        return;
    }
    let _ = opened.send(Ok(()));
    drop(opened);

    let mut pads: Vec<OpenPad> = Vec::new();
    let mut mapper = PadMapper::default();
    let mut read: [MaybeUninit<SDL_Event>; PEEP_BATCH] =
        [const { MaybeUninit::uninit() }; PEEP_BATCH];
    let mut events: Vec<SdlPadEvent> = Vec::with_capacity(PEEP_BATCH);
    let mut next = Instant::now();
    while !sink.stopping() {
        run_haptics(&mut sink, &pads);
        // SAFETY: on SDL's owning thread, after `SDL_Init`.
        unsafe { SDL_PumpEvents() };
        loop {
            // SAFETY: `read` has room for `PEEP_BATCH` events and SDL writes at most that
            // many; on SDL's owning thread.
            let n = unsafe {
                SDL_PeepEvents(
                    read.as_mut_ptr().cast::<SDL_Event>(),
                    PEEP_BATCH as i32,
                    SDL_GETEVENT,
                    SDL_EVENT_FIRST.0,
                    SDL_EVENT_LAST.0,
                )
            };
            let Ok(n) = usize::try_from(n) else { break };
            events.clear();
            for slot in &read[..n.min(PEEP_BATCH)] {
                // SAFETY: SDL wrote the first `n` events.
                let event = unsafe { slot.assume_init_ref() };
                if let Some(event) = pad_event(event) {
                    events.push(event);
                }
            }
            // SAFETY: on SDL's owning thread.
            let sdl_now = unsafe { SDL_GetTicksNS() };
            let clock = PollClock {
                sdl_now,
                read_ns: now_ns(),
            };
            apply(&events, clock, &mut sink, &mut pads, &mut mapper);
            if n < PEEP_BATCH {
                break;
            }
        }
        sink.flush();
        let period = if pads.is_empty() { IDLE_POLL } else { POLL };
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    for open in pads.drain(..) {
        close(open);
    }
    // SAFETY: every pad is closed; this thread initialised SDL and is its last user.
    unsafe { SDL_Quit() };
    SDL_OWNED.store(false, Ordering::Release);
}

/// The gamepad events among SDL's, as plain values; everything else is discarded.
fn pad_event(event: &SDL_Event) -> Option<SdlPadEvent> {
    // SAFETY: every SDL event starts with its type; the union field read below is the one that
    // type names.
    let kind = SDL_EventType(unsafe { event.r#type });
    // SAFETY (each arm): SDL fills the union member that matches the event type.
    unsafe {
        match kind {
            SDL_EVENT_GAMEPAD_ADDED => Some(SdlPadEvent::Added {
                pad: event.gdevice.which.0,
            }),
            SDL_EVENT_GAMEPAD_REMOVED => Some(SdlPadEvent::Removed {
                pad: event.gdevice.which.0,
            }),
            SDL_EVENT_GAMEPAD_BUTTON_DOWN | SDL_EVENT_GAMEPAD_BUTTON_UP => {
                Some(SdlPadEvent::Button {
                    pad: event.gbutton.which.0,
                    t: event.gbutton.timestamp,
                    button: i32::from(event.gbutton.button),
                    down: event.gbutton.down,
                })
            }
            SDL_EVENT_GAMEPAD_AXIS_MOTION => Some(SdlPadEvent::Axis {
                pad: event.gaxis.which.0,
                t: event.gaxis.timestamp,
                axis: i32::from(event.gaxis.axis),
                value: event.gaxis.value,
            }),
            SDL_EVENT_GAMEPAD_SENSOR_UPDATE => {
                let s = event.gsensor;
                let sensor = match SDL_SensorType(s.sensor) {
                    SDL_SENSOR_GYRO => Sensor::Gyro,
                    SDL_SENSOR_ACCEL => Sensor::Accel,
                    _ => Sensor::Other,
                };
                Some(SdlPadEvent::Sensor {
                    pad: s.which.0,
                    t: s.timestamp,
                    sensor,
                    data: s.data,
                    sensor_t: s.sensor_timestamp,
                })
            }
            _ => None,
        }
    }
}

/// Applies one batch of events in order: opens and announces new pads, translates input, and
/// closes removed pads after their last events.
fn apply(
    events: &[SdlPadEvent],
    clock: PollClock,
    sink: &mut PadSink,
    pads: &mut Vec<OpenPad>,
    mapper: &mut PadMapper,
) {
    // Device changes split the batch so each pad's events stay between its Connected and its
    // Disconnected.
    let mut from = 0;
    for (i, event) in events.iter().enumerate() {
        match *event {
            SdlPadEvent::Added { pad } => {
                translate(&events[from..i], clock, sink, mapper);
                from = i + 1;
                if pads.iter().any(|p| p.instance == pad) {
                    continue;
                }
                if let Some((open, desc)) = open(pad) {
                    mapper.open(pad);
                    pads.push(open);
                    sink.connect(pad, desc);
                }
            }
            SdlPadEvent::Removed { pad } => {
                translate(&events[from..i], clock, sink, mapper);
                from = i + 1;
                if let Some(at) = pads.iter().position(|p| p.instance == pad) {
                    close(pads.swap_remove(at));
                    mapper.close(pad);
                    sink.offer(PadMsg::Disconnected { pad });
                }
            }
            _ => {}
        }
    }
    translate(&events[from..], clock, sink, mapper);
}

fn translate(events: &[SdlPadEvent], clock: PollClock, sink: &mut PadSink, mapper: &mut PadMapper) {
    mapper.translate(events, clock, &mut |pad, t_ns, kind: RawInputKind| {
        sink.offer(PadMsg::Event { pad, t_ns, kind });
    });
}

/// Opens a pad SDL announced, turns its motion sensors on, and describes it.
fn open(instance: u32) -> Option<(OpenPad, DeviceDesc)> {
    // SAFETY: on SDL's owning thread; `instance` came from SDL's added event.
    let pad = unsafe { SDL_OpenGamepad(SDL_JoystickID(instance)) };
    if pad.is_null() {
        return None;
    }
    // SAFETY (this block): `pad` is open and owned by this thread; the strings SDL returns are
    // copied before the next SDL call.
    let (name, serial, path, vendor, product, rumble, motion, make) = unsafe {
        let name = sdl_string(SDL_GetGamepadName(pad)).unwrap_or_else(|| "Gamepad".into());
        let serial = sdl_string(SDL_GetGamepadSerial(pad));
        let path = sdl_string(SDL_GetGamepadPath(pad));
        let vendor = SDL_GetGamepadVendor(pad);
        let product = SDL_GetGamepadProduct(pad);
        let rumble = SDL_GetBooleanProperty(
            SDL_GetGamepadProperties(pad),
            SDL_PROP_GAMEPAD_CAP_RUMBLE_BOOLEAN,
            false,
        );
        let mut motion = false;
        for sensor in [SDL_SENSOR_GYRO, SDL_SENSOR_ACCEL] {
            if SDL_GamepadHasSensor(pad, sensor) {
                let on = SDL_SetGamepadSensorEnabled(pad, sensor, true);
                motion |= on && sensor == SDL_SENSOR_GYRO;
            }
        }
        // SDL knows clones by their ids, and what a Steam Input virtual pad stands for.
        let make = match SDL_GetGamepadType(pad) {
            SDL_GamepadType::XBOX360 | SDL_GamepadType::XBOXONE => PadMake::Xbox,
            SDL_GamepadType::PS3 | SDL_GamepadType::PS4 | SDL_GamepadType::PS5 => {
                PadMake::PlayStation
            }
            SDL_GamepadType::NINTENDO_SWITCH_PRO
            | SDL_GamepadType::NINTENDO_SWITCH_JOYCON_LEFT
            | SDL_GamepadType::NINTENDO_SWITCH_JOYCON_RIGHT
            | SDL_GamepadType::NINTENDO_SWITCH_JOYCON_PAIR => PadMake::Nintendo,
            _ => PadMake::from_vendor(vendor),
        };
        (name, serial, path, vendor, product, rumble, motion, make)
    };
    let kind = pad_kind(vendor, product);
    // A serial names the pad itself; otherwise its path and model, which a pad replugged into
    // the same port keeps.
    let serial = match (serial, path) {
        (Some(serial), _) => format!("sdl:{vendor:04x}:{product:04x}:{serial}"),
        (None, Some(path)) => format!("sdl:{vendor:04x}:{product:04x}@{path}"),
        (None, None) => format!("sdl:{vendor:04x}:{product:04x}#{instance}"),
    };
    Some((
        OpenPad { instance, pad },
        DeviceDesc {
            name,
            kind: DeviceKind::Gamepad,
            serial,
            virtual_device: kind.virtual_device,
            rumble,
            motion,
            handheld: kind.handheld,
            make,
        },
    ))
}

/// Stops a pad's motors and closes it.
fn close(open: OpenPad) {
    send(open.pad, HapticsCommand::Stop);
    // SAFETY: `open.pad` is open, owned by this thread, and not used again.
    unsafe { SDL_CloseGamepad(open.pad) };
}

/// Runs the haptics commands the main thread queued. Commands for a pad no longer open are
/// dropped.
fn run_haptics(sink: &mut PadSink, pads: &[OpenPad]) {
    while let Some((instance, cmd)) = sink.haptics.pop() {
        if let Some(open) = pads.iter().find(|p| p.instance == instance) {
            send(open.pad, cmd);
        }
    }
}

fn send(pad: *mut SDL_Gamepad, cmd: HapticsCommand) {
    for call in haptics_call(cmd).into_iter().flatten() {
        // SAFETY: `pad` is open and owned by this thread. A pad without the motors returns
        // false, which is not an error here.
        unsafe {
            match call {
                HapticsCall::Rumble { low, high, ms } => {
                    SDL_RumbleGamepad(pad, low, high, ms);
                }
                HapticsCall::Triggers { left, right, ms } => {
                    SDL_RumbleGamepadTriggers(pad, left, right, ms);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdl_starts_headless_on_linux() {
        let _guard = crate::input::tests::sdl_lock();
        let mut link = start(64).expect("SDL starts with no pads and no display");
        std::thread::sleep(Duration::from_millis(20));
        // No pads in CI: nothing connects.
        assert!(link.pop().is_none());
        drop(link);
        // Shut down cleanly: SDL can start again.
        let link = start(64).expect("SDL starts again after a clean shutdown");
        drop(link);
    }

    /// PLAT-48: Ctrl-C and SIGTERM end a process that has the pad thread running, as they end
    /// one without it. The process is this test again, with `EUC_PADS_CHILD` set.
    #[cfg(unix)]
    #[test]
    fn stop_signals_end_a_process_with_pads() {
        use std::io::BufRead;
        use std::os::unix::process::ExitStatusExt;
        const CHILD: &str = "EUC_PADS_CHILD";
        if std::env::var_os(CHILD).is_some() {
            // A shell starts a background command with SIGINT ignored, and SDL leaves an ignored
            // signal alone, so both start here as a game started by hand has them.
            for signal in [libc::SIGTERM, libc::SIGINT] {
                // SAFETY: the default action installs no code of ours.
                unsafe { libc::signal(signal, libc::SIG_DFL) };
            }
            let _link = start(64).expect("SDL starts");
            eprintln!("pads ready");
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        for signal in [libc::SIGTERM, libc::SIGINT] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["stop_signals_end_a_process_with_pads", "--nocapture"])
                .env(CHILD, "1")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let said = std::io::BufReader::new(child.stderr.take().unwrap());
            assert!(said
                .lines()
                .map_while(Result::ok)
                .any(|line| line.contains("pads ready")));
            // SAFETY: a signal to the child this test started and has not waited for.
            assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, signal) }, 0);
            let end = std::time::Instant::now() + Duration::from_secs(20);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                if std::time::Instant::now() > end {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("still running 20 s after signal {signal}");
                }
                std::thread::sleep(Duration::from_millis(20));
            };
            assert_eq!(status.signal(), Some(signal), "{status:?}");
        }
    }
}
