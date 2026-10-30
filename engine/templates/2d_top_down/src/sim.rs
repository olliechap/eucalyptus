//! The game's simulation: a walker on a map made from a seed. It steps on the fixed tick, holds
//! no client or GPU type, and gives the same run for the same seed and inputs on every machine:
//! the map is made with integer hashing only, and movement is `euc_gameplay_topdown`'s.

use euc_gameplay_topdown::{Dir8, Walker, WalkerParams};
use euc_math::Vec2;
use euc_tilemap::{CellClass, CellClasses, CellGrid, CollisionWorld};

/// The size of one map cell, in metres.
pub const TILE_M: f32 = 1.0;
/// The map's size, in cells.
pub const MAP_CELLS: (u32, u32) = (40, 24);
/// The cell the walker starts on. Its row and column are kept open across the map.
pub const SPAWN_CELL: (u32, u32) = (20, 12);
/// The slow-ground patch's size, in cells.
pub const SLOW_PATCH: (u32, u32) = (6, 4);

/// Cell values: open ground, a wall and slow ground at half speed.
pub const OPEN: u8 = 0;
pub const WALL: u8 = 1;
pub const SLOW: u8 = 2;

/// How the walker moves, in metres and seconds.
pub const WALKER: WalkerParams = WalkerParams {
    max_speed: 4.0,
    accel: 24.0,
    brake: 32.0,
    radius: 0.3,
};

/// One cell in this many, away from the open row and column, is a wall block.
const BLOCK_ONE_IN: u64 = 14;

/// What each cell value means.
pub fn classes() -> CellClasses {
    let mut classes = CellClasses::new();
    classes
        .set(OPEN, CellClass::OPEN)
        .set(WALL, CellClass::SOLID)
        .set(
            SLOW,
            CellClass {
                speed: 0.5,
                path_cost: Some(2.0),
                ..CellClass::OPEN
            },
        );
    classes
}

