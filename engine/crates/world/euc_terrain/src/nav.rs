//! Terrain as the navmesh builder's ground (TERR-11): a leaf tile as a grid of heights with
//! each quad's area, steepness and holes, in plain numbers. Navigation reads it as data; the
//! two crates never name each other.

use euc_math::{DVec3, WorldPos};
use euc_reflect::settings::{SettingValue, Values};
use euc_world::{CellId, GridDesc};

use crate::{HeightfieldTile, Terrain, TerrainLayer};

/// What a layer is to navigation. The bake maps each to one of the project's nav areas.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
pub enum TerrainNavArea {
    /// Plain ground.
    #[default]
    Ground,
    Road,
    Sidewalk,
    Grass,
    Water,
}

impl TerrainNavArea {
    /// The area's number in a [`NavQuad`]: 0 to 4, in the order the areas are declared.
    pub const fn code(self) -> u8 {
        self as u8
    }

    pub const fn from_code(code: u8) -> Option<TerrainNavArea> {
        Some(match code {
            0 => TerrainNavArea::Ground,
            1 => TerrainNavArea::Road,
            2 => TerrainNavArea::Sidewalk,
            3 => TerrainNavArea::Grass,
            4 => TerrainNavArea::Water,
            _ => return None,
        })
    }
}

/// One quad of a [`TerrainNavGrid`]: its area in the low six bits and
/// [`NavQuad::STEEP_BIT`], or [`NavQuad::HOLE`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NavQuad(pub u8);

impl NavQuad {
    /// The quad is cut out: there is no ground.
    pub const HOLE: NavQuad = NavQuad(0xFF);
    /// Set when the quad rises more than the configured grade.
    pub const STEEP_BIT: u8 = 0x40;

    pub fn new(area: TerrainNavArea, steep: bool) -> NavQuad {
        NavQuad(area.code() | if steep { Self::STEEP_BIT } else { 0 })
    }

    pub fn is_hole(self) -> bool {
        self == Self::HOLE
    }

    pub fn is_steep(self) -> bool {
        !self.is_hole() && self.0 & Self::STEEP_BIT != 0
    }

    /// The quad's area; `None` for a hole or a byte that is not a quad this build writes.
    pub fn area(self) -> Option<TerrainNavArea> {
        if self.is_hole() {
            return None;
        }
        TerrainNavArea::from_code(self.0 & 0x3F)
    }
}

/// How a tile becomes a nav grid.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TerrainNavConfig {
    /// `terrain.nav_steep_grade_pct`: a quad rising more than this many metres per 100 m is
    /// marked steep.
    pub steep_grade_pct: f32,
}

impl Default for TerrainNavConfig {
    fn default() -> Self {
        TerrainNavConfig {
            steep_grade_pct: 60.0,
        }
    }
}

impl TerrainNavConfig {
    /// Reads the config from a game's resolved settings, keeping the default where the value
    /// is missing or outside its declared range.
    pub fn from_values(values: &Values) -> TerrainNavConfig {
        let mut out = TerrainNavConfig::default();
        if let Some(v) = values
            .get("terrain.nav_steep_grade_pct")
            .and_then(SettingValue::as_f64)
            .filter(|v| (5.0..=200.0).contains(v))
        {
            out.steep_grade_pct = v as f32;
        }
        out
    }
}

/// A leaf tile as the navmesh builder wants it. `n` is `resolution`, `q` is `n - 1`.
///
/// Sample `(i, j)` is `i` steps along X and `j` along Z from `origin`; a quad is two
/// triangles split along the diagonal from `(i + 1, j)` to `(i, j + 1)`, as everywhere in
/// terrain.
#[derive(Clone, PartialEq, Debug)]
pub struct TerrainNavGrid {
    pub cell: CellId,
    /// The cell's minimum corner; its `y` is the world height `heights` are measured from.
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub resolution: u16,
    /// `n * n` heights above `origin.y` in metres, row-major (Z rows). Each is a whole
    /// number of the tile's height steps, which `f32` holds exactly.
    pub heights: Vec<f32>,
    /// `q * q` quads, row-major.
    pub quads: Vec<NavQuad>,
}

