//! Hierarchical state machines (BEH-08): data-driven states, each optionally hosting a behaviour
//! tree, with transitions on blackboard conditions or on the hosted tree finishing.
//!
//! The active configuration is a leaf state and its ancestors. Each think checks transitions from
//! the outermost active state inwards, so a parent's transition wins over a child's; taking one
//! exits up to the common ancestor, interrupting the trees it leaves, and enters the target and
//! its initial children. The deepest active state with a tree runs that tree.

use serde::{Deserialize, Serialize};

use crate::{BbLayout, BehaviorError, BtStatus, CmpOp};

/// When a transition fires.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WhenDef {
    /// A blackboard condition.
    Key {
        key: String,
        op: CmpOp,
        #[serde(default)]
        value: f64,
    },
    /// The source state's tree finished with this status.
    TreeDone(BtStatus),
    Always,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionDef {
    pub to: String,
    pub when: WhenDef,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateDef {
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    /// The tree this state runs, by name in the brain asset.
    #[serde(default)]
    pub tree: Option<String>,
    /// The child entered with this state, if it has children.
    #[serde(default)]
    pub initial: Option<String>,
    #[serde(default)]
    pub transitions: Vec<TransitionDef>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HsmDef {
    pub initial: String,
    pub states: Vec<StateDef>,
}

/// A cooked transition condition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    Key { key: u16, op: CmpOp, value: f64 },
    TreeDone(BtStatus),
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub to: u16,
    pub when: When,
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub name: String,
    pub parent: Option<u16>,
    pub tree: Option<u16>,
    pub initial: Option<u16>,
    pub transitions: Vec<Transition>,
}

/// A cooked state machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Hsm {
    pub states: Vec<State>,
    pub initial: u16,
}

/// Most states in one machine.
pub const MAX_STATES: usize = 256;
const MAX_DEPTH: usize = 16;

impl Hsm {
    /// Cooks `def`; `tree_index` resolves tree names in the brain asset.
    pub fn cook(
        def: &HsmDef,
        layout: &BbLayout,
        tree_index: impl Fn(&str) -> Option<u16>,
    ) -> Result<Self, BehaviorError> {
        let bad = |why: String| BehaviorError::InvalidAsset(format!("state machine: {why}"));
        if def.states.is_empty() || def.states.len() > MAX_STATES {
            return Err(bad(format!("needs 1 to {MAX_STATES} states")));
        }
        let index = |name: &str| {
            def.states
                .iter()
                .position(|s| s.name == name)
                .map(|i| i as u16)
                .ok_or_else(|| bad(format!("no state `{name}`")))
        };
        let mut states = Vec::new();
        for (i, s) in def.states.iter().enumerate() {
            if def.states[..i].iter().any(|o| o.name == s.name) {
                return Err(bad(format!("state `{}` declared twice", s.name)));
            }
            let mut transitions = Vec::new();
            for t in &s.transitions {
                let when = match &t.when {
                    WhenDef::Key { key, op, value } => {
                        if !value.is_finite() {
                            return Err(bad("a transition value must be finite".into()));
                        }
                        When::Key {
                            key: layout.index(key).ok_or_else(|| {
                                BehaviorError::MissingKey(key.clone(), s.name.clone())
                            })?,
                            op: *op,
                            value: *value,
                        }
                    }
                    WhenDef::TreeDone(st) => When::TreeDone(*st),
                    WhenDef::Always => When::Always,
                };
                transitions.push(Transition {
                    to: index(&t.to)?,
                    when,
                });
            }
            states.push(State {
                name: s.name.clone(),
                parent: s.parent.as_deref().map(index).transpose()?,
                tree: match &s.tree {
                    Some(t) => Some(tree_index(t).ok_or_else(|| bad(format!("no tree `{t}`")))?),
                    None => None,
                },
                initial: s.initial.as_deref().map(index).transpose()?,
                transitions,
            });
        }
        let hsm = Self {
            states,
            initial: index(&def.initial)?,
        };
        hsm.check()?;
        Ok(hsm)
    }

    /// Structural checks: parents form a forest no deeper than 16, initial children are children,
    /// and the machine's initial state is a root.
    pub fn check(&self) -> Result<(), BehaviorError> {
        let bad = |why: &str| BehaviorError::InvalidAsset(format!("state machine: {why}"));
        let n = self.states.len();
        let ok = |i: u16| usize::from(i) < n;
        if n == 0 || !ok(self.initial) {
            return Err(bad("initial state out of range"));
        }
        for (i, s) in self.states.iter().enumerate() {
            if s.parent.is_some_and(|p| !ok(p))
                || s.initial.is_some_and(|c| !ok(c))
                || s.tree.is_some_and(|t| t == u16::MAX)
                || s.transitions.iter().any(|t| !ok(t.to))
            {
                return Err(bad("index out of range"));
            }
            let mut depth = 0;
            let mut at = s.parent;
            while let Some(p) = at {
                depth += 1;
                if depth > MAX_DEPTH || usize::from(p) == i {
                    return Err(bad("parents loop or nest deeper than 16"));
                }
                at = self.states[usize::from(p)].parent;
            }
            if let Some(c) = s.initial {
                if self.states[usize::from(c)].parent != Some(i as u16) {
                    return Err(bad("an initial child must be a child"));
                }
            }
        }
        if self.states[usize::from(self.initial)].parent.is_some() {
            return Err(bad("the initial state must be a root"));
        }
        Ok(())
    }

    /// `state` and its ancestors, outermost first.
    pub fn path(&self, state: u16) -> Vec<u16> {
        let mut p = vec![state];
        let mut at = self.states[usize::from(state)].parent;
        while let Some(s) = at {
            p.push(s);
            at = self.states[usize::from(s)].parent;
        }
        p.reverse();
        p
    }

    /// Follows initial children down from `state` to a leaf.
    pub fn descend(&self, mut state: u16) -> u16 {
        for _ in 0..=MAX_DEPTH {
            match self.states[usize::from(state)].initial {
                Some(c) => state = c,
                None => break,
            }
        }
        state
    }

    /// The deepest state on `path` that hosts a tree.
    pub fn running_tree(&self, leaf: u16) -> Option<(u16, u16)> {
        self.path(leaf)
            .into_iter()
            .rev()
            .find_map(|s| self.states[usize::from(s)].tree.map(|t| (s, t)))
    }

    /// The first transition that fires from the active configuration ending at `leaf`, checking
    /// outer states first. `tree_status` is the last result of each state's tree.
    pub fn fire(
        &self,
        leaf: u16,
        key: impl Fn(u16, CmpOp, f64) -> bool,
        tree_status: impl Fn(u16) -> Option<BtStatus>,
    ) -> Option<(u16, u16)> {
        for s in self.path(leaf) {
            for t in &self.states[usize::from(s)].transitions {
                let fires = match t.when {
                    When::Key { key: k, op, value } => key(k, op, value),
                    When::TreeDone(st) => tree_status(s) == Some(st),
                    When::Always => true,
                };
                if fires {
                    return Some((s, t.to));
                }
            }
        }
        None
    }
}
