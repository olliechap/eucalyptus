//! Names for documents, transactions and groups, and for the people and agents who make them.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A document with its own undo stacks: the settings, a level, a graph.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DocumentId(pub String);

impl DocumentId {
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DocumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A committed transaction, numbered from 1 in commit order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TxId(pub u64);

impl fmt::Display for TxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Transactions undone, accepted or rejected together, such as everything one agent run did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TxGroupId(pub u64);

impl fmt::Display for TxGroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "group {}", self.0)
    }
}

/// People and agents are both participants, with the same history and review (COLLAB-D1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantKind {
    Human,
    Agent,
}

/// A participant's stable id. JSON writes it as 32 hex digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticipantId(pub u128);

impl ParticipantId {
    /// The person at this studio, whatever name they give it.
    pub const LOCAL: ParticipantId = ParticipantId(1);

    /// A stable id for a name, such as an agent's client name. Never [`ParticipantId::LOCAL`].
    pub fn from_name(name: &str) -> Self {
        // Two FNV-1a passes with different offsets: stable across runs and platforms.
        let hash = |offset: u64| {
            name.bytes().fold(offset, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            })
        };
        let id = (u128::from(hash(0xcbf2_9ce4_8422_2325)) << 64)
            | u128::from(hash(0x6c62_272e_07bb_0142));
        Self(id.max(2))
    }
}

impl fmt::Display for ParticipantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl Serialize for ParticipantId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ParticipantId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        u128::from_str_radix(&text, 16)
            .map(ParticipantId)
            .map_err(serde::de::Error::custom)
    }
}

/// Who made a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub kind: ParticipantKind,
    pub id: ParticipantId,
    /// What people read: the person's name, or the agent's client such as `claude-code`.
    pub name: String,
    /// The agent run this belongs to, from the task board. Its changes form one group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_run: Option<String>,
}

impl Author {
    /// The person at this studio. An empty name reads `studio`, as tasks and approvals do.
    pub fn local(name: &str) -> Self {
        let name = name.trim();
        Self {
            kind: ParticipantKind::Human,
            id: ParticipantId::LOCAL,
            name: if name.is_empty() { "studio" } else { name }.to_string(),
            agent_run: None,
        }
    }

    /// Another person, such as a collaborator in a shared session.
    pub fn human(name: &str) -> Self {
        Self {
            kind: ParticipantKind::Human,
            id: ParticipantId::from_name(&format!("human:{name}")),
            name: name.to_string(),
            agent_run: None,
        }
    }

    /// An agent, by its client name, optionally on a run.
    pub fn agent(client: &str, run: Option<String>) -> Self {
        Self {
            kind: ParticipantKind::Agent,
            id: ParticipantId::from_name(&format!("agent:{client}")),
            name: client.to_string(),
            agent_run: run,
        }
    }

    pub fn is_agent(&self) -> bool {
        self.kind == ParticipantKind::Agent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_round_trip_through_json() {
        let a = ParticipantId::from_name("agent:claude-code");
        assert_eq!(a, ParticipantId::from_name("agent:claude-code"));
        assert_ne!(a, ParticipantId::from_name("agent:codex"));
        assert_ne!(ParticipantId::from_name(""), ParticipantId::LOCAL);
        let author = Author::agent("claude-code", Some("run-7".into()));
        let json = serde_json::to_string(&author).unwrap();
        assert_eq!(serde_json::from_str::<Author>(&json).unwrap(), author);
        assert_eq!(Author::local("  ").name, "studio");
        assert_eq!(Author::local("Sam").id, ParticipantId::LOCAL);
        assert!(!Author::human("Sam").is_agent());
    }
}
