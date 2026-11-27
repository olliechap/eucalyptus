//! Field-level patches over [`Value`]: the smallest list of changes between two values, applied
//! in order, with an inverse for undo.
//!
//! [`Patch::diff`] walks two values and records only what differs: a changed struct field is one
//! `Set` at its path, not a copy of the struct, unless more than half of its fields changed. Lists
//! keep their common start and end and record the middle as sets, inserts and removes.
//! [`Patch::apply`] is all or nothing: a patch that does not fit the value returns an error and
//! leaves the value as it was. [`Patch::invert`] gives the patch that undoes this one, from the
//! value it was made against.
//!
//! Patches that touch disjoint paths commute. Patches whose paths overlap (one is a prefix of the
//! other, see [`Path::overlaps`]) do not.
//!
//! Paths name fields, not the field ids the reflection spec plans, because `TypeInfo` does not
//! exist yet. The text form is `/field/0/field`, which is also the agents' patch JSON. A path
//! passes through an enum to its payload, so `/speed` inside `Orbit { speed }` reads `speed`.

use std::fmt;
use std::mem::discriminant;

use crate::{ReflectError, Value};

/// One step of a [`Path`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PathSeg {
    /// A struct field, by name.
    Field(String),
    /// A list element.
    Index(u32),
}

/// Where in a value an op applies. The empty path is the whole value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Path(pub Vec<PathSeg>);

impl Path {
    /// The whole value.
    pub fn root() -> Self {
        Self(Vec::new())
    }

    pub fn field(mut self, name: impl Into<String>) -> Self {
        self.0.push(PathSeg::Field(name.into()));
        self
    }

    pub fn index(mut self, index: u32) -> Self {
        self.0.push(PathSeg::Index(index));
        self
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn segments(&self) -> &[PathSeg] {
        &self.0
    }

    /// Reads `/a/0/b`. A segment of digits is a list index; `/` and the empty text are the root.
    pub fn parse(text: &str) -> Result<Self, ReflectError> {
        let trimmed = text.trim();
        let Some(rest) = trimmed
            .strip_prefix('/')
            .or((trimmed.is_empty()).then_some(""))
        else {
            return Err(ReflectError::Patch(format!(
                "path `{text}` must start with `/`"
            )));
        };
        let mut path = Path::root();
        for segment in rest.split('/').filter(|segment| !segment.is_empty()) {
            if segment.bytes().all(|byte| byte.is_ascii_digit()) {
                let index = segment.parse().map_err(|_| {
                    ReflectError::Patch(format!("index `{segment}` in `{text}` is too large"))
                })?;
                path.0.push(PathSeg::Index(index));
            } else {
                path.0.push(PathSeg::Field(segment.to_string()));
            }
        }
        Ok(path)
    }

    pub fn starts_with(&self, prefix: &Path) -> bool {
        self.0.starts_with(&prefix.0)
    }

    /// True when one path is inside the other, so ops on them do not commute.
    pub fn overlaps(&self, other: &Path) -> bool {
        self.starts_with(other) || other.starts_with(self)
    }

    /// The value at this path, if it exists.
    pub fn get<'a>(&self, value: &'a Value) -> Option<&'a Value> {
        let mut at = value;
        for segment in &self.0 {
            at = child(at, segment)?;
        }
        Some(at)
    }

    /// The value at this path, for writing, if it exists.
    pub fn get_mut<'a>(&self, value: &'a mut Value) -> Option<&'a mut Value> {
        let mut at = value;
        for segment in &self.0 {
            at = child_mut(at, segment)?;
        }
        Some(at)
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("/");
        }
        for segment in &self.0 {
            match segment {
                PathSeg::Field(name) => write!(f, "/{name}")?,
                PathSeg::Index(index) => write!(f, "/{index}")?,
            }
        }
        Ok(())
    }
}

/// An enum's payload, through any number of enum layers.
fn payload(value: &Value) -> &Value {
    match value {
        Value::Enum { payload: inner, .. } => payload(inner),
        other => other,
    }
}

fn payload_mut(value: &mut Value) -> &mut Value {
    match value {
        Value::Enum { payload: inner, .. } => payload_mut(inner),
        other => other,
    }
}

