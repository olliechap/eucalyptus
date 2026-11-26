//! Baked outputs written into terrain's source data (PROC-21): height fields into source
//! tiles' heights, masks into layer weights, placements into `FoliagePlacement`s.
//!
//! The writing is terrain's ([`TerrainSourceWriter`]): it replaces only the parts of a tile
//! it wrote itself and that nobody has changed since, so a person's sculpting and painting
//! survive a re-bake. PROC-10's overrides are already applied to the baked sets, so a moved,
//! deleted, replaced or locked placement comes through as the person left it. Terrain never
//! depends on this crate.

use std::collections::BTreeMap;

use euc_math::{DVec3, WorldPos};
use euc_procgen::Field;
use euc_terrain::{
    foliage_rotation, FoliagePlacement, FoliageType, TerrainLayerId, MAX_FOLIAGE_SCALE,
    MIN_FOLIAGE_SCALE,
};
use euc_terrain_cook::{
    SourceMeta, SourceSamples, SourceSet, SourceWriteRecord, SourceWriteReport, TerrainSourceWriter,
};
use euc_world::{CellId, GridDesc};

use crate::sets::{BakedElements, BakedField, BakedSet, FieldKind, FIELD_EXTENSION, SET_EXTENSION};
use crate::{BakeError, BakeResult, BakeSpec, ElementId, TerrainTarget};

/// The file a project keeps a bake's terrain write record in, beside the manifest: the parts
/// of source tiles the bake wrote, so the next bake can tell them from a person's edits.
pub const TERRAIN_RECORD_FILE: &str = "bake.terrain.ron";

/// Where a bake's terrain targets are written.
#[derive(Clone, Copy, Debug)]
pub struct TerrainWrite<'a> {
    /// The world's grid.
    pub grid: GridDesc,
    /// The resolution of the tiles the bake writes, 129 or 513.
    pub tile_resolution: u16,
    /// The world's source tiles and their metas as they are now, hand edits and all.
    pub sources: &'a SourceSet,
    pub meta: &'a BTreeMap<CellId, SourceMeta>,
    /// The world's foliage types, which placements name by template.
    pub foliage_types: &'a [FoliageType],
    /// The record the last write of this bake left ([`TERRAIN_RECORD_FILE`]); `None` the
    /// first time, when the bake owns nothing and only adds.
    pub previous: Option<&'a SourceWriteRecord>,
}

/// Why a baked placement did not become a foliage placement.
#[derive(Clone, PartialEq, Debug)]
pub enum FoliageIssue {
    /// No foliage type has the name the template maps to.
    UnknownTemplate {
        element: ElementId,
        template: String,
    },
    /// The scale is outside what a foliage instance stores (1/16 to 15.9).
    Scale { element: ElementId, scale: f32 },
}

/// What writing a bake into terrain made.
#[derive(Clone, Debug)]
pub struct TerrainBake {
    pub sources: SourceSet,
    pub meta: BTreeMap<CellId, SourceMeta>,
    /// To keep as [`TERRAIN_RECORD_FILE`] for the next write.
    pub record: SourceWriteRecord,
    /// The baked placements as terrain placements, in the bake file's output order and each
    /// set's canonical order. The caller adds them to its hand placements
    /// (`FoliageScatter::with_placements`).
    pub foliage: Vec<FoliagePlacement>,
    pub report: SourceWriteReport,
    pub foliage_issues: Vec<FoliageIssue>,
}

/// How bake samples land on terrain's source lattice.
struct Lattice {
    /// Bake samples per terrain sample.
    step: i64,
    /// The bake sample of terrain sample 0 (the world's minimum corner).
    origin: i64,
    /// The last terrain sample in the world on each axis.
    last: i64,
    resolution: u16,
}

impl Lattice {
    /// Terrain sample `g` is bake sample `g · step + origin`, exactly, or the lattices do not
    /// meet and the write is refused: no resampling, so no interpolation choice moves a height.
    fn new(grid: &GridDesc, resolution: u16, resolution_m: f32) -> Result<Self, BakeError> {
        let res = f64::from(resolution_m);
        let q = f64::from(resolution) - 1.0;
        let spacing = grid.leaf_size_m / q;
        let step = spacing / res;
        let origin = grid.world_half_extent_m / res;
        let whole = |v: f64| v.is_finite() && v.fract() == 0.0 && v.abs() < 9.0e15;
        if !(step >= 1.0 && whole(step) && step * res == spacing) {
            return Err(BakeError::Terrain(format!(
                "terrain samples are {spacing} m apart, which is not a whole number of the bake's {res} m samples"
            )));
        }
        if !(whole(origin) && origin * res == grid.world_half_extent_m) {
            return Err(BakeError::Terrain(format!(
                "the world's edge at {} m is not on the bake's {res} m lattice",
                -grid.world_half_extent_m
            )));
        }
        Ok(Self {
            step: step as i64,
            origin: -(origin as i64),
            last: i64::from(grid.cells_per_side(0)) * (i64::from(resolution) - 1),
            resolution,
        })
    }

