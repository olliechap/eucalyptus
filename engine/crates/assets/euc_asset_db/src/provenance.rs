//! Where an asset came from, under what licence, and who approved it.
//!
//! Provenance is append-only: each import, regeneration or agent edit adds a
//! [`ProvenanceEntry`] for the bytes it produced. A harness-made file is
//! [`Origin::Generated`]; it ships only once a person has approved those exact bytes, which the
//! task board or the studio records with [`crate::WriteTxn::approve`] when the person marks the
//! review task done.

use serde::{Deserialize, Serialize};

use crate::id::{AssetId, ContentHash, UserId};

/// Who or what made an asset version. A field it does not have is refused ([`crate::MetaFile`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Origin {
    /// A person, in a tool of their choice.
    Human { user: UserId, tool: Option<String> },
    /// An agent edited it through the engine (a task-board run).
    Agent {
        role: String,
        run: String,
        task: Option<String>,
    },
    /// A harness made the file outside the engine and the pipeline imported it.
    Generated {
        /// The generating model and version, as the harness reports them.
        model: String,
        model_version: String,
        /// blake3 of the prompt, so the request can be traced without storing it.
        prompt_hash: ContentHash,
        /// The harness that ran the model: `claude-code`, `codex-cli`.
        backend: String,
        /// The task on the board this asset was made for.
        task: Option<String>,
        /// The harness run on that task, when the harness reports it.
        #[serde(default)]
        run: Option<String>,
    },
    /// Bought or downloaded content.
    ThirdParty {
        source_url: String,
        vendor: Option<String>,
    },
    /// Output of a procedural graph: a bake's file (procedural-generation).
    Procedural {
        /// The graph's id, from its content path.
        graph: AssetId,
        seed: u64,
        /// The graph's content hash as the bake keyed it (64 hex digits): its nodes and
        /// parameters without the editor layout, with every source raster's hash bound in.
        /// Empty in an entry an older tool wrote.
        #[serde(default)]
        graph_hash: String,
        /// The output pin that wrote the file and its node's type and version:
        /// `<node>.<pin> <type>@<version>`. Empty for a file no single node wrote (the bake's
        /// manifest) and in an entry an older tool wrote.
        #[serde(default)]
        node: String,
        /// The cook step and its version that baked the bytes: `euc.procgen.bake@1`. Empty in an
        /// entry an older tool wrote.
        #[serde(default)]
        step: String,
    },
}

impl Origin {
    pub fn kind(&self) -> OriginKind {
        match self {
            Origin::Human { .. } => OriginKind::Human,
            Origin::Agent { .. } => OriginKind::Agent,
            Origin::Generated { .. } => OriginKind::Generated,
            Origin::ThirdParty { .. } => OriginKind::ThirdParty,
            Origin::Procedural { .. } => OriginKind::Procedural,
        }
    }

    /// The task-board task, for agent and generated origins.
    pub fn task(&self) -> Option<&str> {
        match self {
            Origin::Agent { task, .. } | Origin::Generated { task, .. } => task.as_deref(),
            _ => None,
        }
    }
}

/// [`Origin`] without its fields, for queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum OriginKind {
    Human,
    Agent,
    Generated,
    ThirdParty,
    Procedural,
}

/// One version of an asset: the bytes it produced and where they came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvenanceEntry {
    /// The source bytes this entry describes.
    pub produced: ContentHash,
    pub origin: Origin,
    /// SPDX expression: `CC0-1.0`, `LicenseRef-Studio-Internal`.
    pub licence: String,
    #[serde(default)]
    pub attribution: Option<String>,
    /// Consent record for voice or likeness, required by rule for those assets.
    #[serde(default)]
    pub consent: Option<String>,
    /// The person who approved these bytes on the task board.
    #[serde(default)]
    pub approved_by: Option<UserId>,
    #[serde(default)]
    pub approved_at_unix_ms: Option<u64>,
    pub at_unix_ms: u64,
}

impl ProvenanceEntry {
    pub fn new(produced: ContentHash, origin: Origin, licence: impl Into<String>) -> Self {
        Self {
            produced,
            origin,
            licence: licence.into(),
            attribution: None,
            consent: None,
            approved_by: None,
            approved_at_unix_ms: None,
            at_unix_ms: now_unix_ms(),
        }
    }
}

/// Append-only history of an asset's versions, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Provenance {
    pub entries: Vec<ProvenanceEntry>,
}

