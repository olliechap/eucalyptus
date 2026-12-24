//! Wetness, puddles and snow on the CPU side (ENV-09): the parameters shaders and effects
//! read, the clipmap's place in the world, and what of it the GPU still has to take.
//!
//! `euc_weather` keeps the surface around the camera in a [`WetnessClipmap`]; a client inserts
//! and centres it with [`follow_wetness`]. The feature copies the rows that changed out of it
//! in `extract` ([`ClipCopy`]), and `wetness_gpu.rs` uploads and draws them.

use euc_ecs::World;
use euc_math::WorldPos;
use euc_weather::{
    ClipLevel, SurfaceSample, SurfaceWetness, WeatherGrid, WetnessClipmap, WetnessModel,
    CLIPMAP_LEVELS, CLIPMAP_SIDE, CLIPMAP_TEXEL_M,
};

const SIDE: usize = CLIPMAP_SIDE as usize;

/// The weather on the ground at the main view's eye, for shaders and effects (environment spec,
/// "Weather on surfaces"). The rates are for effects such as rain particles; until VFX reads
/// them itself a game copies them into its weather drive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WetnessParams {
    /// Open ground's wetness at the eye, 0 dry to 1 soaked.
    pub global: f32,
    /// The puddle level at which water starts to show, 0 to 1
    /// ([`crate::EnvironmentHandle::set_puddle_threshold`]).
    pub puddle_threshold: f32,
    /// Millimetres an hour falling as rain; 0 while it snows.
    pub rain_rate_mmph: f32,
    /// Millimetres an hour of water falling as snow, at or below the wetness model's
    /// `snow_below_c`; 0 while it rains.
    pub snow_rate_mmph: f32,
    /// Open ground's snow at the eye, as a share of the model's `snow_cap_m`.
    pub snow_cover: f32,
}

impl Default for WetnessParams {
    /// Dry ground under clear air, with the default puddle threshold, 0.4.
    fn default() -> Self {
        Self {
            global: 0.0,
            puddle_threshold: 0.4,
            rain_rate_mmph: 0.0,
            snow_rate_mmph: 0.0,
            snow_cover: 0.0,
        }
    }
}

/// Centres the world's wetness clipmap on `eye`, inserting it first when the world has
/// [`SurfaceWetness`] and no clipmap yet. Without `SurfaceWetness` it does nothing.
///
/// Call it each frame before the simulation ticks, on a client: the weather tick then fills
/// what the move brought in before the renderer reads it. Never call it on a server, which
/// reads `SurfaceWetness` itself and keeps no clipmap; gameplay never reads the clipmap.
pub fn follow_wetness(world: &mut World, eye: WorldPos) {
    if world.resource::<SurfaceWetness>().is_none() {
        return;
    }
    if world.resource::<WetnessClipmap>().is_none() {
        world.insert_resource(WetnessClipmap::new());
    }
    if let Some(clipmap) = world.resource_mut::<WetnessClipmap>() {
        clipmap.set_centre(eye);
    }
}