    /// The terrain samples a field holds, with each one's value, or `None` when it holds none.
    fn samples<T>(&self, field: &Field, value: impl Fn(f32) -> T) -> Option<SourceSamples<T>> {
        let rect = field.rect();
        let (end_x, end_z) = rect.end();
        // Terrain samples g with x ≤ g·step + origin < end.
        let first = |start: i64| {
            let a = start - self.origin;
            (a.div_euclid(self.step) + i64::from(a.rem_euclid(self.step) != 0)).max(0)
        };
        let last = |end: i64| ((end - 1 - self.origin).div_euclid(self.step)).min(self.last);
        let (gx0, gx1) = (first(rect.x), last(end_x));
        let (gz0, gz1) = (first(rect.z), last(end_z));
        if gx1 < gx0 || gz1 < gz0 {
            return None;
        }
        let (w, h) = ((gx1 - gx0 + 1) as u32, (gz1 - gz0 + 1) as u32);
        let mut values = Vec::with_capacity(w as usize * h as usize);
        for gz in gz0..=gz1 {
            for gx in gx0..=gx1 {
                values.push(value(
                    field.at(gx * self.step + self.origin, gz * self.step + self.origin),
                ));
            }
        }
        Some(SourceSamples {
            resolution: self.resolution,
            x: gx0,
            z: gz0,
            w,
            h,
            values,
        })
    }
}

