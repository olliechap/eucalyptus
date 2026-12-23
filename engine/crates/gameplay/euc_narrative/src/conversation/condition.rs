//! Dialogue conditions (NARR-09): a closed set of tests over facts a game fills, the mission
//! journal, and the answers given so far. They read a [`DialogueFacts`], never the world.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::quest::{ChoiceId, MissionJournal, MissionState, ObjectiveId, ObjectiveState, QuestKey};

/// The deepest a condition may nest (a leaf is 1).
pub const MAX_CONDITION_DEPTH: usize = 8;

/// How a fact compares with a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    fn test(self, a: i64, b: i64) -> bool {
        match self {
            Cmp::Eq => a == b,
            Cmp::Ne => a != b,
            Cmp::Lt => a < b,
            Cmp::Le => a <= b,
            Cmp::Gt => a > b,
            Cmp::Ge => a >= b,
        }
    }
}

/// What a line variant, a choice option or a condition node asks of the game. New predicates
/// are new variants, never strings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DialogueCondition {
    /// A fact the game fills (tags as 0 or 1, item counts, windows as flags); a missing fact
    /// reads 0.
    Fact {
        key: QuestKey,
        cmp: Cmp,
        value: i64,
    },
    /// An objective of the running mission is in this state.
    Objective {
        id: ObjectiveId,
        state: ObjectiveState,
    },
    /// The mission is in this state.
    Mission(MissionState),
    /// A choice was answered with this option: this conversation's answers first, then the
    /// journal's (the last answer wins).
    Chose {
        choice: ChoiceId,
        option: u32,
    },
    All(Vec<DialogueCondition>),
    Any(Vec<DialogueCondition>),
    Not(Box<DialogueCondition>),
}

impl DialogueCondition {
    /// Whether it holds. `Objective`, `Mission` and `Chose` with nothing to read are false.
    pub fn holds(&self, facts: &dyn DialogueFacts) -> bool {
        match self {
            Self::Fact { key, cmp, value } => cmp.test(facts.fact(*key).unwrap_or(0), *value),
            Self::Objective { id, state } => facts.objective(*id) == Some(*state),
            Self::Mission(state) => facts.mission() == Some(*state),
            Self::Chose { choice, option } => facts.chose(*choice) == Some(*option),
            Self::All(all) => all.iter().all(|c| c.holds(facts)),
            Self::Any(any) => any.iter().any(|c| c.holds(facts)),
            Self::Not(c) => !c.holds(facts),
        }
    }

    /// How deep it nests; a leaf is 1.
    pub fn depth(&self) -> usize {
        match self {
            Self::All(cs) | Self::Any(cs) => 1 + cs.iter().map(Self::depth).max().unwrap_or(0),
            Self::Not(c) => 1 + c.depth(),
            _ => 1,
        }
    }

    /// Within the depth limit, with no empty `All` or `Any`.
    pub(crate) fn check(&self) -> bool {
        fn walk(c: &DialogueCondition, depth: usize) -> bool {
            if depth > MAX_CONDITION_DEPTH {
                return false;
            }
            match c {
                DialogueCondition::All(cs) | DialogueCondition::Any(cs) => {
                    !cs.is_empty() && cs.iter().all(|c| walk(c, depth + 1))
                }
                DialogueCondition::Not(c) => walk(c, depth + 1),
                _ => true,
            }
        }
        walk(self, 1)
    }
}

/// What conditions may read.
pub trait DialogueFacts {
    /// A fact by key; `None` reads as 0.
    fn fact(&self, key: QuestKey) -> Option<i64>;
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState>;
    fn mission(&self) -> Option<MissionState>;
    /// The last answer to a choice.
    fn chose(&self, choice: ChoiceId) -> Option<u32>;
}

/// No facts: every answer is `None`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFacts;

impl DialogueFacts for NoFacts {
    fn fact(&self, _: QuestKey) -> Option<i64> {
        None
    }
    fn objective(&self, _: ObjectiveId) -> Option<ObjectiveState> {
        None
    }
    fn mission(&self) -> Option<MissionState> {
        None
    }
    fn chose(&self, _: ChoiceId) -> Option<u32> {
        None
    }
}

/// The game's facts for dialogue. Narrative reads it and never writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FactTable {
    facts: BTreeMap<QuestKey, i64>,
}

impl euc_ecs::Resource for FactTable {}

impl FactTable {
    pub fn set(&mut self, key: QuestKey, value: i64) {
        self.facts.insert(key, value);
    }

    pub fn get(&self, key: QuestKey) -> Option<i64> {
        self.facts.get(&key).copied()
    }

    pub fn remove(&mut self, key: QuestKey) -> Option<i64> {
        self.facts.remove(&key)
    }

    /// In key order.
    pub fn iter(&self) -> impl Iterator<Item = (QuestKey, i64)> + '_ {
        self.facts.iter().map(|(k, v)| (*k, *v))
    }
}

impl DialogueFacts for FactTable {
    fn fact(&self, key: QuestKey) -> Option<i64> {
        self.get(key)
    }
    fn objective(&self, _: ObjectiveId) -> Option<ObjectiveState> {
        None
    }
    fn mission(&self) -> Option<MissionState> {
        None
    }
    fn chose(&self, _: ChoiceId) -> Option<u32> {
        None
    }
}

/// Facts from the world: the game's [`FactTable`] and the [`MissionJournal`], either absent.
#[derive(Clone, Copy, Debug, Default)]
pub struct WorldFacts<'a> {
    pub table: Option<&'a FactTable>,
    pub journal: Option<&'a MissionJournal>,
}

impl DialogueFacts for WorldFacts<'_> {
    fn fact(&self, key: QuestKey) -> Option<i64> {
        self.table.and_then(|t| t.get(key))
    }
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState> {
        self.journal.and_then(|j| j.objective(id)).map(|o| o.state)
    }
    fn mission(&self) -> Option<MissionState> {
        self.journal.map(|j| j.state)
    }
    fn chose(&self, choice: ChoiceId) -> Option<u32> {
        self.journal?
            .choices
            .iter()
            .rev()
            .find(|(c, _)| *c == choice)
            .map(|(_, o)| *o)
    }
}

/// The runner's own answers in front of another set of facts.
pub(crate) struct WithAnswers<'a> {
    pub answers: &'a [(ChoiceId, u32)],
    pub facts: &'a dyn DialogueFacts,
}

impl DialogueFacts for WithAnswers<'_> {
    fn fact(&self, key: QuestKey) -> Option<i64> {
        self.facts.fact(key)
    }
    fn objective(&self, id: ObjectiveId) -> Option<ObjectiveState> {
        self.facts.objective(id)
    }
    fn mission(&self) -> Option<MissionState> {
        self.facts.mission()
    }
    fn chose(&self, choice: ChoiceId) -> Option<u32> {
        self.answers
            .iter()
            .rev()
            .find(|(c, _)| *c == choice)
            .map(|(_, o)| *o)
            .or_else(|| self.facts.chose(choice))
    }
}
