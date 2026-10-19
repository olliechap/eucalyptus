//! The overworld: the map the player walks on, its neighbours, its people and signs, warps,
//! ledges and wild grass, on a 16-pixel grid with `euc_gameplay::grid` movement and
//! `euc_tilemap` tiles.

use std::collections::BTreeSet;
use std::rc::Rc;

use euc_gameplay::grid::{Cell, Dir4, Enter, GridEvent, GridMover, GridParams, Wander, WanderAxes};
use euc_math::{Rng, StreamId};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_tilemap::PixelRect;

use crate::data::{GameData, Map, Tileset};
use crate::gfx::{Ink, Palette, Textures};
use crate::input::Pad;
use crate::pack::{flags, paths, Connection, MapObject, Speech};
use crate::sound::{sfx, SoundCue};

/// Cell size in pixels.
pub const CELL: i32 = 16;
/// The player's sprite on screen: four pixels up from the cell, as the original draws.
pub const PLAYER_X: i32 = 64;
pub const PLAYER_Y: i32 = 60;

/// The player walks a cell in 16 ticks at 60 Hz, as the original.
pub fn player_params() -> GridParams {
    GridParams {
        step_ticks: 16,
        turn_ticks: 6,
        bump_ticks: 16,
        jump_ticks_per_cell: 8,
    }
}

fn npc_params() -> GridParams {
    GridParams {
        step_ticks: 16,
        turn_ticks: 0,
        bump_ticks: 8,
        jump_ticks_per_cell: 8,
    }
}

/// A connected map, its tileset, and where its cell (0, 0) is in the current map's cells.
pub type Neighbour = (Rc<Map>, Rc<Tileset>, (i32, i32));

/// A person or thing on the map.
pub struct Actor {
    pub mover: GridMover,
    pub object: MapObject,
    /// Its place in the map's object list, for saves.
    pub index: usize,
    wander: Option<Wander>,
}

/// What the overworld asks the game to do.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldEvent {
    /// The player talked to a person.
    Talk {
        actor: usize,
        speech: Speech,
        text_id: String,
    },
    /// The player read a sign.
    Read { speech: Speech, text_id: String },
    /// A wild creature jumps out.
    Encounter { species: String, level: u32 },
    /// The player opened the start menu.
    Menu,
    /// The player went to another map.
    Entered { map: String },
    /// The player tried to leave by a connection the game blocks (see [`Overworld::block`]).
    Blocked { map: String },
}

/// The overworld.
pub struct Overworld {
    pub map: Rc<Map>,
    pub tileset: Rc<Tileset>,
    pub player: GridMover,
    pub actors: Vec<Actor>,
    /// The outdoor map the player last came from, and its palette index, for `LAST_MAP`
    /// warps and indoor palettes.
    pub last_outdoor: String,
    pub last_outdoor_index: u32,
    /// Objects picked up or gone, as `Map:index`.
    pub gone: BTreeSet<String>,
    /// Objects hidden at the start that a story event has shown, as `Map:index`.
    pub shown: BTreeSet<String>,
    /// Map names the player may not enter by walking (the game lifts the block).
    pub blocked: BTreeSet<String>,
    /// Sounds since the session last took them.
    pub sounds: Vec<SoundCue>,
    neighbours: Vec<Neighbour>,
    /// A step the player takes on their own after a warp (out of a door).
    auto_step: Option<Dir4>,
    tick: u64,
    rng: Rng,
}

impl Overworld {
    /// The overworld on `map`, with the player at `cell`.
    pub fn new(
        data: &GameData,
        map: &str,
        cell: Cell,
        facing: Dir4,
        seed: u64,
    ) -> Result<Self, String> {
        let m = data.map(map)?;
        let tileset = data.tileset(&m.data.tileset)?;
        let mut w = Self {
            last_outdoor: map.to_string(),
            last_outdoor_index: m.data.index,
            map: m,
            tileset,
            player: GridMover::new(cell, facing, player_params()),
            actors: Vec::new(),
            gone: BTreeSet::new(),
            shown: BTreeSet::new(),
            blocked: BTreeSet::new(),
            sounds: Vec::new(),
            neighbours: Vec::new(),
            auto_step: None,
            tick: 0,
            rng: Rng::stream(seed, StreamId(0x574f_524c)),
        };
        w.enter(data, map, cell, facing)?;
        Ok(w)
    }

    /// The map's name.
    pub fn map_name(&self) -> &str {
        &self.map.data.name
    }

    pub fn is_outdoor(&self, data: &GameData) -> bool {
        self.map.data.index < data.index.first_indoor
    }

