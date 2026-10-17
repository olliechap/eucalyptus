//! Open graph documents: the shell [`TxStore`] graph commands read and write.
//!
//! A graph asset is read from its file the first time a command or the page asks for it, and
//! from then on lives here as one [`Value`] in the common form until it is saved or closed.
//! Every change arrives through a transaction, so the store only keeps values and a change
//! counter per document that caches key on.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use mer_editor_core::{EditorError, TxStore, TxTarget};
use mer_reflect::Value;

use crate::doc::GraphDoc;
use crate::model::Graph;
use crate::registry::adapter_for_file;
use crate::types::GraphError;

#[derive(Clone, Debug)]
struct OpenDoc {
    value: Value,
    /// What the file holds, as of the last load or save.
    saved: Value,
    generation: u64,
}

/// The open graph documents, by project path.
#[derive(Debug, Default)]
pub struct GraphDocs {
    /// Where project paths resolve; `None` holds documents in memory only.
    root: Option<PathBuf>,
    open: RefCell<BTreeMap<String, OpenDoc>>,
    generation: std::cell::Cell<u64>,
}

impl GraphDocs {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            open: RefCell::new(BTreeMap::new()),
            generation: std::cell::Cell::new(0),
        }
    }

    /// Sets where project paths resolve. Open documents stay open.
    pub fn set_root(&mut self, root: Option<PathBuf>) {
        self.root = root;
    }

    pub fn root(&self) -> Option<&PathBuf> {
        self.root.as_ref()
    }

    fn bump(&self) -> u64 {
        let next = self.generation.get() + 1;
        self.generation.set(next);
        next
    }

    /// Opens a document from a value, as if its file held it.
    pub fn insert(&self, asset: &str, doc: &GraphDoc) {
        let value = doc.to_value();
        let generation = self.bump();
        self.open.borrow_mut().insert(
            asset.to_string(),
            OpenDoc {
                saved: value.clone(),
                value,
                generation,
            },
        );
    }

    /// Reads a graph file and opens it. Already open documents stay as they are.
    pub fn load(&self, asset: &str) -> Result<(), GraphError> {
        if self.open.borrow().contains_key(asset) {
            return Ok(());
        }
        let Some(root) = &self.root else {
            return Err(GraphError::Format(format!("{asset} is not open")));
        };
        let text = std::fs::read_to_string(root.join(asset))
            .map_err(|e| GraphError::Format(format!("{asset}: {e}")))?;
        let doc = Self::import(asset, &text)?;
        self.insert(asset, &doc);
        Ok(())
    }

    /// Reads a graph file's text into the common form, with the adapter that handles it.
    pub fn import(asset: &str, text: &str) -> Result<GraphDoc, GraphError> {
        let adapter = adapter_for_file(asset, text)
            .ok_or_else(|| GraphError::UnknownDomain(asset.to_string()))?;
        let mut doc = adapter.import(text)?;
        // A file with no saved positions, such as a hand-written script, opens laid out.
        crate::layout::place_unplaced(&mut doc, adapter, crate::layout::DEFAULT_SWEEPS);
        Ok(doc)
    }

    pub fn is_open(&self, asset: &str) -> bool {
        self.open.borrow().contains_key(asset)
    }

    /// The open documents' paths.
    pub fn paths(&self) -> Vec<String> {
        self.open.borrow().keys().cloned().collect()
    }

    /// The document's value, loading it first.
    pub fn value(&self, asset: &str) -> Result<Value, GraphError> {
        self.load(asset)?;
        self.open
            .borrow()
            .get(asset)
            .map(|d| d.value.clone())
            .ok_or_else(|| GraphError::Format(format!("{asset} is not open")))
    }

    /// The document with its adapter, loading it first.
    pub fn graph(&self, asset: &str) -> Result<Graph, GraphError> {
        Graph::from_value(asset, &self.value(asset)?)
    }

    /// What the file holds, as of the last load or save.
    pub fn saved(&self, asset: &str) -> Option<Value> {
        self.open.borrow().get(asset).map(|d| d.saved.clone())
    }

    /// Goes up whenever the document changes; caches key on it.
    pub fn generation(&self, asset: &str) -> u64 {
        self.open.borrow().get(asset).map_or(0, |d| d.generation)
    }

    /// True when the document differs from its file.
    pub fn is_dirty(&self, asset: &str) -> bool {
        self.open
            .borrow()
            .get(asset)
            .is_some_and(|d| !mer_reflect::patch::same(&d.value, &d.saved))
    }

    /// The domain file text for the document as it is now.
    pub fn export(&self, asset: &str) -> Result<String, GraphError> {
        self.graph(asset)?.export()
    }

    /// Records that the file now holds the document as it is: after the caller wrote
    /// [`GraphDocs::export`]'s text.
    pub fn mark_saved(&self, asset: &str) {
        if let Some(doc) = self.open.borrow_mut().get_mut(asset) {
            doc.saved = doc.value.clone();
        }
    }

    /// Writes the document to its file under the root and marks it saved.
    pub fn save(&self, asset: &str) -> Result<(), GraphError> {
        let text = self.export(asset)?;
        let Some(root) = &self.root else {
            return Err(GraphError::Format("no project folder to save to".into()));
        };
        std::fs::write(root.join(asset), text)
            .map_err(|e| GraphError::Format(format!("{asset}: {e}")))?;
        self.mark_saved(asset);
        Ok(())
    }

    /// Forgets the document, saved or not.
    pub fn close(&self, asset: &str) {
        self.open.borrow_mut().remove(asset);
    }

    /// True for a target this store holds: an asset that is a graph file, or its saved
    /// version ([`saved_target_id`]).
    pub fn handles(target: &TxTarget) -> bool {
        matches!(target, TxTarget::Asset { id }
            if crate::registry::is_graph_path(id.strip_prefix(SAVED).unwrap_or(id)))
    }
}

const SAVED: &str = "saved:";

/// The read-only target id of a graph's saved version: what its file held at the last load or
/// save.
pub fn saved_target_id(asset: &str) -> String {
    format!("{SAVED}{asset}")
}

impl TxStore for GraphDocs {
    fn read(&self, target: &TxTarget) -> Result<Value, EditorError> {
        let TxTarget::Asset { id } = target else {
            return Err(EditorError::Store(format!("{target} is not a graph")));
        };
        if let Some(asset) = id.strip_prefix(SAVED) {
            self.load(asset)
                .map_err(|e| EditorError::Store(e.to_string()))?;
            return self
                .saved(asset)
                .ok_or_else(|| EditorError::Store(format!("{asset} is not open")));
        }
        self.value(id)
            .map_err(|e| EditorError::Store(e.to_string()))
    }

    fn write(&mut self, target: &TxTarget, value: Value) -> Result<(), EditorError> {
        let TxTarget::Asset { id } = target else {
            return Err(EditorError::Store(format!("{target} is not a graph")));
        };
        if id.starts_with(SAVED) {
            return Err(EditorError::Store(format!(
                "{id} is a saved version and cannot change"
            )));
        }
        GraphDoc::from_value(&value).map_err(|e| EditorError::Store(e.to_string()))?;
        let generation = self.bump();
        let mut open = self.open.borrow_mut();
        match open.get_mut(id) {
            Some(doc) => {
                doc.value = value;
                doc.generation = generation;
            }
            None => {
                open.insert(
                    id.clone(),
                    OpenDoc {
                        saved: Value::Unit,
                        value,
                        generation,
                    },
                );
            }
        }
        Ok(())
    }
}
