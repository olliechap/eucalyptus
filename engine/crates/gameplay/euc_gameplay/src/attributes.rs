//! Attributes (GAME-02): numbers such as health, armour, stamina or a speed multiplier, each with
//! a base value and a current value made from the base and the modifiers on it.
//!
//! An [`AttributeSet`] is a component laid out by its [`AttributeSetDef`] asset. Modifiers
//! aggregate in a fixed order, additive, then multiplicative, then override, and each group is
//! combined in a sorted order of its own, so the current value is the same bits whatever order
//! the modifiers were added in. Aggregation is a pure function of the base and the modifier
//! list: restoring both restores the value, which is what rollback needs.

use euc_ecs::Component;
use euc_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::GameplayError;

/// An attribute's index in its set's layout.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Reflect,
)]
#[euc_reflect::script_api]
pub struct AttributeId(pub u16);

/// One attribute in a set's layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttributeDef {
    pub name: String,
    pub default: f32,
    #[serde(default)]
    pub min: Option<f32>,
    #[serde(default)]
    pub max: Option<f32>,
}

/// The `.attributes.ron` asset: a set's attributes, defaults and clamps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttributeSetDef {
    pub name: String,
    pub attributes: Vec<AttributeDef>,
}

impl AttributeSetDef {
    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let def: Self =
            euc_reflect::from_ron(text).map_err(|e| GameplayError::Attribute(format!("{e}")))?;
        def.validate()?;
        Ok(def)
    }

    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.attributes.len() > usize::from(u16::MAX) {
            return Err(GameplayError::Attribute(format!(
                "`{}` has more than {} attributes",
                self.name,
                u16::MAX
            )));
        }
        for (i, a) in self.attributes.iter().enumerate() {
            if self.attributes[..i].iter().any(|b| b.name == a.name) {
                return Err(GameplayError::Attribute(format!(
                    "`{}` declares `{}` twice",
                    self.name, a.name
                )));
            }
            let finite = |v: Option<f32>| v.is_none_or(f32::is_finite);
            if !a.default.is_finite() || !finite(a.min) || !finite(a.max) {
                return Err(GameplayError::Attribute(format!(
                    "`{}` has a value that is not a finite number",
                    a.name
                )));
            }
            if let (Some(min), Some(max)) = (a.min, a.max)
                && min > max
            {
                return Err(GameplayError::Attribute(format!(
                    "`{}` has min {min} above max {max}",
                    a.name
                )));
            }
        }
        Ok(())
    }
}

/// An attribute's value.
#[derive(Clone, Copy, Debug, PartialEq, Reflect)]
#[euc_reflect::script_api]
pub struct Attribute {
    pub base: f32,
    pub current: f32,
}

/// How a modifier changes an attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[euc_reflect::script_api]
pub enum ModOp {
    /// Adds its magnitude to the base.
    Add,
    /// Multiplies the base plus the additions by its magnitude.
    Multiply,
    /// Replaces the value; the highest priority wins.
    Override,
}

/// One change to one attribute, from one source (an effect instance, an item, a buff).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[euc_reflect::script_api]
pub struct AttributeModifier {
    pub attribute: AttributeId,
    pub op: ModOp,
    pub magnitude: f32,
    /// Picks between overrides: the highest wins, then the highest source.
    #[serde(default)]
    pub priority: i32,
    /// Who added it, so it can be taken off with everything else from there.
    pub source: u32,
}

/// One attribute of a set, with its clamps.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct AttributeSlot {
    pub name: String,
    pub value: Attribute,
    pub min: Option<f32>,
    pub max: Option<f32>,
}

/// The current value from `base` and `modifiers` (all on one attribute), clamped. Each group is
/// combined in sorted order, so any order of `modifiers` gives the same bits.
pub fn aggregate(
    base: f32,
    modifiers: &[AttributeModifier],
    min: Option<f32>,
    max: Option<f32>,
) -> f32 {
    let mut adds: Vec<f32> = Vec::new();
    let mut muls: Vec<f32> = Vec::new();
    let mut winner: Option<&AttributeModifier> = None;
    for m in modifiers {
        match m.op {
            ModOp::Add => adds.push(m.magnitude),
            ModOp::Multiply => muls.push(m.magnitude),
            ModOp::Override => {
                let key = |m: &AttributeModifier| (m.priority, m.source);
                let better = winner.is_none_or(|w| match key(m).cmp(&key(w)) {
                    std::cmp::Ordering::Equal => m.magnitude.total_cmp(&w.magnitude).is_gt(),
                    order => order.is_gt(),
                });
                if better {
                    winner = Some(m);
                }
            }
        }
    }
    let value = match winner {
        Some(w) => w.magnitude,
        None => {
            adds.sort_by(f32::total_cmp);
            muls.sort_by(f32::total_cmp);
            let added = adds.iter().fold(base, |v, a| v + a);
            muls.iter().fold(added, |v, m| v * m)
        }
    };
    let value = min.map_or(value, |lo| value.max(lo));
    max.map_or(value, |hi| value.min(hi))
}