    /// Moves to `map` with the player at `cell`.
    pub fn enter(
        &mut self,
        data: &GameData,
        map: &str,
        cell: Cell,
        facing: Dir4,
    ) -> Result<(), String> {
        let m = data.map(map)?;
        self.tileset = data.tileset(&m.data.tileset)?;
        if m.data.index < data.index.first_indoor {
            self.last_outdoor = map.to_string();
            self.last_outdoor_index = m.data.index;
        }
        self.map = m;
        self.player.place(cell, facing);
        self.actors = self
            .map
            .data
            .objects
            .iter()
            .enumerate()
            .filter(|(i, o)| {
                let key = format!("{map}:{i}");
                !self.gone.contains(&key) && (!o.hidden || self.shown.contains(&key))
            })
            .map(|(i, o)| {
                let facing = match o.range.as_str() {
                    "UP" => Dir4::Up,
                    "LEFT" => Dir4::Left,
                    "RIGHT" => Dir4::Right,
                    _ => Dir4::Down,
                };
                let wander = (o.movement == "WALK").then(|| {
                    let axes = match o.range.as_str() {
                        "UP_DOWN" => WanderAxes::Vertical,
                        "LEFT_RIGHT" => WanderAxes::Horizontal,
                        _ => WanderAxes::Any,
                    };
                    Wander::new((o.x, o.y), 2, axes, (40, 160), self.rng.next_u64())
                });
                Actor {
                    mover: GridMover::new((o.x, o.y), facing, npc_params()),
                    object: o.clone(),
                    index: i,
                    wander,
                }
            })
            .collect();
        self.neighbours = self
            .map
            .data
            .connections
            .iter()
            .filter_map(|c| {
                let n = data.map(&c.map).ok()?;
                let t = data.tileset(&n.data.tileset).ok()?;
                let origin = neighbour_origin(&self.map, &n, c);
                Some((n, t, origin))
            })
            .collect();
        Ok(())
    }

    /// Hides object `index` of the current map for good (an item picked up).
    pub fn remove_actor(&mut self, actor: usize) {
        if actor < self.actors.len() {
            let a = self.actors.remove(actor);
            self.gone
                .insert(format!("{}:{}", self.map.data.name, a.index));
        }
    }

    /// The cell the player faces.
    pub fn facing_cell(&self) -> Cell {
        self.player.facing.step(self.player.cell, 1)
    }

    /// Whether the player could stand on `cell`: inside the map, on walkable ground, with
    /// nobody there. Bots plan paths with it.
    pub fn walkable(&self, cell: Cell) -> bool {
        self.in_bounds(cell) && self.passable(cell) && self.actor_at(cell).is_none()
    }

    pub fn in_bounds(&self, cell: Cell) -> bool {
        let (w, h) = self.map.cells();
        cell.0 >= 0 && cell.1 >= 0 && cell.0 < w && cell.1 < h
    }

    fn passable(&self, cell: Cell) -> bool {
        self.map
            .foot_tile(cell)
            .is_some_and(|t| self.tileset.set.has(t, flags::PASSABLE))
    }

    fn connection(&self, dir: Dir4) -> Option<&Connection> {
        let name = match dir {
            Dir4::Up => "north",
            Dir4::Down => "south",
            Dir4::Left => "west",
            Dir4::Right => "east",
        };
        self.map.data.connections.iter().find(|c| c.dir == name)
    }

    fn actor_at(&self, cell: Cell) -> Option<usize> {
        self.actors.iter().position(|a| a.mover.occupies(cell))
    }

    fn warp_at(&self, cell: Cell) -> Option<usize> {
        self.map.data.warps.iter().position(|w| (w.x, w.y) == cell)
    }

    /// Whether the player stands on a ledge's top facing over it.
    fn ledge(&self, data: &GameData, dir: Dir4) -> bool {
        let facing = match dir {
            Dir4::Down => "DOWN",
            Dir4::Up => "UP",
            Dir4::Left => "LEFT",
            Dir4::Right => "RIGHT",
        };
        if self.tileset.rules.name != "overworld" {
            return false;
        }
        let (Some(standing), Some(ahead)) = (
            self.map.foot_tile(self.player.cell),
            self.map.foot_tile(dir.step(self.player.cell, 1)),
        ) else {
            return false;
        };
        data.ledges
            .iter()
            .any(|r| r.facing == facing && r.standing == standing && r.ledge == ahead)
    }