fn child<'a>(value: &'a Value, segment: &PathSeg) -> Option<&'a Value> {
    match (payload(value), segment) {
        (Value::Struct { fields, .. }, PathSeg::Field(name)) => fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value),
        // A tuple struct's fields are named by number, which a path's text form reads as an
        // index (REFL-15).
        (Value::Struct { fields, .. }, PathSeg::Index(index)) => {
            let name = index.to_string();
            fields
                .iter()
                .find(|(field, _)| *field == name)
                .map(|(_, value)| value)
        }
        (Value::List(items), PathSeg::Index(index)) => items.get(*index as usize),
        _ => None,
    }
}

fn child_mut<'a>(value: &'a mut Value, segment: &PathSeg) -> Option<&'a mut Value> {
    match (payload_mut(value), segment) {
        (Value::Struct { fields, .. }, PathSeg::Field(name)) => fields
            .iter_mut()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value),
        // A tuple struct's fields are named by number, which a path's text form reads as an
        // index (REFL-15).
        (Value::Struct { fields, .. }, PathSeg::Index(index)) => {
            let name = index.to_string();
            fields
                .iter_mut()
                .find(|(field, _)| *field == name)
                .map(|(_, value)| value)
        }
        (Value::List(items), PathSeg::Index(index)) => items.get_mut(*index as usize),
        _ => None,
    }
}

/// One change in a [`Patch`].
#[derive(Clone, Debug, PartialEq)]
pub enum PatchOp {
    /// Sets the value at `path` to one of the same kind (a number for a number, a struct for a
    /// struct, any variant for an enum).
    Set { path: Path, value: Value },
    /// Replaces the value at `path` with any value, which may change its kind.
    Replace { path: Path, value: Value },
    /// Inserts `value` before `index` in the list at `path`; `index` may be the list's length.
    Insert {
        path: Path,
        index: u32,
        value: Value,
    },
    /// Removes the element at `index` from the list at `path`.
    Remove { path: Path, index: u32 },
}

impl PatchOp {
    /// The path the op writes: the value for `Set` and `Replace`, the list for `Insert` and
    /// `Remove`.
    pub fn path(&self) -> &Path {
        match self {
            PatchOp::Set { path, .. }
            | PatchOp::Replace { path, .. }
            | PatchOp::Insert { path, .. }
            | PatchOp::Remove { path, .. } => path,
        }
    }

    /// True for `Set` and `Replace`, which keep the paths of everything around them.
    pub fn is_write(&self) -> bool {
        matches!(self, PatchOp::Set { .. } | PatchOp::Replace { .. })
    }

    fn name(&self) -> &'static str {
        match self {
            PatchOp::Set { .. } => "Set",
            PatchOp::Replace { .. } => "Replace",
            PatchOp::Insert { .. } => "Insert",
            PatchOp::Remove { .. } => "Remove",
        }
    }
}

/// A list of [`PatchOp`]s, applied in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Patch {
    pub ops: Vec<PatchOp>,
}

impl Patch {
    pub fn new(ops: Vec<PatchOp>) -> Self {
        Self { ops }
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// The smallest patch that turns `before` into `after`. Floats compare by their bits, so the
    /// patch restores exactly the value it was made from.
    pub fn diff(before: &Value, after: &Value) -> Patch {
        let mut ops = Vec::new();
        diff_into(before, after, &Path::root(), &mut ops);
        Patch { ops }
    }

    /// Applies every op in order. On an error the value is left as it was.
    pub fn apply(&self, value: &mut Value) -> Result<(), ReflectError> {
        if self.ops.is_empty() {
            return Ok(());
        }
        let mut copy = value.clone();
        for op in &self.ops {
            apply_op(&mut copy, op)?;
        }
        *value = copy;
        Ok(())
    }

    /// The patch that undoes this one, given the value this one applies to.
    pub fn invert(&self, before: &Value) -> Result<Patch, ReflectError> {
        let mut after = before.clone();
        self.apply(&mut after)?;
        Ok(Patch::diff(&after, before))
    }

    /// Every path the ops write.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.ops.iter().map(PatchOp::path)
    }

    /// This patch, then `next`.
    pub fn then(mut self, next: Patch) -> Patch {
        self.ops.extend(next.ops);
        self
    }

