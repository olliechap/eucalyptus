//! The files a bake reads besides the graph, the bake file and the override file: source
//! rasters the graph's source nodes name, and the override layers' fields (PROC-23).

use std::collections::BTreeMap;

/// Files by content path (a source node's `asset`) or by the name an override layer gives
/// (beside the override file). Every one a bake needs is a declared input of its step.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct BakeFiles {
    files: BTreeMap<String, Vec<u8>>,
}

impl BakeFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the file at `path`, in place of one already there.
    pub fn insert(&mut self, path: &str, bytes: Vec<u8>) {
        self.files.insert(path.to_string(), bytes);
    }

    /// Builder form of [`BakeFiles::insert`].
    pub fn with(mut self, path: &str, bytes: Vec<u8>) -> Self {
        self.insert(path, bytes);
        self
    }

    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }

    /// The files in path order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