    /// One tick: people wander, the player moves or acts. `frozen` stops the player (a text
    /// box is open).
    pub fn tick(
        &mut self,
        data: &GameData,
        pad: &Pad,
        frozen: bool,
    ) -> Result<Option<WorldEvent>, String> {
        self.tick += 1;
        self.tick_actors();
        if frozen {
            return Ok(None);
        }
        if self.player.is_idle() && self.auto_step.is_none() {
            if pad.start_pressed {
                return Ok(Some(WorldEvent::Menu));
            }
            if pad.a_pressed {
                if let Some(e) = self.interact() {
                    return Ok(Some(e));
                }
            }
        }
        // The step out of a door is one step: let go once it has started.
        let intent = match self.auto_step {
            Some(_) if self.player.is_moving() => None,
            Some(dir) => Some(dir),
            None => pad.dir(),
        };
        let mut warp_out: Option<usize> = None;
        let mut blocked_by: Option<String> = None;
        let mut player = self.player.clone();
        let events = {
            let me = &*self;
            let mut can_enter = |cell: Cell, dir: Dir4| -> Enter {
                if !me.in_bounds(cell) {
                    // Off the edge: a connection, or a warp the player stands on (a door mat).
                    if let Some(c) = me.connection(dir) {
                        if me.blocked.contains(&c.map) {
                            blocked_by = Some(c.map.clone());
                            return Enter::Blocked;
                        }
                        return Enter::Walk;
                    }
                    if let Some(w) = me.warp_at(me.player.cell) {
                        warp_out = Some(w);
                    }
                    return Enter::Blocked;
                }
                if me.actor_at(cell).is_some() {
                    return Enter::Blocked;
                }
                if me.ledge(data, dir) {
                    return Enter::Jump { cells: 2 };
                }
                if me.passable(cell) {
                    Enter::Walk
                } else {
                    if dir == Dir4::Down {
                        if let Some(w) = me.warp_at(me.player.cell) {
                            warp_out = Some(w);
                        }
                    }
                    Enter::Blocked
                }
            };
            player.tick(intent, &mut can_enter)
        };
        self.player = player;
        if let Some(map) = blocked_by {
            return Ok(Some(WorldEvent::Blocked { map }));
        }
        if let Some(w) = warp_out {
            return self.warp(data, w).map(Some);
        }
        for e in events {
            match e {
                GridEvent::Bumped(_) => self.sounds.push(SoundCue::Sfx(sfx::COLLISION)),
                GridEvent::Started { jump: true, .. } => {
                    self.sounds.push(SoundCue::Sfx(sfx::LEDGE))
                }
                GridEvent::Arrived { cell, dir } => {
                    self.auto_step = None;
                    if let Some(e) = self.arrived(data, cell, dir)? {
                        return Ok(Some(e));
                    }
                }
                _ => {}
            }
        }
        Ok(None)
    }