    /// The patch as a [`Value`], for the binary codec and journals.
    pub fn to_value(&self) -> Value {
        let ops = self
            .ops
            .iter()
            .map(|op| {
                let mut fields = vec![("path".to_string(), path_value(op.path()))];
                match op {
                    PatchOp::Set { value, .. } | PatchOp::Replace { value, .. } => {
                        fields.push(("value".into(), value.clone()));
                    }
                    PatchOp::Insert { index, value, .. } => {
                        fields.push(("index".into(), Value::I64(i64::from(*index))));
                        fields.push(("value".into(), value.clone()));
                    }
                    PatchOp::Remove { index, .. } => {
                        fields.push(("index".into(), Value::I64(i64::from(*index))));
                    }
                }
                Value::Struct {
                    name: op.name().into(),
                    fields,
                }
            })
            .collect();
        Value::Struct {
            name: "Patch".into(),
            fields: vec![("ops".into(), Value::List(ops))],
        }
    }

    /// Reads [`Patch::to_value`]'s form back.
    pub fn from_value(value: &Value) -> Result<Patch, ReflectError> {
        let bad = |what: &str| ReflectError::Patch(format!("not a patch: {what}"));
        let Some(Value::List(items)) = value.field("ops") else {
            return Err(bad("no ops list"));
        };
        let mut ops = Vec::with_capacity(items.len());
        for item in items {
            let Value::Struct { name, .. } = item else {
                return Err(bad("an op is not a struct"));
            };
            let path = item
                .field("path")
                .ok_or_else(|| bad("an op has no path"))
                .and_then(value_path)?;
            let op_value = || item.field("value").cloned().ok_or_else(|| bad("no value"));
            let index = || match item.field("index") {
                Some(Value::I64(index)) => u32::try_from(*index).map_err(|_| bad("bad index")),
                _ => Err(bad("no index")),
            };
            ops.push(match name.as_str() {
                "Set" => PatchOp::Set {
                    path,
                    value: op_value()?,
                },
                "Replace" => PatchOp::Replace {
                    path,
                    value: op_value()?,
                },
                "Insert" => PatchOp::Insert {
                    path,
                    index: index()?,
                    value: op_value()?,
                },
                "Remove" => PatchOp::Remove {
                    path,
                    index: index()?,
                },
                other => return Err(bad(&format!("unknown op {other}"))),
            });
        }
        Ok(Patch { ops })
    }

    /// The agents' patch JSON: `{ops: [{op, path, index?, value?}]}` with `/field/0` paths.
    pub fn to_json(&self) -> serde_json::Value {
        let ops: Vec<serde_json::Value> = self
            .ops
            .iter()
            .map(|op| {
                let mut out = serde_json::json!({
                    "op": op.name().to_lowercase(),
                    "path": op.path().to_string(),
                });
                match op {
                    PatchOp::Set { value, .. } | PatchOp::Replace { value, .. } => {
                        out["value"] = to_json(value);
                    }
                    PatchOp::Insert { index, value, .. } => {
                        out["index"] = (*index).into();
                        out["value"] = to_json(value);
                    }
                    PatchOp::Remove { index, .. } => out["index"] = (*index).into(),
                }
                out
            })
            .collect();
        serde_json::json!({ "ops": ops })
    }
}

fn path_value(path: &Path) -> Value {
    Value::List(
        path.0
            .iter()
            .map(|segment| match segment {
                PathSeg::Field(name) => Value::Str(name.clone()),
                PathSeg::Index(index) => Value::I64(i64::from(*index)),
            })
            .collect(),
    )
}

fn value_path(value: &Value) -> Result<Path, ReflectError> {
    let Value::List(items) = value else {
        return Err(ReflectError::Patch("a path is not a list".into()));
    };
    items
        .iter()
        .map(|item| match item {
            Value::Str(name) => Ok(PathSeg::Field(name.clone())),
            Value::I64(index) => u32::try_from(*index)
                .map(PathSeg::Index)
                .map_err(|_| ReflectError::Patch(format!("path index {index} is out of range"))),
            other => Err(ReflectError::Patch(format!(
                "a path step is {}, not a name or an index",
                other.kind_name()
            ))),
        })
        .collect::<Result<_, _>>()
        .map(Path)
}

