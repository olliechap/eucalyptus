//! The bake file: one graph, seed, region and the output pins to write.

use std::collections::BTreeSet;

use euc_procgen::{GridRect, Params, PinRef};
use serde::{Deserialize, Serialize};

use crate::BakeError;

/// How far, by default, a generated element may stand from where a patch on it was made
/// before the patch is reported as drifted rather than applied. A scatter's element moves
/// within its lattice cell when the seed changes, so this should be at least the cell's
/// diagonal.
pub const DEFAULT_DRIFT_M: f64 = 16.0;

fn default_drift() -> f64 {
    DEFAULT_DRIFT_M
}

/// One output pin a bake writes.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakeOutput {
    /// The file name, without its ending: lower-case letters, digits, `_` and `-`.
    pub name: String,
    /// The graph's output pin.
    pub pin: PinRef,
    /// How far a patched element may move before its patch is reported as drifted, metres.
    #[serde(default = "default_drift")]
    pub drift_m: f64,
    /// Where in terrain's source data the output is written too, if anywhere (PROC-21). Left
    /// out of the file when `None`, so a bake without targets reads and keys as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<TerrainTarget>,
}

/// A terrain source an output is written into ([`BakeResult::write_terrain`](crate::BakeResult::write_terrain)).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum TerrainTarget {
    /// A height field into the heights of terrain source tiles.
    Heights,
    /// A mask into the weights of the terrain layer with this id (0 to 1 becomes 0 to 255).
    Layer(u16),
    /// Placements into terrain `FoliagePlacement`s. A placement's template names its foliage
    /// type: through `templates` (template, type name) when listed there, else by its own name.
    Foliage {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        templates: Vec<(String, String)>,
    },
    /// Splines into terrain `SplineRoad`s (PROC-20), each styled by the style its tag names.
    Splines { styles: Vec<RoadStyle> },
}

/// How a generated spline with this tag becomes a terrain road (PROC-20).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadStyle {
    /// The tag of the splines this style is for (`"highway"`).
    pub tag: String,
    /// Width of each traffic lane, metres. Lanes are laid side by side, centred on the spline.
    pub lane_width_m: f32,
    /// Width of a sidewalk outside the lanes on each side, metres; 0 for none.
    pub sidewalk_width_m: f32,
    /// Width of a parking lane between the outer lane and the sidewalk on each side of a road,
    /// metres; 0 for none, else 2 to 3. The spline's width must hold it (PROC-32).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub parking_width_m: f32,
    /// The terrain layer painted under the road.
    pub surface_layer: u16,
    /// The terrain layer painted beside it, fading out over the falloff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoulder_layer: Option<u16>,
    /// Metres beside the road over which the ground blends back to its own height.
    pub flatten_falloff_m: f32,
    /// Where roads overlap the greater priority wins.
    pub priority: i16,
    /// A flat road surface this far above the ground, when `profile` is empty.
    pub lift_m: f32,
    /// The road's cross-section, left to right; empty for a flat one at `lift_m`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profile: Vec<StyleProfilePoint>,
    /// Metres of road one repeat of the texture covers.
    pub v_length_m: f32,
    /// The steepest bank, as rise over run, a turn is given for its speed; 0 keeps the bank
    /// the graph gave each control point.
    pub max_superelevation: f32,
}

/// One point of a road style's cross-section: terrain's `ProfilePoint`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleProfilePoint {
    /// −1 is the left edge, 0 the centre, 1 the right edge.
    pub edge: f32,
    /// Metres added to that, to the right.
    pub offset_m: f32,
    /// Metres above the road surface.
    pub height_m: f32,
    /// Texture coordinate across the road.
    pub u: f32,
}

/// The parking lanes a style may ask for, metres. In a narrower one most cars do not fit, and
/// cars stand along the road, so a wider one is wasted (`euc_population`'s spots).
const PARKING_M: std::ops::RangeInclusive<f32> = 2.0..=3.0;

fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// The widest a lane, sidewalk or falloff may be, metres: terrain's `MAX_SPLINE_WIDTH_M`.
const MAX_STYLE_M: f32 = 256.0;
/// The steepest superelevation a style may ask for.
pub const MAX_SUPERELEVATION: f32 = 0.5;