    fn tick_actors(&mut self) {
        let player = self.player.clone();
        let (w, h) = self.map.cells();
        for i in 0..self.actors.len() {
            let actor = &mut self.actors[i];
            let intent = match &mut actor.wander {
                Some(wander) => wander.intent(&actor.mover),
                None => None,
            };
            let others: Vec<GridMover> = self
                .actors
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, a)| a.mover.clone())
                .collect();
            let map = &self.map;
            let set = &self.tileset.set;
            self.actors[i].mover.tick(intent, |cell, _| {
                let inside = cell.0 >= 0 && cell.1 >= 0 && cell.0 < w && cell.1 < h;
                let free = !player.occupies(cell) && !others.iter().any(|o| o.occupies(cell));
                let ground = map
                    .foot_tile(cell)
                    .is_some_and(|t| set.has(t, flags::PASSABLE));
                if inside && free && ground {
                    Enter::Walk
                } else {
                    Enter::Blocked
                }
            });
        }
    }

    /// A on what the player faces: a person (across a counter too) or a sign.
    fn interact(&mut self) -> Option<WorldEvent> {
        let mut cell = self.facing_cell();
        let counter = self
            .map
            .foot_tile(cell)
            .is_some_and(|t| self.tileset.set.has(t, flags::COUNTER));
        if counter {
            cell = self.player.facing.step(cell, 1);
        }
        if let Some(i) = self.actor_at(cell) {
            let a = &mut self.actors[i];
            if a.mover.is_idle() {
                a.mover.facing = self.player.facing.opposite();
            }
            return Some(WorldEvent::Talk {
                actor: i,
                speech: a.object.speech.clone(),
                text_id: a.object.text_id.clone(),
            });
        }
        let facing = self.facing_cell();
        self.map
            .data
            .signs
            .iter()
            .find(|s| (s.x, s.y) == facing)
            .map(|s| WorldEvent::Read {
                speech: s.speech.clone(),
                text_id: s.text_id.clone(),
            })
    }

    fn arrived(
        &mut self,
        data: &GameData,
        cell: Cell,
        dir: Dir4,
    ) -> Result<Option<WorldEvent>, String> {
        if !self.in_bounds(cell) {
            let Some(c) = self.connection(dir).cloned() else {
                return Ok(None);
            };
            let next = data.map(&c.map)?;
            let origin = neighbour_origin(&self.map, &next, &c);
            let to = (cell.0 - origin.0, cell.1 - origin.1);
            self.enter(data, &c.map, to, dir)?;
            return Ok(Some(WorldEvent::Entered { map: c.map }));
        }
        if let Some(w) = self.warp_at(cell) {
            let tile = self.map.foot_tile(cell).unwrap_or(0);
            if self.tileset.set.has(tile, flags::DOOR) || self.tileset.set.has(tile, flags::WARP) {
                return self.warp(data, w).map(Some);
            }
        }
        if let Some(t) = self.map.foot_tile(cell) {
            if self.tileset.set.has(t, flags::GRASS) {
                if let Some(enc) = &self.map.data.grass {
                    if self.rng.range_u32(0..256) < enc.rate {
                        // The ten slots' odds out of 256, most likely first.
                        const ODDS: [u32; 10] = [51, 51, 39, 25, 25, 25, 13, 13, 11, 3];
                        let mut roll = self.rng.range_u32(0..256);
                        for (k, odds) in ODDS.iter().enumerate() {
                            if roll < *odds {
                                if let Some((level, species)) = enc.slots.get(k) {
                                    return Ok(Some(WorldEvent::Encounter {
                                        species: species.clone(),
                                        level: *level,
                                    }));
                                }
                            }
                            roll = roll.saturating_sub(*odds);
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    /// Takes warp `index` of the current map.
    pub fn warp(&mut self, data: &GameData, index: usize) -> Result<WorldEvent, String> {
        let warp = self.map.data.warps[index].clone();
        let dest = if warp.dest_map == "LAST_MAP" {
            self.last_outdoor.clone()
        } else {
            data.index
                .names
                .get(&warp.dest_map)
                .cloned()
                .ok_or_else(|| format!("warp to {} which the pack does not have", warp.dest_map))?
        };
        let target = data.map(&dest)?;
        let w = target
            .data
            .warps
            .get(warp.dest_warp.saturating_sub(1) as usize)
            .cloned()
            .ok_or_else(|| format!("{dest} has no warp {}", warp.dest_warp))?;
        // Through a door from outdoors sounds like going in; stairs and mats like going out.
        let door = self
            .map
            .foot_tile(self.player.cell)
            .is_some_and(|t| self.tileset.set.has(t, flags::DOOR));
        let inside = door && self.is_outdoor(data);
        self.sounds.push(SoundCue::Sfx(if inside {
            sfx::GO_INSIDE
        } else {
            sfx::GO_OUTSIDE
        }));
        let facing = self.player.facing;
        self.enter(data, &dest, (w.x, w.y), facing)?;
        // Out of a door, the player steps down off it.
        let tile = self.map.foot_tile((w.x, w.y)).unwrap_or(0);
        if self.tileset.set.has(tile, flags::DOOR) {
            self.player.facing = Dir4::Down;
            self.auto_step = Some(Dir4::Down);
        }
        Ok(WorldEvent::Entered { map: dest })
    }

    /// The player's position in map pixels.
    fn player_px(&self) -> (i32, i32) {
        let (ox, oy) = self.player.pixel_offset(CELL);
        (
            self.player.cell.0 * CELL + ox,
            self.player.cell.1 * CELL + oy,
        )
    }

    /// Draws the map, its neighbours and border, its people and the player.
    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        tex: &mut Textures,
        data: &GameData,
        palette: &Palette,
    ) -> Result<(), String> {
        let (px, py) = self.player_px();
        let view = PixelRect::new(px - PLAYER_X, py - (PLAYER_Y + 4), 160, 144);
        let content = &data.content;
        let set_tex = tex.get(content, &self.tileset.set.image, palette, false)?;
        let draw_tiles = |frame: &mut CanvasFrame,
                          draws: Vec<euc_tilemap::TileDraw>,
                          set: &euc_tilemap::TileSet,
                          t: crate::gfx::Tex| {
            for d in draws {
                if let Some(src) = set.source_rect(d.tile) {
                    frame.push(CanvasQuad::new(t.id, src, [d.x, d.y]));
                }
            }
        };
        // The border, then neighbours, then the map over both.
        if let Some(pattern) = self
            .tileset
            .rules
            .blocks
            .pattern(self.map.data.border_block)
        {
            draw_tiles(
                frame,
                pattern.visible(&self.tileset.set, view, (0, 0), self.tick),
                &self.tileset.set,
                set_tex,
            );
        }
        for (n, t, origin) in &self.neighbours {
            let nt = tex.get(content, &t.set.image, palette, false)?;
            let o = (origin.0 * CELL, origin.1 * CELL);
            draw_tiles(
                frame,
                n.tiles.visible(&t.set, view, o, self.tick),
                &t.set,
                nt,
            );
        }
        draw_tiles(
            frame,
            self.map
                .tiles
                .visible(&self.tileset.set, view, (0, 0), self.tick),
            &self.tileset.set,
            set_tex,
        );
        // People, then the player, four pixels up from their cells.
        let mut sprites: Vec<(&GridMover, &str)> = self
            .actors
            .iter()
            .map(|a| (&a.mover, a.object.sprite.as_str()))
            .collect();
        sprites.push((&self.player, "red"));
        sprites.sort_by_key(|(m, _)| m.cell.1 * CELL + m.pixel_offset(CELL).1);
        for (mover, sheet) in sprites {
            let (ox, oy) = mover.pixel_offset(CELL);
            let x = mover.cell.0 * CELL + ox - view.x;
            let y = mover.cell.1 * CELL + oy - view.y - 4 - mover.jump_height(8);
            if x < -16 || y < -16 || x > 160 || y > 144 {
                continue;
            }
            let t = tex.get(content, &paths::sprite(sheet), palette, true)?;
            let (src, flip) = sprite_frame(mover, t.h);
            frame.push(CanvasQuad::new(t.id, src, [x, y]).flipped_x(flip));
            // Tall grass covers the lower half of whoever stands in it.
            if !mover.is_moving() {
                if let Some(tile) = self.map.foot_tile(mover.cell) {
                    if self.tileset.set.has(tile, flags::GRASS) {
                        let gx = mover.cell.0 * CELL - view.x;
                        let gy = mover.cell.1 * CELL - view.y + 8;
                        for dx in [0, 8] {
                            if let Some(src) = self
                                .tileset
                                .set
                                .source_rect(self.tileset.set.frame(tile, self.tick))
                            {
                                frame.push(CanvasQuad::new(set_tex.id, src, [gx + dx, gy]));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Draws a text box with `rows` at the bottom of the screen.
    pub fn draw_text_box(frame: &mut CanvasFrame, ink: &Ink, rows: &[String], more: bool) {
        ink.frame_box(frame, 0, 12, 19, 17);
        for (i, row) in rows.iter().enumerate() {
            ink.text(frame, row, 1, 14 + i as i32 * 2);
        }
        if more {
            ink.more(frame, 18, 16);
        }
    }
}

/// Where a connected map's cell (0, 0) is, in the current map's cells.
pub fn neighbour_origin(current: &Map, next: &Map, c: &Connection) -> (i32, i32) {
    let (cw, ch) = current.cells();
    let (nw, nh) = next.cells();
    let shift = c.offset * 2;
    match c.dir.as_str() {
        "north" => (shift, -nh),
        "south" => (shift, ch),
        "west" => (-nw, shift),
        _ => (cw, shift),
    }
}

/// Which 16x16 frame of a sprite sheet to draw, and whether to mirror it.
pub fn sprite_frame(m: &GridMover, sheet_h: u32) -> ([u32; 4], bool) {
    let frames = sheet_h / 16;
    let (stand, walk, flip) = match m.facing {
        Dir4::Down => (0, 3, false),
        Dir4::Up => (1, 4, false),
        Dir4::Left => (2, 5, false),
        Dir4::Right => (2, 5, true),
    };
    let walking = (m.is_moving() && m.progress() < 0.5) || m.is_bumping();
    let mut index = if walking && frames >= 6 { walk } else { stand };
    let mut mirror = flip;
    // Walking up or down mirrors every other step.
    if walking && frames >= 6 && matches!(m.facing, Dir4::Up | Dir4::Down) && m.steps() % 2 == 1 {
        mirror = !mirror;
    }
    if index >= frames {
        index = 0;
    }
    ([0, index * 16, 16, 16], mirror)
}
