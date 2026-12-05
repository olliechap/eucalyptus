//! Type descriptions: what a reflected type is made of (its kind, fields, variants and
//! attributes), readable without a value, and a registry of them in name order so dumps are the
//! same on every link.

use std::collections::BTreeMap;

use crate::function::{FnId, FnInfo, FnRegisterError, ScriptMethods};
use crate::script_type::{
    ScriptType, ScriptTypeError, ScriptTypeId, ScriptTypeInfo, ScriptTypeKind,
};
use crate::Reflect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeKind {
    Primitive,
    Struct,
    TupleStruct,
    Enum,
    List,
    Map,
    Option,
    /// A type that implements [`Reflect`] by hand and does not describe itself.
    Opaque,
}

/// An attribute from `#[reflect(attr(key))]` or `#[reflect(attr(key = "value"))]`, or one
/// reflection stores for another module: `replicated` (a marker with no value) and
/// `replicated.<k>` from a type's `#[replicated(..)]`, and `net.<k>` from a field's `#[net(..)]`,
/// with values as canonical text in the attribute value grammar. `replicated` and `net` are
/// reserved, so no reflect `attr` key takes either name. Reflection does not interpret any of
/// them: each module reads its own keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attr {
    pub key: &'static str,
    pub value: Option<&'static str>,
}

/// A typed hint for the studio's inspector and the JSON schema, from `#[reflect(hint(...))]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditorHint {
    /// The values allowed. An open end is infinite: `range(min = 0)` has `max` of
    /// `f64::INFINITY`.
    Range {
        min: f64,
        max: f64,
    },
    Step(f64),
    Unit(&'static str),
    Tooltip(&'static str),
    Hidden,
    ReadOnly,
}

/// Built with [`FieldInfo::new`] and the `with_*` builders; `#[non_exhaustive]`, so a new
/// field does not break code outside this crate (ECS-22).
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct FieldInfo {
    /// The name in a [`crate::Value`]: the field's name or its `rename`, `0`, `1`... for a
    /// tuple field.
    pub name: &'static str,
    /// The field's type as written in the source.
    pub type_name: &'static str,
    pub attrs: &'static [Attr],
    /// From `#[reflect(hint(...))]`; read them with [`FieldInfo::hints`].
    pub editor_hints: &'static [EditorHint],
    /// `#[reflect(default)]`: a value without this field loads with the field's `Default`.
    pub optional: bool,
    /// The field's doc comment, its lines joined by spaces; empty without one. Tool schemas use
    /// it as the field's description.
    pub doc: &'static str,
    /// The field's type itself, from the derive: `<FieldType as Reflect>::type_info`. Read it
    /// with [`FieldInfo::field_type`]. `None` for a field described by hand, and for a
    /// derived field whose type names a generic parameter or a lifetime of its holder (which
    /// is marked `type_unrecorded`).
    pub type_info: Option<TypeRef>,
    /// A derived field whose type the derive could not record, because it names a generic
    /// parameter or a lifetime of its holder. The versioned encoding refuses such a field: it
    /// cannot tell what the field holds, and it never guesses from `type_name`.
    pub type_unrecorded: bool,
}

/// The fields a person reads. `type_info` is left out: a function pointer prints as an
/// address, which differs from run to run.
impl std::fmt::Debug for FieldInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FieldInfo")
            .field("name", &self.name)
            .field("type_name", &self.type_name)
            .field("attrs", &self.attrs)
            .field("editor_hints", &self.editor_hints)
            .field("optional", &self.optional)
            .field("doc", &self.doc)
            .finish()
    }
}

/// Equal when everything but `type_info` is equal: function pointers do not compare
/// reliably, and `type_name` already says what the type is.
impl PartialEq for FieldInfo {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.type_name == other.type_name
            && self.attrs == other.attrs
            && self.editor_hints == other.editor_hints
            && self.optional == other.optional
            && self.doc == other.doc
    }
}

impl FieldInfo {
    /// A field with no attributes, hints or doc, not optional.
    pub const fn new(name: &'static str, type_name: &'static str) -> Self {
        Self {
            name,
            type_name,
            attrs: &[],
            editor_hints: &[],
            optional: false,
            doc: "",
            type_info: None,
            type_unrecorded: false,
        }
    }

    /// Marks a derived field whose type cannot be recorded (see `type_unrecorded`). The
    /// derive calls this.
    pub const fn with_type_unrecorded(mut self) -> Self {
        self.type_unrecorded = true;
        self
    }