impl Provenance {
    /// The newest entry that describes exactly these bytes.
    pub fn for_hash(&self, hash: ContentHash) -> Option<&ProvenanceEntry> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.produced == hash)
    }

    pub fn latest(&self) -> Option<&ProvenanceEntry> {
        self.entries.last()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Why bytes with this hash may not ship as generated content, or `None` when they may.
    ///
    /// Generated bytes need a recorded approval. A file whose newest entry is generated but
    /// whose bytes changed since is treated as unapproved generated content too.
    pub fn generated_approval_gap(&self, hash: ContentHash) -> Option<String> {
        match self.for_hash(hash) {
            Some(entry) => match (&entry.origin, &entry.approved_by) {
                (Origin::Generated { task, .. }, None) => Some(format!(
                    "generated content is not approved{}",
                    task.as_deref()
                        .map(|task| format!(" (task {task} is not marked done)"))
                        .unwrap_or_default()
                )),
                _ => None,
            },
            None => match self.latest() {
                Some(entry) if entry.origin.kind() == OriginKind::Generated => Some(
                    "the file changed since its generated version was recorded; re-import it and get the new bytes approved"
                        .to_string(),
                ),
                _ => None,
            },
        }
    }
}

/// Milliseconds since the Unix epoch. Tools only; cooked data never stores it.
#[allow(clippy::disallowed_methods)] // Provenance dates are wall-clock by design.
pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// True when `text` reads as an SPDX licence expression: identifiers (`MIT`, `CC0-1.0`,
/// `LicenseRef-Studio-Internal`) joined by `AND`, `OR` and `WITH`, with parentheses.
/// `NONE` and `NOASSERTION` say no licence is known, so they do not count.
pub fn is_spdx_expression(text: &str) -> bool {
    let spaced = text.replace('(', " ( ").replace(')', " ) ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    if tokens.is_empty() {
        return false;
    }
    let mut depth = 0i32;
    let mut expect_id = true;
    for token in tokens {
        match token {
            "(" if expect_id => depth += 1,
            ")" if !expect_id => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            "AND" | "OR" | "WITH" if !expect_id => expect_id = true,
            "NONE" | "NOASSERTION" => return false,
            id if expect_id => {
                let id = id.strip_suffix('+').unwrap_or(id);
                if id.is_empty()
                    || !id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                {
                    return false;
                }
                expect_id = false;
            }
            _ => return false,
        }
    }
    depth == 0 && !expect_id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generated(task: &str) -> Origin {
        Origin::Generated {
            model: "mesh-gen".into(),
            model_version: "1".into(),
            prompt_hash: ContentHash::of(b"a crane"),
            backend: "claude-code".into(),
            task: Some(task.into()),
            run: None,
        }
    }

    #[test]
    fn generated_bytes_need_an_approval_for_those_exact_bytes() {
        let v1 = ContentHash::of(b"v1");
        let mut provenance = Provenance::default();
        assert!(provenance.generated_approval_gap(v1).is_none(), "no entry");
        provenance
            .entries
            .push(ProvenanceEntry::new(v1, generated("T-7"), "CC0-1.0"));
        let gap = provenance.generated_approval_gap(v1).unwrap();
        assert!(gap.contains("T-7"), "{gap}");
        provenance.entries[0].approved_by = Some(UserId::new("u:alice"));
        assert!(provenance.generated_approval_gap(v1).is_none());
        // The harness rewrote the file after approval.
        let v2 = ContentHash::of(b"v2");
        assert!(provenance.generated_approval_gap(v2).is_some());
        // A person's edit of the generated file needs no generated approval.
        provenance.entries.push(ProvenanceEntry::new(
            v2,
            Origin::Human {
                user: UserId::new("u:bob"),
                tool: None,
            },
            "CC0-1.0",
        ));
        assert!(provenance.generated_approval_gap(v2).is_none());
    }

    #[test]
    fn a_procedural_entry_from_before_the_bake_fields_still_reads() {
        let graph = AssetId::from_path("world/zone.procgraph.ron");
        let old = format!("Procedural(graph: \"{graph}\", seed: 7)");
        let origin: Origin = ron::from_str(&old).expect("an old entry reads");
        assert_eq!(
            origin,
            Origin::Procedural {
                graph,
                seed: 7,
                graph_hash: String::new(),
                node: String::new(),
                step: String::new(),
            }
        );
        let new = Origin::Procedural {
            graph,
            seed: 7,
            graph_hash: "ab".repeat(32),
            node: "3.placements scatter.place@1".into(),
            step: "euc.procgen.bake@1".into(),
        };
        let text = ron::to_string(&new).expect("writes");
        assert_eq!(ron::from_str::<Origin>(&text).expect("reads"), new);
    }

    #[test]
    fn spdx_expressions() {
        for good in [
            "MIT",
            "CC0-1.0",
            "MIT OR Apache-2.0",
            "(MIT OR Apache-2.0) AND BSD-3-Clause",
            "GPL-2.0+ WITH Classpath-exception-2.0",
            "LicenseRef-Studio-Internal",
        ] {
            assert!(is_spdx_expression(good), "{good}");
        }
        for bad in ["", "MIT OR", "(MIT", "MIT)", "NOASSERTION", "a b", "MIT/X"] {
            assert!(!is_spdx_expression(bad), "{bad}");
        }
    }
}
