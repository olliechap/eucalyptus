//! The bake as a Strict cook step, and [`Baker`], which runs it.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash, Origin, ProvenanceEntry};
use euc_ddc::{CookCtx, CookStep, StepInputs, StepRunner};
use euc_kernel::JobSystem;
use euc_procgen::{
    compile, CompileOptions, CompiledGraph, EvalConfig, EvalMode, EvalRequest, Evaluator,
    NodeRegistry, PinRef, PinType, ProcCache, ProcDdc, ProcGraph,
};

use crate::manifest::{hex, ManifestNode, ManifestOutput};
use crate::overrides::{apply, Issue, Patch};
use crate::sets::{BakedField, BakedSet, FIELD_EXTENSION, SET_EXTENSION};
use crate::{
    BakeError, BakeManifest, BakeSpec, OverrideReport, OverrideSet, TerrainTarget, MANIFEST_VERSION,
};

/// The step's name in the derived-data cache.
pub const BAKE_STEP: &str = "euc.procgen.bake";
/// Bump when the same inputs bake to different bytes: a file format, the manifest, or how
/// overrides apply.
pub const BAKE_STEP_VERSION: u32 = 1;
/// The manifest's file name, beside the baked files.
pub const MANIFEST_FILE: &str = "bake.manifest.ron";

const GRAPH: &str = "graph";
const SPEC: &str = "bake";
const OVERRIDES: &str = "overrides";

/// One baked file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BakedFile {
    /// The file name, to write beside the bake file.
    pub path: String,
    pub bytes: Vec<u8>,
    /// BLAKE3 of the bytes.
    pub hash: [u8; 32],
}

impl BakedFile {
    fn new(path: String, bytes: Vec<u8>) -> Self {
        let hash = *blake3::hash(&bytes).as_bytes();
        Self { path, bytes, hash }
    }
}

/// What a bake made.
#[derive(Clone, PartialEq, Debug)]
pub struct BakeResult {
    /// The outputs in the bake file's order, then the manifest.
    pub files: Vec<BakedFile>,
    pub manifest: BakeManifest,
    /// The whole bake came from the derived-data cache.
    pub cache_hit: bool,
}

impl BakeResult {
    pub fn file(&self, path: &str) -> Option<&BakedFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// What the overrides did.
    pub fn report(&self) -> &OverrideReport {
        &self.manifest.overrides
    }

    /// An asset-database provenance entry for every baked file, the manifest included:
    /// `Origin::Procedural` with the graph's id (from its content path) and the seed, under
    /// `licence` (the project's, as an SPDX expression). The entry's date is when the database
    /// records it; it is not part of the bake.
    pub fn provenance(&self, licence: &str) -> Vec<(String, ProvenanceEntry)> {
        let graph = AssetId::from_path(&self.manifest.graph);
        self.files
            .iter()
            .map(|file| {
                let origin = Origin::Procedural {
                    graph,
                    seed: self.manifest.seed,
                };
                let entry = ProvenanceEntry::new(ContentHash(file.hash), origin, licence);
                (file.path.clone(), entry)
            })
            .collect()
    }
}

/// Runs bakes through a [`StepRunner`]: cached in its derived-data cache and, when its sample
/// picks a bake, cooked twice with different worker counts.
pub struct Baker<'a> {
    runner: &'a StepRunner,
    registry: &'a NodeRegistry,
    proc_ddc: Option<Arc<ProcDdc>>,
    config: EvalConfig,
}

impl<'a> Baker<'a> {
    pub fn new(runner: &'a StepRunner, registry: &'a NodeRegistry) -> Self {
        Self {
            runner,
            registry,
            proc_ddc: None,
            config: EvalConfig::default(),
        }
    }

    /// Node results go through `ddc` too (PROC-04), so a bake whose inputs changed in a small
    /// way (an override, one parameter) computes only what the change reaches.
    pub fn with_proc_ddc(mut self, ddc: Arc<ProcDdc>) -> Self {
        self.proc_ddc = Some(ddc);
        self
    }

    /// The tile size evaluation cuts the region into. The bytes do not depend on it.
    pub fn with_config(mut self, config: EvalConfig) -> Self {
        self.config = config;
        self
    }