    /// Says which type the field has, as that type's `Reflect::type_info`. The derive calls
    /// this, and a `Reflect` impl written by hand should too
    /// (`.with_type_info(<Lock as Reflect>::type_info)`): it is how a field gives the versioned
    /// encoding its type. A function is stored, not the `TypeInfo`, so a type that holds itself
    /// through a container still has a constant description.
    pub const fn with_type_info(mut self, type_info: fn() -> &'static TypeInfo) -> Self {
        self.type_info = Some(TypeRef::of(type_info));
        self
    }

    /// The field's type, when the derive recorded it. This is the type itself, however the
    /// source spelt it (`Lock`, `locks::Lock`, an alias), so it needs no lookup by name.
    pub fn field_type(&self) -> Option<&'static TypeInfo> {
        self.type_info.map(TypeRef::get)
    }

    pub const fn with_attrs(mut self, attrs: &'static [Attr]) -> Self {
        self.attrs = attrs;
        self
    }

    pub const fn with_hints(mut self, hints: &'static [EditorHint]) -> Self {
        self.editor_hints = hints;
        self
    }

    pub const fn with_optional(mut self, optional: bool) -> Self {
        self.optional = optional;
        self
    }

    pub const fn with_doc(mut self, doc: &'static str) -> Self {
        self.doc = doc;
        self
    }

    pub fn hints(&self) -> impl Iterator<Item = EditorHint> + '_ {
        self.editor_hints.iter().copied()
    }

    /// The value of attribute `key`, `Some(None)` for a key without a value.
    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }
}

/// Built with [`VariantInfo::new`]; `#[non_exhaustive]` like [`FieldInfo`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct VariantInfo {
    pub name: &'static str,
    pub fields: &'static [FieldInfo],
}

impl VariantInfo {
    pub const fn new(name: &'static str, fields: &'static [FieldInfo]) -> Self {
        Self { name, fields }
    }
}

/// Where a field's or an element's [`TypeInfo`] is: the type's `Reflect::type_info`, as the
/// derive and the `with_*` builders record it, or a copy [`detached`] made. Read it with
/// [`TypeRef::get`] (or [`FieldInfo::field_type`] and [`TypeInfo::element_type`]).
#[derive(Clone, Copy)]
pub struct TypeRef(TypeRefKind);

