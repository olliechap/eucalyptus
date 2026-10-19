//! Explain and generate requests: the studio does not call a model. It files a task on the
//! board for the person's own agent with the graph attached, and a graph the agent returns
//! waits as a proposal until a person applies or discards it.
//!
//! Each request is a folder under [`DIR`] in the project:
//!
//! - `request.ron`: what was asked, of which graph, the task it filed, and its state;
//! - `graph.txt`: the graph as compact text with its node kinds' descriptions;
//! - `graph.<ext>`: the graph's file as it was when the request was filed (the base);
//! - `proposal.<ext>`: written by the agent for a generate request: the whole changed graph.
//!
//! Applying a proposal applies the changes from the base to the proposal onto the graph as it
//! is now ([`crate::commands::ApplyChanges`]), so edits made since the request stay.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Graph, GraphModel};
use crate::types::NodeId;

/// Where requests live, from the project root.
pub const DIR: &str = ".eucalyptus/graph-requests";

/// What the person asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestKind {
    /// An explanation, answered as a note on the task.
    Explain,
    /// A changed graph, answered as `proposal.<ext>`.
    Generate,
}

/// Where a request stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestState {
    #[default]
    Open,
    /// A person applied the proposal.
    Applied,
    /// A person discarded the proposal, or closed the request.
    Discarded,
}

/// `request.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestRecord {
    pub kind: RequestKind,
    /// The graph's project path.
    pub asset: String,
    /// The nodes the request is about; empty for the whole graph.
    #[serde(default)]
    pub nodes: Vec<u64>,
    /// The person's words.
    #[serde(default)]
    pub ask: String,
    /// The task filed on the board; 0 until it is filed.
    #[serde(default)]
    pub task: u64,
    #[serde(default)]
    pub state: RequestState,
    pub created_ms: u64,
}

/// A request read back from its folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// The folder, from the project root.
    pub dir: String,
    pub record: RequestRecord,
    /// `proposal.<ext>` from the project root, once the agent has written it.
    pub proposal: Option<String>,
}

impl Request {
    /// The base: the graph's file as it was when the request was filed.
    pub fn base(&self) -> String {
        format!("{}/graph.{}", self.dir, extension(&self.record.asset))
    }

    /// Where the agent writes its proposal.
    pub fn proposal_path(&self) -> String {
        format!("{}/proposal.{}", self.dir, extension(&self.record.asset))
    }

    /// True while a proposal waits for a person.
    pub fn awaits_review(&self) -> bool {
        self.record.state == RequestState::Open && self.proposal.is_some()
    }
}

fn extension(asset: &str) -> &str {
    Path::new(asset)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("graph")
}

fn stem(asset: &str) -> String {
    let name = Path::new(asset)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("graph");
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The text an agent reads: the graph (or the nodes) as compact text, then what each node
/// kind in it does.
pub fn explain_text(graph: &Graph, nodes: Option<&[NodeId]>) -> String {
    let mut out = graph.to_text(nodes);
    let kinds: BTreeSet<&str> = graph
        .doc
        .nodes
        .iter()
        .filter(|n| nodes.is_none_or(|ids| ids.contains(&n.id)))
        .map(|n| n.kind.as_str())
        .collect();
    if !kinds.is_empty() {
        out.push_str("\nnode kinds\n");
        for kind in kinds {
            match graph.desc(kind) {
                Some(desc) if !desc.docs.is_empty() => {
                    out.push_str(&format!("{kind} \"{}\": {}\n", desc.title, desc.docs));
                }
                Some(desc) => out.push_str(&format!("{kind} \"{}\"\n", desc.title)),
                None => out.push_str(&format!("{kind}\n")),
            }
        }
    }
    out
}

/// A request ready to file: its task's words and the files that go with it.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub request: Request,
    pub title: String,
    /// The task's intent: what the agent should do, and where things are.
    pub intent: String,
    /// Files to write, from the project root, with their text.
    pub files: Vec<(String, String)>,
}