impl HeightfieldTile {
    /// The tile as a nav grid on `grid`, with each quad's area from its dominant layer in
    /// `layers`. A quad whose layer is not in the table, or a tile with no layers, is
    /// [`TerrainNavArea::Ground`].
    pub fn nav_grid(
        &self,
        grid: &GridDesc,
        layers: &[TerrainLayer],
        config: &TerrainNavConfig,
    ) -> TerrainNavGrid {
        let n = usize::from(self.resolution());
        let q = n - 1;
        let step = self.height_scale_m() as f32;
        let heights: Vec<f32> = self
            .heights()
            .iter()
            .map(|h| f32::from(*h) * step)
            .collect();
        // Each of the tile's layer slots, looked up once.
        let slot_area: Vec<TerrainNavArea> = self
            .layer_ids()
            .iter()
            .map(|id| {
                layers
                    .iter()
                    .find(|layer| layer.id == *id)
                    .map_or(TerrainNavArea::Ground, |layer| layer.nav_area)
            })
            .collect();
        // Rise over run, squared, against the grade squared: no trigonometry, so the same
        // quads are steep on every machine.
        let run = f64::from(self.spacing_m());
        let grade = f64::from(config.steep_grade_pct) / 100.0;
        let limit = grade * grade * run * run;
        let material = self.quad_material();
        let mut quads = Vec::with_capacity(q * q);
        for j in 0..q {
            for i in 0..q {
                if self.is_hole(i as u16, j as u16) {
                    quads.push(NavQuad::HOLE);
                    continue;
                }
                let h = |di: usize, dj: usize| f64::from(heights[(j + dj) * n + i + di]);
                let (h00, h10, h01, h11) = (h(0, 0), h(1, 0), h(0, 1), h(1, 1));
                let rise = |a: f64, b: f64| a * a + b * b;
                let steep =
                    rise(h10 - h00, h01 - h00) > limit || rise(h11 - h01, h11 - h10) > limit;
                let area = slot_area
                    .get(usize::from(material[j * q + i]))
                    .copied()
                    .unwrap_or_default();
                quads.push(NavQuad::new(area, steep));
            }
        }
        let min = self.cell().bounds(grid).min;
        TerrainNavGrid {
            cell: self.cell(),
            origin: WorldPos(DVec3::new(min.0.x, self.height_offset_m(), min.0.z)),
            spacing_m: self.spacing_m(),
            resolution: self.resolution(),
            heights,
            quads,
        }
    }
}

impl Terrain {
    /// The nav grid of a resident leaf tile, with the world's layer table. `None` when the
    /// cell's tile is not resident.
    pub fn nav_grid(&self, cell: CellId, config: &TerrainNavConfig) -> Option<TerrainNavGrid> {
        Some(
            self.tile(cell)?
                .nav_grid(self.grid(), self.layers(), config),
        )
    }

    /// The surface type of the ground under `pos`: the `surface` of the dominant layer of the
    /// quad there, which is the value of physics' `SurfaceType`. `None` where no leaf tile is
    /// resident, over a hole, or where the tile has no layer the world's table knows.
    pub fn surface_at(&self, pos: WorldPos) -> Option<u16> {
        let sample = self.sample(pos);
        if sample.hole {
            return None;
        }
        Some(self.layer(sample.layer?)?.surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::tests::tile_from;
    use crate::{TerrainLayerId, TileParts};

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 4, 64.0).unwrap()
    }

    fn cell(x: u32, y: u32) -> CellId {
        CellId::new(0, x, y, 0).unwrap()
    }

    fn layer(id: u16, area: TerrainNavArea, surface: u16) -> TerrainLayer {
        let mut layer = TerrainLayer::new(TerrainLayerId(id), "layer", [0.5; 3]);
        layer.nav_area = area;
        layer.surface = surface;
        layer
    }

    /// `tile_from`'s tile (layers 3 then 1) with its parts changed.
    fn tile_with(
        height: impl Fn(usize, usize) -> u16,
        change: impl FnOnce(&mut TileParts),
    ) -> HeightfieldTile {
        let mut parts = tile_from(cell(9, 7), 129, height).into_parts();
        change(&mut parts);
        HeightfieldTile::new(parts).unwrap()
    }