impl RoadStyle {
    fn check(&self) -> Result<(), String> {
        let within = |v: f32, lo: f32, hi: f32| v.is_finite() && v >= lo && v <= hi;
        if self.tag.is_empty() {
            return Err("a style's tag is empty".into());
        }
        let tag = &self.tag;
        if !(self.lane_width_m > 0.0 && within(self.lane_width_m, 0.0, MAX_STYLE_M)) {
            return Err(format!(
                "style `{tag}`: the lane width is not above 0 and up to 256 m"
            ));
        }
        if !within(self.sidewalk_width_m, 0.0, MAX_STYLE_M) {
            return Err(format!(
                "style `{tag}`: the sidewalk width is not 0 to 256 m"
            ));
        }
        if !(self.parking_width_m == 0.0 || PARKING_M.contains(&self.parking_width_m)) {
            return Err(format!(
                "style `{tag}`: the parking width is not 0, or 2 to 3 m"
            ));
        }
        if !within(self.flatten_falloff_m, 0.0, MAX_STYLE_M) {
            return Err(format!("style `{tag}`: the falloff is not 0 to 256 m"));
        }
        if self.surface_layer == NO_LAYER || self.shoulder_layer == Some(NO_LAYER) {
            return Err(format!("style `{tag}`: a layer is the unused marker"));
        }
        if !self.lift_m.is_finite() {
            return Err(format!("style `{tag}`: the lift is not a number"));
        }
        if !(self.v_length_m > 0.0 && self.v_length_m.is_finite()) {
            return Err(format!("style `{tag}`: the texture length is not positive"));
        }
        if !within(self.max_superelevation, 0.0, MAX_SUPERELEVATION) {
            return Err(format!("style `{tag}`: the superelevation is not 0 to 0.5"));
        }
        if self.profile.len() == 1 {
            return Err(format!(
                "style `{tag}`: a profile needs at least two points"
            ));
        }
        if self.profile.iter().any(|p| {
            !(within(p.edge, -1.0, 1.0)
                && p.offset_m.is_finite()
                && p.height_m.is_finite()
                && p.u.is_finite())
        }) {
            return Err(format!("style `{tag}`: a profile point is out of range"));
        }
        Ok(())
    }
}

/// The unused layer marker (`euc_terrain::TerrainLayerId::NONE`), never a layer.
const NO_LAYER: u16 = u16::MAX;

/// A bake: `<name>.procbake.ron`. Its overrides are `<name>.procoverrides.ron` beside it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakeSpec {
    /// [`BakeSpec::FORMAT_VERSION`] when written by this engine.
    pub version: u32,
    /// The bake's name. Override files name it, so an override file meets only its own bake.
    pub name: String,
    /// The graph's content path (`world/zone_a.procgraph.ron`).
    pub graph: String,
    /// The root seed.
    pub seed: u64,
    /// Metres between lattice samples.
    pub resolution_m: f32,
    /// The samples to bake, on the lattice at `resolution_m`.
    pub region: GridRect,
    /// Values for the graph's exposed parameters; one left out takes its default.
    #[serde(default, skip_serializing_if = "Params::is_empty")]
    pub exposed: Params,
    pub outputs: Vec<BakeOutput>,
}

/// A name is safe as a file name on every platform and reads the same everywhere.
pub(crate) fn good_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

impl BakeSpec {
    pub const FORMAT_VERSION: u32 = 1;
    pub const EXTENSION: &'static str = "procbake.ron";

    /// Reads a bake file and checks it ([`BakeSpec::check`]).
    pub fn from_ron(text: &str) -> Result<Self, BakeError> {
        let spec: Self = ron::from_str(text).map_err(|e| BakeError::Spec(e.to_string()))?;
        spec.check()?;
        Ok(spec)
    }

    /// The file's text. Two specs that are equal give the same text.
    pub fn to_ron(&self) -> String {
        crate::sets::pretty(self)
    }

