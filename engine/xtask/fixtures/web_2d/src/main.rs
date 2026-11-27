//! The browser smoke's fixture (VER-31): a 2D game that draws four flat quadrants on the pixel
//! canvas with a marker square in the middle. The marker is red until the right arrow reaches the
//! game, then green, so a screenshot shows both that the game draws and that the page's key
//! input arrives. Nothing moves with time, so the frame is the same on every machine. Its colour
//! cells are a texture in its content package (IO-16), which `xtask web --smoke` writes and serves
//! beside the page, so the frame also shows the package was fetched, mounted and read. It asks
//! for mouse look at start, so the smoke can see a click lock the pointer.

use std::process::ExitCode;

use euc_client::{Client, ClientDesc, Game, InputDesc, PLAYER};
use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
use euc_platform::KeyCode;
use euc_renderer::{CanvasFrame, CanvasQuad, CanvasTexture};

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

struct Fixture {
    texture: CanvasTexture,
    pressed: bool,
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
        if client.input.map().pressed(PLAYER, PRESSED.id) {
            self.pressed = true;
        }
        let canvas = client.features.canvas()?.clone();
        canvas.submit(self.frame_now());
        client.render_2d(None)?;
        Ok(true)
    }
}

fn main() -> ExitCode {
    let mut desc = ClientDesc::new("Web smoke 2D", "web-smoke-2d").two_d();
    desc.input = Fixture::input();
    desc.content = Some(euc_client::content_source(
        "WEB_SMOKE_2D_CONTENT",
        concat!(env!("CARGO_MANIFEST_DIR"), "/content"),
    ));
    match euc_client::run(desc, Fixture::new) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-smoke-2d: {e}");
            ExitCode::FAILURE
        }
    }
}
