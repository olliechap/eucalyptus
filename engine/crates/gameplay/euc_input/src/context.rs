//! Bindings and contexts. A context is a named group of bindings with a priority and a
//! consumption policy; a stack of them decides which binding drives each action.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::action::ActionId;
use crate::control::Control;
use crate::modifier::Modifier;
use crate::trigger::Trigger;

/// A control bound to an action, with its modifier chain and trigger.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub action: ActionId,
    pub control: Control,
    pub trigger: Trigger,
    pub modifiers: Vec<Modifier>,
}

impl Binding {
    /// A binding with no modifiers.
    pub fn new(action: ActionId, control: Control, trigger: Trigger) -> Self {
        Self {
            action,
            control,
            trigger,
            modifiers: Vec::new(),
        }
    }

    /// Adds a modifier to the end of the chain.
    pub fn with(mut self, modifier: Modifier) -> Self {
        self.modifiers.push(modifier);
        self
    }
}

/// Which controls a context hides from the contexts below it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ConsumePolicy {
    /// Lower contexts still see every control.
    #[default]
    None,
    /// Controls bound to these actions in this context are hidden from lower contexts.
    Listed(Vec<String>),
    /// Every control is hidden from lower contexts. A menu uses this so play gets nothing.
    All,
}

/// A named group of bindings with a priority and a consumption policy.
#[derive(Clone, Debug, PartialEq)]
pub struct InputContext {
    pub name: Cow<'static, str>,
    pub priority: i16,
    pub bindings: Vec<Binding>,
    pub consume: ConsumePolicy,
}

impl InputContext {
    /// An empty context that consumes nothing.
    pub fn new(name: impl Into<Cow<'static, str>>, priority: i16) -> Self {
        Self {
            name: name.into(),
            priority,
            bindings: Vec::new(),
            consume: ConsumePolicy::None,
        }
    }

    pub fn bind(mut self, binding: Binding) -> Self {
        self.bindings.push(binding);
        self
    }

    pub fn consuming(mut self, consume: ConsumePolicy) -> Self {
        self.consume = consume;
        self
    }

    /// True if `action` is in the consumed list.
    pub(crate) fn consumes(&self, action: ActionId) -> bool {
        match &self.consume {
            ConsumePolicy::None => false,
            ConsumePolicy::All => true,
            ConsumePolicy::Listed(names) => names.iter().any(|n| ActionId::from_name(n) == action),
        }
    }
}

/// A binding as data: the action by name, the control in text form.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BindingDef {
    pub action: String,
    pub control: Control,
    #[serde(default = "default_trigger")]
    pub trigger: Trigger,
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
}

fn default_trigger() -> Trigger {
    Trigger::Down
}

/// A context as data (RON or JSON): `{name, priority, consume, bindings}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContextDef {
    pub name: String,
    pub priority: i16,
    #[serde(default)]
    pub consume: ConsumePolicy,
    pub bindings: Vec<BindingDef>,
}

impl ContextDef {
    /// Parses a context from RON.
    pub fn from_ron(text: &str) -> Result<Self, crate::InputError> {
        euc_reflect::from_ron(text).map_err(|err| crate::InputError::Document(err.to_string()))
    }

    /// Resolves action names to ids.
    pub fn resolve(&self) -> InputContext {
        InputContext {
            name: Cow::Owned(self.name.clone()),
            priority: self.priority,
            consume: self.consume.clone(),
            bindings: self
                .bindings
                .iter()
                .map(|b| Binding {
                    action: ActionId::from_name(&b.action),
                    control: b.control.clone(),
                    trigger: b.trigger,
                    modifiers: b.modifiers.clone(),
                })
                .collect(),
        }
    }
}

/// An ordered set of contexts. Higher priority wins; at equal priority the later push wins.
#[derive(Clone, Debug, Default)]
pub struct ContextStack {
    contexts: Vec<(u64, InputContext)>,
    next_id: u64,
}

impl ContextStack {
    /// A stack whose context ids start above `base`, so two stacks never share an id.
    pub(crate) fn with_id_base(base: u64) -> Self {
        Self {
            contexts: Vec::new(),
            next_id: base,
        }
    }

    pub fn push(&mut self, context: InputContext) {
        self.next_id += 1;
        self.contexts.push((self.next_id, context));
    }

    /// Removes the most recently pushed context.
    pub fn pop(&mut self) -> Option<InputContext> {
        self.contexts.pop().map(|(_, c)| c)
    }

    /// Removes the most recently pushed context with this name.
    pub fn remove(&mut self, name: &str) -> bool {
        match self.contexts.iter().rposition(|(_, c)| c.name == name) {
            Some(i) => {
                self.contexts.remove(i);
                true
            }
            None => false,
        }
    }

    /// The most recently pushed context.
    pub fn top(&self) -> Option<&InputContext> {
        self.contexts.last().map(|(_, c)| c)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.contexts.iter().any(|(_, c)| c.name == name)
    }

    pub fn len(&self) -> usize {
        self.contexts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.contexts.is_empty()
    }

    /// Context names from highest priority to lowest.
    pub fn names(&self) -> Vec<&str> {
        self.ordered()
            .into_iter()
            .map(|(_, c)| c.name.as_ref())
            .collect()
    }

    /// `(id, context)` from highest priority to lowest.
    pub(crate) fn ordered(&self) -> Vec<(u64, &InputContext)> {
        let mut out: Vec<(u64, &InputContext)> =
            self.contexts.iter().map(|(id, c)| (*id, c)).collect();
        out.sort_by_key(|(id, c)| std::cmp::Reverse((c.priority, *id)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_platform::{KeyCode, PadButton, Side};

    #[test]
    fn contexts_load_from_ron_and_order_by_priority() {
        let def = ContextDef::from_ron(
            r#"(
                name: "climb",
                priority: 10,
                consume: Listed(["climb.move"]),
                bindings: [
                    (action: "climb.move", control: "PadStick:Left", modifiers: [PlayerStick]),
                    (action: "climb.grab", control: "Pad:South", trigger: Pressed),
                    (action: "climb.grab", control: "Key:Space", trigger: Pressed),
                ],
            )"#,
        )
        .unwrap();
        let climb = def.resolve();
        assert_eq!(climb.bindings.len(), 3);
        assert_eq!(climb.bindings[0].control, Control::PadStick(Side::Left));
        assert_eq!(
            climb.bindings[1].control,
            Control::Gamepad(PadButton::South)
        );
        assert_eq!(climb.bindings[2].control, Control::Key(KeyCode::Space));
        assert!(climb.consumes(ActionId::from_name("climb.move")));
        assert!(!climb.consumes(ActionId::from_name("climb.grab")));

        let mut stack = ContextStack::default();
        stack.push(InputContext::new("global", 0));
        stack.push(climb);
        stack.push(InputContext::new("menu", 100));
        stack.push(InputContext::new("fall", 10));
        assert_eq!(stack.names(), ["menu", "fall", "climb", "global"]);
        assert!(stack.remove("menu"));
        assert!(!stack.remove("menu"));
        assert_eq!(stack.top().map(|c| c.name.as_ref()), Some("fall"));
    }
}
