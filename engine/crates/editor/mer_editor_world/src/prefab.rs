//! Prefabs: a file of actors placed as one instance, with per-instance overrides as patches.
//!
//! A prefab file (`*.prefab.ron`) lists its parts with ids local to the prefab and transforms
//! relative to the prefab's origin. Placing it makes an instance root (an actor with a
//! [`PrefabLink`]) and one actor per part, whose GUIDs come from the root's GUID and the part's
//! id ([`member_guid`]), so the same parts get the same GUIDs every time the level loads.
//!
//! While a level is open the parts are ordinary actors that people edit. When it saves,
//! [`overrides_of`] compares each part with the prefab and keeps the differences as
//! `mer_reflect` patches in the root's file; loading applies them again ([`expand`]). "Apply to
//! prefab" moves an instance's differences into the prefab; "break" turns the parts into plain
//! actors.

use std::collections::{BTreeMap, BTreeSet};

use mer_reflect::{Patch, Value};

use crate::actor::{member_guid, Actor, MemberOf, Override};
use crate::component::{structv, ComponentRegistry, Transform, TRANSFORM};
use crate::error::WorldEditorError;
use crate::math::Xform;

/// The override component name that patches a part's name.
pub const NAME_OVERRIDE: &str = "@name";

/// A prefab: a name and its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Prefab {
    pub name: String,
    /// Parts, with GUIDs that are ids inside the prefab and parents among the parts.
    pub actors: Vec<Actor>,
}

impl Prefab {
    pub fn to_value(&self) -> Value {
        structv(
            "Prefab",
            vec![
                ("name", Value::Str(self.name.clone())),
                (
                    "actors",
                    Value::List(self.actors.iter().map(|a| a.to_value(false)).collect()),
                ),
            ],
        )
    }

    pub fn from_value(value: &Value) -> Result<Prefab, WorldEditorError> {
        let name = match value.field("name") {
            Some(Value::Str(name)) => name.clone(),
            _ => String::new(),
        };
        let Some(Value::List(items)) = value.field("actors") else {
            return Err(WorldEditorError::Invalid(
                "a prefab needs an actors list".into(),
            ));
        };
        let actors = items
            .iter()
            .map(Actor::from_value)
            .collect::<Result<Vec<_>, _>>()?;
        let ids: BTreeSet<u64> = actors.iter().map(|a| a.guid).collect();
        if ids.len() != actors.len() {
            return Err(WorldEditorError::Invalid(
                "two parts of the prefab share an id".into(),
            ));
        }
        if let Some(bad) = actors
            .iter()
            .find(|a| a.prefab.is_some() || a.parent.is_some_and(|p| !ids.contains(&p)))
        {
            return Err(WorldEditorError::Invalid(format!(
                "part {} is a prefab or has a parent outside the prefab; nested prefabs arrive later",
                bad.name
            )));
        }
        Ok(Prefab { name, actors })
    }

    pub fn write(&self) -> String {
        let mut text = crate::ron_value::write(&self.to_value());
        text.push('\n');
        text
    }

    pub fn read(text: &str) -> Result<Prefab, WorldEditorError> {
        let value =
            crate::ron_value::read(text).map_err(|e| WorldEditorError::Invalid(e.to_string()))?;
        Prefab::from_value(&value)
    }

    /// A prefab from actors and their world transforms. Parts get ids 1, 2, ...; actors
    /// whose parent is not among them become top-level parts placed relative to `origin`.
    pub fn from_actors(name: &str, actors: &[(Actor, Xform)], origin: &Xform) -> Prefab {
        let ids: BTreeMap<u64, u64> = actors
            .iter()
            .enumerate()
            .map(|(i, (a, _))| (a.guid, i as u64 + 1))
            .collect();
        let parts = actors
            .iter()
            .map(|(actor, world)| {
                let mut part = actor.clone();
                part.guid = ids[&actor.guid];
                part.member = None;
                part.prefab = None;
                part.folder.clear();
                part.parent = actor.parent.and_then(|p| ids.get(&p).copied());
                if part.parent.is_none() {
                    let hint = actor.transform();
                    let local = Transform::from_xform(&origin.relative(world), Some(&hint));
                    part.components.insert(TRANSFORM.into(), local.to_value());
                }
                part
            })
            .collect();
        Prefab {
            name: name.to_string(),
            actors: parts,
        }
    }
}

