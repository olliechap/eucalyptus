//! Level actors and their file form: one RON file per placed actor.
//!
//! ```ron
//! Actor(
//!     guid: "3f0c9a51e2b04d7a",
//!     name: "Crate",
//!     parent: None,
//!     folder: "Props",
//!     prefab: None,
//!     components: (
//!         StaticMesh: StaticMesh(shape: Box, size: [1.0, 1.0, 1.0], asset: ""),
//!         Transform: Transform(position: [0.0, 0.5, 0.0], rotation: [0.0, 0.0, 0.0], scale: [1.0, 1.0, 1.0]),
//!     ),
//! )
//! ```
//!
//! GUIDs are written as 16 hex digits, the same as the file name. Components are listed by type
//! name in name order. A prefab instance is one file: its `prefab` holds the prefab's path and
//! the override patches of its parts, which are not files of their own.

use std::collections::BTreeMap;

use euc_reflect::{Patch, Value};

use crate::component::{self, structv, Transform, TRANSFORM};
use crate::error::WorldEditorError;
use crate::math::Xform;

/// A GUID as 16 hex digits.
pub fn guid_text(guid: u64) -> String {
    format!("{guid:016x}")
}

/// Reads [`guid_text`]'s form.
pub fn parse_guid(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() || text.len() > 16 {
        return None;
    }
    u64::from_str_radix(text, 16).ok().filter(|g| *g != 0)
}

/// Mixes bits; used for member GUIDs and fresh GUIDs.
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// A new GUID, different on every call in the process and across runs.
pub fn fresh_guid() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let guid = splitmix64(now ^ splitmix64(count ^ (pid << 40)));
    if guid == 0 {
        1
    } else {
        guid
    }
}

/// The GUID of part `member` of the prefab instance `root`. The same every time.
pub fn member_guid(root: u64, member: u64) -> u64 {
    let guid = splitmix64(root ^ splitmix64(member ^ 0x5052_4546_4142)); // "PREFAB"
    if guid == 0 {
        1
    } else {
        guid
    }
}

/// One override: a patch to one component of one prefab part. `@name` patches the part's
/// name.
#[derive(Clone, Debug, PartialEq)]
pub struct Override {
    /// The part's id inside the prefab.
    pub member: u64,
    pub component: String,
    pub patch: Patch,
}

/// The prefab an instance root places, and its parts' overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct PrefabLink {
    /// The prefab file, relative to the project root.
    pub path: String,
    /// Read from the file and written back on save. While the level is open the parts hold the
    /// truth; overrides are worked out again when it saves.
    pub overrides: Vec<Override>,
}

/// Marks a part of a prefab instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberOf {
    pub root: u64,
    /// The part's id inside the prefab.
    pub member: u64,
}

/// One placed actor.
#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    pub guid: u64,
    pub name: String,
    pub parent: Option<u64>,
    /// The outliner folder, such as `Props/Crates`. Empty for none.
    pub folder: String,
    /// Set on a prefab instance's root.
    pub prefab: Option<PrefabLink>,
    /// Set on the parts of a prefab instance. Parts are not saved as files.
    pub member: Option<MemberOf>,
    /// Components by type name.
    pub components: BTreeMap<String, Value>,
}

impl Actor {
    pub fn new(guid: u64, name: impl Into<String>) -> Self {
        Self {
            guid,
            name: name.into(),
            parent: None,
            folder: String::new(),
            prefab: None,
            member: None,
            components: BTreeMap::new(),
        }
    }

    pub fn with(mut self, name: &str, value: Value) -> Self {
        self.components.insert(name.to_string(), value);
        self
    }

    pub fn with_transform(self, transform: Transform) -> Self {
        self.with(TRANSFORM, transform.to_value())
    }

    /// Makes the actor an instance root of the prefab at `path`, with no overrides.
    pub fn with_prefab(mut self, path: impl Into<String>) -> Self {
        self.prefab = Some(PrefabLink {
            path: path.into(),
            overrides: Vec::new(),
        });
        self
    }

    pub fn component(&self, name: &str) -> Option<&Value> {
        self.components.get(name)
    }

    /// The transform relative to the parent; identity when there is none.
    pub fn transform(&self) -> Transform {
        self.components
            .get(TRANSFORM)
            .and_then(Transform::from_value)
            .unwrap_or_default()
    }