/// A 64-bit mix of `seed` and two numbers (SplitMix64's finaliser).
fn hash(seed: u64, a: u64, b: u64) -> u64 {
    let mut z = seed
        .wrapping_add(a.wrapping_mul(0x9e37_79b9_7f4a_7c15))
        .wrapping_add(b.wrapping_mul(0xbf58_476d_1ce4_e5b9));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The greybox map made from `seed`: walls round the border, scattered wall blocks, and one
/// patch of slow ground. The spawn row and column stay open, so the walker can always move.
pub fn map(seed: u64) -> CellGrid {
    let (w, h) = MAP_CELLS;
    let (pw, ph) = SLOW_PATCH;
    let mut grid = CellGrid::filled(w, h, OPEN);
    let patch_col = 2 + (hash(seed, 1, 0) % u64::from(w - pw - 4)) as u32;
    let patch_row = 2 + (hash(seed, 2, 0) % u64::from(h - ph - 4)) as u32;
    let in_patch = |col: u32, row: u32| {
        (patch_col..patch_col + pw).contains(&col) && (patch_row..patch_row + ph).contains(&row)
    };
    for row in 0..h {
        for col in 0..w {
            let border = col == 0 || row == 0 || col == w - 1 || row == h - 1;
            let value = if border {
                WALL
            } else if in_patch(col, row) {
                SLOW
            } else if col != SPAWN_CELL.0
                && row != SPAWN_CELL.1
                && hash(seed, u64::from(col), u64::from(row)).is_multiple_of(BLOCK_ONE_IN)
            {
                WALL
            } else {
                OPEN
            };
            grid.set(col as i32, row as i32, value);
        }
    }
    grid
}

/// The walker on its map, stepped one fixed tick at a time.
#[derive(Clone, Debug)]
pub struct Sim {
    pub world: CollisionWorld,
    pub walker: Walker,
    /// Where the walker was before the last tick, for drawing between ticks.
    pub prev: Vec2,
    /// Ticks stepped.
    pub tick: u64,
}

impl Sim {
    /// The greybox map made from `seed` (border walls, blocks, a patch of slow ground), with
    /// the walker on the spawn cell facing south.
    pub fn new(seed: u64) -> Sim {
        let world = CollisionWorld::single(classes(), TILE_M, map(seed), WALL);
        let spawn = world.cell_center((SPAWN_CELL.0 as i32, SPAWN_CELL.1 as i32));
        Sim {
            world,
            walker: Walker::new(spawn, Dir8::S),
            prev: spawn,
            tick: 0,
        }
    }

    /// One fixed tick: `wish` is the `move` action's `axis2d` value, x right and y down.
    pub fn step(&mut self, wish: Vec2, dt: f32) {
        self.prev = self.walker.pos;
        self.walker.step(&WALKER, wish, dt, &self.world);
        self.tick += 1;
    }

    /// The walker between the last two ticks, for the camera and drawing: `alpha` 0 is the
    /// tick before the last, 1 the last.
    pub fn presented(&self, alpha: f32) -> Vec2 {
        self.prev.lerp(self.walker.pos, alpha.clamp(0.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn run(sim: &mut Sim, wish: Vec2, ticks: u32) {
        for _ in 0..ticks {
            sim.step(wish, DT);
        }
    }

    #[test]
    fn walker_crosses_open_ground() {
        let mut sim = Sim::new(1);
        let start = sim.walker.pos;
        run(&mut sim, Vec2::new(-1.0, 0.0), 60);
        assert!(start.x - sim.walker.pos.x > 1.5, "{:?}", sim.walker.pos);
        assert_eq!(sim.walker.pos.y, start.y);
        assert_eq!(sim.walker.facing, Dir8::W);
        assert_eq!(sim.tick, 60);
    }

    #[test]
    fn walls_stop_the_walker() {
        for seed in 0..8 {
            let mut sim = Sim::new(seed);
            // Ten seconds east along the open row ends against the border wall.
            run(&mut sim, Vec2::new(1.0, 0.0), 600);
            let wall = (MAP_CELLS.0 - 1) as f32 * TILE_M;
            let x = sim.walker.pos.x;
            assert!(x <= wall - WALKER.radius + 1e-3, "seed {seed}: {x}");
            assert!(x > wall - WALKER.radius - 0.05, "seed {seed}: {x}");
        }
    }

    #[test]
    fn slow_ground_slows_the_walker() {
        let mut sim = Sim::new(3);
        let (w, h) = MAP_CELLS;
        let corner = (0..h as i32)
            .flat_map(|row| (0..w as i32).map(move |col| (col, row)))
            .find(|cell| sim.world.value(*cell) == SLOW)
            .unwrap();
        let mut slow = sim.clone();
        slow.walker = Walker::new(slow.world.cell_center(corner), Dir8::E);
        run(&mut slow, Vec2::new(1.0, 0.0), 30);
        run(&mut sim, Vec2::new(1.0, 0.0), 30);
        assert!(
            (slow.walker.vel.x - WALKER.max_speed * 0.5).abs() < 1e-3,
            "{:?}",
            slow.walker.vel
        );
        assert!(
            sim.walker.vel.x > WALKER.max_speed * 0.9,
            "{:?}",
            sim.walker.vel
        );
    }

    #[test]
    fn the_same_seed_makes_the_same_run() {
        let script = |tick: u32| Dir8::ALL[(tick / 50) as usize % 8].vector() * 0.8;
        let mut a = Sim::new(7);
        let mut b = Sim::new(7);
        for tick in 0..600 {
            a.step(script(tick), DT);
            b.step(script(tick), DT);
            assert_eq!(a.walker.pos.x.to_bits(), b.walker.pos.x.to_bits());
            assert_eq!(a.walker.pos.y.to_bits(), b.walker.pos.y.to_bits());
        }
        assert_ne!(a.walker.pos, Sim::new(7).walker.pos, "the script moves");
        let cells = |seed| {
            let sim = Sim::new(seed);
            (0..MAP_CELLS.1 as i32)
                .flat_map(|row| (0..MAP_CELLS.0 as i32).map(move |col| (col, row)))
                .map(|cell| sim.world.value(cell))
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(7), cells(7));
        assert_ne!(cells(7), cells(8), "another seed makes another map");
    }
}
