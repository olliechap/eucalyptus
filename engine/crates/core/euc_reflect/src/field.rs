//! Field access and patches through `&dyn Reflect` (REFL-15): the walks behind
//! [`Reflect::get_field`], [`Reflect::set_field`] and [`Reflect::apply_patch`], their errors, and
//! the counter behind [`Reflect::as_value`].
//!
//! A path is a [`Path`], the same `/field/0/field` form a [`Patch`] uses, walked with the hooks
//! [`Reflect::reflect_field`] and [`Reflect::reflect_element`]. A list index step on a value that
//! has no elements names the field of that number, so `/0` is a tuple struct's first field. A
//! path passes through an enum, or an `Option`, to the value it holds, as a patch path does.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Patch, PatchOp, Path, PathSeg, Reflect, ReflectError, Value};

static VALUE_ENCODES: AtomicU64 = AtomicU64::new(0);

/// How many times [`Reflect::as_value`] has run in this process. A frame gate reads it before
/// and after a gameplay frame: the module spec's budget is zero calls on the tick. Nested
/// `to_value` calls inside one `as_value` are not counted.
pub fn value_encodes() -> u64 {
    VALUE_ENCODES.load(Ordering::Relaxed)
}

pub(crate) fn count_encode() {
    VALUE_ENCODES.fetch_add(1, Ordering::Relaxed);
}

/// A field path that does not fit a live value, or a value that does not fit the field.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldError {
    /// `path` names a field `name` that the value at `at`, a `type_name`, does not have.
    NoField {
        path: String,
        at: String,
        type_name: &'static str,
        name: String,
    },
    /// `path` names an element `index` that the value at `at`, a `type_name`, does not have.
    NoElement {
        path: String,
        at: String,
        type_name: &'static str,
        index: u32,
    },
    /// The value written at `path`, a `type_name`, does not fit it.
    Mismatch {
        path: String,
        type_name: &'static str,
        message: String,
    },
    /// The value at `path`, a `type_name`, cannot be written, nor can anything holding it.
    NotWritable {
        path: String,
        type_name: &'static str,
    },
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoField {
                path,
                at,
                type_name,
                name,
            } => write!(
                f,
                "{path}: {at} is {type_name}, which has no field `{name}`"
            ),
            Self::NoElement {
                path,
                at,
                type_name,
                index,
            } => write!(
                f,
                "{path}: {at} is {type_name}, which has no element {index}"
            ),
            Self::Mismatch {
                path,
                type_name,
                message,
            } => write!(f, "{path} is {type_name}: {message}"),
            Self::NotWritable { path, type_name } => {
                write!(f, "{path} is {type_name}, which cannot be written")
            }
        }
    }
}

fn step<'a>(node: &'a dyn Reflect, segment: &PathSeg) -> Option<&'a dyn Reflect> {
    match segment {
        PathSeg::Field(name) => node.reflect_field(name),
        PathSeg::Index(index) => node
            .reflect_element(*index as usize)
            .or_else(|| node.reflect_field(&index.to_string())),
    }
}

fn step_mut<'a>(node: &'a mut dyn Reflect, segment: &PathSeg) -> Option<&'a mut dyn Reflect> {
    match segment {
        PathSeg::Field(name) => node.reflect_field_mut(name),
        PathSeg::Index(index) => {
            // Ask without borrowing for writing first: a borrow returned from one branch cannot
            // be followed by a second call.
            if node.reflect_element(*index as usize).is_some() {
                node.reflect_element_mut(*index as usize)
            } else {
                node.reflect_field_mut(&index.to_string())
            }
        }
    }
}

fn missing(path: &Path, depth: usize, type_name: &'static str) -> ReflectError {
    let at = Path(path.0[..depth].to_vec()).to_string();
    let path_text = path.to_string();
    ReflectError::Field(match &path.0[depth] {
        PathSeg::Field(name) => FieldError::NoField {
            path: path_text,
            at,
            type_name,
            name: name.clone(),
        },
        PathSeg::Index(index) => FieldError::NoElement {
            path: path_text,
            at,
            type_name,
            index: *index,
        },
    })
}

pub(crate) fn get<'a>(root: &'a dyn Reflect, path: &Path) -> Result<&'a dyn Reflect, ReflectError> {
    let (node, depth) = walk(root, path.segments());
    if depth < path.0.len() {
        return Err(missing(path, depth, node.type_name()));
    }
    Ok(node)
}

