//! Baked outputs written into terrain's source data (PROC-21): height fields into source
//! tiles' heights, masks into layer weights, placements into `FoliagePlacement`s; and
//! splines into terrain's `SplineRoad`s (PROC-20), styled by tag.
//!
//! The writing is terrain's ([`TerrainSourceWriter`]): it replaces only the parts of a tile
//! it wrote itself and that nobody has changed since, so a person's sculpting and painting
//! survive a re-bake; its spline writer ([`TerrainSplineWriter`]) does the same for roads,
//! and keeps each road's world id across re-bakes. PROC-10's overrides are already applied to the baked sets, so a moved,
//! deleted, replaced or locked placement comes through as the person left it. Terrain never
//! depends on this crate.

use std::collections::BTreeMap;

use euc_math::det::soft;
use euc_math::{DVec3, WorldPos};
use euc_procgen::Field;
use euc_terrain::{
    foliage_rotation, FoliagePlacement, FoliageType, LaneDesc, LaneDirection, LaneKind,
    ProfilePoint, RoadProfile, SplineKind, SplinePoint, SplineRoad, TerrainLayerId,
    MAX_FOLIAGE_SCALE, MAX_SPLINE_BANK_RAD, MIN_FOLIAGE_SCALE,
};
use euc_terrain_cook::{
    RoadCurve, SourceMeta, SourceSamples, SourceSet, SourceWriteRecord, SourceWriteReport,
    SplineWriteReport, TerrainSourceWriter, TerrainSplineWriter,
};
use euc_world::{CellId, GridDesc};

use crate::sets::{
    BakedElements, BakedField, BakedSet, BakedSpline, BakedSplineClass, FieldKind, FIELD_EXTENSION,
    SET_EXTENSION,
};
use crate::{BakeError, BakeResult, BakeSpec, ElementId, RoadStyle, TerrainTarget};

/// Standard gravity, for the bank a turn needs at speed.
pub const GRAVITY_MPS2: f64 = 9.80665;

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
    /// The world's foliage types, which placements name by template: a table with every type at
    /// the place its id says ([`euc_terrain::check_foliage_table`]).
    pub foliage_types: &'a [FoliageType],
    /// The world's splines as they are now, hand ones and the bake's own as people left them
    /// (PROC-20).
    pub splines: &'a [SplineRoad],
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

/// Why a baked spline did not become a terrain road (PROC-20), or not all of one (PROC-32).
#[derive(Clone, PartialEq, Debug)]
pub enum SplineIssue {
    /// No road style in the output is for the spline's tag.
    UnknownTag { element: ElementId, tag: String },
    /// Terrain cannot use the road it makes (`SplineRoad::validate` or `RoadCurve::new`).
    Invalid { element: ElementId, reason: String },
    /// The road is written, but without the parking lanes of its style: with them it needs
    /// `needs_m`, and is `has_m` wide where it is narrowest.
    NoRoomToPark {
        element: ElementId,
        needs_m: f32,
        has_m: f32,
    },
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
    /// The world's splines after the write, ascending by id: the given ones when the bake has
    /// no `Splines` target. The caller keeps them in its world.
    pub splines: Vec<SplineRoad>,
    pub spline_report: SplineWriteReport,
    pub spline_issues: Vec<SplineIssue>,
}