/// A component holding one set's attributes and the modifiers on them.
#[derive(Clone, Debug, PartialEq, Reflect)]
pub struct AttributeSet {
    /// The [`AttributeSetDef`] it was laid out from.
    pub set: String,
    slots: Vec<AttributeSlot>,
    /// In the order they were added; aggregation does not depend on it.
    modifiers: Vec<AttributeModifier>,
}

impl Component for AttributeSet {}

impl AttributeSet {
    /// A set at `def`'s defaults, with no modifiers.
    pub fn new(def: &AttributeSetDef) -> Self {
        Self {
            set: def.name.clone(),
            slots: def
                .attributes
                .iter()
                .map(|a| {
                    let v = aggregate(a.default, &[], a.min, a.max);
                    AttributeSlot {
                        name: a.name.clone(),
                        value: Attribute {
                            base: a.default,
                            current: v,
                        },
                        min: a.min,
                        max: a.max,
                    }
                })
                .collect(),
            modifiers: Vec::new(),
        }
    }

    pub fn id(&self, name: &str) -> Option<AttributeId> {
        self.slots
            .iter()
            .position(|s| s.name == name)
            .map(|i| AttributeId(i as u16))
    }

    pub fn get(&self, id: AttributeId) -> Option<Attribute> {
        self.slots.get(id.0 as usize).map(|s| s.value)
    }

    /// The current value of the named attribute.
    pub fn current(&self, name: &str) -> Option<f32> {
        self.get(self.id(name)?).map(|a| a.current)
    }

    pub fn slots(&self) -> &[AttributeSlot] {
        &self.slots
    }

    pub fn modifiers(&self) -> &[AttributeModifier] {
        &self.modifiers
    }

    fn slot(&self, id: AttributeId) -> Result<&AttributeSlot, GameplayError> {
        self.slots.get(id.0 as usize).ok_or_else(|| {
            GameplayError::Attribute(format!("`{}` has no attribute {}", self.set, id.0))
        })
    }

    /// Sets the base value and recomputes the current one.
    pub fn set_base(&mut self, id: AttributeId, value: f32) -> Result<(), GameplayError> {
        self.slot(id)?;
        if !value.is_finite() {
            return Err(GameplayError::Attribute(format!(
                "a base cannot be {value}"
            )));
        }
        self.slots[id.0 as usize].value.base = value;
        self.recompute(id);
        Ok(())
    }

    /// Adds a modifier and recomputes its attribute.
    pub fn add_modifier(&mut self, modifier: AttributeModifier) -> Result<(), GameplayError> {
        self.slot(modifier.attribute)?;
        if !modifier.magnitude.is_finite() {
            return Err(GameplayError::Attribute(format!(
                "a modifier cannot be {}",
                modifier.magnitude
            )));
        }
        self.modifiers.push(modifier);
        self.recompute(modifier.attribute);
        Ok(())
    }

    /// Takes off every modifier from `source`. Returns how many.
    pub fn remove_source(&mut self, source: u32) -> usize {
        let before = self.modifiers.len();
        let mut touched: Vec<AttributeId> = self
            .modifiers
            .iter()
            .filter(|m| m.source == source)
            .map(|m| m.attribute)
            .collect();
        self.modifiers.retain(|m| m.source != source);
        touched.sort_unstable();
        touched.dedup();
        for id in touched {
            self.recompute(id);
        }
        before - self.modifiers.len()
    }

