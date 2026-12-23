//! `.mui` templates and ECS bindings (UI-07).
//!
//! A [`UiTemplate`] is a widget tree as data: each node names a widget type, an optional `#id`,
//! classes, constant properties and bindings. [`UiTemplate::from_ron`] reads the `.mui` RON text
//! and checks its shape; [`UiTemplate::check`] types its bindings against the world's reflected
//! components and resources, so a wrong path or type is a load error and not a blank widget.
//! [`UiTemplate::instantiate`] builds the tree under a parent through a [`WidgetFactory`] and
//! returns the [`UiBindings`] table.
//!
//! [`UiBindings::extract`] is the extract step of the module spec: it walks the flat table of
//! `(entity, component, field path, node, property)` rows and, for a component, reads the field
//! only when the component was written since the last extract (its change tick), then writes it
//! into the row's signal. The signal drives a tree binding, so the next [`UiTree::update`]
//! repaints only the nodes whose values changed. Resources carry no change ticks: their rows are
//! read on every extract, and an equal value changes nothing.
//!
//! ```ron
//! UiTemplate(
//!     root: (
//!         widget: "Panel",
//!         classes: ["hud"],
//!         children: [
//!             (widget: "Text", id: Some("ammo"),
//!              bind: [(prop: "text", source: Component(entity: "pawn", path: "Weapon.ammo"))]),
//!             (widget: "Meter", props: {"threshold": Float(0.25)},
//!              bind: [(prop: "value", source: Component(entity: "pawn", path: "Health.current"),
//!                      over: Some("Health.max"))]),
//!         ],
//!     ),
//! )
//! ```
//!
//! A node may repeat for each element of a list ([`TemplateEach`]), be there only while a
//! condition holds ([`TemplateWhen`]), or use a part with props and slots ([`TemplatePart`])
//! (UI-44):
//!
//! ```ron
//! UiTemplate(
//!     parts: {
//!         "Slot": (
//!             props: {"item": None},   // no default: it must be given
//!             root: (widget: "Panel", classes: ["slot"], children: [
//!                 (widget: "Text", bind: [(prop: "text", source: Prop(name: "item", path: "name"))]),
//!                 (slot: Some("children")),
//!             ]),
//!         ),
//!     },
//!     root: (widget: "List", children: [
//!         (part: Some("Slot"),
//!          each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
//!          bind: [(prop: "item", source: Item(name: "it"))]),
//!         (widget: "Text", props: {"text": Key("bag.empty")},
//!          when: Some((source: Component(entity: "pawn", path: "Bag.items"), test: No))),
//!     ]),
//! )
//! ```
//!
//! Templates are engine data; the screens a game ships are its own content.

use std::collections::BTreeMap;

use euc_ecs::{EcsError, Entity, World};
use euc_reflect::{Path, PathSeg, TypeInfo, TypeKind, Value};
use serde::{Deserialize, Serialize};

use crate::{
    Button, Color, Compass, Counter, FloatingNumbers, List, LocKey, Meter, Panel, ProgressBar,
    Prompt, PropValue, Reel, RingMeter, Slider, Subtitle, Text, TextSource, Toast, Toggle, UiError,
    UiNodeId, UiTree, Widget,
};

mod expand;
mod rows;

use expand::{expand, Base, PlanNode, Source};
pub use rows::{ExtractStats, RowKey, TemplateRow, UiBindings, MAX_LIVE_NODES};

/// The `.mui` format version this build reads and writes.
pub const TEMPLATE_VERSION: u32 = 1;
/// The file extension of a UI template.
pub const TEMPLATE_EXTENSION: &str = "mui";
/// The most nodes one template may hold, with its parts written in.
pub const MAX_TEMPLATE_NODES: usize = 4096;
/// The deepest a template's tree may go. A part inside a part is a level too.
pub const MAX_TEMPLATE_DEPTH: usize = 32;
/// The most parts one template may have.
pub const MAX_TEMPLATE_PARTS: usize = 256;

fn version() -> u32 {
    TEMPLATE_VERSION
}

/// A `.mui` document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiTemplate {
    #[serde(default = "version")]
    pub version: u32,
    /// Pieces that nodes use by name, with `part`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parts: BTreeMap<String, TemplatePart>,
    pub root: TemplateNode,
}

