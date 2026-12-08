//! Component migrations on a plugin swap (SCRIPT-02).
//!
//! Before a swap restores the snapshot, every reflected struct component the new code still
//! registers is compared, field by field, with the values the old code saved, using the new
//! type's `TypeInfo`:
//!
//! - A field the new type marks `#[reflect(attr(renamed_from = "old"))]` takes the old field's
//!   value. Lossless.
//! - A field the old values lack loads with its `Default` when the new type marks it
//!   `#[reflect(default)]`. Lossless.
//! - Without that, a new field is a missing migration. With `script.migration_policy` at
//!   `default_init` it starts at its type's zero (0, false, empty) and is reported as reset.
//! - A field the new type no longer has is dropped. The type can declare the drop with
//!   `#[reflect(attr(removed = "field"))]`; otherwise it is a missing migration, or with
//!   `default_init` a reported drop.
//!
//! A missing migration refuses the swap and the old code keeps running. Every migration that
//! loses data (a drop or a reset) is in the swap's [`TypeMigration`] list: never silent.

use euc_ecs::{EcsError, World};
use euc_reflect::{TypeInfo, TypeKind, Value};

use crate::{MigrationPolicy, ScriptError};

/// What a swap did to one component type's saved values.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeMigration {
    /// The type's path, as `PluginReport::types_dropped` names types (ECS-22).
    pub type_name: String,
    /// `(old, new)` field names.
    pub renamed: Vec<(String, String)>,
    /// New fields that loaded with their declared `Default`.
    pub added: Vec<String>,
    /// New fields without a declared default, started at zero under `default_init`.
    pub reset: Vec<String>,
    /// Old fields dropped, declared with `removed` or under `default_init`.
    pub removed: Vec<String>,
}

impl TypeMigration {
    /// Whether saved data was lost: a field dropped or reset.
    pub fn lossy(&self) -> bool {
        !self.reset.is_empty() || !self.removed.is_empty()
    }

    fn is_empty(&self) -> bool {
        self.renamed.is_empty()
            && self.added.is_empty()
            && self.reset.is_empty()
            && self.removed.is_empty()
    }
}

/// The zero value of a reflected field type written as `type_name`, for a reset.
fn zero(type_name: &str) -> Option<Value> {
    Some(match type_name {
        "f32" => Value::F32(0.0),
        "f64" => Value::F64(0.0),
        "i8" | "i16" | "i32" => Value::I32(0),
        "i64" | "u8" | "u16" | "u32" => Value::I64(0),
        "bool" => Value::Bool(false),
        "String" => Value::Str(String::new()),
        t if t.starts_with("Vec<") => Value::List(Vec::new()),
        t if t.starts_with("Option<") => Value::Enum {
            variant: "None".into(),
            payload: Box::new(Value::Unit),
        },
        _ => return None,
    })
}

fn missing(type_name: &str, field: &str, why: &str) -> ScriptError {
    ScriptError::MigrationMissing {
        type_path: format!("{type_name}.{field} ({why})"),
    }
}

/// The migration of one column's `values` (saved by the old code) to `info` (the new type).
/// Values are rewritten in place; `None` when nothing changed.
pub fn migrate_values(
    info: &TypeInfo,
    values: &mut [Value],
    policy: MigrationPolicy,
) -> Result<Option<TypeMigration>, ScriptError> {
    if info.kind != TypeKind::Struct {
        return Ok(None);
    }
    // The old fields: every name any saved value has, in first-seen order.
    let mut old: Vec<String> = Vec::new();
    for value in values.iter() {
        if let Value::Struct { fields, .. } = value {
            for (name, _) in fields {
                if !old.contains(name) {
                    old.push(name.clone());
                }
            }
        }
    }
    if old.is_empty() {
        return Ok(None);
    }
    let has_old = |name: &str| old.iter().any(|o| o == name);
    let declared_removed: Vec<&str> = info
        .attrs
        .iter()
        .filter(|a| a.key == "removed")
        .filter_map(|a| a.value)
        .collect();
    let mut plan = TypeMigration {
        type_name: info.path.to_string(),
        ..TypeMigration::default()
    };
    // New field name, and where its value comes from.
    enum Source {
        Keep,
        Rename(String),
        Default,
        Zero(Value),
    }
    let mut sources: Vec<(&str, Source)> = Vec::new();
    for field in info.fields {
        if has_old(field.name) {
            sources.push((field.name, Source::Keep));
            continue;
        }
        if let Some(Some(from)) = field.attr("renamed_from")
            && has_old(from)
        {
            plan.renamed
                .push((from.to_string(), field.name.to_string()));
            sources.push((field.name, Source::Rename(from.to_string())));
            continue;
        }
        if field.optional {
            plan.added.push(field.name.to_string());
            sources.push((field.name, Source::Default));
            continue;
        }
        match policy {
            MigrationPolicy::Reject => {
                return Err(missing(
                    info.path,
                    field.name,
                    "added without #[reflect(default)]",
                ))
            }
            MigrationPolicy::DefaultInit => {
                let value = zero(field.type_name).ok_or_else(|| {
                    missing(
                        info.path,
                        field.name,
                        "added, and its type has no zero to reset to",
                    )
                })?;
                plan.reset.push(field.name.to_string());
                sources.push((field.name, Source::Zero(value)));
            }
        }
    }
    for name in &old {
        let kept = info.fields.iter().any(|f| f.name == name);
        let renamed = plan.renamed.iter().any(|(from, _)| from == name);
        if kept || renamed {
            continue;
        }
        if !declared_removed.contains(&name.as_str()) && policy == MigrationPolicy::Reject {
            return Err(missing(
                info.path,
                name,
                "removed without #[reflect(attr(removed = ...))]",
            ));
        }
        plan.removed.push(name.clone());
    }
    if plan.is_empty() {
        return Ok(None);
    }
    for value in values.iter_mut() {
        let Value::Struct { fields, .. } = value else {
            continue;
        };
        let mut take = |name: &str| {
            fields
                .iter()
                .position(|(n, _)| n == name)
                .map(|i| fields.remove(i).1)
        };
        let mut next: Vec<(String, Value)> = Vec::with_capacity(sources.len());
        for (name, source) in &sources {
            let v = match source {
                Source::Keep => take(name),
                Source::Rename(from) => take(from),
                Source::Default => None,
                Source::Zero(zero) => Some(zero.clone()),
            };
            if let Some(v) = v {
                next.push((name.to_string(), v));
            }
        }
        *fields = next;
    }
    Ok(Some(plan))
}

