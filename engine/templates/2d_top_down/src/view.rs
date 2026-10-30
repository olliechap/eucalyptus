//! The game's window: the map, the walker and a status line on the pixel canvas, with a follow
//! camera. It steps its own [`Sim`] from its own fixed-tick clock and draws the walker between
//! ticks. Move with WASD, the arrows, the D-pad or the left stick; Esc, or Start, quits.

use std::path::PathBuf;

use euc_client::{Client, Game, InputDesc, PLAYER, QUIT};
use euc_gameplay_topdown::{world_to_px, Dir8, FollowCamera2d};
use euc_input::{Binding, Control, InputAction, InputContext, Modifier, Trigger};
use euc_kernel::{AppDesc, TickClock};
use euc_math::Vec2;
use euc_platform::{KeyCode, PadButton, Side};
use euc_renderer::{
    BitmapFont, CanvasFrame, CanvasQuad, CanvasTexture, DirectionOrder, SpriteSheet,
};

use crate::sim::{Sim, MAP_CELLS, OPEN, SLOW, TILE_M, WALL};
use crate::SEED;

/// Moves the walker.
pub const MOVE: InputAction = InputAction::axis2d("player.move");

/// The canvas's size, in its own pixels.
pub const CANVAS: (u32, u32) = (320, 180);
/// Canvas pixels per metre: one 16-pixel tile per map cell.
pub const PX_PER_M: f32 = 16.0;
/// A map cell's size on the canvas.
const TILE_PX: u32 = 16;
/// A walker frame's size; its anchor is its centre.
const SPRITE_PX: u32 = 16;

/// The walker's body colour, which the view test looks for.
pub const BODY: [u8; 4] = [236, 178, 86, 255];
const NOSE: [u8; 4] = [255, 240, 200, 255];
const TILE_COLOURS: [(u8, [u8; 4], [u8; 4]); 3] = [
    (OPEN, [86, 98, 82, 255], [80, 92, 77, 255]),
    (WALL, [52, 54, 64, 255], [40, 42, 50, 255]),
    (SLOW, [104, 86, 60, 255], [96, 79, 55, 255]),
];

fn composite(up: KeyCode, down: KeyCode, left: KeyCode, right: KeyCode) -> Control {
    Control::Composite2D {
        up: Box::new(Control::Key(up)),
        down: Box::new(Control::Key(down)),
        left: Box::new(Control::Key(left)),
        right: Box::new(Control::Key(right)),
    }
}

/// The map's tiles in one texture, one 16-pixel tile per cell value, each lightly checked.
fn tile_rgba() -> Vec<u8> {
    let width = TILE_PX * TILE_COLOURS.len() as u32;
    let mut rgba = Vec::with_capacity((width * TILE_PX * 4) as usize);
    for y in 0..TILE_PX {
        for x in 0..width {
            let (_, light, dark) = TILE_COLOURS[(x / TILE_PX) as usize];
            let edge = x % TILE_PX == 0 || y == 0;
            rgba.extend_from_slice(if edge { &dark } else { &light });
        }
    }
    rgba
}

/// The walker's sheet: one frame per facing, rows in [`Dir8::ALL`] order (east first, then
/// clockwise as seen, y down). A round body with a nose on the side it faces.
fn walker_rgba() -> Vec<u8> {
    let rows = Dir8::ALL.len() as u32;
    let mut rgba = vec![0u8; (SPRITE_PX * SPRITE_PX * rows * 4) as usize];
    let c = SPRITE_PX as i32 / 2;
    for (row, dir) in Dir8::ALL.iter().enumerate() {
        let v = dir.vector();
        let nose = (c + (v.x * 5.0) as i32, c + (v.y * 5.0) as i32);
        for y in 0..SPRITE_PX as i32 {
            for x in 0..SPRITE_PX as i32 {
                let body = (x - c).pow(2) + (y - c).pow(2) <= 25;
                let tip = (x - nose.0).pow(2) + (y - nose.1).pow(2) <= 2;
                let colour = if tip {
                    NOSE
                } else if body {
                    BODY
                } else {
                    continue;
                };
                let p = ((row as i32 * SPRITE_PX as i32 + y) * SPRITE_PX as i32 + x) as usize * 4;
                rgba[p..p + 4].copy_from_slice(&colour);
            }
        }
    }
    rgba
}