    /// Refuses a newer format, a bad name, a resolution that is not a positive number, an
    /// empty region, no outputs, two outputs with one name or one pin, a drift tolerance
    /// that is not a number of at least 0, and terrain targets that clash: two written as
    /// heights, two on one layer, the unused layer id, a template mapped twice, or road styles
    /// with a repeated tag or values out of range.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |reason: String| Err(BakeError::Spec(reason));
        if self.version > Self::FORMAT_VERSION {
            return bad(format!(
                "format {} is newer than this engine's {}",
                self.version,
                Self::FORMAT_VERSION
            ));
        }
        if !good_name(&self.name) {
            return bad(format!(
                "`{}` is not a bake name (lower-case letters, digits, `_` and `-`)",
                self.name
            ));
        }
        if self.graph.is_empty() {
            return bad("no graph is named".into());
        }
        if !(self.resolution_m.is_finite() && self.resolution_m > 0.0) {
            return bad(format!(
                "the resolution {} is not a positive number",
                self.resolution_m
            ));
        }
        if self.region.is_empty() {
            return bad("the region is empty".into());
        }
        if self.outputs.is_empty() {
            return bad("no outputs are named".into());
        }
        let mut names = BTreeSet::new();
        let mut pins = BTreeSet::new();
        let mut heights = false;
        let mut layers = BTreeSet::new();
        for output in &self.outputs {
            if !good_name(&output.name) || output.name == "bake" {
                return bad(format!(
                    "`{}` is not an output name (lower-case letters, digits, `_` and `-`; not `bake`)",
                    output.name
                ));
            }
            if !names.insert(output.name.as_str()) {
                return bad(format!("two outputs are named `{}`", output.name));
            }
            if !pins.insert(&output.pin) {
                return bad(format!("two outputs write the pin {}", output.pin));
            }
            if !(output.drift_m.is_finite() && output.drift_m >= 0.0) {
                return bad(format!(
                    "output `{}`: the drift tolerance {} is not a number of at least 0",
                    output.name, output.drift_m
                ));
            }
            match &output.terrain {
                None => {}
                Some(TerrainTarget::Heights) => {
                    if std::mem::replace(&mut heights, true) {
                        return bad("two outputs are written as terrain heights".into());
                    }
                }
                Some(TerrainTarget::Layer(id)) => {
                    if *id == NO_LAYER {
                        return bad(format!(
                            "output `{}`: layer {id} is the unused marker",
                            output.name
                        ));
                    }
                    if !layers.insert(*id) {
                        return bad(format!("two outputs are written into terrain layer {id}"));
                    }
                }
                Some(TerrainTarget::Splines { styles }) => {
                    let mut tags = BTreeSet::new();
                    for style in styles {
                        if let Err(reason) = style.check() {
                            return bad(format!("output `{}`: {reason}", output.name));
                        }
                        if !tags.insert(style.tag.as_str()) {
                            return bad(format!(
                                "output `{}`: two styles are for the tag `{}`",
                                output.name, style.tag
                            ));
                        }
                    }
                }
                Some(TerrainTarget::Foliage { templates }) => {
                    let mut seen = BTreeSet::new();
                    for (template, foliage_type) in templates {
                        if template.is_empty() || foliage_type.is_empty() {
                            return bad(format!(
                                "output `{}`: a template or foliage type name is empty",
                                output.name
                            ));
                        }
                        if !seen.insert(template) {
                            return bad(format!(
                                "output `{}`: the template `{template}` is mapped twice",
                                output.name
                            ));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The output that writes `pin`.
    pub fn output_for(&self, pin: &PinRef) -> Option<&BakeOutput> {
        self.outputs.iter().find(|output| &output.pin == pin)
    }
}

#[cfg(test)]
mod tests {
    use euc_procgen::{NodeStableId, ParamValue};

    use super::*;

    fn spec() -> BakeSpec {
        BakeSpec {
            version: 1,
            name: "zone_a".into(),
            graph: "world/zone_a.procgraph.ron".into(),
            seed: 7,
            resolution_m: 2.0,
            region: GridRect::new(-8, 0, 16, 16),
            exposed: Params::new().with("density", ParamValue::Float(0.5)),
            outputs: vec![BakeOutput {
                name: "trees".into(),
                pin: PinRef::new(NodeStableId(4), "placements"),
                drift_m: 8.0,
                terrain: None,
            }],
        }
    }

    fn output(name: &str, node: u64, terrain: TerrainTarget) -> BakeOutput {
        BakeOutput {
            name: name.into(),
            pin: PinRef::new(NodeStableId(node), "out"),
            drift_m: DEFAULT_DRIFT_M,
            terrain: Some(terrain),
        }
    }

    #[test]
    fn terrain_targets_round_trip_and_a_bake_without_them_reads_as_before() {
        let plain = spec().to_ron();
        assert!(!plain.contains("terrain"), "{plain}");
        let mut spec = spec();
        spec.outputs
            .push(output("height", 1, TerrainTarget::Heights));
        spec.outputs
            .push(output("forest", 2, TerrainTarget::Layer(3)));
        spec.outputs.push(output(
            "rocks",
            3,
            TerrainTarget::Foliage {
                templates: vec![("boulder".into(), "rock_large".into())],
            },
        ));
        spec.outputs.push(output(
            "bushes",
            5,
            TerrainTarget::Foliage { templates: vec![] },
        ));
        spec.outputs.push(output(
            "roads",
            6,
            TerrainTarget::Splines {
                styles: vec![
                    style("highway"),
                    RoadStyle {
                        shoulder_layer: None,
                        profile: vec![
                            StyleProfilePoint {
                                edge: -1.0,
                                offset_m: 0.0,
                                height_m: 0.1,
                                u: 0.0,
                            },
                            StyleProfilePoint {
                                edge: 1.0,
                                offset_m: 0.3,
                                height_m: 0.1,
                                u: 1.0,
                            },
                        ],
                        ..style("street")
                    },
                ],
            },
        ));
        let text = spec.to_ron();
        assert_eq!(BakeSpec::from_ron(&text).expect("reads"), spec);
        assert_eq!(BakeSpec::from_ron(&text).expect("reads").to_ron(), text);
    }

    fn style(tag: &str) -> RoadStyle {
        RoadStyle {
            tag: tag.into(),
            lane_width_m: 3.5,
            sidewalk_width_m: 0.0,
            parking_width_m: 0.0,
            surface_layer: 1,
            shoulder_layer: Some(2),
            flatten_falloff_m: 8.0,
            priority: 2,
            lift_m: 0.02,
            profile: vec![],
            v_length_m: 8.0,
            max_superelevation: 0.08,
        }
    }

    #[test]
    fn a_style_without_parking_writes_nothing_of_it() {
        let text = |parking_width_m: f32| {
            let styles = vec![RoadStyle {
                parking_width_m,
                ..style("street")
            }];
            let mut spec = spec();
            spec.outputs
                .push(output("roads", 6, TerrainTarget::Splines { styles }));
            let text = spec.to_ron();
            assert_eq!(BakeSpec::from_ron(&text).expect("reads"), spec);
            text
        };
        assert!(!text(0.0).contains("parking"));
        assert!(text(2.3).contains("parking_width_m: 2.3"));
    }

    #[test]
    fn a_parking_lane_is_2_to_3_m_wide() {
        for (width, good) in [
            (0.0, true),
            (2.0, true),
            (2.3, true),
            (3.0, true),
            (-1.0, false),
            (1.9, false),
            (3.1, false),
            (f32::NAN, false),
            (f32::INFINITY, false),
        ] {
            let style = RoadStyle {
                parking_width_m: width,
                ..style("street")
            };
            assert_eq!(style.check().is_ok(), good, "{width} m");
        }
    }

    #[test]
    fn bad_road_styles_are_refused() {
        let refused = |styles: Vec<RoadStyle>| {
            let mut spec = spec();
            spec.outputs
                .push(output("roads", 6, TerrainTarget::Splines { styles }));
            spec.check().is_err()
        };
        assert!(!refused(vec![style("a"), style("b")]));
        assert!(!refused(vec![]));
        assert!(refused(vec![style("a"), style("a")]));
        assert!(refused(vec![style("")]));
        let bad: [&dyn Fn(&mut RoadStyle); 12] = [
            &|s| s.lane_width_m = 0.0,
            &|s| s.lane_width_m = 300.0,
            &|s| s.sidewalk_width_m = -1.0,
            &|s| s.flatten_falloff_m = f32::NAN,
            &|s| s.surface_layer = u16::MAX,
            &|s| s.shoulder_layer = Some(u16::MAX),
            &|s| s.lift_m = f32::INFINITY,
            &|s| s.v_length_m = 0.0,
            &|s| s.max_superelevation = 0.6,
            &|s| s.max_superelevation = -0.1,
            &|s| {
                s.profile = vec![StyleProfilePoint {
                    edge: 0.0,
                    offset_m: 0.0,
                    height_m: 0.0,
                    u: 0.0,
                }]
            },
            &|s| {
                let p = StyleProfilePoint {
                    edge: 1.5,
                    offset_m: 0.0,
                    height_m: 0.0,
                    u: 0.0,
                };
                s.profile = vec![p, p]
            },
        ];
        for change in bad {
            let mut s = style("a");
            change(&mut s);
            assert!(refused(vec![s]));
        }
    }

    #[test]
    fn clashing_terrain_targets_are_refused() {
        let with = |outputs: Vec<BakeOutput>| {
            let mut spec = spec();
            spec.outputs.extend(outputs);
            spec.check().is_err()
        };
        assert!(with(vec![
            output("a", 1, TerrainTarget::Heights),
            output("b", 2, TerrainTarget::Heights),
        ]));
        assert!(with(vec![
            output("a", 1, TerrainTarget::Layer(2)),
            output("b", 2, TerrainTarget::Layer(2)),
        ]));
        assert!(with(vec![output("a", 1, TerrainTarget::Layer(u16::MAX))]));
        let pair = |t: &str, f: &str| (t.to_string(), f.to_string());
        assert!(with(vec![output(
            "a",
            1,
            TerrainTarget::Foliage {
                templates: vec![pair("oak", "tree"), pair("oak", "bush")]
            }
        )]));
        assert!(with(vec![output(
            "a",
            1,
            TerrainTarget::Foliage {
                templates: vec![pair("", "tree")]
            }
        )]));
        assert!(!with(vec![
            output("a", 1, TerrainTarget::Heights),
            output("b", 2, TerrainTarget::Layer(2)),
            output("c", 3, TerrainTarget::Layer(4)),
        ]));
    }

    #[test]
    fn a_bake_file_round_trips() {
        let spec = spec();
        let text = spec.to_ron();
        assert_eq!(BakeSpec::from_ron(&text).expect("reads"), spec);
        assert_eq!(BakeSpec::from_ron(&text).expect("reads").to_ron(), text);
    }

    #[test]
    fn the_drift_tolerance_has_a_default() {
        let text = spec().to_ron().replace("drift_m: 8.0,", "");
        assert_eq!(
            BakeSpec::from_ron(&text).expect("reads").outputs[0].drift_m,
            DEFAULT_DRIFT_M
        );
    }

    #[test]
    fn bad_bake_files_are_refused() {
        let refused = |change: &dyn Fn(&mut BakeSpec)| {
            let mut spec = spec();
            change(&mut spec);
            spec.check().is_err()
        };
        assert!(refused(&|s| s.version = 2));
        assert!(refused(&|s| s.name = "Zone A".into()));
        assert!(refused(&|s| s.graph.clear()));
        assert!(refused(&|s| s.resolution_m = 0.0));
        assert!(refused(&|s| s.resolution_m = f32::NAN));
        assert!(refused(&|s| s.region.w = 0));
        assert!(refused(&|s| s.outputs.clear()));
        assert!(refused(&|s| s.outputs[0].name = "../x".into()));
        assert!(refused(&|s| s.outputs[0].name = "bake".into()));
        assert!(refused(&|s| s.outputs[0].drift_m = -1.0));
        assert!(refused(&|s| {
            let mut again = s.outputs[0].clone();
            again.pin = PinRef::new(NodeStableId(5), "points");
            s.outputs.push(again);
        }));
        assert!(refused(&|s| {
            let mut again = s.outputs[0].clone();
            again.name = "rocks".into();
            s.outputs.push(again);
        }));
        assert!(!refused(&|_| {}));
        assert!(BakeSpec::from_ron("(version: 1)").is_err());
    }
}