/// Walks as far as the hooks reach: the last value reached and how many steps that took.
fn walk<'a>(root: &'a dyn Reflect, segments: &[PathSeg]) -> (&'a dyn Reflect, usize) {
    let mut at = root;
    for (depth, segment) in segments.iter().enumerate() {
        match step(at, segment) {
            Some(next) => at = next,
            None => return (at, depth),
        }
    }
    (at, segments.len())
}

pub(crate) fn get_mut<'a>(
    root: &'a mut dyn Reflect,
    path: &Path,
) -> Result<&'a mut dyn Reflect, ReflectError> {
    let mut at = root;
    for (depth, segment) in path.0.iter().enumerate() {
        let type_name = at.type_name();
        match step_mut(at, segment) {
            Some(next) => at = next,
            None => return Err(missing(path, depth, type_name)),
        }
    }
    Ok(at)
}

pub(crate) fn set(root: &mut dyn Reflect, path: &Path, value: &Value) -> Result<(), ReflectError> {
    write(root, path, 0, value)
}

/// Writes `value` at `path`, from the node at `depth`. A target that cannot be written is
/// written through the nearest holder that can: the holder's value with the target replaced.
fn write(
    node: &mut dyn Reflect,
    path: &Path,
    depth: usize,
    value: &Value,
) -> Result<(), ReflectError> {
    let type_name = node.type_name();
    let here = || Path(path.0[..depth].to_vec());
    if depth == path.0.len() {
        return set_whole(node, &here(), value);
    }
    let result = match step_mut(node, &path.0[depth]) {
        Some(child) => write(child, path, depth + 1, value),
        None => return Err(missing(path, depth, type_name)),
    };
    match result {
        Err(ReflectError::Field(FieldError::NotWritable { .. })) => {
            let mut whole = node.to_value();
            let rest = Path(path.0[depth..].to_vec());
            Patch::new(vec![PatchOp::Replace {
                path: rest,
                value: value.clone(),
            }])
            .apply(&mut whole)?;
            set_whole(node, &here(), &whole)
        }
        other => other,
    }
}

/// `node.set_value(value)`, with a refusal said as a [`FieldError`] at `path`.
fn set_whole(node: &mut dyn Reflect, path: &Path, value: &Value) -> Result<(), ReflectError> {
    let type_name = node.type_name();
    node.set_value(value).map_err(|err| {
        ReflectError::Field(match err {
            ReflectError::Field(FieldError::NotWritable { .. }) => FieldError::NotWritable {
                path: path.to_string(),
                type_name,
            },
            ReflectError::Field(other) => other,
            other => FieldError::Mismatch {
                path: path.to_string(),
                type_name,
                message: other.to_string(),
            },
        })
    })
}

pub(crate) fn apply_patch(root: &mut dyn Reflect, patch: &Patch) -> Result<(), ReflectError> {
    let Some(first) = patch.ops.first() else {
        return Ok(());
    };
    // The longest path every op lies in, then as much of it as the hooks reach: one slider
    // drag rebuilds one field, not the whole value.
    let mut common = first.path().segments();
    for op in &patch.ops[1..] {
        let shared = common
            .iter()
            .zip(op.path().segments())
            .take_while(|(a, b)| a == b)
            .count();
        common = &common[..shared];
    }
    let (node, depth) = walk(&*root, common);
    let mut value = node.to_value();
    let rebased = Patch::new(
        patch
            .ops
            .iter()
            .map(|op| rebase(op, depth))
            .collect::<Vec<_>>(),
    );
    if let Err(err) = rebased.apply(&mut value) {
        // Say the error with the patch's own paths.
        let mut whole = root.to_value();
        return Err(patch.apply(&mut whole).err().unwrap_or(err));
    }
    write(root, &Path(common[..depth].to_vec()), 0, &value)
}

/// `op` with its first `depth` path steps removed.
fn rebase(op: &PatchOp, depth: usize) -> PatchOp {
    let cut = |path: &Path| Path(path.0[depth..].to_vec());
    match op {
        PatchOp::Set { path, value } => PatchOp::Set {
            path: cut(path),
            value: value.clone(),
        },
        PatchOp::Replace { path, value } => PatchOp::Replace {
            path: cut(path),
            value: value.clone(),
        },
        PatchOp::Insert { path, index, value } => PatchOp::Insert {
            path: cut(path),
            index: *index,
            value: value.clone(),
        },
        PatchOp::Remove { path, index } => PatchOp::Remove {
            path: cut(path),
            index: *index,
        },
    }
}