    /// Bakes `spec` from `graph` with `overrides` applied.
    pub fn bake(
        &self,
        spec: &BakeSpec,
        graph: &ProcGraph,
        overrides: &OverrideSet,
    ) -> Result<BakeResult, BakeError> {
        let inputs = Inputs::new(self.registry, spec, graph, overrides)?;
        let step = BakeStep {
            registry: self.registry,
            proc_ddc: self.proc_ddc.clone(),
            config: self.config,
        };
        let out = self
            .runner
            .run(&step, &inputs.step())
            .map_err(|e| BakeError::Step(e.to_string()))?;
        let files = decode_bundle(&out.bytes)?;
        let manifest_file = files
            .iter()
            .find(|file| file.path == MANIFEST_FILE)
            .ok_or_else(|| BakeError::Format("the bake has no manifest".into()))?;
        let text = std::str::from_utf8(&manifest_file.bytes)
            .map_err(|_| BakeError::Format("the manifest is not UTF-8".into()))?;
        let manifest = BakeManifest::from_ron(text)?;
        Ok(BakeResult {
            files,
            manifest,
            cache_hit: out.cache_hit,
        })
    }

    /// Bakes twice past every cache (no proc DDC either), with one worker and with the
    /// runner's (at least four), and says whether the bytes matched.
    pub fn double_cook(
        &self,
        spec: &BakeSpec,
        graph: &ProcGraph,
        overrides: &OverrideSet,
    ) -> Result<bool, BakeError> {
        let inputs = Inputs::new(self.registry, spec, graph, overrides)?;
        let step = BakeStep {
            registry: self.registry,
            proc_ddc: None,
            config: self.config,
        };
        self.runner
            .double_cook(&step, &inputs.step())
            .map(|d| d.same())
            .map_err(|e| BakeError::Step(e.to_string()))
    }
}

/// Everything a bake is keyed on.
struct Inputs {
    graph: String,
    spec: String,
    overrides: String,
}

impl Inputs {
    /// Checks the inputs (so a mistake comes back as itself, not as a step error) and writes
    /// them as the step reads them.
    fn new(
        registry: &NodeRegistry,
        spec: &BakeSpec,
        graph: &ProcGraph,
        overrides: &OverrideSet,
    ) -> Result<Self, BakeError> {
        spec.check()?;
        overrides.check_for(&spec.name)?;
        graph.check()?;
        let compiled = compile(graph, registry, &options(spec))?;
        bakeable(&compiled, spec)?;
        // The editor layout changes nothing the bake writes.
        let mut graph = graph.clone();
        graph.layout.clear();
        Ok(Self {
            graph: graph.to_ron()?,
            spec: spec.to_ron(),
            overrides: overrides.to_ron(),
        })
    }

    fn step(&self) -> StepInputs<'_> {
        StepInputs::new()
            .with(GRAPH, self.graph.as_bytes())
            .with(SPEC, self.spec.as_bytes())
            .with(OVERRIDES, self.overrides.as_bytes())
    }
}

fn options(spec: &BakeSpec) -> CompileOptions {
    CompileOptions {
        runtime: false,
        resolution_m: spec.resolution_m,
        exposed: spec.exposed.clone(),
    }
}

/// Refuses an output pin the graph does not have, one that is not a field or element set, and
/// a terrain target that does not fit its pin's type.
fn bakeable(graph: &CompiledGraph, spec: &BakeSpec) -> Result<(), BakeError> {
    for output in &spec.outputs {
        let source = graph.output(&output.pin)?;
        let ty = graph.nodes()[source.node].desc.outputs[source.output].ty;
        if !matches!(
            ty,
            PinType::Heightfield
                | PinType::Mask
                | PinType::PointSet
                | PinType::Placements
                | PinType::SplineSet
        ) {
            return Err(BakeError::Spec(format!(
                "output `{}`: the pin {} is a {ty:?}, which is not bakeable (fields and element sets are)",
                output.name, output.pin
            )));
        }
        let fits = match &output.terrain {
            None => true,
            Some(TerrainTarget::Heights) => ty == PinType::Heightfield,
            Some(TerrainTarget::Layer(_)) => ty == PinType::Mask,
            Some(TerrainTarget::Foliage { .. }) => ty == PinType::Placements,
        };
        if !fits {
            return Err(BakeError::Spec(format!(
                "output `{}`: a {ty:?} cannot be written as terrain {:?} (heights take a height field, layers a mask, foliage placements)",
                output.name,
                output.terrain.as_ref().expect("a target")
            )));
        }
    }
    Ok(())
}

