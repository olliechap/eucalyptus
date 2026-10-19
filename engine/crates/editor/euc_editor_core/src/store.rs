//! An in-memory [`TxStore`], for tests, headless tools and plugins that keep their own data.

use std::collections::BTreeMap;

use euc_reflect::Value;

use crate::error::EditorError;
use crate::transaction::{TxStore, TxTarget};

/// Targets, entities and assets held in maps. A missing target reads as [`Value::Unit`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryStore {
    pub values: BTreeMap<TxTarget, Value>,
    pub entities: BTreeMap<u64, Value>,
    pub assets: BTreeMap<String, Value>,
    /// Asset id to its current name.
    pub names: BTreeMap<String, String>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, target: TxTarget, value: Value) -> Self {
        self.values.insert(target, value);
        self
    }
}

impl TxStore for MemoryStore {
    fn read(&self, target: &TxTarget) -> Result<Value, EditorError> {
        Ok(self.values.get(target).cloned().unwrap_or(Value::Unit))
    }

    fn write(&mut self, target: &TxTarget, value: Value) -> Result<(), EditorError> {
        if value == Value::Unit {
            self.values.remove(target);
        } else {
            self.values.insert(target.clone(), value);
        }
        Ok(())
    }

    fn snapshot(&self, entities: &[u64]) -> Result<Value, EditorError> {
        entities
            .iter()
            .map(|e| {
                self.entities
                    .get(e)
                    .cloned()
                    .ok_or_else(|| EditorError::Store(format!("there is no entity {e}")))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List)
    }

    fn spawn(&mut self, entities: &[u64], snapshot: &Value) -> Result<(), EditorError> {
        let Value::List(items) = snapshot else {
            return Err(EditorError::Store(
                "an entity snapshot must be a list".into(),
            ));
        };
        if items.len() != entities.len() {
            return Err(EditorError::Store(
                "the snapshot does not match the entities".into(),
            ));
        }
        if let Some(e) = entities.iter().find(|e| self.entities.contains_key(e)) {
            return Err(EditorError::Store(format!("entity {e} already exists")));
        }
        for (e, item) in entities.iter().zip(items) {
            self.entities.insert(*e, item.clone());
        }
        Ok(())
    }

    fn despawn(&mut self, entities: &[u64]) -> Result<(), EditorError> {
        if let Some(e) = entities.iter().find(|e| !self.entities.contains_key(e)) {
            return Err(EditorError::Store(format!("there is no entity {e}")));
        }
        for e in entities {
            self.entities.remove(e);
        }
        Ok(())
    }

    fn create_asset(&mut self, id: &str, content: &Value) -> Result<(), EditorError> {
        if self.assets.contains_key(id) {
            return Err(EditorError::Store(format!("asset {id} already exists")));
        }
        self.assets.insert(id.to_string(), content.clone());
        self.values.insert(TxTarget::asset(id), content.clone());
        Ok(())
    }

    fn delete_asset(&mut self, id: &str) -> Result<(), EditorError> {
        self.assets
            .remove(id)
            .ok_or_else(|| EditorError::Store(format!("there is no asset {id}")))?;
        self.values.remove(&TxTarget::asset(id));
        Ok(())
    }

    fn rename_asset(&mut self, id: &str, to: &str) -> Result<(), EditorError> {
        if !self.assets.contains_key(id) {
            return Err(EditorError::Store(format!("there is no asset {id}")));
        }
        self.names.insert(id.to_string(), to.to_string());
        Ok(())
    }
}
