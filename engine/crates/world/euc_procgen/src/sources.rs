//! Authored rasters a graph reads: painted masks and height stamps (PROC-23).
//!
//! A raster enters a graph only through a source node (`source.height@1`, `source.mask@1`)
//! whose `asset` parameter names its content path and whose `hash` parameter carries the
//! file's content hash. [`SourceInputs::bind`] writes the hashes from the files supplied, so
//! a changed file changes the source node's key and the key of every node downstream of it,
//! and nothing else. A source node refuses to run unbound or against another file.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use crate::{Field, NodeStableId, NodeTypeName, ParamValue, ProcError, ProcGraph};

/// The node types that read a [`SourceRaster`], by name (any version).
pub const SOURCE_NODE_NAMES: [&str; 2] = ["source.height", "source.mask"];

/// The parameter naming a source node's file.
pub const SOURCE_ASSET_PARAM: &str = "asset";
/// The parameter carrying the file's content hash, 64 hex digits.
pub const SOURCE_HASH_PARAM: &str = "hash";

/// Whether `name` is a source node type.
pub fn is_source_node(name: &NodeTypeName) -> bool {
    SOURCE_NODE_NAMES.contains(&name.name())
}

/// One authored raster: samples on a lattice of its own resolution. Sample `(x, z)` of
/// `field` stands at `(x · resolution_m, z · resolution_m)` metres, before a source node moves
/// or scales it.
#[derive(Clone, PartialEq, Debug)]
pub struct SourceRaster {
    pub resolution_m: f32,
    pub field: Field,
}

/// The rasters a run may read, by content path, each with its content hash.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct SourceInputs {
    rasters: BTreeMap<String, (String, Arc<SourceRaster>)>,
}

/// 64 lower-case hex digits.
pub fn hash_hex(hash: &[u8; 32]) -> String {
    let mut text = String::with_capacity(64);
    for byte in hash {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

impl SourceInputs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the raster at `asset` (a content path), whose file has the content hash `hash`.
    /// Refuses an empty path and a resolution that is not a positive number.
    pub fn insert(
        &mut self,
        asset: &str,
        hash: [u8; 32],
        raster: SourceRaster,
    ) -> Result<(), ProcError> {
        if asset.is_empty() {
            return Err(ProcError::Param {
                name: SOURCE_ASSET_PARAM.into(),
                reason: "a source needs a content path".into(),
            });
        }
        if !(raster.resolution_m.is_finite() && raster.resolution_m > 0.0) {
            return Err(ProcError::BadResolution(raster.resolution_m));
        }
        self.rasters
            .insert(asset.to_string(), (hash_hex(&hash), Arc::new(raster)));
        Ok(())
    }

    /// The raster at `asset` and its hash as 64 hex digits.
    pub fn get(&self, asset: &str) -> Option<(&str, &SourceRaster)> {
        self.rasters
            .get(asset)
            .map(|(hash, raster)| (hash.as_str(), &**raster))
    }

    pub fn len(&self) -> usize {
        self.rasters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rasters.is_empty()
    }

    /// Writes each source node's `hash` parameter from the raster supplied for its `asset`.
    /// Refuses a source node whose file is not here.
    pub fn bind(&self, graph: &mut ProcGraph) -> Result<(), ProcError> {
        for (id, asset) in source_assets(graph)? {
            let Some((hash, _)) = self.get(&asset) else {
                return Err(ProcError::NodeParam {
                    node: id,
                    name: SOURCE_ASSET_PARAM.into(),
                    reason: format!("no file was supplied for `{asset}`"),
                });
            };
            let node = graph
                .nodes
                .iter_mut()
                .find(|node| node.stable_id == id)
                .expect("source_assets names nodes of this graph");
            node.params
                .set(SOURCE_HASH_PARAM, ParamValue::Text(hash.to_string()));
        }
        Ok(())
    }
}

/// Every source node of `graph` and the content path it reads, in node order. Refuses a
/// source node whose `asset` is not a non-empty text (an exposed parameter cannot name a file:
/// the file must be known before the graph compiles).
pub fn source_assets(graph: &ProcGraph) -> Result<Vec<(NodeStableId, String)>, ProcError> {
    graph
        .nodes
        .iter()
        .filter(|node| is_source_node(&node.node_type))
        .map(|node| match node.params.get(SOURCE_ASSET_PARAM) {
            Some(ParamValue::Text(asset)) if !asset.is_empty() => {
                Ok((node.stable_id, asset.clone()))
            }
            _ => Err(ProcError::NodeParam {
                node: node.stable_id,
                name: SOURCE_ASSET_PARAM.into(),
                reason: "a source node names its file as a content path".into(),
            }),
        })
        .collect()
}