/// `euc.procgen.bake`: the graph, the bake file and the override file in; the baked files and
/// the manifest out, as one bundle.
struct BakeStep<'r> {
    registry: &'r NodeRegistry,
    /// Never changes the bytes (PROC-04), so it is not an input.
    proc_ddc: Option<Arc<ProcDdc>>,
    /// The tile size; the bytes do not depend on it (PROC-03's gate).
    config: EvalConfig,
}

impl CookStep for BakeStep<'_> {
    fn name(&self) -> &'static str {
        BAKE_STEP
    }

    fn version(&self) -> u32 {
        BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let text = |name: &str| -> Result<&str, String> {
            std::str::from_utf8(ctx.input(name)?).map_err(|_| format!("{name} is not UTF-8"))
        };
        let graph = ProcGraph::from_ron(text(GRAPH)?).map_err(|e| e.to_string())?;
        let spec = BakeSpec::from_ron(text(SPEC)?).map_err(|e| e.to_string())?;
        let overrides = OverrideSet::from_ron(text(OVERRIDES)?).map_err(|e| e.to_string())?;
        let (files, report) = self
            .bake(&graph, &spec, &overrides, ctx.workers())
            .map_err(|e| e.to_string())?;
        for issue in &report.issues {
            ctx.warn(format!(
                "{} patch on {} element {}: {:?}",
                issue.op, issue.pin, issue.element, issue.issue
            ));
        }
        Ok(encode_bundle(&files))
    }
}

impl BakeStep<'_> {
    fn bake(
        &self,
        graph: &ProcGraph,
        spec: &BakeSpec,
        overrides: &OverrideSet,
        workers: usize,
    ) -> Result<(Vec<BakedFile>, OverrideReport), BakeError> {
        overrides.check_for(&spec.name)?;
        let compiled = compile(graph, self.registry, &options(spec))?;
        bakeable(&compiled, spec)?;
        let pins: Vec<PinRef> = spec.outputs.iter().map(|o| o.pin.clone()).collect();

        // The calling thread helps, so `workers - 1` threads make `workers`.
        let jobs = JobSystem::new(workers.max(1) - 1);
        let mut evaluator = Evaluator::new(self.registry, ProcCache::new(), self.config);
        if let Some(ddc) = &self.proc_ddc {
            evaluator = evaluator.with_ddc(ddc.clone());
        }
        let request = EvalRequest {
            outputs: pins.clone(),
            region: spec.region,
            seed: spec.seed,
            mode: EvalMode::Offline,
        };
        let generated = evaluator.evaluate(&jobs, &compiled, &request)?;

        let mut by_pin: BTreeMap<&PinRef, Vec<&Patch>> = BTreeMap::new();
        let mut report = OverrideReport::default();
        let canonical = overrides.canonical();
        for patch in &canonical.patches {
            if spec.output_for(&patch.pin).is_some() {
                by_pin.entry(&patch.pin).or_default().push(patch);
            } else {
                report.push(patch, Issue::NoSuchOutput);
            }
        }

        let mut files = Vec::with_capacity(spec.outputs.len() + 1);
        let mut outputs = Vec::with_capacity(spec.outputs.len());
        for output in &spec.outputs {
            let data = generated
                .get(&output.pin)
                .ok_or_else(|| BakeError::Step(format!("the run did not return {}", output.pin)))?;
            let patches = by_pin.remove(&output.pin).unwrap_or_default();
            let (file, elements, patched) = if let Some(set) = BakedSet::from_pin(data) {
                let (patched_set, applied) = apply(&set, &patches, output.drift_m, &mut report);
                report.applied += applied;
                // Back through the pin value: the set's own checks, and canonical order.
                let checked = BakedSet::from_pin(&patched_set.to_pin()?)
                    .expect("an element set reads back as one");
                let elements = checked.elements.len() as u64;
                let path = format!("{}.{SET_EXTENSION}", output.name);
                (
                    BakedFile::new(path, checked.to_ron().into_bytes()),
                    Some(elements),
                    applied,
                )
            } else if let Some(field) = BakedField::from_pin(data, spec.resolution_m) {
                for patch in &patches {
                    report.push(patch, Issue::WrongKind);
                }
                let path = format!("{}.{FIELD_EXTENSION}", output.name);
                (BakedFile::new(path, field.encode()), None, 0)
            } else {
                return Err(BakeError::Spec(format!(
                    "output `{}` is not a field or an element set",
                    output.name
                )));
            };
            let node = &compiled.nodes()[compiled.output(&output.pin)?.node];
            outputs.push(ManifestOutput {
                name: output.name.clone(),
                file: file.path.clone(),
                pin: output.pin.clone(),
                node_type: node.node_type.to_string(),
                node_key: hex(&node.key.0),
                hash: hex(&file.hash),
                elements,
                patched,
            });
            files.push(file);
        }
        report
            .issues
            .sort_by(|a, b| (&a.pin, a.element).cmp(&(&b.pin, b.element)));

        let margins = compiled.margins(&pins)?;
        let nodes = compiled
            .nodes()
            .iter()
            .zip(&margins)
            .filter(|(_, margin)| margin.is_some())
            .map(|(node, _)| ManifestNode {
                id: node.id,
                node_type: node.node_type.to_string(),
                key: hex(&node.key.0),
            })
            .collect();
        let manifest = BakeManifest {
            version: MANIFEST_VERSION,
            bake: spec.name.clone(),
            step: BAKE_STEP.to_string(),
            step_version: BAKE_STEP_VERSION,
            graph: spec.graph.clone(),
            graph_hash: hex(&compiled.graph_hash().0),
            seed: spec.seed,
            resolution_m: spec.resolution_m,
            region: spec.region,
            exposed: spec.exposed.clone(),
            overrides_hash: hex(&overrides.content_hash()),
            nodes,
            outputs,
            overrides: report.clone(),
        };
        files.push(BakedFile::new(
            MANIFEST_FILE.to_string(),
            manifest.to_ron().into_bytes(),
        ));
        Ok((files, report))
    }
}

