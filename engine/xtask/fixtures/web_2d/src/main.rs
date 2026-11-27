//! The browser smoke's fixture (VER-31): a 2D game that draws four flat quadrants on the pixel
//! canvas with a marker square in the middle. The marker is red until the right arrow reaches the
//! game, then green, so a screenshot shows both that the game draws and that the page's key
//! input arrives. Nothing moves with time, so the frame is the same on every machine. It loads
//! no content, and asks for mouse look at start, so the smoke can see a click lock the pointer.
//! `xtask web --smoke` builds and plays it.

use std::process::ExitCode;

use euc_client::{Client, ClientDesc, Game, InputDesc, PLAYER};
use euc_input::{Binding, Control, InputAction, InputContext, Trigger};
use euc_platform::KeyCode;
use euc_renderer::{CanvasFrame, CanvasQuad, CanvasTexture};

/// The canvas's size, in its own pixels.
const CANVAS: (u32, u32) = (320, 180);
/// The side of one colour cell in the texture, and of the marker.
const CELL: u32 = 16;
/// The texture's cells, left to right: the four quadrants, then the marker before and after.
const COLOURS: [[u8; 4]; 6] = [
    [32, 64, 160, 255],
    [224, 200, 64, 255],
    [48, 160, 96, 255],
    [200, 72, 160, 255],
    [255, 0, 0, 255],
    [0, 255, 0, 255],
];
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
        let width = CELL * COLOURS.len() as u32;
        let mut rgba = Vec::with_capacity((width * CELL * 4) as usize);
        for _ in 0..CELL {
            for x in 0..width {
                rgba.extend_from_slice(&COLOURS[(x / CELL) as usize]);
            }
        }
        let texture = client.features.canvas()?.add_texture(width, CELL, rgba)?;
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
    match euc_client::run(desc, Fixture::new) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("web-smoke-2d: {e}");
            ExitCode::FAILURE
        }
    }
}