#[derive(Clone, Copy)]
enum TypeRefKind {
    Fn(fn() -> &'static TypeInfo),
    Static(&'static TypeInfo),
    /// Set once, as soon as the copy it names is built; a type that holds itself through a
    /// container names its own copy before that copy is finished.
    Detached(&'static std::sync::OnceLock<&'static TypeInfo>),
}

impl TypeRef {
    /// The type `type_info` returns.
    pub const fn of(type_info: fn() -> &'static TypeInfo) -> Self {
        Self(TypeRefKind::Fn(type_info))
    }

    /// `info` itself, as [`detached`] returns it.
    pub const fn to(info: &'static TypeInfo) -> Self {
        Self(TypeRefKind::Static(info))
    }

    /// The type this names.
    pub fn get(self) -> &'static TypeInfo {
        match self.0 {
            TypeRefKind::Fn(type_info) => type_info(),
            TypeRefKind::Static(info) => info,
            TypeRefKind::Detached(cell) => cell.get().copied().unwrap_or(&OPAQUE_INFO),
        }
    }
}

/// A copy of `info`, and of every type it reaches through its fields, variants and element,
/// that holds nothing of the code that described it: every name, attribute, hint and doc is on
/// the heap, and every nested type is named by its copy, not by a function (SCRIPT-17). A
/// plugin library's descriptions point into the library, which is unmapped when it unloads;
/// a world keeps this copy instead, so a `TypeInfo` taken from it stays readable after.
///
/// Copies are kept until the process exits, one per distinct description (two descriptions
/// that read the same, nested types included, share one), so they are bounded by the types the
/// process has seen. A library carries its own copy of this function and its set, so a world
/// calls the copy the host's `euc_ecs` names in `World::new`, never the library's (SCRIPT-23).
pub fn detached(info: &'static TypeInfo) -> &'static TypeInfo {
    static COPIES: std::sync::Mutex<BTreeMap<String, &'static TypeInfo>> =
        std::sync::Mutex::new(BTreeMap::new());

    /// Every type `info` reaches, in the order a walk first meets it, by address. The walk
    /// stops at a type it has met, so a type that holds itself ends.
    fn reach(
        info: &'static TypeInfo,
        order: &mut Vec<&'static TypeInfo>,
        at: &mut BTreeMap<usize, usize>,
    ) {
        let mut stack = vec![info];
        while let Some(next) = stack.pop() {
            let key = std::ptr::from_ref(next) as usize;
            if at.contains_key(&key) {
                continue;
            }
            at.insert(key, order.len());
            order.push(next);
            let nested = next
                .fields
                .iter()
                .chain(next.variants.iter().flat_map(|variant| variant.fields))
                .filter_map(FieldInfo::field_type)
                .chain(next.element_type());
            let mut found: Vec<&'static TypeInfo> = nested.collect();
            found.reverse();
            stack.extend(found);
        }
    }
    let mut order = Vec::new();
    let mut at = BTreeMap::new();
    reach(info, &mut order, &mut at);
    let index = |info: &'static TypeInfo| at[&(std::ptr::from_ref(info) as usize)];
    let ref_index = |r: Option<TypeRef>| r.map(|r| index(r.get()));

    // What the copies are keyed by: every type's `Debug` (all but its functions) and the
    // index of each nested type in `order`, so two keys are equal only when the graphs are.
    let mut key = String::new();
    for info in &order {
        use std::fmt::Write;
        let fields: Vec<Option<usize>> = info
            .fields
            .iter()
            .chain(info.variants.iter().flat_map(|variant| variant.fields))
            .map(|field| ref_index(field.type_info))
            .collect();
        let unrecorded: Vec<bool> = info
            .fields
            .iter()
            .chain(info.variants.iter().flat_map(|variant| variant.fields))
            .map(|field| field.type_unrecorded)
            .collect();
        let _ = writeln!(
            key,
            "{info:?} {fields:?} {unrecorded:?} {:?}",
            ref_index(info.element)
        );
    }
    let mut copies = COPIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = copies.get(&key) {
        return found;
    }

    fn text(text: &'static str) -> &'static str {
        if text.is_empty() {
            ""
        } else {
            Box::leak(Box::from(text))
        }
    }
    fn slice<T>(items: Vec<T>) -> &'static [T] {
        if items.is_empty() {
            &[]
        } else {
            Box::leak(items.into_boxed_slice())
        }
    }
    let cells: Vec<&'static std::sync::OnceLock<&'static TypeInfo>> = order
        .iter()
        .map(|_| &*Box::leak(Box::new(std::sync::OnceLock::new())))
        .collect();
    let named =
        |r: Option<TypeRef>| r.map(|r| TypeRef(TypeRefKind::Detached(cells[index(r.get())])));
    let attrs = |attrs: &'static [Attr]| {
        slice(
            attrs
                .iter()
                .map(|attr| Attr {
                    key: text(attr.key),
                    value: attr.value.map(text),
                })
                .collect(),
        )
    };
    let fields = |fields: &'static [FieldInfo]| {
        slice(
            fields
                .iter()
                .map(|field| FieldInfo {
                    name: text(field.name),
                    type_name: text(field.type_name),
                    attrs: attrs(field.attrs),
                    editor_hints: slice(
                        field
                            .editor_hints
                            .iter()
                            .map(|hint| match *hint {
                                EditorHint::Unit(unit) => EditorHint::Unit(text(unit)),
                                EditorHint::Tooltip(tip) => EditorHint::Tooltip(text(tip)),
                                other => other,
                            })
                            .collect(),
                    ),
                    optional: field.optional,
                    doc: text(field.doc),
                    type_info: named(field.type_info),
                    type_unrecorded: field.type_unrecorded,
                })
                .collect(),
        )
    };
    for (info, cell) in order.iter().zip(&cells) {
        let copy: &'static TypeInfo = Box::leak(Box::new(TypeInfo {
            name: text(info.name),
            path: text(info.path),
            kind: info.kind,
            fields: fields(info.fields),
            variants: slice(
                info.variants
                    .iter()
                    .map(|variant| VariantInfo {
                        name: text(variant.name),
                        fields: fields(variant.fields),
                    })
                    .collect(),
            ),
            attrs: attrs(info.attrs),
            version: info.version,
            element: named(info.element),
        }));
        let _ = cell.set(copy);
    }
    let copy = cells[0].get().copied().expect("every copy is set above");
    copies.insert(key, copy);
    copy
}

