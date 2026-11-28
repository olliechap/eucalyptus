//! Node descriptors: one `host.call` node per function a graph can call, with the pins the
//! script host's type checker gives it (`euc_script::nodes::node_signature`), in path order.

use std::collections::BTreeMap;

use euc_reflect::{Deprecation, FnInfo};
use euc_script::graph::{GraphNode, Literal, NodeId};
use euc_script::nodes::node_signature;
use euc_script::{PinType, ScriptApi};
use serde_json::{json, Value as Json};

use crate::Refusal;

/// The descriptors document's `format`.
pub const FORMAT: &str = "euc.script.node_descriptors";

/// The descriptors document's `version`: it goes up when a key is added or changes meaning.
pub const VERSION: u32 = 1;

/// The node a graph stores to call `path`: kind `host.call`, param `item`.
pub(crate) fn call_node(path: &str) -> GraphNode {
    GraphNode {
        id: NodeId(0),
        kind: "host.call".to_string(),
        pos: [0.0, 0.0],
        params: BTreeMap::from([("item".to_string(), Literal::Text(path.to_string()))]),
        pin_defaults: BTreeMap::new(),
        comment: None,
    }
}

/// The category a palette files a function under: the owner's path for a method, the path
/// without its last segment otherwise (empty for a path with one segment).
pub(crate) fn category(info: &FnInfo, path: &str) -> String {
    if let Some(owner) = info.owner_type() {
        return owner.path.to_string();
    }
    match path.rfind("::") {
        Some(at) => path[..at].to_string(),
        None => String::new(),
    }
}

pub(crate) fn deprecated_json(deprecated: Option<Deprecation>) -> Json {
    match deprecated {
        Some(deprecation) => json!({ "since": deprecation.since, "note": deprecation.note }),
        None => Json::Null,
    }
}

fn pins_json(pins: &[(String, PinType)]) -> Json {
    pins.iter()
        .map(|(name, ty)| json!({ "name": name, "type": ty.name() }))
        .collect()
}

/// The document: the callable functions in `infos` (path order) as nodes against `api`, and
/// the refused ones with their reasons.
pub(crate) fn document(
    infos: &[&'static FnInfo],
    api: &ScriptApi,
    refused: &[Refusal],
    version: euc_script::ApiVersion,
) -> Json {
    let mut nodes = Vec::new();
    for info in infos {
        let path = info.path();
        if api.item(&path).is_none() {
            continue;
        }
        // The catalogue holds the item, so the checker accepts the node; an error here would be
        // a disagreement inside euc_script, written out rather than hidden.
        let entry = match node_signature(&call_node(&path), api, &[]) {
            Ok(signature) => json!({
                "inputs": pins_json(&signature.inputs),
                "outputs": pins_json(&signature.outputs),
                "pure": signature.pure,
            }),
            Err(message) => json!({ "error": message }),
        };
        let mut entry = entry;
        let fields = [
            ("kind", json!("host.call")),
            ("params", json!({ "item": path })),
            ("path", json!(path)),
            ("id", json!(info.id().to_string())),
            ("name", json!(info.name)),
            ("category", json!(category(info, &path))),
            ("stability", json!(info.stability().as_str())),
            ("since", json!(info.since())),
            ("doc", json!(info.doc)),
            ("deprecated", deprecated_json(info.deprecated)),
        ];
        for (key, value) in fields {
            entry[key] = value;
        }
        nodes.push(entry);
    }
    let refused: Vec<Json> = refused
        .iter()
        .map(|refusal| json!({ "path": refusal.path, "id": refusal.id, "reason": refusal.reason }))
        .collect();
    json!({
        "format": FORMAT,
        "version": VERSION,
        "api_version": format!("{}.{}", version.major, version.minor),
        "nodes": nodes,
        "refused": refused,
    })
}