impl Default for UiTemplate {
    fn default() -> Self {
        Self {
            version: TEMPLATE_VERSION,
            parts: BTreeMap::new(),
            root: TemplateNode::default(),
        }
    }
}

/// A reusable piece of a template. A node that uses it (`part: Some("Slot")`) gives its props
/// in `props` and `bind`, and fills its slots with its children. The use's `id` and `a11y` go
/// on the part's root, and its classes are added there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplatePart {
    /// Its props and their defaults; `None` must be given. In the part a prop is a constant
    /// (`Prop("tint")` in `props`) or a source (`Prop(name: "item", path: "count")` in `bind`,
    /// `each` and `when`). One given a binding may be used as either.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, Option<TemplateValue>>,
    pub root: TemplateNode,
}

/// Repeats a node for each element of a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateEach {
    /// The list. A missing one is empty.
    pub source: BindSource,
    /// What the node, and those under it, call the element: `Item(name: "it", path: "name")`.
    pub item: String,
    /// A path in the element to what tells it from the others: a whole number, text, a toggle
    /// or an enum. A row keeps its widgets, focus and state while its key is in the list.
    /// Without one a row belongs to its place in the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The most rows to show, after `when` has left some out.
    #[serde(default = "each_max", skip_serializing_if = "is_each_max")]
    pub max: u32,
}

fn each_max() -> u32 {
    1024
}

fn is_each_max(max: &u32) -> bool {
    *max == each_max()
}

/// Keeps a node in the tree only while a test holds. With `each` it is asked for each row and
/// may read the row's element.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateWhen {
    pub source: BindSource,
    #[serde(default)]
    pub test: WhenTest,
}

/// What a [`TemplateWhen`] asks of its value. Empty is a missing value, false, 0, no text, an
/// empty list or `None`; `Some(x)` is tested as `x`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum WhenTest {
    /// Not empty.
    #[default]
    Yes,
    /// Empty.
    No,
    /// Equal to a `Raw` (text or an enum's variant), `Bool`, `Int` or `Float`.
    Is(TemplateValue),
    /// Not equal to it; a missing value is not.
    Not(TemplateValue),
    Above(f32),
    Below(f32),
}

/// One node of a template: a widget, a part's use, or a slot in a part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TemplateNode {
    /// The widget type, as the [`WidgetFactory`] names it: `Panel`, `Text`, `Meter`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub widget: String,
    /// The part to use here, instead of `widget`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// In a part, instead of `widget`: where the children of the part's use go. `children`
    /// takes those that name no slot. Its own children show when nothing fills it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// On a child of a part's use: the slot it fills, when that is not `children`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<String>,
    /// Properties set once, at instantiate.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, TemplateValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bind: Vec<TemplateBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TemplateNode>,
    /// What a screen reader reads (UI-12): a name over the widget's label, or the node left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a11y: Option<TemplateA11y>,
    /// One of these for each element of a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<TemplateEach>,
    /// Only while this holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<TemplateWhen>,
}

/// A template node's accessibility annotations (UI-12): a `Key` name for an icon-only button or
/// an image that carries meaning, or `hidden` for decoration a screen reader should skip.
///
/// ```ron
/// (widget: "Button", id: Some("close"), a11y: Some((label: Some(Key("menu.close")))))
/// ```
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TemplateA11y {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<TemplateValue>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// A constant property value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TemplateValue {
    /// A string table key: UI copy.
    Key(String),
    /// Text shown as is; data, not copy.
    Raw(String),
    Bool(bool),
    Float(f32),
    Int(i64),
    /// `#rrggbb` or `#rrggbbaa`.
    Color(String),
    /// A value the caller passes to [`UiTemplate::instantiate`] by name; in a part, one of the
    /// part's own props.
    Prop(String),
}

/// A widget property bound to a reflected field.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TemplateBinding {
    pub prop: String,
    pub source: BindSource,
    /// What the property takes. Without it the field's own kind decides: numbers with a
    /// fraction are `Float`, whole numbers `Int`, text and enum variants `Text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<BindKind>,
    /// A second path on the same entity, resource, list element or prop: the property gets `value / over` as a
    /// `Float`, for bars such as `Health.current` over `Health.max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<String>,
}