/// What a reflected type is made of. Built with [`TypeInfo::leaf`] and the `with_*` builders;
/// `#[non_exhaustive]`, so a new field does not break code outside this crate (ECS-22).
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct TypeInfo {
    /// The short display name, as the type is written (`Health`, `r#loop`).
    pub name: &'static str,
    /// The type's one stable name: `module_path!()::Ident` for a derived type, or its
    /// `#[reflect(path = "...")]` pin; the name itself for a hand-written leaf (ECS-22). The
    /// world, snapshots, replication and tools key a reflected type by it.
    pub path: &'static str,
    pub kind: TypeKind,
    /// A struct's fields; empty for other kinds.
    pub fields: &'static [FieldInfo],
    /// An enum's variants; empty for other kinds.
    pub variants: &'static [VariantInfo],
    pub attrs: &'static [Attr],
    /// The type's version, from `#[reflect(version = N)]`; 1 unless it says otherwise. It
    /// goes up when old data needs a [`crate::Migration`] to load (REFL-05).
    pub version: u16,
    /// A list's or an option's element type: `T` of `Vec<T>`, `[T; N]` and `Option<T>`
    /// (REFL-14). Read it with [`TypeInfo::element_type`]. A function, as
    /// [`FieldInfo::type_info`], so a type that holds itself through a container still has a
    /// constant description. `None` for other kinds and for a container described by hand
    /// without [`TypeInfo::with_element`].
    pub element: Option<TypeRef>,
}

/// Everything but `element`, which is a function and prints as an address that differs from
/// run to run. A container's element is in its `Debug` as `element_path`.
impl std::fmt::Debug for TypeInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("TypeInfo");
        out.field("name", &self.name)
            .field("path", &self.path)
            .field("kind", &self.kind)
            .field("fields", &self.fields)
            .field("variants", &self.variants)
            .field("attrs", &self.attrs)
            .field("version", &self.version);
        if let Some(element) = self.element_type() {
            out.field("element_path", &element.path);
        }
        out.finish()
    }
}

/// Equal when everything is equal and the elements, if any, have the same path: function
/// pointers do not compare reliably, and following the element further could loop.
impl PartialEq for TypeInfo {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.path == other.path
            && self.kind == other.kind
            && self.fields == other.fields
            && self.variants == other.variants
            && self.attrs == other.attrs
            && self.version == other.version
            && self.element_type().map(|e| e.path) == other.element_type().map(|e| e.path)
    }
}

impl TypeInfo {
    /// A type with no fields, variants or attributes, whose path is its name.
    pub const fn leaf(name: &'static str, kind: TypeKind) -> Self {
        Self {
            name,
            path: name,
            kind,
            fields: &[],
            variants: &[],
            attrs: &[],
            version: 1,
            element: None,
        }
    }

    /// Says which type a list or an option holds, as that type's `Reflect::type_info`
    /// (REFL-14). `Vec<T>`, `[T; N]` and `Option<T>` call it; a container written by hand
    /// should too, or the versioned encoding cannot reach what it holds.
    pub const fn with_element(mut self, element: fn() -> &'static TypeInfo) -> Self {
        self.element = Some(TypeRef::of(element));
        self
    }

    /// A list's or an option's element type, when it was recorded.
    pub fn element_type(&self) -> Option<&'static TypeInfo> {
        self.element.map(TypeRef::get)
    }

    /// The same type at `version`. 0 is not a version and is kept as 1.
    pub const fn with_version(mut self, version: u16) -> Self {
        self.version = if version == 0 { 1 } else { version };
        self
    }

    pub const fn with_path(mut self, path: &'static str) -> Self {
        self.path = path;
        self
    }

    pub const fn with_fields(mut self, fields: &'static [FieldInfo]) -> Self {
        self.fields = fields;
        self
    }

    pub const fn with_variants(mut self, variants: &'static [VariantInfo]) -> Self {
        self.variants = variants;
        self
    }

    pub const fn with_attrs(mut self, attrs: &'static [Attr]) -> Self {
        self.attrs = attrs;
        self
    }

    /// The path's last segment: the name a lookup accepts when no other type has it.
    pub fn short_name(&self) -> &'static str {
        short_name(self.path)
    }

    pub fn field(&self, name: &str) -> Option<&'static FieldInfo> {
        self.fields.iter().find(|field| field.name == name)
    }

    pub fn attr(&self, key: &str) -> Option<Option<&'static str>> {
        find_attr(self.attrs, key)
    }
}

/// The JSON type a field's Rust type maps to: numbers, integers, booleans, and strings for
/// anything else.
pub(crate) fn json_type(type_name: &str) -> &'static str {
    match type_name {
        "f32" | "f64" => "number",
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => {
            "integer"
        }
        "bool" => "boolean",
        _ => "string",
    }
}