/// The actors of instance `root` of `prefab`, with `overrides` applied. Top-level parts are
/// children of the root. An override that no longer fits is skipped and reported.
pub fn expand(
    prefab: &Prefab,
    root: u64,
    overrides: &[Override],
    registry: &ComponentRegistry,
) -> (Vec<Actor>, Vec<String>) {
    let mut problems = Vec::new();
    let mut parts: Vec<Actor> = prefab
        .actors
        .iter()
        .map(|part| {
            let mut actor = part.clone();
            actor.guid = member_guid(root, part.guid);
            actor.parent = Some(part.parent.map_or(root, |p| member_guid(root, p)));
            actor.member = Some(MemberOf {
                root,
                member: part.guid,
            });
            actor
        })
        .collect();
    for o in overrides {
        let Some(actor) = parts
            .iter_mut()
            .find(|a| a.member.is_some_and(|m| m.member == o.member))
        else {
            problems.push(format!(
                "an override names part {:x}, which the prefab no longer has",
                o.member
            ));
            continue;
        };
        if o.component == NAME_OVERRIDE {
            let mut name = Value::Str(actor.name.clone());
            match o.patch.apply(&mut name) {
                Ok(()) => {
                    if let Value::Str(text) = name {
                        actor.name = text;
                    }
                }
                Err(error) => problems.push(format!("{}: {error}", actor.name)),
            }
            continue;
        }
        let mut value = actor
            .components
            .get(&o.component)
            .cloned()
            .unwrap_or(Value::Unit);
        match o.patch.apply(&mut value) {
            Ok(()) if value == Value::Unit => {
                actor.components.remove(&o.component);
            }
            Ok(()) => {
                let value = registry.conform(&o.component, value);
                actor.components.insert(o.component.clone(), value);
            }
            Err(error) => problems.push(format!("{} {}: {error}", actor.name, o.component)),
        }
    }
    (parts, problems)
}

/// How instance `root`'s parts differ from `prefab`, as patches.
pub fn overrides_of<'a>(
    prefab: &Prefab,
    parts: impl IntoIterator<Item = &'a Actor>,
) -> Vec<Override> {
    let mut out = Vec::new();
    let parts: Vec<&Actor> = parts.into_iter().collect();
    for part in &prefab.actors {
        let Some(live) = parts
            .iter()
            .find(|a| a.member.is_some_and(|m| m.member == part.guid))
        else {
            continue;
        };
        let name = Patch::diff(
            &Value::Str(part.name.clone()),
            &Value::Str(live.name.clone()),
        );
        if !name.is_empty() {
            out.push(Override {
                member: part.guid,
                component: NAME_OVERRIDE.into(),
                patch: name,
            });
        }
        let names: BTreeSet<&String> = part
            .components
            .keys()
            .chain(live.components.keys())
            .collect();
        for component in names {
            let before = part.components.get(component).unwrap_or(&Value::Unit);
            let after = live.components.get(component).unwrap_or(&Value::Unit);
            let patch = Patch::diff(before, after);
            if !patch.is_empty() {
                out.push(Override {
                    member: part.guid,
                    component: component.clone(),
                    patch,
                });
            }
        }
    }
    out
}

/// `prefab` with an instance's parts written into it: what "apply to prefab" saves.
pub fn applied(prefab: &Prefab, parts: &[&Actor]) -> Prefab {
    let mut next = prefab.clone();
    for part in &mut next.actors {
        if let Some(live) = parts
            .iter()
            .find(|a| a.member.is_some_and(|m| m.member == part.guid))
        {
            part.name = live.name.clone();
            part.components = live.components.clone();
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{MaterialTint, MATERIAL_TINT};

    fn stack() -> Prefab {
        let mut top = Actor::new(2, "Top").with_transform(Transform::at([0.0, 1.0, 0.0]));
        top.parent = Some(1);
        Prefab {
            name: "Stack".into(),
            actors: vec![
                Actor::new(1, "Bottom").with_transform(Transform::at([0.0, 0.5, 0.0])),
                top,
            ],
        }
    }

    #[test]
    fn overrides_round_trip_through_patches() {
        let registry = ComponentRegistry::with_builtins();
        let prefab = stack();
        assert_eq!(Prefab::read(&prefab.write()).unwrap(), prefab);
        let root = 0xabc;
        let (mut parts, problems) = expand(&prefab, root, &[], &registry);
        assert!(problems.is_empty());
        assert_eq!(parts[0].parent, Some(root));
        assert_eq!(parts[1].parent, Some(parts[0].guid));
        // Edit the top part: move it, tint it and rename it.
        parts[1].name = "Lid".into();
        parts[1]
            .components
            .insert(TRANSFORM.into(), Transform::at([0.25, 1.0, 0.0]).to_value());
        parts[1].components.insert(
            MATERIAL_TINT.into(),
            MaterialTint::color([1.0, 0.0, 0.0]).to_value(),
        );
        let overrides = overrides_of(&prefab, &parts);
        assert_eq!(overrides.len(), 3);
        let (again, problems) = expand(&prefab, root, &overrides, &registry);
        assert!(problems.is_empty());
        assert_eq!(again, parts);
        // Applying moves the edits into the prefab; nothing is overridden after.
        let next = applied(&prefab, &parts.iter().collect::<Vec<_>>());
        assert!(overrides_of(&next, &parts).is_empty());
    }
}
