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
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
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
    /// heights, two on one layer, the unused layer id, or a template mapped twice.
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
        let text = spec.to_ron();
        assert_eq!(BakeSpec::from_ron(&text).expect("reads"), spec);
        assert_eq!(BakeSpec::from_ron(&text).expect("reads").to_ron(), text);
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
