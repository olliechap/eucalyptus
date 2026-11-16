//! The table of node types a graph may use.

use std::collections::BTreeMap;

use crate::{NodeDesc, NodeTypeName, ParamKind, ProcError, ProcNode};

/// Node types by `name@version`. Built-in nodes are added by their crates' `register`
/// functions; a game plugin adds its own at startup. Two versions of one node may be
/// registered side by side, so an old graph keeps the version it was written against.
#[derive(Default)]
pub struct NodeRegistry {
    nodes: BTreeMap<NodeTypeName, Box<dyn ProcNode>>,
}

impl NodeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a node type. Refuses a name already taken and a description that names a pin or
    /// parameter twice or gives a parameter a default that stands for an exposed parameter.
    pub fn register(&mut self, node: Box<dyn ProcNode>) -> Result<(), ProcError> {
        let desc = node.desc();
        check_desc(&desc)?;
        if self.nodes.contains_key(&desc.name) {
            return Err(ProcError::DuplicateType(desc.name));
        }
        self.nodes.insert(desc.name, node);
        Ok(())
    }

    pub fn get(&self, name: &NodeTypeName) -> Option<&dyn ProcNode> {
        self.nodes.get(name).map(|node| &**node)
    }

    /// Every registered type's description, in name order.
    pub fn schemas(&self) -> impl Iterator<Item = NodeDesc> + '_ {
        self.nodes.values().map(|node| node.desc())
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

fn check_desc(desc: &NodeDesc) -> Result<(), ProcError> {
    let twice = |what: &'static str, names: Vec<&str>| {
        let mut sorted = names;
        sorted.sort_unstable();
        match sorted.windows(2).find(|pair| pair[0] == pair[1]) {
            Some(pair) => Err(ProcError::BadNodeDesc {
                node: desc.name.clone(),
                what,
                name: pair[0].to_string(),
            }),
            None => Ok(()),
        }
    };
    twice(
        "input",
        desc.inputs.iter().map(|p| p.name.as_str()).collect(),
    )?;
    twice(
        "output",
        desc.outputs.iter().map(|p| p.name.as_str()).collect(),
    )?;
    twice(
        "parameter",
        desc.params.iter().map(|p| p.name.as_str()).collect(),
    )?;
    if let Some(param) = desc
        .params
        .iter()
        .find(|param| param.default.kind() == ParamKind::Exposed)
    {
        return Err(ProcError::Param {
            name: param.name.clone(),
            reason: format!(
                "the default of a parameter {} declares must be a value",
                desc.name
            ),
        });
    }
    Ok(())
}