/// The game in its window, as a [`Game`]. With a screenshot path it draws one frame offscreen,
/// saves it and quits.
pub struct View {
    sim: Sim,
    clock: TickClock,
    camera: FollowCamera2d,
    tiles: CanvasTexture,
    walker: SpriteSheet,
    font: BitmapFont,
    shot: Option<PathBuf>,
}

impl View {
    /// What the game reads from input: `move` from WASD, the arrows, the D-pad and the left
    /// stick, and Esc or Start to quit.
    pub fn input() -> InputDesc {
        let bind = |action: &InputAction, control| Binding::new(action.id, control, Trigger::Down);
        let pad = Control::Composite2D {
            up: Box::new(Control::Gamepad(PadButton::DPadUp)),
            down: Box::new(Control::Gamepad(PadButton::DPadDown)),
            left: Box::new(Control::Gamepad(PadButton::DPadLeft)),
            right: Box::new(Control::Gamepad(PadButton::DPadRight)),
        };
        InputDesc {
            actions: vec![MOVE, QUIT],
            contexts: vec![InputContext::new("play", 10)
                .bind(bind(
                    &MOVE,
                    composite(KeyCode::W, KeyCode::S, KeyCode::A, KeyCode::D),
                ))
                .bind(bind(
                    &MOVE,
                    composite(KeyCode::Up, KeyCode::Down, KeyCode::Left, KeyCode::Right),
                ))
                .bind(bind(&MOVE, pad))
                .bind(bind(&MOVE, Control::PadStick(Side::Left)).with(Modifier::PlayerStick))
                .bind(bind(&QUIT, Control::Key(KeyCode::Escape)))
                .bind(bind(&QUIT, Control::Gamepad(PadButton::Start)))],
        }
    }

    /// Makes the sim and uploads the tiles, the walker's sheet and the debug font.
    pub fn new(client: &mut Client) -> Result<Self, String> {
        let canvas = client.features.canvas()?;
        let tile_width = TILE_PX * TILE_COLOURS.len() as u32;
        let tiles = canvas.add_texture(tile_width, TILE_PX, tile_rgba())?;
        let rows = Dir8::ALL.len() as u32;
        let texture = canvas.add_texture(SPRITE_PX, SPRITE_PX * rows, walker_rgba())?;
        let walker = SpriteSheet::new(
            texture,
            [SPRITE_PX, SPRITE_PX * rows],
            [SPRITE_PX, SPRITE_PX],
            rows,
            DirectionOrder {
                first: 0.0,
                clockwise: true,
            },
            [SPRITE_PX as i32 / 2, SPRITE_PX as i32 / 2],
        )?;
        let font = BitmapFont::debug(canvas)?;
        let clock = TickClock::new(AppDesc::default().tick_rate).map_err(|e| e.to_string())?;
        let sim = Sim::new(SEED);
        let map = Vec2::new(MAP_CELLS.0 as f32, MAP_CELLS.1 as f32) * TILE_M;
        let camera = FollowCamera2d {
            center: sim.walker.pos,
            dead_zone: Vec2::new(1.5, 1.0),
            smoothing: 8.0,
            view: Vec2::new(CANVAS.0 as f32 / PX_PER_M, CANVAS.1 as f32 / PX_PER_M),
            bounds: Some((Vec2::ZERO, map)),
        };
        let mut view = Self {
            sim,
            clock,
            camera,
            tiles,
            walker,
            font,
            shot: None,
        };
        // Start framed: the bounds hold the camera inside the map from the first frame.
        view.camera.update(view.sim.walker.pos, 1.0);
        Ok(view)
    }

    /// Draws one frame offscreen to `path` and quits, when `path` is given. The client must be
    /// offscreen.
    pub fn with_shot(mut self, path: Option<PathBuf>) -> Self {
        self.shot = path;
        self
    }

    /// The sim the window steps.
    pub fn sim(&self) -> &Sim {
        &self.sim
    }

    /// The walker's sheet row for its facing.
    pub fn walker_row(&self) -> u32 {
        let facing = self.sim.walker.facing;
        Dir8::ALL.iter().position(|d| *d == facing).unwrap_or(0) as u32
    }

    /// The walker's anchor on the canvas, between the last two ticks.
    pub fn walker_px(&self) -> [i32; 2] {
        let at = world_to_px(self.sim.presented(self.clock.alpha()), PX_PER_M);
        let origin = self.camera.origin_px(PX_PER_M);
        [at[0] - origin[0], at[1] - origin[1]]
    }