/// Migrates every reflected column of `snapshot` that `world` (with the new code registered)
/// knows, and returns the rewritten snapshot with what changed.
pub(crate) fn migrate_snapshot(
    world: &World,
    snapshot: &str,
    policy: MigrationPolicy,
) -> Result<(String, Vec<TypeMigration>), ScriptError> {
    let names: Vec<&str> = world.reflected_names().collect();
    let mut migrations = Vec::new();
    let mut failure = None;
    let text = World::map_reflected_snapshot(snapshot, &names, |name, values| {
        let Ok(info) = world.reflected_info(name) else {
            return Ok(());
        };
        match migrate_values(info, values, policy) {
            Ok(Some(m)) => migrations.push(m),
            Ok(None) => {}
            Err(err) => {
                failure = Some(err);
                return Err(EcsError::Snapshot("migration refused".into()));
            }
        }
        Ok(())
    });
    if let Some(err) = failure {
        return Err(err);
    }
    let text = text.map_err(|err| ScriptError::Snapshot(err.to_string()))?;
    Ok((text, migrations))
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_reflect::{FromReflect, Reflect};

    mod v1 {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Score {
            pub points: i64,
            pub combo: i32,
            pub label: String,
        }
    }

    mod v2 {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        #[reflect(attr(removed = "label"))]
        pub struct Score {
            #[reflect(attr(renamed_from = "points"))]
            pub total: i64,
            pub combo: i32,
            #[reflect(default)]
            pub bonus: f32,
        }
    }

    mod v3 {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Score {
            pub points: i64,
            pub combo: i32,
            pub label: String,
            pub streak: u32,
        }
    }

    fn saved() -> Vec<Value> {
        [3, 7]
            .map(|p| {
                v1::Score {
                    points: p,
                    combo: 2,
                    label: "x".into(),
                }
                .to_value()
            })
            .to_vec()
    }

    #[test]
    fn rename_add_and_declared_remove_migrate() {
        let mut values = saved();
        let plan = migrate_values(v2::Score::type_info(), &mut values, MigrationPolicy::Reject)
            .unwrap()
            .unwrap();
        assert_eq!(plan.renamed, [("points".to_string(), "total".to_string())]);
        assert_eq!(plan.added, ["bonus"]);
        assert_eq!(plan.removed, ["label"]);
        assert!(plan.lossy(), "a declared removal still loses the field");
        let back: Vec<v2::Score> = values
            .iter()
            .map(|v| v2::Score::from_value(v).unwrap())
            .collect();
        assert_eq!(
            back[1],
            v2::Score {
                total: 7,
                combo: 2,
                bonus: 0.0
            }
        );
    }

    #[test]
    fn unchanged_types_need_nothing() {
        let mut values = saved();
        assert_eq!(
            migrate_values(v1::Score::type_info(), &mut values, MigrationPolicy::Reject).unwrap(),
            None
        );
        assert_eq!(values, saved());
    }

    #[test]
    fn missing_migrations_follow_the_policy() {
        let mut values = saved();
        let err = migrate_values(v3::Score::type_info(), &mut values, MigrationPolicy::Reject)
            .unwrap_err();
        assert!(err.to_string().contains("Score.streak"), "{err}");
        assert_eq!(values, saved(), "a refused migration changes nothing");

        let plan = migrate_values(
            v3::Score::type_info(),
            &mut values,
            MigrationPolicy::DefaultInit,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.reset, ["streak"]);
        assert!(plan.lossy());
        assert_eq!(v3::Score::from_value(&values[0]).unwrap().streak, 0);

        // An undeclared removal: refused, or dropped and reported.
        let mut newer = saved();
        let err = migrate_values(
            v2_undeclared::Score::type_info(),
            &mut newer,
            MigrationPolicy::Reject,
        )
        .unwrap_err();
        assert!(err.to_string().contains("Score.label"), "{err}");
        let plan = migrate_values(
            v2_undeclared::Score::type_info(),
            &mut newer,
            MigrationPolicy::DefaultInit,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.removed, ["label"]);
    }

    mod v2_undeclared {
        #[derive(Clone, Debug, PartialEq, euc_reflect::Reflect)]
        pub struct Score {
            pub points: i64,
            pub combo: i32,
        }
    }
}