/// Where a bound value comes from. A path is `Type.field.field`; a field of digits indexes a
/// list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum BindSource {
    /// A component on the entity the caller names at instantiate (`pawn`, `target`).
    Component { entity: String, path: String },
    /// A resource registered with `World::register_reflect_resource`.
    Resource { path: String },
    /// The element of the `each` around this node whose `item` is `name`, or a path in it.
    Item {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        path: String,
    },
    /// That element's place in its list, from 0.
    Index { name: String },
    /// In a part: what the prop `name` is bound to, or a path in it.
    Prop {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        path: String,
    },
}

/// The property value a binding produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BindKind {
    Float,
    Int,
    Bool,
    Text,
}

impl BindKind {
    fn name(self) -> &'static str {
        match self {
            BindKind::Float => "a number",
            BindKind::Int => "a whole number",
            BindKind::Bool => "a toggle",
            BindKind::Text => "text",
        }
    }
}

/// A bound path, split into the reflected type's name and the path inside its value.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundPath {
    /// A type path (`game::Health`) or a short name (`Health`), as written.
    pub type_name: String,
    pub path: Path,
}

impl BoundPath {
    /// Reads `Health.current`, `Inventory.slots.0.count` or, naming the type by its path,
    /// `game::Health.current` (ECS-22). A path segment may start `r#`, as `module_path!` writes
    /// a raw module.
    pub fn parse(text: &str) -> Result<Self, UiError> {
        let mut parts = text.split('.');
        let type_name = parts.next().unwrap_or_default();
        if !is_type_name(type_name) {
            return Err(UiError::Template(format!(
                "binding path `{text}` must start with a type name"
            )));
        }
        Ok(Self {
            type_name: type_name.to_string(),
            path: fields(text, parts)?,
        })
    }
}

fn fields<'a>(text: &str, parts: impl Iterator<Item = &'a str>) -> Result<Path, UiError> {
    let mut path = Path::root();
    for part in parts {
        if part.is_empty() {
            return Err(UiError::Template(format!(
                "binding path `{text}` has an empty field"
            )));
        }
        if part.bytes().all(|b| b.is_ascii_digit()) {
            let index = part.parse().map_err(|_| {
                UiError::Template(format!("index `{part}` in `{text}` is too large"))
            })?;
            path = path.index(index);
        } else if is_name(part) {
            path = path.field(part);
        } else {
            return Err(UiError::Template(format!(
                "binding path `{text}` has a field `{part}` that is not a name"
            )));
        }
    }
    Ok(path)
}

/// A path inside a list's element or a prop, `count` or `stats.0`; empty is the whole of it.
fn relative(text: &str) -> Result<Path, UiError> {
    if text.is_empty() {
        return Ok(Path::root());
    }
    fields(text, text.split('.'))
}

fn is_name(text: &str) -> bool {
    text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A short name, or `::`-separated non-empty segments that are names, each maybe `r#`.
fn is_type_name(text: &str) -> bool {
    !text.is_empty()
        && text.split("::").all(|segment| {
            let segment = segment.strip_prefix("r#").unwrap_or(segment);
            !segment.is_empty() && is_name(segment)
        })
}

impl UiTemplate {
    /// Reads a `.mui` document and checks its version and shape.
    pub fn from_ron(text: &str) -> Result<Self, UiError> {
        let template: UiTemplate =
            ron::from_str(text).map_err(|err| UiError::Template(err.to_string()))?;
        template.validate()?;
        Ok(template)
    }

    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).unwrap_or_default()
    }

    /// Checks the version, the size and depth limits, every binding path's syntax, and that
    /// every part, prop, slot and list item that is named is there, in parts nobody uses too.
    pub fn validate(&self) -> Result<(), UiError> {
        self.plan().map(|_| ())
    }

    fn plan(&self) -> Result<std::sync::Arc<PlanNode>, UiError> {
        if self.version != TEMPLATE_VERSION {
            return Err(UiError::Template(format!(
                "version {} is not {TEMPLATE_VERSION}",
                self.version
            )));
        }
        expand(self)
    }

    /// Types every binding, list and condition against the reflected components and resources
    /// of `world`: the type must be registered, its first field must exist, and a field whose
    /// type is known must suit the binding's kind, be a list for an `each`, and be a number for
    /// `Above` and `Below`. The fields of a list's elements are checked where the element's
    /// type is recorded; other nested fields are checked when they are read. A type name that
    /// is unknown, or a short name more than one reflected type has, is an error naming the
    /// candidates (ECS-22).
    ///
    /// A game's UI loader calls `UiTemplate::check(&world)` once the world has its
    /// registrations, in development builds and in tests.
    pub fn check(&self, world: &World) -> Result<(), UiError> {
        let mut checker = Checker {
            world,
            elements: BTreeMap::new(),
        };
        let plan = self.plan()?;
        plan.nodes().into_iter().try_for_each(|n| checker.node(n))
    }

    /// The names of the entities the template's bindings, lists and conditions use, sorted.
    pub fn entities(&self) -> Vec<String> {
        self.plan().map(|plan| entities(&plan)).unwrap_or_default()
    }

    /// Builds the tree under `parent` and returns its root with the binding table. Every widget
    /// type must be known to `factory` and every entity and `Prop` the template names must be in
    /// `props`; on an error nothing is left in the tree. The rows of lists and what is under a
    /// condition are built by [`UiBindings::extract`].
    pub fn instantiate(
        &self,
        tree: &mut UiTree,
        parent: UiNodeId,
        factory: &WidgetFactory,
        props: &TemplateProps,
    ) -> Result<(UiNodeId, UiBindings), UiError> {
        let plan = self.plan()?;
        let mut found = BTreeMap::new();
        for name in entities(&plan) {
            let entity = props
                .entities
                .get(&name)
                .ok_or_else(|| UiError::Template(format!("no entity named `{name}` was passed")))?;
            found.insert(name, *entity);
        }
        UiBindings::build(tree, parent, &plan, factory, &props.values, found)
    }
}