impl Draft {
    /// The files an agent reads: the graph text, its file, and the graph itself.
    pub fn attachments(&self) -> Vec<String> {
        vec![
            self.request.record.asset.clone(),
            format!("{}/graph.txt", self.request.dir),
            self.request.base(),
        ]
    }

    /// What the agent may write.
    pub fn write_set(&self) -> Vec<String> {
        match self.request.record.kind {
            RequestKind::Explain => Vec::new(),
            RequestKind::Generate => vec![self.request.proposal_path()],
        }
    }
}

/// Drafts a request about `graph`. `file` is the graph's file text as it is now (its export),
/// kept as the base.
pub fn draft(
    graph: &Graph,
    file: &str,
    kind: RequestKind,
    nodes: &[NodeId],
    ask: &str,
    now_ms: u64,
) -> Draft {
    let asset = graph.asset.clone();
    let dir = format!("{DIR}/{}-{now_ms}", stem(&asset));
    let request = Request {
        dir: dir.clone(),
        record: RequestRecord {
            kind,
            asset: asset.clone(),
            nodes: nodes.iter().map(|n| n.0).collect(),
            ask: ask.trim().to_string(),
            task: 0,
            state: RequestState::Open,
            created_ms: now_ms,
        },
        proposal: None,
    };
    let name = Path::new(&asset)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&asset)
        .to_string();
    let scope = match nodes.len() {
        0 => String::new(),
        1 => format!(" (node {})", nodes[0].0),
        n => format!(
            " ({n} nodes: {})",
            nodes
                .iter()
                .map(|id| id.0.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let ask = ask.trim();
    // The person's words as a sentence, so the intent reads on.
    let said = match ask.chars().last() {
        Some('.' | '?' | '!') | None => ask.to_string(),
        Some(_) => format!("{ask}."),
    };
    let read = format!(
        "The graph is attached: {dir}/graph.txt has it as compact text with what each node kind does, and {base} is its file as it was when this task was filed.",
        base = request.base()
    );
    let (title, intent) = match kind {
        RequestKind::Explain => {
            let title = format!("Explain the graph {name}{scope}");
            let mut intent = format!("Explain what {asset}{scope} does, in plain words, for the people who work on it. {read} Answer in a note on this task. Change no files.");
            if !ask.is_empty() {
                intent.push_str(&format!(" They asked: {said}"));
            }
            (title, intent)
        }
        RequestKind::Generate => {
            let title = format!("Change the graph {name}: {}", first_words(ask, 8));
            let intent = format!(
                "Change {asset}{scope}: {said} {read} Write the whole changed graph, in the same file format, to {proposal}. Keep the ids of nodes you keep. Do not edit {asset} itself: the studio shows your proposal as a diff on the Graphs page, and a person applies or discards it.",
                proposal = request.proposal_path()
            );
            (title, intent)
        }
    };
    let files = vec![
        (
            format!("{dir}/graph.txt"),
            explain_text(graph, (!nodes.is_empty()).then_some(nodes)),
        ),
        (request.base(), file.to_string()),
    ];
    Draft {
        request,
        title,
        intent,
        files,
    }
}

fn first_words(text: &str, count: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= count {
        words.join(" ")
    } else {
        format!("{}...", words[..count].join(" "))
    }
}

/// Writes a draft's files and `request.ron` under `root`.
pub fn write(root: &Path, draft: &Draft) -> std::io::Result<()> {
    std::fs::create_dir_all(root.join(&draft.request.dir))?;
    for (path, text) in &draft.files {
        std::fs::write(root.join(path), text)?;
    }
    save(root, &draft.request)
}

/// Writes a request's `request.ron`.
pub fn save(root: &Path, request: &Request) -> std::io::Result<()> {
    let text = euc_reflect::to_ron(&request.record)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    std::fs::write(root.join(&request.dir).join("request.ron"), text)
}

/// Removes a request's folder, for a request whose task was not filed.
pub fn remove(root: &Path, request: &Request) {
    let _ = std::fs::remove_dir_all(root.join(&request.dir));
}

/// Every request about `asset` (all requests when `None`), oldest first.
pub fn list(root: &Path, asset: Option<&str>) -> Vec<Request> {
    let Ok(entries) = std::fs::read_dir(root.join(DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<Request> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let folder: PathBuf = entry.path();
            let text = std::fs::read_to_string(folder.join("request.ron")).ok()?;
            let record: RequestRecord = euc_reflect::from_ron(&text).ok()?;
            if asset.is_some_and(|asset| asset != record.asset) {
                return None;
            }
            let dir = format!("{DIR}/{name}");
            let proposal = format!("{dir}/proposal.{}", extension(&record.asset));
            let proposal = root.join(&proposal).is_file().then_some(proposal);
            Some(Request {
                dir,
                record,
                proposal,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.record.created_ms, &a.dir).cmp(&(b.record.created_ms, &b.dir)));
    out
}

/// The request a proposal file belongs to.
pub fn of_proposal(root: &Path, path: &str) -> Option<Request> {
    let dir = Path::new(path).parent()?.to_str()?;
    if !dir.starts_with(DIR) {
        return None;
    }
    list(root, None)
        .into_iter()
        .find(|r| r.dir == dir && r.proposal.as_deref() == Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::MathAdapter;
    use crate::GraphDomainAdapter;
    use std::sync::Arc;

    fn graph() -> Graph {
        let adapter = MathAdapter::new();
        Graph::new(
            "content/graphs/sum.mtestgraph",
            adapter.starter(),
            Arc::new(adapter),
        )
    }

    #[test]
    fn a_generate_request_attaches_the_graph_and_names_where_the_answer_goes() {
        let graph = graph();
        let out = graph.doc.nodes[0].id;
        let draft = draft(
            &graph,
            "FILE",
            RequestKind::Generate,
            &[out],
            "  add a constant 2  ",
            42,
        );
        assert_eq!(draft.request.dir, ".eucalyptus/graph-requests/sum-42");
        assert!(draft
            .title
            .starts_with("Change the graph sum.mtestgraph: add a constant 2"));
        assert!(draft.intent.contains("proposal.mtestgraph"));
        assert!(draft.intent.contains("a person applies or discards it"));
        assert_eq!(draft.write_set(), vec![draft.request.proposal_path()]);
        assert_eq!(draft.files[1], (draft.request.base(), "FILE".to_string()));
        assert!(draft.files[0].1.contains("node kinds"));
        assert_eq!(draft.request.record.ask, "add a constant 2");

        let root = std::env::temp_dir().join(format!("euc-graph-requests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        write(&root, &draft).unwrap();
        let found = list(&root, Some(&graph.asset));
        assert_eq!(found.len(), 1);
        assert!(!found[0].awaits_review());
        std::fs::write(root.join(draft.request.proposal_path()), "NEW").unwrap();
        let found = list(&root, Some(&graph.asset));
        assert!(found[0].awaits_review());
        assert_eq!(
            of_proposal(&root, &draft.request.proposal_path()).map(|r| r.dir),
            Some(draft.request.dir.clone())
        );
        let mut closed = found[0].clone();
        closed.record.state = RequestState::Applied;
        save(&root, &closed).unwrap();
        assert!(!list(&root, None)[0].awaits_review());
        assert!(list(&root, Some("other.mgraph")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_explain_request_changes_no_files() {
        let draft = draft(&graph(), "FILE", RequestKind::Explain, &[], "", 7);
        assert_eq!(draft.title, "Explain the graph sum.mtestgraph");
        assert!(draft.intent.contains("Answer in a note on this task"));
        assert!(draft.write_set().is_empty());
        assert_eq!(draft.attachments().len(), 3);
    }
}