/// True when the values are identical. Floats compare by their bits, so `NaN` equals itself and
/// `0.0` differs from `-0.0`.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::F32(x), Value::F32(y)) => x.to_bits() == y.to_bits(),
        (Value::F64(x), Value::F64(y)) => x.to_bits() == y.to_bits(),
        (Value::List(x), Value::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y))
        }
        (
            Value::Struct {
                name: n1,
                fields: f1,
            },
            Value::Struct {
                name: n2,
                fields: f2,
            },
        ) => {
            n1 == n2
                && f1.len() == f2.len()
                && f1
                    .iter()
                    .zip(f2)
                    .all(|((a, x), (b, y))| a == b && same(x, y))
        }
        (
            Value::Enum {
                variant: v1,
                payload: p1,
            },
            Value::Enum {
                variant: v2,
                payload: p2,
            },
        ) => v1 == v2 && same(p1, p2),
        _ => a == b,
    }
}

/// A value as JSON, for agents. Structs become objects, enums `{variant, payload}`, and a float
/// JSON cannot hold (`NaN`, infinities) becomes `null`.
pub fn to_json(value: &Value) -> serde_json::Value {
    use serde_json::Value as Json;
    match value {
        Value::Unit => Json::Null,
        Value::Bool(v) => Json::Bool(*v),
        Value::I32(v) => (*v).into(),
        Value::I64(v) => (*v).into(),
        Value::F32(v) => {
            serde_json::Number::from_f64(f64::from(*v)).map_or(Json::Null, Json::Number)
        }
        Value::F64(v) => serde_json::Number::from_f64(*v).map_or(Json::Null, Json::Number),
        Value::Str(text) => Json::String(text.clone()),
        Value::List(items) => Json::Array(items.iter().map(to_json).collect()),
        Value::Struct { fields, .. } => Json::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), to_json(value)))
                .collect(),
        ),
        Value::Enum { variant, payload } => {
            serde_json::json!({ "variant": variant, "payload": to_json(payload) })
        }
    }
}

fn index(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

fn diff_into(before: &Value, after: &Value, path: &Path, ops: &mut Vec<PatchOp>) {
    if same(before, after) {
        return;
    }
    match (before, after) {
        (
            Value::Struct {
                name: n1,
                fields: f1,
            },
            Value::Struct {
                name: n2,
                fields: f2,
            },
        ) if n1 == n2
            && f1.len() == f2.len()
            && f1.iter().zip(f2).all(|((a, _), (b, _))| a == b) =>
        {
            let changed = f1
                .iter()
                .zip(f2)
                .filter(|((_, x), (_, y))| !same(x, y))
                .count();
            if f1.len() > 1 && changed * 2 > f1.len() {
                ops.push(PatchOp::Set {
                    path: path.clone(),
                    value: after.clone(),
                });
                return;
            }
            for ((name, x), (_, y)) in f1.iter().zip(f2) {
                diff_into(x, y, &path.clone().field(name.clone()), ops);
            }
        }
        (Value::List(a), Value::List(b)) => diff_list(a, b, path, ops),
        (
            Value::Enum {
                variant: v1,
                payload: p1,
            },
            Value::Enum {
                variant: v2,
                payload: p2,
            },
        ) if v1 == v2 && matches!(**p1, Value::Struct { .. } | Value::List(_)) => {
            // A path passes through the enum to its payload. An op the payload diff makes at
            // the enum's own path would replace the enum, so it sets the whole enum instead.
            let mut inner = Vec::new();
            diff_into(p1, p2, path, &mut inner);
            for op in inner {
                match op {
                    PatchOp::Set { path: at, .. } | PatchOp::Replace { path: at, .. }
                        if at == *path =>
                    {
                        ops.push(PatchOp::Set {
                            path: at,
                            value: after.clone(),
                        });
                    }
                    other => ops.push(other),
                }
            }
        }
        _ if discriminant(before) == discriminant(after) => ops.push(PatchOp::Set {
            path: path.clone(),
            value: after.clone(),
        }),
        _ => ops.push(PatchOp::Replace {
            path: path.clone(),
            value: after.clone(),
        }),
    }
}

fn diff_list(a: &[Value], b: &[Value], path: &Path, ops: &mut Vec<PatchOp>) {
    let mut start = 0;
    while start < a.len() && start < b.len() && same(&a[start], &b[start]) {
        start += 1;
    }
    let mut end = 0;
    while end < a.len() - start
        && end < b.len() - start
        && same(&a[a.len() - 1 - end], &b[b.len() - 1 - end])
    {
        end += 1;
    }
    let old = &a[start..a.len() - end];
    let new = &b[start..b.len() - end];
    let common = old.len().min(new.len());
    for at in 0..common {
        diff_into(
            &old[at],
            &new[at],
            &path.clone().index(index(start + at)),
            ops,
        );
    }
    for _ in common..old.len() {
        ops.push(PatchOp::Remove {
            path: path.clone(),
            index: index(start + common),
        });
    }
    for (at, value) in new.iter().enumerate().skip(common) {
        ops.push(PatchOp::Insert {
            path: path.clone(),
            index: index(start + at),
            value: value.clone(),
        });
    }
}

fn missing(value: &Value, path: &Path) -> ReflectError {
    // Walk as far as the path goes, to say which step is missing.
    let mut at = value;
    let mut walked = Path::root();
    for segment in &path.0 {
        match child(at, segment) {
            Some(next) => {
                at = next;
                walked.0.push(segment.clone());
            }
            None => {
                let step = match segment {
                    PathSeg::Field(name) => format!("no field `{name}`"),
                    PathSeg::Index(index) => match payload(at) {
                        Value::List(items) => {
                            format!("no index {index} (the list has {})", items.len())
                        }
                        _ => format!("no index {index}"),
                    },
                };
                return ReflectError::Patch(format!(
                    "{step} at {walked}, which is {}",
                    payload(at).kind_name()
                ));
            }
        }
    }
    ReflectError::Patch(format!("{path} does not exist"))
}

fn list_at<'a>(root: &'a mut Value, path: &Path) -> Result<&'a mut Vec<Value>, ReflectError> {
    let probe = path.get(root).map(|value| payload(value).kind_name());
    match path.get_mut(root).map(payload_mut) {
        Some(Value::List(items)) => Ok(items),
        Some(_) => Err(ReflectError::Patch(format!(
            "{path} is {}, not a list",
            probe.unwrap_or("nothing")
        ))),
        None => Err(ReflectError::Patch(format!("{path} does not exist"))),
    }
}

