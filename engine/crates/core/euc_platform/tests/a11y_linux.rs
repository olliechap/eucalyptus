//! The Linux screen-reader bridge with nobody to talk to (UI-28), by hand: it needs a display.
//!
//! ```text
//! dbus-run-session -- xvfb-run -a cargo test -p euc_platform --features accessibility \
//!     --test a11y_linux -- --ignored
//! ```
#![cfg(target_os = "linux")]

use std::process::Command;
use std::time::{Duration, Instant};

use euc_platform::a11y::{A11yNodeId, A11yRole, A11yUpdate, AccessibilityNode, ScreenReaderBridge};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::wayland::EventLoopBuilderExtWayland;
use winit::platform::x11::EventLoopBuilderExtX11;
use winit::window::{Window, WindowId};

/// Set in the child process that opens the window.
const CHILD: &str = "EUC_A11Y_LINUX_CHILD";
const TEST: &str = "no_session_bus_is_harmless";
/// How long the window stays open: time for the adapter's thread to look for a bus.
const OPEN: Duration = Duration::from_secs(2);

/// A window with a bridge, sent a tree every turn, that closes after [`OPEN`].
#[derive(Default)]
struct App {
    open: Option<(Window, ScreenReaderBridge, Instant)>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let attributes = Window::default_attributes().with_visible(false);
        let window = event_loop.create_window(attributes).unwrap();
        let bridge = ScreenReaderBridge::new(event_loop, &window, "Test");
        window.set_visible(true);
        self.open = Some((window, bridge, Instant::now()));
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some((window, bridge, _)) = &mut self.open {
            bridge.window_event(window, &event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let (_, bridge, since) = self.open.as_mut().unwrap();
        bridge.update(tree());
        let mut requests = Vec::new();
        bridge.take_requests(&mut requests);
        assert!(!bridge.is_active(), "no screen reader is running");
        assert!(!bridge.take_full_request() && requests.is_empty());
        if since.elapsed() > OPEN {
            event_loop.exit();
        }
        let next = Instant::now() + Duration::from_millis(16);
        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
    }
}

/// A window with nothing in it.
fn tree() -> A11yUpdate {
    let root = A11yNodeId(1);
    A11yUpdate {
        root,
        focus: root,
        language: "en".into(),
        nodes: vec![AccessibilityNode {
            id: root,
            role: A11yRole::Window,
            name: None,
            label: "Test".into(),
            value: None,
            range: None,
            checked: None,
            disabled: false,
            modal: false,
            live: Default::default(),
            spoken: false,
            bounds: Default::default(),
            actions: Default::default(),
            children: Vec::new(),
        }],
        full: true,
    }
}

/// A window opens, runs and closes with a bridge on it when the session bus is missing, and when
/// there is one with no screen reader behind it. Each runs in a process of its own, since the
/// bus's address comes from the environment.
#[test]
#[ignore = "needs a display; run by hand under dbus-run-session"]
fn no_session_bus_is_harmless() {
    if std::env::var_os(CHILD).is_some() {
        let mut builder = EventLoop::builder();
        EventLoopBuilderExtX11::with_any_thread(&mut builder, true);
        EventLoopBuilderExtWayland::with_any_thread(&mut builder, true);
        builder
            .build()
            .unwrap()
            .run_app(&mut App::default())
            .unwrap();
        return;
    }
    const { assert!(ScreenReaderBridge::SUPPORTED) };
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .expect("run it under dbus-run-session, which gives it a bus with no screen reader");
    for address in ["unix:path=/nonexistent/bus", bus.as_str()] {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([TEST, "--exact", "--ignored", "--nocapture"])
            .env(CHILD, "1")
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        // A panic on the adapter's own thread would not fail the child.
        assert!(
            out.status.success() && !text.contains("panicked"),
            "with the bus at {address}: {}\n{text}",
            out.status
        );
    }
}
