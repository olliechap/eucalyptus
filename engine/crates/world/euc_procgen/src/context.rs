//! What a node may depend on besides its inputs and parameters.

use euc_math::{mix64, HashRng, Rng, StreamId};

use crate::{GridRect, NodeStableId, TileKey};

/// Whether a run is a bake or happens while a game plays.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EvalMode {
    /// Tools and the cook farm: every node may run.
    Offline,
    /// A running game: only `runtime_allowed` nodes, within `budget_us` of worker time.
    Runtime { budget_us: u32 },
}

/// Everything a node may depend on besides its inputs. No other source of nondeterminism
/// exists: a node that reads only this, its parameters and its inputs gives the same bytes on
/// every machine.
#[derive(Clone, Debug, PartialEq)]
pub struct GenContext {
    /// The root seed of the graph run.
    pub seed: u64,
    /// The samples this evaluation must produce.
    pub region: GridRect,
    /// The tile being evaluated; `None` in global mode.
    pub tile: Option<TileKey>,
    /// Metres between lattice samples.
    pub resolution_m: f32,
    pub mode: EvalMode,
}

/// Separates the tile stream of a global evaluation from every real tile's.
const GLOBAL_STREAM: u64 = 0x676c_6f62_616c_5f5f;

impl GenContext {
    /// The seed of everything random `node` does in this run: the root seed mixed with the
    /// node's stable id and nothing else, so adding, removing or re-wiring other nodes never
    /// changes it.
    pub fn node_seed(&self, node: NodeStableId) -> u64 {
        mix64(self.seed ^ mix64(node.0 ^ 0x70_726f_6367_656e))
    }

    /// The sequential stream for `(node, tile)`, never shared between nodes. Its values depend
    /// on the tile, so use it where the output is defined per tile or the node runs in global
    /// mode; a tiled node whose output must not depend on the tiling uses
    /// [`GenContext::hash_rng`] keyed by lattice position.
    pub fn rng(&self, node: NodeStableId) -> Rng {
        let stream = match self.tile {
            Some(tile) => mix64(mix64(tile.x as u64) ^ (tile.z as u64).rotate_left(32)),
            None => GLOBAL_STREAM,
        };
        Rng::stream(self.node_seed(node), StreamId(stream))
    }

    /// Stateless randomness for `node`, keyed by whatever the caller hashes in (a sample's
    /// lattice coordinates, a cell of a scatter grid). The same key gives the same value in
    /// every tile, on any thread, in any order.
    pub fn hash_rng(&self, node: NodeStableId) -> HashRng {
        HashRng::new(self.node_seed(node))
    }

    /// The world rectangle `region` covers on the ground plane: `[x, z]` of its first sample
    /// and of one past its last, in metres.
    pub fn world_bounds(&self) -> ([f64; 2], [f64; 2]) {
        let (x1, z1) = self.region.end();
        (
            GridRect::world(self.region.x, self.region.z, self.resolution_m),
            GridRect::world(x1, z1, self.resolution_m),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(seed: u64, tile: Option<TileKey>) -> GenContext {
        GenContext {
            seed,
            region: GridRect::new(-8, 4, 8, 8),
            tile,
            resolution_m: 0.5,
            mode: EvalMode::Offline,
        }
    }

    fn first(mut rng: Rng) -> [u64; 3] {
        [rng.next_u64(), rng.next_u64(), rng.next_u64()]
    }

    #[test]
    fn a_stream_is_fixed_by_seed_node_and_tile() {
        let tile = Some(TileKey::new(3, -2));
        let base = first(ctx(7, tile).rng(NodeStableId(11)));
        assert_eq!(base, first(ctx(7, tile).rng(NodeStableId(11))));
        assert_ne!(base, first(ctx(8, tile).rng(NodeStableId(11))));
        assert_ne!(base, first(ctx(7, tile).rng(NodeStableId(12))));
        assert_ne!(
            base,
            first(ctx(7, Some(TileKey::new(-2, 3))).rng(NodeStableId(11)))
        );
        assert_ne!(base, first(ctx(7, None).rng(NodeStableId(11))));
    }

    #[test]
    fn hash_rng_ignores_the_tile() {
        let stream = StreamId::from_name("test");
        let a = ctx(7, Some(TileKey::new(0, 0))).hash_rng(NodeStableId(5));
        let b = ctx(7, Some(TileKey::new(9, 9))).hash_rng(NodeStableId(5));
        assert_eq!(a.u64(1, 2, stream), b.u64(1, 2, stream));
        let other = ctx(7, None).hash_rng(NodeStableId(6));
        assert_ne!(a.u64(1, 2, stream), other.u64(1, 2, stream));
    }

    #[test]
    fn world_bounds_follow_the_lattice() {
        let (min, max) = ctx(0, None).world_bounds();
        assert_eq!(min, [-4.0, 2.0]);
        assert_eq!(max, [0.0, 6.0]);
    }
}
