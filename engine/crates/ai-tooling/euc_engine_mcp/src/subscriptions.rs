//! Resource subscriptions for long runs (MCP-12): live `euc://` resources a client subscribes
//! to with `resources/subscribe`, and is told about with `notifications/resources/updated` when
//! they change.
//!
//! The live resources are the project's tasks, `euc://tasks/<id>`: a task as `tasks_get` reads
//! it from the board, as JSON. A long agent run subscribes to its task and hears when a person
//! (or another agent) adds a note, changes its state or approves it, without polling the board.
//! Stored results (`euc://result/...`) never change once stored, so they take no subscription.
//!
//! A [`Subscriptions`] remembers each subscribed resource's last text. [`Subscriptions::poll`]
//! reads them again and returns an update for each one whose text changed (or that went away),
//! once per change. The stdio server polls after every message it handles and about once a
//! second while the client is quiet. Streamable HTTP sends no messages of its own
//! (`GET /mcp` is 405), so its sessions do not offer subscriptions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use euc_agents::TaskStore;
use serde_json::{json, Value};

/// The scheme and kind of a task's live resource.
pub const TASK_URI_PREFIX: &str = "euc://tasks/";
/// The most resources one connection may subscribe to.
pub const MAX_SUBSCRIPTIONS: usize = 64;

/// A connection's subscriptions, shared between the thread that answers its messages and the
/// one that watches while it is quiet.
#[derive(Clone)]
pub struct Subscriptions {
    root: PathBuf,
    /// Each subscribed URI and its text when last read (`None`: it did not exist).
    watched: Arc<Mutex<BTreeMap<String, Option<String>>>>,
}

/// Why a subscription was refused, as a JSON-RPC error code and message.
pub type Refusal = (i64, String);

impl Subscriptions {
    /// Live resources of the project at `root`.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            watched: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// The task id a live URI names: `euc://tasks/12` gives 12.
    pub fn task_id(uri: &str) -> Option<u64> {
        let id = uri.strip_prefix(TASK_URI_PREFIX)?;
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            .then(|| id.parse().ok())
            .flatten()
    }

    /// Whether `uri` is a live resource this server serves.
    pub fn is_live(uri: &str) -> bool {
        Self::task_id(uri).is_some()
    }

    /// A live resource's text now, or `None` when it does not exist.
    pub fn read(&self, uri: &str) -> Option<String> {
        let id = Self::task_id(uri)?;
        let task = TaskStore::for_project(&self.root).get(id).ok()??;
        serde_json::to_string(&task).ok()
    }

    /// Starts watching `uri`. Subscribing twice is the same as once.
    pub fn subscribe(&self, uri: &str) -> Result<(), Refusal> {
        if !Self::is_live(uri) {
            return Err((
                -32602,
                format!(
                    "{uri} is not a resource that changes; subscribe to a task as {TASK_URI_PREFIX}<id>. Stored results never change once stored."
                ),
            ));
        }
        let Some(text) = self.read(uri) else {
            return Err((-32002, format!("resource not found: {uri}")));
        };
        let mut watched = self.watched.lock().map_err(|_| poisoned())?;
        if !watched.contains_key(uri) && watched.len() >= MAX_SUBSCRIPTIONS {
            return Err((
                -32602,
                format!("a connection holds at most {MAX_SUBSCRIPTIONS} subscriptions; unsubscribe from one first"),
            ));
        }
        watched.insert(uri.to_string(), Some(text));
        Ok(())
    }

    /// Stops watching `uri`; true when it was watched.
    pub fn unsubscribe(&self, uri: &str) -> bool {
        self.watched
            .lock()
            .map(|mut watched| watched.remove(uri).is_some())
            .unwrap_or(false)
    }

    /// The URIs watched, sorted.
    pub fn watched(&self) -> Vec<String> {
        self.watched
            .lock()
            .map(|watched| watched.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Reads every watched resource again and returns `notifications/resources/updated` for
    /// each one that changed since the last read, in URI order. A resource that went away is
    /// reported once and kept, so it is reported again if it comes back.
    pub fn poll(&self) -> Vec<Value> {
        let uris = self.watched();
        let mut out = Vec::new();
        for uri in uris {
            let now = self.read(&uri);
            let Ok(mut watched) = self.watched.lock() else {
                break;
            };
            // Unsubscribed while this poll read it.
            let Some(last) = watched.get_mut(&uri) else {
                continue;
            };
            if *last != now {
                *last = now;
                out.push(json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/resources/updated",
                    "params": { "uri": uri }
                }));
            }
        }
        out
    }

    /// The `resources/templates/list` entry for tasks.
    pub fn templates() -> Value {
        json!([{
            "uriTemplate": format!("{TASK_URI_PREFIX}{{id}}"),
            "name": "task",
            "title": "A task on the project's board",
            "description": "A task as tasks_get reads it, as JSON. Subscribe to hear when a person or another agent adds a note or changes its state.",
            "mimeType": "application/json"
        }])
    }
}

fn poisoned() -> Refusal {
    (
        -32603,
        "the subscription table is unusable after a panic".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agents::{TaskChange, TaskState};

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("euc_mcp_subs_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn uris_name_tasks() {
        assert_eq!(Subscriptions::task_id("euc://tasks/12"), Some(12));
        assert_eq!(Subscriptions::task_id("euc://tasks/"), None);
        assert_eq!(Subscriptions::task_id("euc://tasks/1x"), None);
        assert_eq!(Subscriptions::task_id("euc://tasks/-1"), None);
        assert_eq!(Subscriptions::task_id("euc://result/ab"), None);
        assert_eq!(
            Subscriptions::task_id("euc://tasks/99999999999999999999999"),
            None
        );
    }

    #[test]
    fn a_changed_task_is_reported_once() {
        let root = project("change");
        let store = TaskStore::for_project(&root);
        let task = store
            .create("Paint the map", "", Default::default(), "Ollie")
            .unwrap();
        let uri = format!("{TASK_URI_PREFIX}{}", task.id);
        let subs = Subscriptions::new(&root);
        assert!(subs.subscribe("euc://result/0123").is_err());
        assert_eq!(subs.subscribe("euc://tasks/999").unwrap_err().0, -32002);
        subs.subscribe(&uri).unwrap();
        subs.subscribe(&uri).unwrap();
        assert_eq!(subs.watched(), std::slice::from_ref(&uri));
        assert!(subs.poll().is_empty(), "nothing changed yet");
        store
            .apply(
                task.id,
                "Ollie",
                TaskChange {
                    state: Some(TaskState::InProgress),
                    ..TaskChange::default()
                },
            )
            .unwrap();
        let updates = subs.poll();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["method"], "notifications/resources/updated");
        assert_eq!(updates[0]["params"]["uri"], uri);
        assert!(subs.poll().is_empty(), "one update per change");
        assert!(subs.read(&uri).unwrap().contains("in_progress"));
        assert!(subs.unsubscribe(&uri));
        assert!(!subs.unsubscribe(&uri));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn subscriptions_are_capped() {
        let root = project("cap");
        let store = TaskStore::for_project(&root);
        let subs = Subscriptions::new(&root);
        for i in 0..=MAX_SUBSCRIPTIONS {
            let task = store
                .create(&format!("t{i}"), "", Default::default(), "a")
                .unwrap();
            let result = subs.subscribe(&format!("{TASK_URI_PREFIX}{}", task.id));
            assert_eq!(result.is_ok(), i < MAX_SUBSCRIPTIONS, "{i}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
