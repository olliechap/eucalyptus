//! The browser smoke's fixture (VER-31): a 2D game that draws four flat quadrants on the pixel
//! canvas with a marker square in the middle. The marker is red until the right arrow reaches the
//! game, then green, so a screenshot shows both that the game draws and that the page's key
//! input arrives. Nothing moves with time, so the frame is the same on every machine. Its colour
//! cells are a texture in its content package (IO-16), which `xtask web --smoke` writes and serves
//! beside the page, so the frame also shows the package was fetched, mounted and read. It asks
//! for mouse look at start, so the smoke can see a click lock the pointer.
//!
//! In a browser it also loses its GPU device once, a few frames after it starts, so the smoke
//! sees the page recover (RHI-34). It logs `euc: frames drawn <n>` and `euc: validation errors
//! <n>` before the loss and again a few frames after the recovery, and `euc: the key reached
//! the game (frame <n>)` from the frame that draws the marker's new state. The smoke requires
//! no validation errors and the frame count rising from line to line, which shows frames are
//! drawn on both sides of the loss where it cannot read a WebGPU canvas's pixels.
//!
//! It also checks its own frame (VER-40, `ClientDesc::frame_checks`), since a screenshot of a
//! WebGPU canvas is blank: the frame that logs its counts after the recovery, and the frame that
//! draws the key, are read back and the colours at the marker and the middle of each quadrant
//! logged
//! (`euc: frame check recovered ...` and `euc: frame check key ...`). The smoke wants the
//! marker red, then green, and the quadrants their colours, and on WebGL2 the same colours in
//! its screenshot.

use std::process::ExitCode;

use euc_client::{Client, ClientDesc, Game, InputDesc, PLAYER};
use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
use euc_platform::KeyCode;
use euc_renderer::{CanvasFrame, CanvasLayout, CanvasQuad, CanvasTexture};

/// The canvas's size, in its own pixels.
const CANVAS: (u32, u32) = (320, 180);
/// The side of one colour cell in the texture, and of the marker.
const CELL: u32 = 16;
/// The texture in the package: one row of colour cells, left to right the four quadrants, then
/// the marker before and after (`xtask web` writes it).
const CELLS: &str = "fixture/cells.png";
/// The marker cell before and after the key.
const MARKER_WAITING: u32 = 4;
const MARKER_PRESSED: u32 = 5;

const PRESSED: InputAction = InputAction::button("web_smoke.pressed");

/// The drawn frame after which a page loses its device, and the frames after the recovery at
/// which it logs its validation errors again.
const LOSE_AFTER: u32 = 3;
const CHECK_AFTER_RECOVERY: u32 = 5;

struct Fixture {
    texture: CanvasTexture,
    pressed: bool,
    /// Frames drawn since start, and since the recovery once there was one.
    drawn: u32,
    lost: bool,
    recovered_at: Option<u32>,
}

impl Fixture {
    fn input() -> InputDesc {
        InputDesc {
            actions: vec![PRESSED],
            contexts: vec![InputContext::new("web_smoke", 10).bind(Binding::new(
                PRESSED.id,
                Control::Key(KeyCode::Right),
                Trigger::Down,
            ))],
        }
    }

    fn new(client: &mut Client) -> Result<Self, String> {
        let cells = client
            .content
            .cooked_texture(CELLS)
            .map_err(|e| format!("{CELLS}: {e}"))?;
        let rgba = cells.level_rgba8(0).map_err(|e| format!("{CELLS}: {e}"))?;
        if cells.width < CELL * (MARKER_PRESSED + 1) || cells.height < CELL {
            return Err(format!(
                "{CELLS} is {}x{}, too small for the fixture's cells",
                cells.width, cells.height
            ));
        }
        let texture = client
            .features
            .canvas()?
            .add_texture(cells.width, cells.height, rgba)?;
        Ok(Self {
            texture,
            pressed: false,
            drawn: 0,
            lost: false,
            recovered_at: None,
        })
    }

    fn frame_now(&self) -> CanvasFrame {
        let (w, h) = CANVAS;
        let mut frame = CanvasFrame::new(w, h);
        for row in 0..h.div_ceil(CELL) {
            for col in 0..w.div_ceil(CELL) {
                let (x, y) = (col * CELL, row * CELL);
                let quadrant = u32::from(x >= w / 2) + 2 * u32::from(y >= h / 2);
                frame.push(self.cell(quadrant, x as i32, y as i32));
            }
        }
        let marker = if self.pressed {
            MARKER_PRESSED
        } else {
            MARKER_WAITING
        };
        let (x, y) = ((w - CELL) / 2, (h - CELL) / 2);
        frame.push(self.cell(marker, x as i32, y as i32));
        frame
    }

    fn cell(&self, index: u32, x: i32, y: i32) -> CanvasQuad {
        CanvasQuad::new(self.texture, [index * CELL, 0, CELL, CELL], [x, y])
    }
}