    pub fn local_xform(&self) -> Xform {
        self.transform().xform()
    }

    /// The type shown in the outliner and matched by `type:`: the first of light, marker,
    /// prefab, mesh, collider; `Actor` otherwise.
    pub fn type_name(&self) -> &'static str {
        if self.prefab.is_some() {
            "Prefab"
        } else if self.components.contains_key(component::LIGHT) {
            "Light"
        } else if self.components.contains_key(component::MARKER) {
            "Marker"
        } else if self.components.contains_key(component::STATIC_MESH) {
            "Mesh"
        } else if self.components.contains_key(component::COLLIDER) {
            "Collider"
        } else {
            "Actor"
        }
    }

    /// The tags in its `Tags` component.
    pub fn tags(&self) -> Vec<String> {
        self.components
            .get(component::TAGS)
            .map(component::tags_of)
            .unwrap_or_default()
    }

    /// The `@actor` value transactions patch for name, parent and folder.
    pub fn meta_value(&self) -> Value {
        structv(
            "Actor",
            vec![
                ("name", Value::Str(self.name.clone())),
                (
                    "parent",
                    Value::Str(self.parent.map(guid_text).unwrap_or_default()),
                ),
                ("folder", Value::Str(self.folder.clone())),
            ],
        )
    }

    /// The actor as a value: the file form, plus `member` when `with_member`.
    pub fn to_value(&self, with_member: bool) -> Value {
        let mut fields = vec![
            ("guid", Value::Str(guid_text(self.guid))),
            ("name", Value::Str(self.name.clone())),
            (
                "parent",
                option(self.parent.map(|p| Value::Str(guid_text(p)))),
            ),
            ("folder", Value::Str(self.folder.clone())),
            ("prefab", option(self.prefab.as_ref().map(link_value))),
        ];
        if with_member {
            fields.push((
                "member",
                option(self.member.map(|m| {
                    structv(
                        "Member",
                        vec![
                            ("root", Value::Str(guid_text(m.root))),
                            ("id", Value::Str(guid_text(m.member))),
                        ],
                    )
                })),
            ));
        }
        fields.push((
            "components",
            Value::Struct {
                name: String::new(),
                fields: self
                    .components
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
            },
        ));
        structv("Actor", fields)
    }

    /// Reads [`Actor::to_value`]'s form.
    pub fn from_value(value: &Value) -> Result<Actor, WorldEditorError> {
        let bad = |what: &str| WorldEditorError::Invalid(format!("not an actor: {what}"));
        let guid = match value.field("guid") {
            Some(Value::Str(text)) => parse_guid(text).ok_or_else(|| bad("a bad guid"))?,
            _ => return Err(bad("no guid")),
        };
        let name = match value.field("name") {
            Some(Value::Str(text)) => text.clone(),
            None => String::new(),
            _ => return Err(bad("the name is not text")),
        };
        let parent = match some(value.field("parent")) {
            None => None,
            Some(Value::Str(text)) if text.is_empty() => None,
            Some(Value::Str(text)) => Some(parse_guid(text).ok_or_else(|| bad("a bad parent"))?),
            Some(_) => return Err(bad("the parent is not a guid")),
        };
        let folder = match value.field("folder") {
            Some(Value::Str(text)) => text.clone(),
            _ => String::new(),
        };
        let prefab = some(value.field("prefab"))
            .map(|link| link_from(link).map_err(|e| bad(&e)))
            .transpose()?;
        let member = match some(value.field("member")) {
            None => None,
            Some(m) => {
                let read = |field: &str| match m.field(field) {
                    Some(Value::Str(text)) => parse_guid(text),
                    _ => None,
                };
                Some(MemberOf {
                    root: read("root").ok_or_else(|| bad("a bad member root"))?,
                    member: read("id").ok_or_else(|| bad("a bad member id"))?,
                })
            }
        };
        let mut components = BTreeMap::new();
        match value.field("components") {
            Some(Value::Struct { fields, .. }) => {
                for (name, component) in fields {
                    components.insert(name.clone(), component.clone());
                }
            }
            None | Some(Value::Unit) => {}
            Some(_) => return Err(bad("components is not a list of named components")),
        }
        Ok(Actor {
            guid,
            name,
            parent,
            folder,
            prefab,
            member,
            components,
        })
    }
}