fn entities(plan: &PlanNode) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for source in plan.nodes().into_iter().flat_map(|n| n.sources()) {
        if let Base::Component { entity, .. } = &source.base {
            out.insert(entity.clone());
        }
    }
    out.into_iter().collect()
}

/// Types a template's sources against a world.
struct Checker<'a> {
    world: &'a World,
    /// The element type of each list met so far, where it is recorded.
    elements: BTreeMap<usize, &'a TypeInfo>,
}

impl<'a> Checker<'a> {
    fn node(&mut self, node: &PlanNode) -> Result<(), UiError> {
        if let Some(each) = &node.each
            && let Some(info) = self.source(&each.source, None)?
        {
            if !matches!(info.kind, TypeKind::List) {
                return Err(UiError::BindingType {
                    path: each.source.to_string(),
                    expected: "a list",
                    found: info.name.to_string(),
                });
            }
            if let Some(element) = info.element_type() {
                self.elements.insert(each.scope, element);
                if let Some(key) = &each.key {
                    type_at(element, key, &each.source)?;
                }
            }
        }
        if let Some(when) = &node.when {
            let number = matches!(when.test, WhenTest::Above(_) | WhenTest::Below(_));
            self.source(&when.source, number.then_some(BindKind::Float))?;
        }
        for bind in &node.binds {
            let kind = match bind.over {
                Some(_) => Some(BindKind::Float),
                None => bind.kind,
            };
            self.source(&bind.source, kind)?;
            if let Some(over) = &bind.over {
                let over = Source {
                    base: bind.source.base.clone(),
                    path: over.clone(),
                };
                self.source(&over, kind)?;
            }
        }
        Ok(())
    }

    /// The type a source reads, where it is recorded.
    fn source(
        &self,
        source: &Source,
        kind: Option<BindKind>,
    ) -> Result<Option<&'a TypeInfo>, UiError> {
        let info: &TypeInfo = match &source.base {
            Base::Component { type_name, .. } => self
                .world
                .reflected_info(type_name)
                .map_err(|err| name_error(source, type_name, "component", err))?,
            Base::Resource { type_name } => self
                .world
                .reflected_resource_info(type_name)
                .map_err(|err| name_error(source, type_name, "resource", err))?,
            Base::Item(scope) => {
                let Some(element) = self.elements.get(scope) else {
                    return Ok(None);
                };
                let found = type_at(element, &source.path, source)?;
                if let (Some(info), Some(kind)) = (found, kind) {
                    suits(source, info.name, kind)?;
                }
                return Ok(found);
            }
            Base::Index(_) => return Ok(None),
        };
        let Some(PathSeg::Field(first)) = source.path.segments().first() else {
            return Ok(None);
        };
        if !matches!(info.kind, TypeKind::Struct | TypeKind::TupleStruct) {
            return Ok(None);
        }
        let field = info.field(first).ok_or_else(|| {
            UiError::Template(format!("`{source}`: {} has no field {first}", info.name))
        })?;
        if source.path.segments().len() > 1 {
            // What is under it is checked when it is read.
            return Ok(type_at(info, &source.path, source).ok().flatten());
        }
        if let Some(kind) = kind {
            suits(source, field.type_name, kind)?;
        }
        Ok(field.field_type())
    }
}

