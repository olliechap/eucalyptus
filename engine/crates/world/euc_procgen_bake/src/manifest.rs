//! The bake manifest: what made every baked file.

use euc_procgen::{GridRect, NodeStableId, Params, PinRef};
use serde::{Deserialize, Serialize};

use crate::sets::pretty;
use crate::{BakeError, OverrideReport};

/// The manifest format this engine writes.
pub const MANIFEST_VERSION: u32 = 1;

/// A node an output reads.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestNode {
    pub id: NodeStableId,
    /// `name@version`.
    pub node_type: String,
    /// The node's key: its type and version, id, resolved parameters and the keys it reads
    /// (PROC-02), as 64 hex digits.
    pub key: String,
}

/// One baked file.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestOutput {
    pub name: String,
    /// The file name, beside the manifest.
    pub file: String,
    pub pin: PinRef,
    /// The type and version of the node that wrote the pin.
    pub node_type: String,
    /// That node's key, as 64 hex digits.
    pub node_key: String,
    /// BLAKE3 of the file, as 64 hex digits.
    pub hash: String,
    /// Elements in the file; `None` for a field.
    pub elements: Option<u64>,
    /// Patches applied to it.
    pub patched: u32,
    /// Deltas and lock regions applied to it (PROC-23).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub layers: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A file the bake read besides the graph, the bake file and the override file: a source
/// raster or an override layer (PROC-23).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestInput {
    /// The content path (a source) or the name beside the override file (a layer).
    pub path: String,
    /// BLAKE3 of the file, as 64 hex digits.
    pub hash: String,
}

/// `bake.manifest.ron`: the provenance of one bake. It holds nothing that differs between two
/// bakes of the same inputs: no date, machine or path on disk.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BakeManifest {
    pub version: u32,
    /// The bake's name.
    pub bake: String,
    /// The cook step that baked it and its version.
    pub step: String,
    pub step_version: u32,
    /// The graph's content path and content hash (64 hex digits; the hash leaves out the
    /// editor layout).
    pub graph: String,
    pub graph_hash: String,
    pub seed: u64,
    pub resolution_m: f32,
    pub region: GridRect,
    #[serde(default, skip_serializing_if = "Params::is_empty")]
    pub exposed: Params,
    /// BLAKE3 of the override file's canonical text, as 64 hex digits.
    pub overrides_hash: String,
    /// Every node an output reads, in evaluation order.
    pub nodes: Vec<ManifestNode>,
    /// The baked files, in the bake file's order.
    pub outputs: Vec<ManifestOutput>,
    /// What the overrides did.
    pub overrides: OverrideReport,
    /// Every other file the bake read, by path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<ManifestInput>,
}

impl BakeManifest {
    pub fn to_ron(&self) -> String {
        pretty(self)
    }

    pub fn from_ron(text: &str) -> Result<Self, BakeError> {
        let manifest: Self = ron::from_str(text).map_err(|e| BakeError::Format(e.to_string()))?;
        if manifest.version > MANIFEST_VERSION {
            return Err(BakeError::Format(format!(
                "manifest format {} is newer than this engine's {MANIFEST_VERSION}",
                manifest.version
            )));
        }
        Ok(manifest)
    }

    /// The output written to `file`.
    pub fn output(&self, file: &str) -> Option<&ManifestOutput> {
        self.outputs.iter().find(|output| output.file == file)
    }
}

/// 64 hex digits.
pub(crate) fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