fn option(value: Option<Value>) -> Value {
    match value {
        Some(value) => Value::Enum {
            variant: "Some".into(),
            payload: Box::new(value),
        },
        None => Value::Enum {
            variant: "None".into(),
            payload: Box::new(Value::Unit),
        },
    }
}

/// `Some(x)` as `x`, `None` (or a missing field) as `None`.
fn some(value: Option<&Value>) -> Option<&Value> {
    match value? {
        Value::Enum { variant, payload } if variant == "Some" => Some(payload),
        Value::Enum { variant, .. } if variant == "None" => None,
        Value::Unit => None,
        other => Some(other),
    }
}

fn link_value(link: &PrefabLink) -> Value {
    structv(
        "Prefab",
        vec![
            ("path", Value::Str(link.path.clone())),
            (
                "overrides",
                Value::List(
                    link.overrides
                        .iter()
                        .map(|o| {
                            structv(
                                "Override",
                                vec![
                                    ("member", Value::Str(guid_text(o.member))),
                                    ("component", Value::Str(o.component.clone())),
                                    ("patch", o.patch.to_value()),
                                ],
                            )
                        })
                        .collect(),
                ),
            ),
        ],
    )
}

fn link_from(value: &Value) -> Result<PrefabLink, String> {
    let path = match value.field("path") {
        Some(Value::Str(path)) => path.clone(),
        _ => return Err("a prefab without a path".into()),
    };
    let mut overrides = Vec::new();
    if let Some(Value::List(items)) = value.field("overrides") {
        for item in items {
            let member = match item.field("member") {
                Some(Value::Str(text)) => parse_guid(text).ok_or("a bad override member")?,
                _ => return Err("an override without a member".into()),
            };
            let component = match item.field("component") {
                Some(Value::Str(text)) => text.clone(),
                _ => return Err("an override without a component".into()),
            };
            let patch = item
                .field("patch")
                .ok_or("an override without a patch")
                .and_then(|p| Patch::from_value(p).map_err(|_| "a bad override patch"))?;
            overrides.push(Override {
                member,
                component,
                patch,
            });
        }
    }
    Ok(PrefabLink { path, overrides })
}

/// An actor file's text.
pub fn write_actor_file(actor: &Actor) -> String {
    let mut text = crate::ron_value::write(&actor.to_value(false));
    text.push('\n');
    text
}

/// Reads an actor file's text.
pub fn read_actor_file(text: &str) -> Result<Actor, WorldEditorError> {
    let value =
        crate::ron_value::read(text).map_err(|e| WorldEditorError::Invalid(e.to_string()))?;
    let mut actor = Actor::from_value(&value)?;
    actor.member = None;
    Ok(actor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::{MeshShape, StaticMesh, STATIC_MESH};
    use euc_reflect::{PatchOp, Path};

    #[test]
    fn actor_files_round_trip() {
        let mut actor = Actor::new(0x3f0c_9a51_e2b0_4d7a, "Crate \"big\"")
            .with_transform(Transform::at([1.0, 0.5, -2.25]))
            .with(
                STATIC_MESH,
                StaticMesh::primitive(MeshShape::Box, [1.0, 1.0, 1.0]).to_value(),
            )
            .with("GameThing", Value::List(vec![Value::I64(3)]));
        actor.parent = Some(42);
        actor.folder = "Props/Crates".into();
        actor.prefab = Some(PrefabLink {
            path: "engine/content/prefabs/stack.prefab.ron".into(),
            overrides: vec![Override {
                member: 2,
                component: TRANSFORM.into(),
                patch: Patch::new(vec![PatchOp::Set {
                    path: Path::root().field("position").index(1),
                    value: Value::F64(3.5),
                }]),
            }],
        });
        let text = write_actor_file(&actor);
        let back = read_actor_file(&text).unwrap();
        assert_eq!(back, actor);
        assert_eq!(write_actor_file(&back), text);
        assert!(text.contains("guid: \"3f0c9a51e2b04d7a\""), "{text}");
        assert!(read_actor_file("Actor(name: \"x\")").is_err());
        assert_eq!(parse_guid("0000000000000000"), None);
        assert_ne!(member_guid(1, 2), member_guid(2, 1));
        assert_ne!(fresh_guid(), fresh_guid());
    }
}