/// The type at `path` in `info`, where every type on the way is recorded.
fn type_at<'a>(
    info: &'a TypeInfo,
    path: &Path,
    source: &Source,
) -> Result<Option<&'a TypeInfo>, UiError> {
    let mut at = info;
    for segment in path.segments() {
        let next = match (segment, &at.kind) {
            (PathSeg::Field(name), TypeKind::Struct | TypeKind::TupleStruct) => at
                .field(name)
                .ok_or_else(|| {
                    UiError::Template(format!("`{source}`: {} has no field {name}", at.name))
                })?
                .field_type(),
            (PathSeg::Index(_), TypeKind::List) => at.element_type(),
            _ => None,
        };
        let Some(next) = next else {
            return Ok(None);
        };
        at = next;
    }
    Ok(Some(at))
}

fn suits(source: &Source, type_name: &str, kind: BindKind) -> Result<(), UiError> {
    if type_suits(type_name, kind) {
        return Ok(());
    }
    Err(UiError::BindingType {
        path: source.to_string(),
        expected: kind.name(),
        found: type_name.to_string(),
    })
}

/// A binding's type name the world does not resolve: unknown, or a short name more than one
/// reflected type has, naming their paths (ECS-22).
fn name_error(path: &Source, type_name: &str, what: &str, err: EcsError) -> UiError {
    match err {
        EcsError::AmbiguousName { candidates, .. } => UiError::Template(format!(
            "`{path}`: {type_name} names more than one reflected {what}: {}; name one by its path",
            candidates.join(", ")
        )),
        _ => UiError::Template(format!(
            "`{path}`: no reflected {what} is called {type_name}"
        )),
    }
}

const NUMBERS: &[&str] = &[
    "f32", "f64", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "usize", "isize",
];

/// Whether a field declared as `type_name` can make `kind`. Types that are not primitives pass:
/// their values are checked when read.
fn type_suits(type_name: &str, kind: BindKind) -> bool {
    let primitive = NUMBERS.contains(&type_name) || matches!(type_name, "bool" | "String");
    if !primitive {
        return true;
    }
    match kind {
        BindKind::Text => true,
        BindKind::Float | BindKind::Int => NUMBERS.contains(&type_name),
        BindKind::Bool => type_name == "bool",
    }
}

/// Values a caller passes to [`UiTemplate::instantiate`]: the entities its bindings read and
/// the values its `Prop` properties take.
#[derive(Clone, Debug, Default)]
pub struct TemplateProps {
    pub entities: BTreeMap<String, Entity>,
    pub values: BTreeMap<String, PropValue>,
}

impl TemplateProps {
    pub fn entity(mut self, name: &str, entity: Entity) -> Self {
        self.entities.insert(name.to_string(), entity);
        self
    }

    pub fn value(mut self, name: &str, value: PropValue) -> Self {
        self.values.insert(name.to_string(), value);
        self
    }
}

/// A constant as a property's value; `values` is what the caller passed.
fn prop_value(
    value: &TemplateValue,
    values: &BTreeMap<String, PropValue>,
) -> Result<PropValue, UiError> {
    Ok(match value {
        TemplateValue::Key(id) => PropValue::Text(TextSource::Loc(LocKey::from_id(id), Vec::new())),
        TemplateValue::Raw(text) => PropValue::Text(TextSource::Raw(text.clone())),
        TemplateValue::Bool(v) => PropValue::Bool(*v),
        TemplateValue::Float(v) => PropValue::Float(*v),
        TemplateValue::Int(v) => PropValue::Int(*v),
        TemplateValue::Color(hex) => PropValue::Color(
            Color::parse_hex(hex)
                .ok_or_else(|| UiError::Template(format!("`{hex}` is not a colour")))?,
        ),
        TemplateValue::Prop(name) => values
            .get(name)
            .cloned()
            .ok_or_else(|| UiError::Template(format!("no value named `{name}` was passed")))?,
    })
}