    #[test]
    fn the_nav_grid_is_the_sampled_surface() {
        let mut terrain = Terrain::new(grid());
        let tile = tile_from(cell(9, 7), 129, |i, j| ((i * 31 + j * 17) % 97) as u16);
        terrain.insert_tile(tile).unwrap();
        let nav = terrain
            .nav_grid(cell(9, 7), &TerrainNavConfig::default())
            .unwrap();
        assert_eq!(nav.cell, cell(9, 7));
        assert_eq!((nav.resolution, nav.spacing_m), (129, 1.0));
        // Cell (9, 7) of a world from -1024 m: its corner is at (128, -128).
        assert_eq!((nav.origin.0.x, nav.origin.0.z), (128.0, -128.0));
        assert_eq!(nav.origin.0.y, -10.0);
        assert_eq!(nav.heights.len(), 129 * 129);
        assert_eq!(nav.quads.len(), 128 * 128);
        for j in 0..129usize {
            for i in 0..129usize {
                let pos = WorldPos(DVec3::new(
                    nav.origin.0.x + i as f64,
                    0.0,
                    nav.origin.0.z + j as f64,
                ));
                let height = nav.origin.0.y + f64::from(nav.heights[j * 129 + i]);
                let tile = terrain.tile(cell(9, 7)).unwrap();
                assert_eq!(Some(height), tile.height(i as u16, j as u16), "({i}, {j})");
                // The far edges belong to the neighbouring cells, which are not resident.
                if i < 128 && j < 128 {
                    assert_eq!(height, terrain.sample(pos).height_m, "({i}, {j})");
                }
            }
        }
        assert!(terrain
            .nav_grid(cell(1, 1), &TerrainNavConfig::default())
            .is_none());
    }

    #[test]
    fn quads_take_their_layers_area() {
        // Slot 0 is layer 3, slot 1 is layer 1.
        let tile = tile_with(
            |_, _| 0,
            |parts| {
                parts.quad_material[5] = 1;
                parts.quad_material[128 * 3 + 2] = 1;
            },
        );
        let layers = [
            layer(1, TerrainNavArea::Road, 7),
            layer(3, TerrainNavArea::Grass, 2),
        ];
        let nav = tile.nav_grid(&grid(), &layers, &TerrainNavConfig::default());
        for (at, quad) in nav.quads.iter().enumerate() {
            let want = if at == 5 || at == 128 * 3 + 2 {
                TerrainNavArea::Road
            } else {
                TerrainNavArea::Grass
            };
            assert_eq!(quad.area(), Some(want), "quad {at}");
            assert!(!quad.is_steep() && !quad.is_hole());
        }
        // A layer the table lacks, and a tile with no layers, are plain ground.
        let nav = tile.nav_grid(&grid(), &layers[..1], &TerrainNavConfig::default());
        assert_eq!(nav.quads[0].area(), Some(TerrainNavArea::Ground));
        assert_eq!(nav.quads[5].area(), Some(TerrainNavArea::Road));
        let bare = tile_with(|_, _| 0, |parts| parts.layer_ids.clear());
        let nav = bare.nav_grid(&grid(), &layers, &TerrainNavConfig::default());
        assert!(nav
            .quads
            .iter()
            .all(|quad| *quad == NavQuad::new(TerrainNavArea::Ground, false)));
    }

    #[test]
    fn steep_quads_are_flagged_at_the_grade() {
        // One step is 1/16 m and a quad is 1 m: 8 steps a quad along X is a 50% grade, 10 is
        // 62.5%. Columns from 64 on climb at 10 steps.
        let tile = tile_with(
            |i, _| {
                if i <= 64 {
                    (i * 8) as u16
                } else {
                    (512 + (i - 64) * 10) as u16
                }
            },
            |_| {},
        );
        let nav = tile.nav_grid(&grid(), &[], &TerrainNavConfig::default());
        for j in [0usize, 77, 127] {
            for i in 0..128usize {
                assert_eq!(nav.quads[j * 128 + i].is_steep(), i >= 64, "({i}, {j})");
            }
        }
        // Exactly at the grade is not steep; just under it is.
        let at = TerrainNavConfig {
            steep_grade_pct: 62.5,
        };
        assert!(!tile.nav_grid(&grid(), &[], &at).quads[100].is_steep());
        let under = TerrainNavConfig {
            steep_grade_pct: 62.0,
        };
        assert!(tile.nav_grid(&grid(), &[], &under).quads[100].is_steep());
        // A quad with one flat and one steep triangle is steep: a single raised corner.
        let spike = tile_with(|i, j| if (i, j) == (11, 11) { 40 } else { 0 }, |_| {});
        let nav = spike.nav_grid(&grid(), &[], &TerrainNavConfig::default());
        let steep: Vec<usize> = (0..128 * 128)
            .filter(|at| nav.quads[*at].is_steep())
            .collect();
        assert_eq!(
            steep,
            vec![10 * 128 + 10, 10 * 128 + 11, 11 * 128 + 10, 11 * 128 + 11]
        );
    }