impl TypeInfo {
    /// JSON Schema for a struct's fields, with each field's editor hints: a range becomes
    /// `minimum` and `maximum`, a tooltip `description`, and read-only `readOnly`.
    pub fn json_schema(&self) -> serde_json::Value {
        let properties: serde_json::Map<String, serde_json::Value> = self
            .fields
            .iter()
            .map(|field| {
                let mut property = serde_json::json!({ "type": json_type(field.type_name) });
                for hint in field.hints() {
                    match hint {
                        EditorHint::Range { min, max } => {
                            if min.is_finite() {
                                property["minimum"] = min.into();
                            }
                            if max.is_finite() {
                                property["maximum"] = max.into();
                            }
                        }
                        EditorHint::Tooltip(text) => property["description"] = text.into(),
                        EditorHint::ReadOnly => property["readOnly"] = true.into(),
                        EditorHint::Step(_) | EditorHint::Unit(_) | EditorHint::Hidden => {}
                    }
                }
                (field.name.to_string(), property)
            })
            .collect();
        let required: Vec<&str> = self.fields.iter().map(|field| field.name).collect();
        serde_json::json!({
            "title": self.name,
            "type": "object",
            "properties": properties,
            "required": required,
        })
    }
}

pub(crate) fn find_attr(attrs: &'static [Attr], key: &str) -> Option<Option<&'static str>> {
    attrs
        .iter()
        .find(|attr| attr.key == key)
        .map(|attr| attr.value)
}

/// What [`Reflect::type_info`] returns for a type that does not describe itself.
pub static OPAQUE_INFO: TypeInfo = TypeInfo::leaf("opaque", TypeKind::Opaque);

/// The last `::` segment of a type path.
pub fn short_name(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path)
}

/// Why [`resolve_name`] found no single type.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NameError {
    #[error("no reflected type is named `{0}`")]
    Unknown(String),
    #[error("`{name}` names more than one reflected type: {}", candidates.join(", "))]
    Ambiguous {
        name: String,
        /// The paths that end in `name`, sorted.
        candidates: Vec<String>,
    },
}

/// The one name rule (ECS-22): an exact path first; otherwise the paths whose last segment is
/// `name`, where exactly one is the answer, more than one is [`NameError::Ambiguous`] with the
/// candidates sorted, and none is [`NameError::Unknown`].
pub fn resolve_name<'a>(
    name: &str,
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<&'a str, NameError> {
    let mut found: Option<&'a str> = None;
    let mut candidates: Vec<&'a str> = Vec::new();
    for path in paths {
        if path == name {
            return Ok(path);
        }
        if short_name(path) == name {
            if found.is_none() {
                found = Some(path);
            }
            candidates.push(path);
        }
    }
    match candidates.len() {
        0 => Err(NameError::Unknown(name.to_string())),
        1 => Ok(found.expect("one candidate")),
        _ => {
            let mut candidates: Vec<String> = candidates.iter().map(|c| c.to_string()).collect();
            candidates.sort();
            candidates.dedup();
            Err(NameError::Ambiguous {
                name: name.to_string(),
                candidates,
            })
        }
    }
}

/// Reflected types by path, in path order; the script API's functions (REFL-07) by path, in
/// path order; and the script API's types (REFL-16) by path, in path order.
#[derive(Clone, Debug, Default)]
pub struct TypeRegistry {
    types: BTreeMap<&'static str, &'static TypeInfo>,
    functions: BTreeMap<String, &'static FnInfo>,
    function_ids: BTreeMap<FnId, String>,
    script_types: BTreeMap<&'static str, &'static ScriptTypeInfo>,
    script_type_ids: BTreeMap<ScriptTypeId, &'static str>,
}