/// Makes widgets by type name for templates. [`WidgetFactory::standard`] knows the engine's
/// widgets; a game registers its own.
#[derive(Clone, Debug)]
pub struct WidgetFactory {
    makers: BTreeMap<String, fn() -> Box<dyn Widget>>,
}

impl Default for WidgetFactory {
    fn default() -> Self {
        Self::standard()
    }
}

impl WidgetFactory {
    /// No widget types.
    pub fn empty() -> Self {
        Self {
            makers: BTreeMap::new(),
        }
    }

    /// The containers and the standard and HUD widgets, each made empty: a template sets what it
    /// shows through properties.
    pub fn standard() -> Self {
        let mut factory = Self::empty();
        factory.register("Panel", || Box::new(Panel));
        factory.register("List", || Box::new(List));
        factory.register("Text", || {
            Box::new(Text::new(TextSource::Raw(String::new())))
        });
        factory.register("Button", || {
            Box::new(Button::new(TextSource::Raw(String::new())))
        });
        factory.register("Toggle", || {
            Box::new(Toggle::new(TextSource::Raw(String::new()), false))
        });
        factory.register("Slider", || {
            Box::new(Slider::new(
                TextSource::Raw(String::new()),
                0.0,
                0.0,
                1.0,
                0.1,
            ))
        });
        factory.register("ProgressBar", || Box::new(ProgressBar::new(0.0)));
        factory.register("Meter", || Box::new(Meter::new(0.0, 0.0)));
        factory.register("RingMeter", || Box::new(RingMeter::new(0.0, 0.0)));
        factory.register("Prompt", || {
            Box::new(Prompt::new(
                TextSource::Raw(String::new()),
                TextSource::Raw(String::new()),
            ))
        });
        factory.register("Toast", || {
            Box::new(Toast::new(TextSource::Raw(String::new())))
        });
        factory.register("Subtitle", || {
            Box::new(Subtitle::new(
                TextSource::Raw(String::new()),
                TextSource::Raw(String::new()),
            ))
        });
        factory.register("Counter", || Box::new(Counter::default()));
        factory.register("Reel", || Box::new(Reel::default()));
        factory.register("FloatingNumbers", || Box::new(FloatingNumbers::default()));
        factory.register("Compass", || Box::new(Compass::new(90.0)));
        factory
    }

    pub fn register(&mut self, name: &str, make: fn() -> Box<dyn Widget>) {
        self.makers.insert(name.to_string(), make);
    }

    pub fn make(&self, name: &str) -> Option<Box<dyn Widget>> {
        self.makers.get(name).map(|make| make())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.makers.keys().map(String::as_str)
    }
}

/// A reflected value as a property value of `kind`, or of the value's own kind.
pub fn to_prop(value: &Value, kind: Option<BindKind>) -> Option<PropValue> {
    let text = |value: &Value| -> Option<String> {
        Some(match value {
            Value::Str(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::I32(v) => v.to_string(),
            Value::I64(v) => v.to_string(),
            Value::F32(v) => v.to_string(),
            Value::F64(v) => v.to_string(),
            Value::Enum { variant, .. } => variant.clone(),
            _ => return None,
        })
    };
    match kind {
        None => match value {
            Value::F32(_) | Value::F64(_) => Some(PropValue::Float(value.as_f64()? as f32)),
            Value::I32(_) | Value::I64(_) => match value {
                Value::I32(v) => Some(PropValue::Int(i64::from(*v))),
                Value::I64(v) => Some(PropValue::Int(*v)),
                _ => None,
            },
            Value::Bool(b) => Some(PropValue::Bool(*b)),
            _ => text(value).map(|t| PropValue::Text(TextSource::Raw(t))),
        },
        Some(BindKind::Float) => Some(PropValue::Float(value.as_f64()? as f32)),
        Some(BindKind::Int) => Some(PropValue::Int(value.as_f64()? as i64)),
        Some(BindKind::Bool) => match value {
            Value::Bool(b) => Some(PropValue::Bool(*b)),
            other => Some(PropValue::Bool(other.as_f64()? != 0.0)),
        },
        Some(BindKind::Text) => text(value).map(|t| PropValue::Text(TextSource::Raw(t))),
    }
}