/// The points a frame check reads (VER-40), in canvas pixels: the marker's middle, then the
/// middle of each quadrant, `q0` to `q3` in the order of the texture's cells.
const CHECK_POINTS: [(&str, [u32; 2]); 5] = {
    let (w, h) = CANVAS;
    [
        ("marker", [w / 2, h / 2]),
        ("q0", [w / 4, h / 4]),
        ("q1", [w * 3 / 4, h / 4]),
        ("q2", [w / 4, h * 3 / 4]),
        ("q3", [w * 3 / 4, h * 3 / 4]),
    ]
};

/// Asks for a check of the frame about to be drawn, at [`CHECK_POINTS`] placed in the window.
fn check_frame(client: &mut Client, frame: &CanvasFrame, label: &str) {
    let (w, h) = client.size();
    let layout = CanvasLayout::of(frame);
    let points: Vec<(&str, [u32; 2])> = CHECK_POINTS
        .iter()
        .map(|(name, [x, y])| {
            // A pixel's middle, so a scaled canvas lands inside it.
            let [wx, wy] = layout.canvas_to_window(w, h, [*x as f32 + 0.5, *y as f32 + 0.5]);
            (*name, [wx as u32, wy as u32])
        })
        .collect();
    client.check_frame(label, &points);
}

impl Game for Fixture {
    /// Asks for mouse look at once, before any gesture: the page grants the pointer lock at the
    /// first click, which the smoke checks (PLAT-26).
    fn start(&mut self, client: &mut Client) -> Result<(), String> {
        client.capture_cursor(true);
        Ok(())
    }

    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        client.begin_frame();
        client.input.sample(false);
        let pressed_now = client.input.map().pressed(PLAYER, PRESSED.id) && !self.pressed;
        if pressed_now {
            self.pressed = true;
        }
        // The canvas's textures come back by themselves after a recovery; the fixture only
        // marks when it happened.
        if client.take_device_lost().is_some() {
            self.recovered_at = Some(self.drawn);
        }
        let canvas = client.features.canvas()?.clone();
        let frame = self.frame_now();
        // The frame after the recovery that logs its counts, and the one that draws the key,
        // check their own pixels (VER-40).
        let recovered_check = self
            .recovered_at
            .is_some_and(|at| self.drawn + 1 == at + CHECK_AFTER_RECOVERY);
        if recovered_check {
            check_frame(client, &frame, "recovered");
        }
        if pressed_now {
            check_frame(client, &frame, "key");
        }
        canvas.submit(frame);
        client.render_2d(None)?;
        self.drawn += 1;
        if pressed_now {
            // This frame drew the marker's new state (RHI-34).
            euc_client::console_line(&format!(
                "euc: the key reached the game (frame {})",
                self.drawn
            ));
        }
        if cfg!(target_arch = "wasm32") && !self.lost && self.drawn == LOSE_AFTER {
            log_frames(client, self.drawn);
            self.lost = true;
            client
                .renderer
                .device()
                .simulate_loss("the web smoke's drill (RHI-34)");
        }
        if self
            .recovered_at
            .is_some_and(|at| self.drawn == at + CHECK_AFTER_RECOVERY)
        {
            log_frames(client, self.drawn);
        }
        Ok(true)
    }
}

/// Logs the frames drawn, the device's validation-error count, then each error, for the smoke
/// (RHI-34).
fn log_frames(client: &Client, drawn: u32) {
    euc_client::console_line(&format!("euc: frames drawn {drawn}"));
    let device = client.renderer.device();
    euc_client::console_line(&format!(
        "euc: validation errors {}",
        device.validation_error_count()
    ));
    for error in device.take_validation_errors() {
        euc_client::console_line(&format!("euc: validation error: {error:?}"));
    }
}

fn main() -> ExitCode {
    let mut desc = ClientDesc::new("Web smoke 2D", "web-smoke-2d").two_d();
    desc.input = Fixture::input();
    desc.frame_checks = true;
    desc.content = Some(euc_client::content_source(
        "WEB_SMOKE_2D_CONTENT",
        concat!(env!("CARGO_MANIFEST_DIR"), "/content"),
    ));
    // The smoke builds this with its own key and signs the package with it (IO-37).
    desc.content_key = euc_client::content_key!();
    // A package in range chunks is read over HTTP once the cells are in; the smoke's
    // `?start-content=none` page fetches the cook's start set first instead, or the whole
    // package when the cook named none (IO-17, IO-20).
    if !start_content_none() {
        desc.start_content = vec![CELLS.to_string()];
    }
    match euc_client::run(desc, Fixture::new) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-smoke-2d: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether the page asks for no start content (`?start-content=none`).
#[cfg(target_arch = "wasm32")]
fn start_content_none() -> bool {
    web_sys::window()
        .and_then(|window| window.location().search().ok())
        .is_some_and(|query| query.contains("start-content=none"))
}

#[cfg(not(target_arch = "wasm32"))]
fn start_content_none() -> bool {
    false
}