/// A mask's weight as a layer weight: 0 to 1 onto 0 to 255, rounded; `NaN` is 0.
fn weight(v: f32) -> u8 {
    if v.is_nan() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn terrain_err(err: impl std::fmt::Display) -> BakeError {
    BakeError::Terrain(err.to_string())
}

impl BakeResult {
    /// Writes the outputs `spec` gives a terrain target into terrain's sources, from this
    /// bake's own files (so a cache hit writes too). Refuses a spec that is not this bake's, a
    /// bake lattice that does not land on terrain's, and sources the writer refuses; what the
    /// writer left alone, and placements with no foliage type, are in the report.
    pub fn write_terrain(
        &self,
        spec: &BakeSpec,
        write: &TerrainWrite<'_>,
    ) -> Result<TerrainBake, BakeError> {
        if spec.name != self.manifest.bake {
            return Err(BakeError::Terrain(format!(
                "the bake file is `{}`, but these files are `{}`'s",
                spec.name, self.manifest.bake
            )));
        }
        let mut writer: Option<TerrainSourceWriter> = None;
        let mut lattice: Option<Lattice> = None;
        let mut foliage = Vec::new();
        let mut foliage_issues = Vec::new();
        for output in &spec.outputs {
            let Some(target) = &output.terrain else {
                continue;
            };
            let extension = match target {
                TerrainTarget::Foliage { .. } => SET_EXTENSION,
                _ => FIELD_EXTENSION,
            };
            let path = format!("{}.{extension}", output.name);
            let file = self.file(&path).ok_or_else(|| {
                BakeError::Terrain(format!("the bake has no file `{path}` to write"))
            })?;
            match target {
                TerrainTarget::Heights | TerrainTarget::Layer(_) => {
                    let field = BakedField::decode(&file.bytes)?;
                    let want = match target {
                        TerrainTarget::Heights => FieldKind::Height,
                        _ => FieldKind::Mask,
                    };
                    if field.kind != want {
                        return Err(BakeError::Terrain(format!(
                            "`{path}` is a {:?} field, not a {want:?} field",
                            field.kind
                        )));
                    }
                    if lattice.is_none() {
                        lattice = Some(Lattice::new(
                            &write.grid,
                            write.tile_resolution,
                            field.resolution_m,
                        )?);
                    }
                    let lattice = lattice.as_ref().expect("set above");
                    let w = match writer.take() {
                        Some(w) => w,
                        None => {
                            TerrainSourceWriter::new(write.grid, write.tile_resolution, &spec.name)
                                .map_err(terrain_err)?
                        }
                    };
                    writer = Some(match target {
                        TerrainTarget::Heights => match lattice.samples(&field.field, |v| v) {
                            Some(s) => w.heights(s).map_err(terrain_err)?,
                            None => w,
                        },
                        TerrainTarget::Layer(id) => match lattice.samples(&field.field, weight) {
                            Some(s) => w.layer(TerrainLayerId(*id), s).map_err(terrain_err)?,
                            None => w,
                        },
                        TerrainTarget::Foliage { .. } => unreachable!("fields only"),
                    });
                }
                TerrainTarget::Foliage { templates } => {
                    let text = std::str::from_utf8(&file.bytes)
                        .map_err(|_| BakeError::Format(format!("`{path}` is not UTF-8")))?;
                    let BakedElements::Placements(placements) = BakedSet::from_ron(text)?.elements
                    else {
                        return Err(BakeError::Terrain(format!(
                            "`{path}` does not hold placements"
                        )));
                    };
                    let names: BTreeMap<&str, &str> = templates
                        .iter()
                        .map(|(t, f)| (t.as_str(), f.as_str()))
                        .collect();
                    for p in &placements {
                        let name = names
                            .get(p.template.as_str())
                            .copied()
                            .unwrap_or(&p.template);
                        let Some(type_index) =
                            write.foliage_types.iter().position(|t| t.name == name)
                        else {
                            foliage_issues.push(FoliageIssue::UnknownTemplate {
                                element: p.id,
                                template: p.template.clone(),
                            });
                            continue;
                        };
                        if !(MIN_FOLIAGE_SCALE..=MAX_FOLIAGE_SCALE).contains(&p.scale) {
                            foliage_issues.push(FoliageIssue::Scale {
                                element: p.id,
                                scale: p.scale,
                            });
                            continue;
                        }
                        let up = p.up.map(f64::from);
                        foliage.push(FoliagePlacement {
                            type_index: type_index as u16,
                            position: WorldPos(DVec3::new(p.pos[0], p.pos[1], p.pos[2])),
                            rotation: foliage_rotation(f64::from(p.yaw), up, 1.0),
                            scale: p.scale,
                        });
                    }
                }
            }
        }

        let (sources, meta, record, report) = match writer {
            Some(writer) => {
                let out = writer
                    .write(write.sources, write.meta, write.previous)
                    .map_err(terrain_err)?;
                (out.sources, out.meta, out.record, out.report)
            }
            None => (
                write.sources.clone(),
                write.meta.clone(),
                write
                    .previous
                    .cloned()
                    .unwrap_or_else(|| SourceWriteRecord::empty(&spec.name)),
                SourceWriteReport::default(),
            ),
        };
        Ok(TerrainBake {
            sources,
            meta,
            record,
            foliage,
            report,
            foliage_issues,
        })
    }
}

#[cfg(test)]
mod tests {
    use euc_procgen::GridRect;

    use super::*;

    fn grid() -> GridDesc {
        GridDesc::new(128.0, 3, 3, 64.0).expect("grid")
    }

    #[test]
    fn bake_samples_land_on_terrain_samples_or_are_refused() {
        // 1 m terrain samples: a 1 m and a 0.5 m bake land; 2 m and 0.3 m do not.
        let one = Lattice::new(&grid(), 129, 1.0).expect("lands");
        assert_eq!((one.step, one.origin, one.last), (1, -512, 1024));
        let half = Lattice::new(&grid(), 129, 0.5).expect("lands");
        assert_eq!((half.step, half.origin), (2, -1024));
        assert!(Lattice::new(&grid(), 129, 2.0).is_err());
        assert!(Lattice::new(&grid(), 129, 0.3).is_err());
        // Hero tiles are 0.25 m apart.
        assert_eq!(Lattice::new(&grid(), 513, 0.25).expect("lands").step, 1);

        // A field from world -2 m to 3 m at 0.5 m: terrain samples 510 to 515 (world -2 to 3).
        let field = Field::from_fn(GridRect::new(-4, 0, 11, 1), |x, _| x as f32);
        let s = half.samples(&field, |v| v).expect("some");
        assert_eq!((s.x, s.z, s.w, s.h), (510, 512, 6, 1));
        assert_eq!(s.values, vec![-4.0, -2.0, 0.0, 2.0, 4.0, 6.0]);
        // Outside the world: nothing.
        let outside = Field::from_fn(GridRect::new(-5000, 0, 10, 1), |_, _| 0.0);
        assert!(one.samples(&outside, |v| v).is_none());
    }

    #[test]
    fn mask_weights_round_onto_bytes() {
        assert_eq!(weight(0.0), 0);
        assert_eq!(weight(1.0), 255);
        assert_eq!(weight(0.5), 128);
        assert_eq!(weight(-3.0), 0);
        assert_eq!(weight(7.0), 255);
        assert_eq!(weight(f32::NAN), 0);
    }
}
