use euc_math::Vec2;
use euc_nav::GridCell;
use euc_tilemap::{CollisionWorld, Moved};

/// What [`Walker`](crate::Walker) and [`ArcadeCar`](crate::ArcadeCar) ask of the world they move
/// through (GAME-34). [`CollisionWorld`] answers it from its cell grid and blockers; a game that
/// collides another way (free polygons, a physics world) implements it for its own type. Every
/// query runs on the fixed tick, so an implementation must be deterministic: the same inputs give
/// the same bits on every machine.
pub trait TopDownWorld {
    /// Moves a circle of `radius` at `pos` by `delta` and returns where it ends. The contract the
    /// movers rely on: the circle never ends inside anything solid; `blocked` is true when the
    /// move did not reach `pos + delta`; `normal`, when given, is the unit normal of the last
    /// contact, pointing out of what was hit; a zero `delta` returns `pos` unblocked. The movers
    /// split a move into at most 1024 pieces of at most 16 radii, so a `delta` is longer than 16
    /// radii only when one tick's move is longer than 16,384 radii.
    fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved;
    /// The speed multiplier for a body whose centre is at `pos` (1 is full speed, 0 stops it).
    fn ground_speed(&self, pos: Vec2) -> f32;
}

/// A [`TopDownWorld`] with planning cells, for [`GridPathFollower`](crate::GridPathFollower):
/// the cells NAV-14's grid search runs over and what crossing each costs.
pub trait TopDownGrid: TopDownWorld {
    /// The planning cell that holds `pos`.
    fn cell_at(&self, pos: Vec2) -> GridCell;
    /// The centre of a planning cell.
    fn cell_center(&self, cell: GridCell) -> Vec2;
    /// What crossing a cell costs a path; `None` keeps paths out.
    fn path_cost(&self, cell: GridCell) -> Option<f32>;
    /// The cheapest cost any cell has, so the planner's heuristic stays admissible; 0 or less
    /// turns the heuristic off.
    fn min_path_cost(&self) -> f32;
}

impl TopDownWorld for CollisionWorld {
    fn move_circle(&self, pos: Vec2, radius: f32, delta: Vec2) -> Moved {
        CollisionWorld::move_circle(self, pos, radius, delta)
    }

    fn ground_speed(&self, pos: Vec2) -> f32 {
        self.class_at(pos).speed
    }
}

impl TopDownGrid for CollisionWorld {
    fn cell_at(&self, pos: Vec2) -> GridCell {
        CollisionWorld::cell_at(self, pos)
    }

    fn cell_center(&self, cell: GridCell) -> Vec2 {
        CollisionWorld::cell_center(self, cell)
    }

    fn path_cost(&self, cell: GridCell) -> Option<f32> {
        CollisionWorld::path_cost(self, cell)
    }

    fn min_path_cost(&self) -> f32 {
        let classes = self.classes();
        let min = (0..=255u8)
            .filter_map(|v| classes.get(v).path_cost)
            .filter(|c| c.is_finite() && *c >= 0.0)
            .fold(f32::INFINITY, f32::min);
        if min.is_finite() {
            min
        } else {
            0.0
        }
    }
}