/// The ground and the air at `eye`: the parameters with `puddle_threshold` as given, and the
/// open-sky sample as the clipmap packs one (wetness, puddle, snow).
pub(crate) fn open_sky(
    world: &World,
    eye: WorldPos,
    puddle_threshold: f32,
) -> (WetnessParams, [u8; 3]) {
    let wetness = world.resource::<SurfaceWetness>();
    let model = wetness.map_or_else(WetnessModel::default, |w| *w.model());
    let ground = wetness.map_or_else(SurfaceSample::default, |w| w.sample_coarse(eye));
    let snow_cover = if model.snow_cap_m > 0.0 {
        (ground.snow_m / model.snow_cap_m).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (mut rain, mut snow) = (0.0, 0.0);
    if let Some(grid) = world.resource::<WeatherGrid>() {
        let air = grid.sample(eye);
        let rate = air.precip_mm_per_h.max(0.0);
        if air.temperature_c <= model.snow_below_c {
            snow = rate;
        } else {
            rain = rate;
        }
    }
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    (
        WetnessParams {
            global: ground.wetness,
            puddle_threshold,
            rain_rate_mmph: rain,
            snow_rate_mmph: snow,
            snow_cover,
        },
        [byte(ground.wetness), byte(ground.puddle), byte(snow_cover)],
    )
}

/// Whether a clipmap texel holds water or snow; its mud is not drawn.
fn wet(texel: &[u8; 4]) -> bool {
    texel[0] | texel[1] | texel[2] != 0
}

/// One level as the GPU holds it, or is about to.
#[derive(Clone, Debug)]
pub(crate) struct LevelCopy {
    /// The clipmap's revision these texels and `min_texel` were copied at; 0 is none yet.
    revision: u64,
    pub min_texel: [i64; 2],
    /// Empty until the first copy.
    pub texels: Vec<[u8; 4]>,
    /// Rows copied since the last upload.
    changed: [bool; SIDE],
    wet_rows: [bool; SIDE],
}

impl Default for LevelCopy {
    fn default() -> Self {
        Self {
            revision: 0,
            min_texel: [0; 2],
            texels: Vec::new(),
            changed: [false; SIDE],
            wet_rows: [false; SIDE],
        }
    }
}

impl LevelCopy {
    /// Takes the rows of `level` that differ and its place together, and only when its
    /// revision moved: a clipmap whose centre moved holds another place's texels in the band
    /// that came in until a refresh fills them, and a refresh is what moves the revision. A
    /// clipmap put in place of another one at the same revision is therefore seen at its next
    /// refresh, which the weather tick gives every level within half a second.
    fn take(&mut self, level: &ClipLevel<'_>) {
        if level.revision == self.revision {
            return;
        }
        self.revision = level.revision;
        self.min_texel = level.min_texel;
        let fresh = self.texels.is_empty();
        if fresh {
            self.texels.resize(SIDE * SIDE, [0; 4]);
        }
        let held_rows = self.texels.as_chunks_mut::<SIDE>().0.iter_mut();
        let rows = held_rows.zip(level.texels.as_chunks::<SIDE>().0);
        for (row, (held, now)) in rows.enumerate() {
            if fresh || held != now {
                *held = *now;
                self.changed[row] = true;
                self.wet_rows[row] = now.iter().any(wet);
            }
        }
    }

    /// Whether the level holds anything: before the clipmap's first refresh it does not, and
    /// the coarser levels and the open-sky sample stand in for it.
    pub fn filled(&self) -> bool {
        self.revision != 0
    }

    /// The changed rows as runs `(first, count)`, cleared; every row when `all`.
    pub fn take_runs(&mut self, all: bool) -> Vec<(u32, u32)> {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        if self.texels.is_empty() {
            return runs;
        }
        for (row, changed) in self.changed.iter_mut().enumerate() {
            if !std::mem::take(changed) && !all {
                continue;
            }
            match runs.last_mut() {
                Some((first, count)) if *first + *count == row as u32 => *count += 1,
                _ => runs.push((row as u32, 1)),
            }
        }
        runs
    }
}

/// The clipmap as last copied out of the world, with the open-sky sample beyond it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ClipCopy {
    pub levels: [LevelCopy; CLIPMAP_LEVELS],
    /// Wetness, puddle and snow of open ground at the eye.
    pub open_sky: [u8; 3],
}

impl ClipCopy {
    pub fn take(&mut self, clipmap: &WetnessClipmap, open_sky: [u8; 3]) {
        self.open_sky = open_sky;
        for (index, held) in self.levels.iter_mut().enumerate() {
            if let Some(level) = clipmap.level(index) {
                held.take(&level);
            }
        }
    }

    /// Whether nothing anywhere holds water or snow.
    pub fn dry(&self) -> bool {
        self.open_sky == [0; 3]
            && !self
                .levels
                .iter()
                .any(|l| l.wet_rows.iter().any(|wet| *wet))
    }
}

/// The middle of the clipmap's finest level: the eye it was centred on, within 1/8 of the level.
pub(crate) fn clipmap_centre(clipmap: &WetnessClipmap) -> Option<WorldPos> {
    let level = clipmap.level(0)?;
    let middle = |min: i64| (min + i64::from(CLIPMAP_SIDE) / 2) as f64 * CLIPMAP_TEXEL_M[0];
    Some(WorldPos(euc_math::DVec3::new(
        middle(level.min_texel[0]),
        0.0,
        middle(level.min_texel[1]),
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(texels: &[[u8; 4]], min_x: i64, revision: u64) -> ClipLevel<'_> {
        ClipLevel {
            texel_m: 1.0,
            min_texel: [min_x, 0],
            texels,
            revision,
        }
    }

    #[test]
    fn a_level_is_copied_only_when_its_revision_moves() {
        let mut texels = vec![[0u8; 4]; SIDE * SIDE];
        let mut held = LevelCopy::default();
        held.take(&level(&texels, 0, 0));
        assert!(!held.filled() && held.take_runs(false).is_empty());
        held.take(&level(&texels, 0, 1));
        assert!(held.filled());
        assert_eq!(held.take_runs(false), [(0, 256)], "the first copy is whole");
        // Mud alone is a change, and is not wet.
        texels[5 * SIDE + 3] = [0, 0, 0, 9];
        texels[6 * SIDE] = [1, 0, 0, 0];
        texels[200 * SIDE + 255] = [0, 0, 7, 0];
        held.take(&level(&texels, 40, 1));
        assert_eq!(held.min_texel, [0, 0], "a move without a refresh waits");
        assert!(held.take_runs(false).is_empty());
        held.take(&level(&texels, 40, 2));
        assert_eq!(held.min_texel, [40, 0]);
        let wet: Vec<usize> = (0..SIDE).filter(|r| held.wet_rows[*r]).collect();
        assert_eq!(wet, [6, 200]);
        assert_eq!(held.take_runs(false), [(5, 2), (200, 1)]);
        assert!(held.take_runs(false).is_empty());
        assert_eq!(held.take_runs(true), [(0, 256)]);
    }
}