    fn recompute(&mut self, id: AttributeId) {
        let on: Vec<AttributeModifier> = self
            .modifiers
            .iter()
            .filter(|m| m.attribute == id)
            .copied()
            .collect();
        let slot = &mut self.slots[id.0 as usize];
        slot.value.current = aggregate(slot.value.base, &on, slot.min, slot.max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::{Rng, StreamId};
    use euc_reflect::FromReflect;

    const SET: &str = r#"(
        name: "character",
        attributes: [
            (name: "health", default: 100.0, min: Some(0.0), max: Some(150.0)),
            (name: "speed", default: 1.0),
        ],
    )"#;

    fn m(op: ModOp, magnitude: f32, source: u32) -> AttributeModifier {
        AttributeModifier {
            attribute: AttributeId(0),
            op,
            magnitude,
            priority: 0,
            source,
        }
    }

    #[test]
    fn modifiers_add_then_multiply_then_override_and_clamp() {
        let def = AttributeSetDef::from_ron(SET).unwrap();
        let mut set = AttributeSet::new(&def);
        let health = set.id("health").unwrap();
        set.add_modifier(m(ModOp::Add, 20.0, 1)).unwrap();
        set.add_modifier(m(ModOp::Multiply, 0.5, 2)).unwrap();
        assert_eq!(set.current("health"), Some(60.0));
        set.add_modifier(m(ModOp::Multiply, 3.0, 3)).unwrap();
        assert_eq!(set.current("health"), Some(150.0), "clamped to max");
        set.add_modifier(AttributeModifier {
            priority: 5,
            ..m(ModOp::Override, 7.0, 4)
        })
        .unwrap();
        set.add_modifier(m(ModOp::Override, 99.0, 9)).unwrap();
        assert_eq!(
            set.current("health"),
            Some(7.0),
            "the highest priority wins"
        );
        assert_eq!(set.remove_source(4), 1);
        assert_eq!(set.current("health"), Some(99.0));
        set.remove_source(9);
        set.remove_source(3);
        set.set_base(health, 10.0).unwrap();
        assert_eq!(
            set.get(health).unwrap(),
            Attribute {
                base: 10.0,
                current: 15.0
            }
        );
        assert_eq!(
            set.current("speed"),
            Some(1.0),
            "other attributes are untouched"
        );
        assert!(set.add_modifier(m(ModOp::Add, f32::NAN, 1)).is_err());
        assert!(set
            .add_modifier(AttributeModifier {
                attribute: AttributeId(9),
                ..m(ModOp::Add, 1.0, 1)
            })
            .is_err());
        let back = AttributeSet::from_value(&set.to_value()).unwrap();
        assert_eq!(back, set);
    }

    /// The aggregation property: any order of the same modifiers gives the same bits.
    #[test]
    fn aggregation_ignores_modifier_order() {
        let mut rng = Rng::stream(7, StreamId::from_name("game02.aggregate"));
        for case in 0..200 {
            let count = rng.range_u32(1..24) as usize;
            let mut mods: Vec<AttributeModifier> = (0..count)
                .map(|i| {
                    let op = match rng.range_u32(0..10) {
                        0 => ModOp::Override,
                        1..=3 => ModOp::Multiply,
                        _ => ModOp::Add,
                    };
                    let magnitude = match op {
                        ModOp::Multiply => 0.5 + rng.f32() * 1.5,
                        _ => (rng.f32() - 0.5) * 1_000.0,
                    };
                    AttributeModifier {
                        priority: rng.range_u32(0..3) as i32,
                        // Repeated sources too, so ties fall to the magnitude.
                        ..m(op, magnitude, (i % 5) as u32)
                    }
                })
                .collect();
            let base = rng.f32() * 100.0;
            let expected = aggregate(base, &mods, None, None).to_bits();
            for _ in 0..8 {
                for i in (1..mods.len()).rev() {
                    let j = rng.range_u32(0..i as u32 + 1) as usize;
                    mods.swap(i, j);
                }
                assert_eq!(
                    aggregate(base, &mods, None, None).to_bits(),
                    expected,
                    "case {case}"
                );
            }
        }
    }

    #[test]
    fn set_definitions_are_checked() {
        for bad in [
            r#"(name: "a", attributes: [(name: "x", default: 1.0), (name: "x", default: 2.0)])"#,
            r#"(name: "a", attributes: [(name: "x", default: 1.0, min: Some(5.0), max: Some(1.0))])"#,
        ] {
            assert!(AttributeSetDef::from_ron(bad).is_err(), "{bad}");
        }
        let def = AttributeSetDef::from_ron(
            r#"(name: "a", attributes: [(name: "x", default: -5.0, min: Some(0.0))])"#,
        )
        .unwrap();
        assert_eq!(
            AttributeSet::new(&def).get(AttributeId(0)).unwrap(),
            Attribute {
                base: -5.0,
                current: 0.0
            }
        );
    }
}