impl TypeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `T`. Registering a type twice keeps one entry.
    pub fn register<T: Reflect>(&mut self) {
        let info = T::type_info();
        self.types.insert(info.path, info);
    }

    /// Adds `T` and every type reachable from it: through the fields of structs and tuple
    /// structs, the fields of enum variants and the elements of lists and options, as far as
    /// they go (REFL-14). Only structs, tuple structs and enums are added besides `T` itself:
    /// they are what the versioned encoding needs registered. A field described by hand
    /// without [`FieldInfo::with_type_info`] is not followed, and a type that holds itself is
    /// added once.
    pub fn register_nested<T: Reflect>(&mut self) {
        let root = T::type_info();
        self.types.insert(root.path, root);
        self.add_reachable(root);
    }

    /// Adds the structs, tuple structs and enums reachable from `root` (not `root` itself)
    /// through fields, variant fields and elements.
    fn add_reachable(&mut self, root: &'static TypeInfo) {
        let mut seen = std::collections::BTreeSet::from([root.path]);
        let mut open = vec![root];
        while let Some(info) = open.pop() {
            let fields = info
                .fields
                .iter()
                .chain(info.variants.iter().flat_map(|variant| variant.fields));
            let reached = fields
                .filter_map(FieldInfo::field_type)
                .chain(info.element_type());
            for next in reached {
                if matches!(
                    next.kind,
                    TypeKind::Struct | TypeKind::TupleStruct | TypeKind::Enum
                ) {
                    self.types.insert(next.path, next);
                }
                // A container is followed, not added: `Vec` is the path of every `Vec<T>`,
                // so it is not deduplicated by path either. A chain of containers always ends
                // in an element that is not one.
                if next.element.is_some() || seen.insert(next.path) {
                    open.push(next);
                }
            }
        }
    }

    /// Adds a function of the script API (REFL-07), and the structs, tuple structs and enums
    /// its owner, parameters and return reach, as [`TypeRegistry::register_nested`] does, so
    /// every type a binding names is in the same registry. The same `FnInfo` twice keeps one
    /// entry. A different function at a path already registered is
    /// [`FnRegisterError::DuplicatePath`], and two paths with one id
    /// [`FnRegisterError::IdCollision`]; either leaves the registry as it was.
    pub fn register_fn(&mut self, info: &'static FnInfo) -> Result<FnId, FnRegisterError> {
        self.insert_fn(info.path(), info.id(), info)
    }

    /// Adds every method of `T`'s `#[script_api] impl` block, each as
    /// [`TypeRegistry::register_fn`]. Stops at the first refusal; the methods before it stay.
    pub fn register_methods<T: ScriptMethods>(&mut self) -> Result<(), FnRegisterError> {
        for info in T::SCRIPT_METHODS {
            self.register_fn(info)?;
        }
        Ok(())
    }

    /// `register_fn` with the path and id given, so a test can make two ids collide.
    fn insert_fn(
        &mut self,
        path: String,
        id: FnId,
        info: &'static FnInfo,
    ) -> Result<FnId, FnRegisterError> {
        if let Some(existing) = self.functions.get(&path) {
            if std::ptr::eq(*existing, info) || **existing == *info {
                return Ok(id);
            }
            return Err(FnRegisterError::DuplicatePath { path });
        }
        if let Some(first) = self.function_ids.get(&id) {
            return Err(FnRegisterError::IdCollision {
                id,
                first: first.clone(),
                second: path,
            });
        }
        let reached = info.owner_type().into_iter().chain(
            info.params
                .iter()
                .chain(info.ret.iter())
                .map(|p| p.param_type()),
        );
        for ty in reached {
            if matches!(
                ty.kind,
                TypeKind::Struct | TypeKind::TupleStruct | TypeKind::Enum
            ) {
                self.types.insert(ty.path, ty);
            }
            self.add_reachable(ty);
        }
        self.function_ids.insert(id, path.clone());
        self.functions.insert(path, info);
        Ok(id)
    }

    /// Every registered function, in path order.
    pub fn functions(&self) -> impl Iterator<Item = &'static FnInfo> + '_ {
        self.functions.values().copied()
    }

    /// The function registered under exactly this path.
    pub fn function(&self, path: &str) -> Option<&'static FnInfo> {
        self.functions.get(path).copied()
    }

    /// The function with this id.
    pub fn function_by_id(&self, id: FnId) -> Option<&'static FnInfo> {
        self.function_ids
            .get(&id)
            .and_then(|path| self.function(path))
    }

    /// The function a path or a unique last segment names ([`resolve_name`]).
    pub fn resolve_function(&self, name: &str) -> Result<&'static FnInfo, NameError> {
        let path = resolve_name(name, self.functions.keys().map(String::as_str))?;
        Ok(self.functions[path])
    }

    pub fn function_count(&self) -> usize {
        self.functions.len()
    }

    /// Adds a type of the script API (REFL-16), `T` marked `#[script_api]`, and `T` itself
    /// with everything it reaches, as [`TypeRegistry::register_nested`] does. The same type
    /// twice keeps one entry. A different [`ScriptTypeInfo`] at a path already registered is
    /// [`ScriptTypeError::DuplicatePath`], and two paths with one id
    /// [`ScriptTypeError::IdCollision`]; either leaves the registry as it was.
    pub fn register_script_type<T: ScriptType>(&mut self) -> Result<ScriptTypeId, ScriptTypeError> {
        self.register_script_info(T::SCRIPT_TYPE)
    }

    /// [`TypeRegistry::register_script_type`] from the info alone, for a tool that holds a
    /// list of them or a hand-built one.
    pub fn register_script_info(
        &mut self,
        info: &'static ScriptTypeInfo,
    ) -> Result<ScriptTypeId, ScriptTypeError> {
        self.insert_script_type(info.path(), info.id(), info)
    }

    /// `register_script_info` with the path and id given, so a test can make two ids collide.
    fn insert_script_type(
        &mut self,
        path: &'static str,
        id: ScriptTypeId,
        info: &'static ScriptTypeInfo,
    ) -> Result<ScriptTypeId, ScriptTypeError> {
        if let Some(existing) = self.script_types.get(path) {
            if std::ptr::eq(*existing, info) || **existing == *info {
                return Ok(id);
            }
            return Err(ScriptTypeError::DuplicatePath {
                path: path.to_string(),
            });
        }
        if let Some(first) = self.script_type_ids.get(&id) {
            return Err(ScriptTypeError::IdCollision {
                id,
                first: first.to_string(),
                second: path.to_string(),
            });
        }
        let root = info.reflected();
        self.types.insert(root.path, root);
        self.add_reachable(root);
        self.script_type_ids.insert(id, path);
        self.script_types.insert(path, info);
        Ok(id)
    }

    /// Every registered script type, in path order.
    pub fn script_types(&self) -> impl Iterator<Item = &'static ScriptTypeInfo> + '_ {
        self.script_types.values().copied()
    }

    /// The registered script types of one kind, in path order: the resources a script can
    /// read, the events it can handle.
    pub fn script_types_of(
        &self,
        kind: ScriptTypeKind,
    ) -> impl Iterator<Item = &'static ScriptTypeInfo> + '_ {
        self.script_types().filter(move |info| info.kind == kind)
    }

    /// The script type registered under exactly this path.
    pub fn script_type(&self, path: &str) -> Option<&'static ScriptTypeInfo> {
        self.script_types.get(path).copied()
    }

    /// The script type with this id.
    pub fn script_type_by_id(&self, id: ScriptTypeId) -> Option<&'static ScriptTypeInfo> {
        self.script_type_ids
            .get(&id)
            .and_then(|path| self.script_type(path))
    }

    /// The script type a path or a unique last segment names ([`resolve_name`]).
    pub fn resolve_script_type(&self, name: &str) -> Result<&'static ScriptTypeInfo, NameError> {
        let path = resolve_name(name, self.script_types.keys().copied())?;
        Ok(self.script_types[path])
    }

    pub fn script_type_count(&self) -> usize {
        self.script_types.len()
    }

    /// The type registered under exactly this path.
    pub fn get(&self, path: &str) -> Option<&'static TypeInfo> {
        self.types.get(path).copied()
    }

    /// The type a path or unique short name names ([`resolve_name`]).
    pub fn resolve(&self, name: &str) -> Result<&'static TypeInfo, NameError> {
        let path = resolve_name(name, self.types.keys().copied())?;
        Ok(self.types[path])
    }

    /// Every registered type, in path order.
    pub fn iter(&self) -> impl Iterator<Item = &'static TypeInfo> + '_ {
        self.types.values().copied()
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FromReflect, ReflectError, Value};

    struct Handmade;

    impl Reflect for Handmade {
        fn type_name(&self) -> &'static str {
            "Handmade"
        }
        fn to_value(&self) -> Value {
            Value::Unit
        }
    }

    impl FromReflect for Handmade {
        fn from_value(_: &Value) -> Result<Self, ReflectError> {
            Ok(Handmade)
        }
    }

    #[test]
    fn registry_lists_registered_types_in_path_order() {
        let mut registry = TypeRegistry::new();
        registry.register::<String>();
        registry.register::<bool>();
        registry.register::<f32>();
        registry.register::<Vec<i32>>();
        let names: Vec<&str> = registry.iter().map(|info| info.name).collect();
        assert_eq!(names, ["String", "Vec", "bool", "f32"]);
        assert_eq!(registry.get("f32").unwrap().kind, TypeKind::Primitive);
        assert!(registry.get("u128").is_none());
    }

    #[test]
    fn primitive_type_info() {
        for (info, name) in [
            (bool::type_info(), "bool"),
            (i32::type_info(), "i32"),
            (u32::type_info(), "u32"),
            (f64::type_info(), "f64"),
            (String::type_info(), "String"),
        ] {
            assert_eq!(info.name, name);
            assert_eq!(info.kind, TypeKind::Primitive);
            assert!(info.fields.is_empty() && info.variants.is_empty());
        }
        assert_eq!(Vec::<f32>::type_info().kind, TypeKind::List);
        assert_eq!(Option::<f32>::type_info().kind, TypeKind::Option);
        assert_eq!(Handmade::type_info().kind, TypeKind::Opaque);
    }

    mod a {
        #[derive(crate::Reflect)]
        #[reflect(path = "a::Health")]
        pub struct Health;
    }

    mod b {
        #[derive(crate::Reflect)]
        #[reflect(path = "b::Health")]
        pub struct Health;
    }

    #[test]
    fn type_registry_keys_by_path() {
        let mut registry = TypeRegistry::new();
        registry.register::<b::Health>();
        registry.register::<a::Health>();
        registry.register::<u32>();
        let paths: Vec<&str> = registry.iter().map(|info| info.path).collect();
        assert_eq!(paths, ["a::Health", "b::Health", "u32"]);
        assert_eq!(registry.get("b::Health").unwrap().path, "b::Health");
        assert!(registry.get("Health").is_none());
        assert_eq!(registry.resolve("u32").unwrap().path, "u32");
        assert_eq!(registry.resolve("a::Health").unwrap().path, "a::Health");
        assert_eq!(
            registry.resolve("Health"),
            Err(NameError::Ambiguous {
                name: "Health".into(),
                candidates: vec!["a::Health".into(), "b::Health".into()],
            })
        );
        assert_eq!(
            registry.resolve("Mana"),
            Err(NameError::Unknown("Mana".into()))
        );
    }

    #[test]
    fn resolve_name_prefers_an_exact_path() {
        // `Health` is one type's whole path and another's short name: the exact path wins.
        let paths = ["game::Health", "Health"];
        assert_eq!(resolve_name("Health", paths), Ok("Health"));
        assert_eq!(resolve_name("game::Health", paths), Ok("game::Health"));
        assert_eq!(resolve_name("Health", ["game::Health"]), Ok("game::Health"));
        assert_eq!(
            NameError::Ambiguous {
                name: "Health".into(),
                candidates: vec!["a::Health".into(), "b::Health".into()],
            }
            .to_string(),
            "`Health` names more than one reflected type: a::Health, b::Health"
        );
    }

    #[test]
    fn two_paths_with_one_id_are_refused_naming_both() {
        static FIRST: FnInfo = FnInfo::new("first", "fixture");
        static SECOND: FnInfo = FnInfo::new("second", "fixture");
        let mut registry = TypeRegistry::new();
        let id = FnId(7);
        assert_eq!(registry.insert_fn(FIRST.path(), id, &FIRST), Ok(id));
        assert_eq!(
            registry.insert_fn(SECOND.path(), id, &SECOND),
            Err(FnRegisterError::IdCollision {
                id,
                first: "fixture::first".into(),
                second: "fixture::second".into(),
            })
        );
        assert_eq!(registry.function_count(), 1);
        assert_eq!(registry.function_by_id(id).unwrap().name, "first");
        assert_eq!(
            FnRegisterError::IdCollision {
                id,
                first: "a::f".into(),
                second: "b::g".into(),
            }
            .to_string(),
            "functions `a::f` and `b::g` have the same id 0000000000000007"
        );
    }

    #[test]
    fn two_script_types_with_one_id_are_refused_naming_both() {
        static FIRST: ScriptTypeInfo = ScriptTypeInfo::new(<a::Health as Reflect>::type_info);
        static SECOND: ScriptTypeInfo = ScriptTypeInfo::new(<b::Health as Reflect>::type_info);
        let mut registry = TypeRegistry::new();
        let id = ScriptTypeId(7);
        assert_eq!(
            registry.insert_script_type(FIRST.path(), id, &FIRST),
            Ok(id)
        );
        let types = registry.len();
        assert_eq!(
            registry.insert_script_type(SECOND.path(), id, &SECOND),
            Err(ScriptTypeError::IdCollision {
                id,
                first: "a::Health".into(),
                second: "b::Health".into(),
            })
        );
        assert_eq!(registry.script_type_count(), 1);
        assert_eq!(registry.len(), types, "a refusal registers nothing");
        assert_eq!(registry.script_type_by_id(id).unwrap().path(), "a::Health");
        assert_eq!(
            ScriptTypeError::IdCollision {
                id,
                first: "a::A".into(),
                second: "b::B".into(),
            }
            .to_string(),
            "script types `a::A` and `b::B` have the same id 0000000000000007"
        );
    }

    #[test]
    fn duplicate_registration_is_idempotent() {
        let mut registry = TypeRegistry::new();
        registry.register::<i64>();
        registry.register::<i64>();
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.get("i64"), Some(i64::type_info()));
    }
}