/// The bank at each control point for a turn taken at `speed_mps`: `atan(min(v²/(g·r), e))`
/// with `r` the radius of the circle through the point and its neighbours on the ground
/// plane and `e` the `max_superelevation`, lowering the inside of the turn (positive for a
/// right turn, which lowers the right edge, as terrain's bank does). A straight run and the
/// two ends are 0. Basic operations, square roots and `det::soft::atan64` only, so the banks
/// are the same on every machine.
pub fn superelevation(points: &[[f64; 3]], speed_mps: f32, max_superelevation: f32) -> Vec<f32> {
    let mut banks = vec![0.0f32; points.len()];
    let speed = if speed_mps.is_finite() {
        f64::from(speed_mps.max(0.0))
    } else {
        0.0
    };
    let cap = f64::from(max_superelevation.max(0.0));
    for k in 1..points.len().saturating_sub(1) {
        let (a, b, c) = (points[k - 1], points[k], points[k + 1]);
        let (abx, abz) = (b[0] - a[0], b[2] - a[2]);
        let (bcx, bcz) = (c[0] - b[0], c[2] - b[2]);
        let (cax, caz) = (a[0] - c[0], a[2] - c[2]);
        // The second leg against the first's right, (-dz, dx): above 0 the road turns right.
        let cross = abx * bcz - abz * bcx;
        let lengths = (abx * abx + abz * abz).sqrt()
            * (bcx * bcx + bcz * bcz).sqrt()
            * (cax * cax + caz * caz).sqrt();
        if cross == 0.0 || lengths.is_nan() || lengths <= 0.0 || !cross.is_finite() {
            continue;
        }
        // 1/r = 2·|cross| / (|ab|·|bc|·|ca|).
        let rise = (speed * speed * 2.0 * cross.abs() / (lengths * GRAVITY_MPS2)).min(cap);
        if rise > 0.0 {
            let bank = soft::atan64(rise).min(f64::from(MAX_SPLINE_BANK_RAD)) as f32;
            banks[k] = if cross > 0.0 { bank } else { -bank };
        }
    }
    banks
}

/// What stays free between the outer lane and the parking lane beside it, metres. A parked car
/// needs a straight 6 m, so on the outside of a bend a lane edge to edge with the traffic would
/// have no spots.
const PARKING_GAP_M: f32 = 0.1;
/// A road this much too narrow still holds its parking lanes, metres.
const PARKING_SLACK_M: f32 = 0.01;

/// Whether the road gets its style's parking lanes, or what it needs for them and what it has.
/// A lane runs the whole length, so the narrowest point counts.
fn parking_room(spline: &BakedSpline, style: &RoadStyle) -> Result<bool, (f32, f32)> {
    let drives = spline.class == BakedSplineClass::Road && spline.lanes_each_way > 0;
    if !drives || style.parking_width_m == 0.0 {
        return Ok(false);
    }
    let lanes = f32::from(spline.lanes_each_way) * style.lane_width_m;
    let needs = 2.0 * (lanes + PARKING_GAP_M + style.parking_width_m);
    let has = spline
        .points
        .iter()
        .map(|p| p.width_m)
        .fold(f32::INFINITY, f32::min);
    if has + PARKING_SLACK_M >= needs {
        Ok(true)
    } else {
        Err((needs, has))
    }
}