fn apply_op(root: &mut Value, op: &PatchOp) -> Result<(), ReflectError> {
    match op {
        PatchOp::Set { path, value } => {
            if path.get(root).is_none() {
                return Err(missing(root, path));
            }
            let Some(slot) = path.get_mut(root) else {
                return Err(missing(root, path));
            };
            if discriminant(slot) != discriminant(value) {
                return Err(ReflectError::Patch(format!(
                    "{path} holds {}, not {}",
                    slot.kind_name(),
                    value.kind_name()
                )));
            }
            *slot = value.clone();
        }
        PatchOp::Replace { path, value } => {
            if path.get(root).is_none() {
                return Err(missing(root, path));
            }
            if let Some(slot) = path.get_mut(root) {
                *slot = value.clone();
            }
        }
        PatchOp::Insert { path, index, value } => {
            let items = list_at(root, path)?;
            let at = *index as usize;
            if at > items.len() {
                return Err(ReflectError::Patch(format!(
                    "cannot insert at {index} in {path}, which has {} items",
                    items.len()
                )));
            }
            items.insert(at, value.clone());
        }
        PatchOp::Remove { path, index } => {
            let items = list_at(root, path)?;
            let at = *index as usize;
            if at >= items.len() {
                return Err(ReflectError::Patch(format!(
                    "cannot remove {index} from {path}, which has {} items",
                    items.len()
                )));
            }
            items.remove(at);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{from_binary, to_binary};

    /// A small deterministic generator, so failures repeat.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
    }

    fn leaf(rng: &mut Rng) -> Value {
        match rng.below(6) {
            0 => Value::Bool(rng.below(2) == 0),
            1 => Value::I32(rng.below(7) as i32 - 3),
            2 => Value::I64(rng.next() as i64),
            3 => Value::F32(rng.below(9) as f32 * 0.25),
            4 => Value::F64(rng.below(9) as f64 * 0.1),
            _ => Value::Str(["", "a", "box", "crane"][rng.below(4) as usize].into()),
        }
    }

    fn value(rng: &mut Rng, depth: u32) -> Value {
        if depth == 0 {
            return leaf(rng);
        }
        match rng.below(5) {
            0 => Value::List((0..rng.below(5)).map(|_| value(rng, depth - 1)).collect()),
            1 => Value::Struct {
                name: "S".into(),
                fields: (0..1 + rng.below(4))
                    .map(|at| (format!("f{at}"), value(rng, depth - 1)))
                    .collect(),
            },
            2 => Value::Enum {
                variant: ["A", "B"][rng.below(2) as usize].into(),
                payload: Box::new(value(rng, depth - 1)),
            },
            _ => leaf(rng),
        }
    }

    /// A random edit that keeps most of the shape, so diffs recurse.
    fn mutate(rng: &mut Rng, value: &Value, depth: u32) -> Value {
        match value {
            Value::List(items) if rng.below(3) > 0 => {
                let mut items: Vec<Value> = items
                    .iter()
                    .map(|item| {
                        if rng.below(3) == 0 {
                            mutate(rng, item, depth.saturating_sub(1))
                        } else {
                            item.clone()
                        }
                    })
                    .collect();
                match rng.below(3) {
                    0 if !items.is_empty() => {
                        let at = rng.below(items.len() as u64) as usize;
                        items.remove(at);
                    }
                    1 => {
                        let at = rng.below(items.len() as u64 + 1) as usize;
                        items.insert(at, self::value(rng, depth.saturating_sub(1)));
                    }
                    _ => {}
                }
                Value::List(items)
            }
            Value::Struct { name, fields } if rng.below(4) > 0 => Value::Struct {
                name: name.clone(),
                fields: fields
                    .iter()
                    .map(|(field, item)| {
                        let item = if rng.below(2) == 0 {
                            mutate(rng, item, depth.saturating_sub(1))
                        } else {
                            item.clone()
                        };
                        (field.clone(), item)
                    })
                    .collect(),
            },
            Value::Enum { variant, payload } if rng.below(3) > 0 => Value::Enum {
                variant: variant.clone(),
                payload: Box::new(mutate(rng, payload, depth.saturating_sub(1))),
            },
            _ => self::value(rng, depth),
        }
    }

    #[test]
    fn random_diffs_apply_invert_and_encode_exactly() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for case in 0..5000 {
            let before = value(&mut rng, 3);
            let after = if case % 4 == 0 {
                value(&mut rng, 3)
            } else {
                mutate(&mut rng, &before, 3)
            };
            let patch = Patch::diff(&before, &after);
            let mut out = before.clone();
            patch.apply(&mut out).unwrap();
            assert!(same(&out, &after), "case {case}: {before:?} -> {after:?}");
            let inverse = patch.invert(&before).unwrap();
            inverse.apply(&mut out).unwrap();
            assert!(same(&out, &before), "case {case}: inverse");
            let decoded =
                Patch::from_value(&from_binary(&to_binary(&patch.to_value())).unwrap()).unwrap();
            assert_eq!(decoded, patch);
            assert_eq!(Patch::diff(&after, &after), Patch::default());
        }
    }

    fn gain(value: f32, muted: bool, tags: &[&str]) -> Value {
        Value::Struct {
            name: "Gain".into(),
            fields: vec![
                ("value".into(), Value::F32(value)),
                ("muted".into(), Value::Bool(muted)),
                (
                    "tags".into(),
                    Value::List(tags.iter().map(|tag| Value::Str(tag.to_string())).collect()),
                ),
            ],
        }
    }

    #[test]
    fn a_changed_field_is_one_set_at_its_path() {
        let patch = Patch::diff(&gain(0.5, false, &["a"]), &gain(0.75, false, &["a"]));
        assert_eq!(
            patch.ops,
            vec![PatchOp::Set {
                path: Path::root().field("value"),
                value: Value::F32(0.75)
            }]
        );
        assert_eq!(patch.ops[0].path().to_string(), "/value");
        // Most fields changed: one set of the whole struct.
        let whole = Patch::diff(&gain(0.5, false, &["a"]), &gain(0.75, true, &["b"]));
        assert_eq!(whole.len(), 1);
        assert!(whole.ops[0].path().is_root());
        // A list grows at its end with one insert.
        let grown = Patch::diff(&gain(0.5, false, &["a"]), &gain(0.5, false, &["a", "b"]));
        assert_eq!(
            grown.ops,
            vec![PatchOp::Insert {
                path: Path::root().field("tags"),
                index: 1,
                value: Value::Str("b".into())
            }]
        );
        let json = grown.to_json();
        assert_eq!(json["ops"][0]["op"], "insert");
        assert_eq!(json["ops"][0]["path"], "/tags");
    }

    #[test]
    fn a_patch_that_does_not_fit_changes_nothing() {
        let before = gain(0.5, false, &["a"]);
        let mut value = before.clone();
        let patch = Patch::new(vec![
            PatchOp::Set {
                path: Path::root().field("muted"),
                value: Value::Bool(true),
            },
            PatchOp::Set {
                path: Path::root().field("value"),
                value: Value::Str("loud".into()),
            },
        ]);
        let error = patch.apply(&mut value).unwrap_err();
        assert!(
            error.to_string().contains("/value holds a number"),
            "{error}"
        );
        assert_eq!(value, before, "all or nothing");
        let missing = Patch::new(vec![PatchOp::Remove {
            path: Path::root().field("tags"),
            index: 4,
        }]);
        assert!(missing
            .apply(&mut value)
            .unwrap_err()
            .to_string()
            .contains("has 1 items"));
        let nowhere = Patch::new(vec![PatchOp::Set {
            path: Path::root().field("nope").field("deeper"),
            value: Value::Unit,
        }]);
        let error = nowhere.apply(&mut value).unwrap_err().to_string();
        assert!(error.contains("no field `nope`"), "{error}");
    }

    #[test]
    fn paths_parse_print_and_overlap() {
        let path = Path::parse("/tags/0/name").unwrap();
        assert_eq!(path, Path::root().field("tags").index(0).field("name"));
        assert_eq!(path.to_string(), "/tags/0/name");
        assert_eq!(Path::parse("/").unwrap(), Path::root());
        assert_eq!(Path::parse("").unwrap(), Path::root());
        assert!(Path::parse("tags").is_err());
        assert!(Path::parse("/99999999999").is_err());
        let tags = Path::root().field("tags");
        assert!(path.overlaps(&tags) && tags.overlaps(&path));
        assert!(!path.overlaps(&Path::root().field("value")));
        assert!(Path::root().overlaps(&path));
    }

    #[test]
    fn paths_pass_through_enums() {
        let orbit = |speed: f32| Value::Enum {
            variant: "Orbit".into(),
            payload: Box::new(Value::Struct {
                name: "Orbit".into(),
                fields: vec![
                    ("speed".into(), Value::F32(speed)),
                    ("radius".into(), Value::F32(2.0)),
                ],
            }),
        };
        let patch = Patch::diff(&orbit(1.0), &orbit(3.0));
        assert_eq!(patch.ops[0].path().to_string(), "/speed");
        let mut value = orbit(1.0);
        patch.apply(&mut value).unwrap();
        assert_eq!(value, orbit(3.0));
        // A different variant sets the whole enum.
        let fly = Value::Enum {
            variant: "Fly".into(),
            payload: Box::new(Value::Unit),
        };
        let patch = Patch::diff(&orbit(1.0), &fly);
        assert_eq!(patch.len(), 1);
        assert!(patch.ops[0].path().is_root());
        // A leaf payload sets the whole enum too, never the payload in its place.
        let level = |n: i32| Value::Enum {
            variant: "Level".into(),
            payload: Box::new(Value::I32(n)),
        };
        let patch = Patch::diff(&level(1), &level(2));
        let mut value = level(1);
        patch.apply(&mut value).unwrap();
        assert_eq!(value, level(2));
    }

    #[test]
    fn floats_restore_bit_for_bit() {
        let before = Value::List(vec![
            Value::F64(0.1),
            Value::F32(-0.0),
            Value::F64(f64::NAN),
        ]);
        let after = Value::List(vec![Value::F64(0.1), Value::F32(0.0), Value::F64(f64::NAN)]);
        let patch = Patch::diff(&before, &after);
        assert_eq!(
            patch.len(),
            1,
            "only the zero's sign changed; NaN equals itself"
        );
        let mut value = after.clone();
        patch.invert(&before).unwrap().apply(&mut value).unwrap();
        assert!(same(&value, &before));
        assert!(!same(&Value::F32(0.0), &Value::F32(-0.0)));
        assert_eq!(to_json(&Value::F64(f64::NAN)), serde_json::Value::Null);
    }
}