    #[test]
    fn holes_are_holes() {
        let tile = tile_with(
            |i, _| (i * 12) as u16,
            |parts| {
                let bit = 128 * 4 + 9;
                parts.holes[bit / 8] |= 1 << (bit % 8);
            },
        );
        let nav = tile.nav_grid(&grid(), &[], &TerrainNavConfig::default());
        let holes: Vec<usize> = (0..128 * 128)
            .filter(|at| nav.quads[*at].is_hole())
            .collect();
        assert_eq!(holes, vec![128 * 4 + 9]);
        let hole = nav.quads[128 * 4 + 9];
        assert_eq!((hole.area(), hole.is_steep()), (None, false));
        assert!(nav.quads[0].is_steep());
    }

    #[test]
    fn quad_bytes_round_trip() {
        for code in 0..5u8 {
            let area = TerrainNavArea::from_code(code).unwrap();
            assert_eq!(area.code(), code);
            for steep in [false, true] {
                let quad = NavQuad::new(area, steep);
                assert_eq!((quad.area(), quad.is_steep()), (Some(area), steep));
                assert!(!quad.is_hole());
            }
        }
        assert_eq!(TerrainNavArea::from_code(5), None);
        assert_eq!(NavQuad(0x3F).area(), None);
    }

    #[test]
    fn the_config_reads_its_setting() {
        let mut values = Values::new();
        assert_eq!(
            TerrainNavConfig::from_values(&values),
            TerrainNavConfig::default()
        );
        assert_eq!(TerrainNavConfig::default().steep_grade_pct, 60.0);
        values.set("terrain.nav_steep_grade_pct", SettingValue::Float(35.0));
        assert_eq!(TerrainNavConfig::from_values(&values).steep_grade_pct, 35.0);
        // Out of range keeps the default.
        values.set("terrain.nav_steep_grade_pct", SettingValue::Float(900.0));
        assert_eq!(
            TerrainNavConfig::from_values(&values),
            TerrainNavConfig::default()
        );
    }

    #[test]
    fn surface_at_is_the_dominant_layers_surface() {
        let mut terrain = Terrain::new(grid());
        let tile = tile_with(
            |_, _| 0,
            |parts| {
                // The quad at (2, 3) is layer 1, and the one at (4, 3) is cut out.
                parts.quad_material[128 * 3 + 2] = 1;
                let bit = 128 * 3 + 4;
                parts.holes[bit / 8] |= 1 << (bit % 8);
            },
        );
        terrain.insert_tile(tile).unwrap();
        let at = |x: f64, z: f64| WorldPos(DVec3::new(128.0 + x, 50.0, -128.0 + z));
        // No layer table yet.
        assert_eq!(terrain.surface_at(at(0.5, 0.5)), None);
        terrain
            .set_layers(vec![
                layer(1, TerrainNavArea::Road, 7),
                layer(3, TerrainNavArea::Grass, 2),
            ])
            .unwrap();
        assert_eq!(terrain.surface_at(at(0.5, 0.5)), Some(2));
        assert_eq!(terrain.surface_at(at(2.5, 3.5)), Some(7));
        assert_eq!(terrain.surface_at(at(4.5, 3.5)), None, "a hole");
        assert_eq!(terrain.surface_at(at(-300.0, 0.0)), None, "no tile");
        // A table without the quad's layer.
        terrain
            .set_layers(vec![layer(1, TerrainNavArea::Road, 7)])
            .unwrap();
        assert_eq!(terrain.surface_at(at(0.5, 0.5)), None);
    }
}