/// The terrain road a baked spline makes in `style`, its id 0 (the writer assigns ids).
fn road_of(spline: &BakedSpline, style: &RoadStyle, parking: bool) -> SplineRoad {
    let (kind, lane_kind) = match spline.class {
        BakedSplineClass::Road => (SplineKind::Road, Some(LaneKind::Car)),
        BakedSplineClass::Rail => (SplineKind::Rail, Some(LaneKind::Rail)),
        BakedSplineClass::Path => (SplineKind::Path, Some(LaneKind::Sidewalk)),
        BakedSplineClass::River => (SplineKind::River, None),
    };
    let speed = if spline.speed_limit_mps.is_finite() {
        spline.speed_limit_mps.max(0.0)
    } else {
        0.0
    };
    let mut lanes = Vec::new();
    if let Some(lane_kind) = lane_kind {
        let (w, sw) = (style.lane_width_m, style.sidewalk_width_m);
        let n = spline.lanes_each_way;
        let half = f32::from(n) * w;
        // Where the parking lane begins and ends; without one the sidewalk is at the lanes.
        let pw = style.parking_width_m;
        let (park, edge) = if parking {
            (half + PARKING_GAP_M, half + PARKING_GAP_M + pw)
        } else {
            (half, half)
        };
        let lane = |offset_m: f32, width_m: f32, direction, speed_limit_mps, kind| LaneDesc {
            offset_m,
            width_m,
            direction,
            speed_limit_mps,
            kind,
        };
        let sidewalk = |offset_m| lane(offset_m, sw, LaneDirection::Both, 0.0, LaneKind::Sidewalk);
        if sw > 0.0 {
            lanes.push(sidewalk(-(edge + sw * 0.5)));
        }
        if parking {
            let (offset, way) = (-(park + pw * 0.5), LaneDirection::Backward);
            lanes.push(lane(offset, pw, way, speed, LaneKind::Parking));
        }
        for i in (0..n).rev() {
            let offset = -(f32::from(i) + 0.5) * w;
            lanes.push(lane(offset, w, LaneDirection::Backward, speed, lane_kind));
        }
        for i in 0..n {
            let offset = (f32::from(i) + 0.5) * w;
            lanes.push(lane(offset, w, LaneDirection::Forward, speed, lane_kind));
        }
        if parking {
            let (offset, way) = (park + pw * 0.5, LaneDirection::Forward);
            lanes.push(lane(offset, pw, way, speed, LaneKind::Parking));
        }
        if sw > 0.0 {
            lanes.push(sidewalk(edge + sw * 0.5));
        }
    }
    let banks = if style.max_superelevation > 0.0 {
        let points: Vec<[f64; 3]> = spline.points.iter().map(|p| p.pos).collect();
        superelevation(&points, speed, style.max_superelevation)
    } else {
        spline.points.iter().map(|p| p.bank_rad).collect()
    };
    let profile = if style.profile.is_empty() {
        RoadProfile {
            v_length_m: style.v_length_m,
            ..RoadProfile::flat(style.lift_m)
        }
    } else {
        RoadProfile {
            points: style
                .profile
                .iter()
                .map(|p| ProfilePoint {
                    edge: p.edge,
                    offset_m: p.offset_m,
                    height_m: p.height_m,
                    u: p.u,
                })
                .collect(),
            v_length_m: style.v_length_m,
        }
    };
    SplineRoad {
        id: 0,
        kind,
        points: spline
            .points
            .iter()
            .zip(banks)
            .map(|(p, bank_rad)| SplinePoint {
                pos: WorldPos(DVec3::new(p.pos[0], p.pos[1], p.pos[2])),
                width_m: p.width_m,
                bank_rad,
            })
            .collect(),
        profile,
        lanes,
        surface_layer: TerrainLayerId(style.surface_layer),
        shoulder_layer: style.shoulder_layer.map(TerrainLayerId),
        flatten_falloff_m: style.flatten_falloff_m,
        priority: style.priority,
    }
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
        euc_terrain::check_foliage_table(write.foliage_types).map_err(terrain_err)?;
        let mut writer: Option<TerrainSourceWriter> = None;
        let mut lattice: Option<Lattice> = None;
        let mut foliage = Vec::new();
        let mut foliage_issues = Vec::new();
        let mut spline_writer: Option<TerrainSplineWriter> = None;
        let mut spline_issues = Vec::new();
        for output in &spec.outputs {
            let Some(target) = &output.terrain else {
                continue;
            };
            let extension = match target {
                TerrainTarget::Foliage { .. } | TerrainTarget::Splines { .. } => SET_EXTENSION,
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
                        TerrainTarget::Foliage { .. } | TerrainTarget::Splines { .. } => {
                            unreachable!("fields only")
                        }
                    });
                }
                TerrainTarget::Splines { styles } => {
                    let text = std::str::from_utf8(&file.bytes)
                        .map_err(|_| BakeError::Format(format!("`{path}` is not UTF-8")))?;
                    let BakedElements::Splines(splines) = BakedSet::from_ron(text)?.elements else {
                        return Err(BakeError::Terrain(format!(
                            "`{path}` does not hold splines"
                        )));
                    };
                    let mut w = match spline_writer.take() {
                        Some(w) => w,
                        None => TerrainSplineWriter::new(&spec.name).map_err(terrain_err)?,
                    };
                    for spline in &splines {
                        let Some(style) = styles.iter().find(|s| s.tag == spline.tag) else {
                            spline_issues.push(SplineIssue::UnknownTag {
                                element: spline.id,
                                tag: spline.tag.clone(),
                            });
                            continue;
                        };
                        let parking = parking_room(spline, style);
                        let road = road_of(spline, style, parking == Ok(true));
                        let usable = road.validate().map_err(|e| e.to_string()).and_then(|()| {
                            RoadCurve::new(road.clone())
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        });
                        if let Err(reason) = usable {
                            spline_issues.push(SplineIssue::Invalid {
                                element: spline.id,
                                reason,
                            });
                            continue;
                        }
                        if let Err((needs_m, has_m)) = parking {
                            spline_issues.push(SplineIssue::NoRoomToPark {
                                element: spline.id,
                                needs_m,
                                has_m,
                            });
                        }
                        let key = format!("{}/{}", output.name, spline.id);
                        w = w.spline(&key, road).map_err(terrain_err)?;
                    }
                    spline_writer = Some(w);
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
        // The splines after the tiles, into the same record.
        let (splines, record, spline_report) = match spline_writer {
            Some(w) => {
                let out = w.write(write.splines, Some(&record)).map_err(terrain_err)?;
                (out.splines, out.record, out.report)
            }
            None => (write.splines.to_vec(), record, SplineWriteReport::default()),
        };
        Ok(TerrainBake {
            sources,
            meta,
            record,
            foliage,
            report,
            foliage_issues,
            splines,
            spline_report,
            spline_issues,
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
    fn banks_lean_into_turns_up_to_the_limit_and_the_ends_are_level() {
        // Straight: no bank.
        let straight = [[0.0, 0.0, 0.0], [0.0, 1.0, 50.0], [0.0, 2.0, 100.0]];
        assert_eq!(superelevation(&straight, 30.0, 0.08), vec![0.0; 3]);
        // A gentle turn on a 1000 m circle at 20 m/s: v²/(g·r) = 400 / 9806.65.
        let r: f64 = 1000.0;
        let on_circle = |deg: f64| {
            let (s, c) = (deg.to_radians().sin(), deg.to_radians().cos());
            [r - r * c, 0.0, r * s]
        };
        // Drawn along +z bending towards +x: right is (-dz, dx) = (-1, 0) at the start, so
        // bending towards +x is a left turn: the bank is negative (the left edge lowered).
        let left = [on_circle(0.0), on_circle(3.0), on_circle(6.0)];
        let banks = superelevation(&left, 20.0, 0.08);
        let want = (400.0 / (GRAVITY_MPS2 * r)).atan() as f32;
        assert_eq!((banks[0], banks[2]), (0.0, 0.0));
        assert!((banks[1] + want).abs() < 1e-5, "{banks:?} {want}");
        // The same turn mirrored is a right turn.
        let right: Vec<[f64; 3]> = left.iter().map(|p| [-p[0], p[1], p[2]]).collect();
        let banks = superelevation(&right, 20.0, 0.08);
        assert!((banks[1] - want).abs() < 1e-5, "{banks:?}");
        // Fast enough, it is held at the limit; no speed, no bank.
        let fast = superelevation(&right, 60.0, 0.08)[1];
        assert!((fast - 0.08f64.atan() as f32).abs() < 1e-6, "{fast}");
        assert_eq!(superelevation(&right, 0.0, 0.08)[1], 0.0);
        assert_eq!(superelevation(&right, f32::NAN, 0.08)[1], 0.0);
        // Too short to turn: two points, or one.
        assert_eq!(superelevation(&left[..2], 20.0, 0.08), vec![0.0; 2]);
        assert!(superelevation(&[], 20.0, 0.08).is_empty());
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
