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
}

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
    /// empty region, no outputs, two outputs with one name or one pin, and a drift tolerance
    /// that is not a number of at least 0.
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
            }],
        }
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