const BUNDLE_MAGIC: [u8; 4] = *b"EPBB";

/// The step's output: `EPBB`, the file count, then each file's name and bytes, each with its
/// length before it.
fn encode_bundle(files: &[BakedFile]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(BUNDLE_MAGIC);
    out.extend((files.len() as u32).to_le_bytes());
    for file in files {
        out.extend((file.path.len() as u32).to_le_bytes());
        out.extend(file.path.as_bytes());
        out.extend((file.bytes.len() as u64).to_le_bytes());
        out.extend(&file.bytes);
    }
    out
}

fn decode_bundle(bytes: &[u8]) -> Result<Vec<BakedFile>, BakeError> {
    let bad = || BakeError::Format("the bake bundle is damaged".into());
    let mut at = 0usize;
    let mut take = |n: usize| -> Result<&[u8], BakeError> {
        let end = at
            .checked_add(n)
            .filter(|&end| end <= bytes.len())
            .ok_or_else(bad)?;
        let slice = &bytes[at..end];
        at = end;
        Ok(slice)
    };
    if take(4)? != BUNDLE_MAGIC {
        return Err(bad());
    }
    let count = u32::from_le_bytes(take(4)?.try_into().expect("4"));
    let mut files = Vec::new();
    for _ in 0..count {
        let len = u32::from_le_bytes(take(4)?.try_into().expect("4")) as usize;
        let path = String::from_utf8(take(len)?.to_vec()).map_err(|_| bad())?;
        let len = u64::from_le_bytes(take(8)?.try_into().expect("8"));
        let len = usize::try_from(len).map_err(|_| bad())?;
        files.push(BakedFile::new(path, take(len)?.to_vec()));
    }
    if at != bytes.len() {
        return Err(bad());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundle_round_trips_and_damage_is_refused() {
        let files = vec![
            BakedFile::new("a.procfield".into(), vec![1, 2, 3]),
            BakedFile::new(MANIFEST_FILE.into(), b"()".to_vec()),
        ];
        let bytes = encode_bundle(&files);
        assert_eq!(decode_bundle(&bytes).expect("reads"), files);
        assert!(decode_bundle(&bytes[..bytes.len() - 1]).is_err());
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(decode_bundle(&longer).is_err());
        assert!(decode_bundle(b"EPBB").is_err());
    }
}
