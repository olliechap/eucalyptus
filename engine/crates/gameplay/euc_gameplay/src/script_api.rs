//! The gameplay framework's script API (SCRIPT-22): the health, life state and attribute reads
//! games bind most, as `#[script_api(call)]` functions a graph, a tool or (later) a WASM module
//! calls with the ECS [`euc_ecs::World`] lent as host context, plus [`crate::revive`], marked in place.
//!
//! Script paths are pinned (`euc_gameplay::damage::*`, `euc_gameplay::attributes::*`), so
//! moving a function never breaks a saved graph. Everything here is `Experimental`.

use euc_reflect::{fn_info, ScriptApiError, TypeRegistry};

use crate::{Attribute, AttributeId, AttributeModifier, ModOp};

/// Adds the gameplay framework's script API to `registry`: the damage and attribute functions
/// and the attribute value types.
pub fn register_script_api(registry: &mut TypeRegistry) -> Result<(), ScriptApiError> {
    registry.register_script_type::<Attribute>()?;
    registry.register_script_type::<AttributeId>()?;
    registry.register_script_type::<AttributeModifier>()?;
    registry.register_script_type::<ModOp>()?;
    for info in [
        fn_info!(damage::health),
        fn_info!(damage::is_alive),
        fn_info!(crate::damage::revive),
        fn_info!(attributes::current),
        fn_info!(attributes::base),
    ] {
        registry.register_fn(info)?;
    }
    Ok(())
}

/// Health and life state of things that take damage ([`crate::DamageTaker`]).
pub mod damage {
    use euc_ecs::{Entity, World};
    use euc_reflect::script_api;

    use crate::{AttributeSet, DamageTaker, GameplayError, LifeState};

    /// The current value of `target`'s health attribute (the one its `DamageTaker` names).
    #[script_api(
        call,
        path = "euc_gameplay::damage::health",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn health(
        #[script_api(context)] world: &World,
        target: Entity,
    ) -> Result<f32, GameplayError> {
        let taker = world.get::<DamageTaker>(target).ok_or_else(|| {
            GameplayError::Attribute(format!("entity {target:?} has no DamageTaker"))
        })?;
        let set = world
            .get::<AttributeSet>(target)
            .ok_or(GameplayError::NoAttributes(target))?;
        set.current(&taker.health).ok_or_else(|| {
            GameplayError::Attribute(format!("`{}` has no attribute `{}`", set.set, taker.health))
        })
    }

    /// Whether `target` is a live entity that is not downed or dead: true for one without a
    /// `DamageTaker`, false for a despawned one.
    #[script_api(
        call,
        path = "euc_gameplay::damage::is_alive",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn is_alive(#[script_api(context)] world: &World, target: Entity) -> bool {
        world.is_alive(target)
            && world
                .get::<DamageTaker>(target)
                .is_none_or(|t| t.state == LifeState::Alive)
    }
}

/// An entity's [`crate::AttributeSet`], by attribute index (its place in the set's layout).
pub mod attributes {
    use euc_ecs::{Entity, World};
    use euc_reflect::script_api;

    use crate::{Attribute, AttributeId, AttributeSet, GameplayError};

    fn read(world: &World, entity: Entity, attribute: u16) -> Result<Attribute, GameplayError> {
        let set = world
            .get::<AttributeSet>(entity)
            .ok_or(GameplayError::NoAttributes(entity))?;
        set.get(AttributeId(attribute)).ok_or_else(|| {
            GameplayError::Attribute(format!("`{}` has no attribute {attribute}", set.set))
        })
    }

    /// The current value (base and modifiers, clamped) of attribute `attribute` of `entity`.
    #[script_api(
        call,
        path = "euc_gameplay::attributes::current",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn current(
        #[script_api(context)] world: &World,
        entity: Entity,
        attribute: u16,
    ) -> Result<f32, GameplayError> {
        Ok(read(world, entity, attribute)?.current)
    }

    /// The base value of attribute `attribute` of `entity`, before modifiers.
    #[script_api(
        call,
        path = "euc_gameplay::attributes::base",
        attr(pure),
        attr(capability = "ecs-read")
    )]
    pub fn base(
        #[script_api(context)] world: &World,
        entity: Entity,
        attribute: u16,
    ) -> Result<f32, GameplayError> {
        Ok(read(world, entity, attribute)?.base)
    }
}