    /// The canvas for this frame.
    pub fn canvas_frame(&self) -> CanvasFrame {
        let (w, h) = CANVAS;
        let mut frame = CanvasFrame::new(w, h);
        let origin = self.camera.origin_px(PX_PER_M);
        let tile = TILE_PX as i32;
        let first = [origin[0].div_euclid(tile), origin[1].div_euclid(tile)];
        for row in first[1]..=first[1] + h as i32 / tile + 1 {
            for col in first[0]..=first[0] + w as i32 / tile + 1 {
                let value = self.sim.world.value((col, row));
                let Some(index) = TILE_COLOURS.iter().position(|(v, _, _)| *v == value) else {
                    continue;
                };
                let src = [index as u32 * TILE_PX, 0, TILE_PX, TILE_PX];
                let dst = [col * tile - origin[0], row * tile - origin[1]];
                frame.push(CanvasQuad::new(self.tiles, src, dst));
            }
        }
        frame.push(self.walker.quad(0, self.walker_row(), 0, self.walker_px()));
        let pos = self.sim.walker.pos;
        let status = format!("tick {}  x {:.1}  y {:.1}", self.sim.tick, pos.x, pos.y);
        for quad in self.font.quads(&status, 4, 4, [1.0, 1.0, 1.0, 1.0]) {
            frame.push(quad);
        }
        frame
    }

    /// Steps the sim for `dt` seconds of play with the player's `wish`, x right and y down, and
    /// moves the camera after the walker.
    pub fn advance(&mut self, client: &mut Client, wish: Vec2, dt: f32) {
        let due = self.clock.advance(f64::from(dt));
        let ticks = client.play_ticks(due);
        let tick_dt = self.clock.tick_dt() as f32;
        for _ in 0..ticks {
            self.sim.step(wish, tick_dt);
        }
        let target = self.sim.presented(self.clock.alpha());
        self.camera.update(target, f64::from(dt));
    }
}

impl Game for View {
    fn frame(&mut self, client: &mut Client) -> Result<bool, String> {
        let canvas = client.features.canvas()?.clone();
        if let Some(path) = self.shot.take() {
            canvas.submit(self.canvas_frame());
            client.render_2d(Some(&path))?;
            println!("shot {}", path.display());
            return Ok(false);
        }
        let dt = client.begin_frame();
        client.input.sample(false);
        let map = client.input.map();
        if map.pressed(PLAYER, QUIT.id) {
            return Ok(false);
        }
        // Input's y points up; the map's points down.
        let axis = map.axis2d(PLAYER, MOVE.id);
        self.advance(client, Vec2::new(axis.x, -axis.y), dt);
        canvas.submit(self.canvas_frame());
        client.render_2d(None)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_client::ClientDesc;
    use euc_renderer::canvas_to_window;

    #[test]
    fn the_view_draws_offscreen() {
        let mut desc = ClientDesc::new("Template", "template").two_d();
        desc.width = 640;
        desc.height = 360;
        desc.offscreen = true;
        desc.input = View::input();
        let mut client = Client::headless(desc).unwrap();
        let mut view = View::new(&mut client).unwrap();
        // Two seconds east: the walker moves, the camera follows, and it faces east.
        for _ in 0..120 {
            view.advance(&mut client, Vec2::new(1.0, 0.0), 1.0 / 60.0);
        }
        assert!(view.sim().tick >= 119);
        assert_eq!(view.sim().walker.facing, Dir8::E);
        assert_eq!(view.walker_row(), view.walker.direction_for([1.0, 0.0]));
        let frame = view.canvas_frame();
        client.features.canvas().unwrap().submit(frame.clone());
        client.render_2d(None).unwrap();
        assert!(client.renderer.device().take_validation_errors().is_empty());
        let (w, h, rgba) = client.capture().unwrap();
        // Just behind the walker's centre is its body, where `world_to_px` puts it.
        let at = view.walker_px();
        let pixel = [at[0] as f32 - 1.5, at[1] as f32 + 0.5];
        let [x, y] = canvas_to_window(&frame, w, h, pixel);
        let i = ((y as u32 * w + x as u32) * 4) as usize;
        assert_eq!(rgba[i..i + 3], BODY[..3], "at canvas {at:?}");
        assert!((0..CANVAS.0 as i32).contains(&at[0]) && (0..CANVAS.1 as i32).contains(&at[1]));
    }
}
