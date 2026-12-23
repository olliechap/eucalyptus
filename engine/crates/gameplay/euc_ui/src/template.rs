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
//! Templates are engine data; the screens a game ships are its own content.

use std::collections::BTreeMap;

use euc_ecs::{EcsError, Entity, World, WorldId};
use euc_reflect::{Path, PathSeg, TypeKind, Value};
use serde::{Deserialize, Serialize};

use crate::{
    Button, Color, Compass, Counter, FloatingNumbers, List, LocKey, Meter, Panel, ProgressBar,
    Prompt, PropValue, ReactiveCx, Reel, RingMeter, Signal, Slider, Subtitle, Text, TextSource,
    Toast, Toggle, UiError, UiNodeId, UiTree, Widget,
};

/// The `.mui` format version this build reads and writes.
pub const TEMPLATE_VERSION: u32 = 1;
/// The file extension of a UI template.
pub const TEMPLATE_EXTENSION: &str = "mui";
/// The most nodes one template may hold.
pub const MAX_TEMPLATE_NODES: usize = 4096;
/// The deepest a template's tree may go.
pub const MAX_TEMPLATE_DEPTH: usize = 32;

fn version() -> u32 {
    TEMPLATE_VERSION
}

/// A `.mui` document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiTemplate {
    #[serde(default = "version")]
    pub version: u32,
    pub root: TemplateNode,
}

/// One widget of a template.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TemplateNode {
    /// The widget type, as the [`WidgetFactory`] names it: `Panel`, `Text`, `Meter`.
    pub widget: String,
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
    /// A value the caller passes to [`UiTemplate::instantiate`] by name.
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
    /// A second path on the same entity or resource: the property gets `value / over` as a
    /// `Float`, for bars such as `Health.current` over `Health.max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<String>,
}

/// Where a bound value comes from. A path is `Type.field.field`; a field of digits indexes a
/// list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BindSource {
    /// A component on the entity the caller names at instantiate (`pawn`, `target`).
    Component { entity: String, path: String },
    /// A resource registered with `World::register_reflect_resource`.
    Resource { path: String },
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
        Ok(Self {
            type_name: type_name.to_string(),
            path,
        })
    }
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

    /// Checks the version, the size and depth limits, and every binding path's syntax.
    pub fn validate(&self) -> Result<(), UiError> {
        if self.version != TEMPLATE_VERSION {
            return Err(UiError::Template(format!(
                "version {} is not {TEMPLATE_VERSION}",
                self.version
            )));
        }
        let mut count = 0;
        validate_node(&self.root, 1, &mut count)
    }

    /// Types every binding against the reflected components and resources of `world`: the type
    /// must be registered, its first field must exist, and a field whose type is known must suit
    /// the binding's kind. Fields under a nested type are checked when they are read. A type
    /// name that is unknown, or a short name more than one reflected type has, is an error
    /// naming the candidates (ECS-22).
    ///
    /// A game's UI loader calls `UiTemplate::check(&world)` once the world has its
    /// registrations, in development builds and in tests.
    pub fn check(&self, world: &World) -> Result<(), UiError> {
        let mut result = Ok(());
        visit(&self.root, &mut |node| {
            for binding in &node.bind {
                if result.is_ok() {
                    result = check_binding(world, binding);
                }
            }
        });
        result
    }

    /// The names of the entities the template's bindings use, sorted.
    pub fn entities(&self) -> Vec<String> {
        let mut out = Vec::new();
        visit(&self.root, &mut |node| {
            for binding in &node.bind {
                if let BindSource::Component { entity, .. } = &binding.source
                    && !out.contains(entity)
                {
                    out.push(entity.clone());
                }
            }
        });
        out.sort();
        out
    }

    /// Builds the tree under `parent` and returns its root with the binding table. Every widget
    /// type must be known to `factory` and every entity and `Prop` the template names must be in
    /// `props`; on an error nothing is left in the tree.
    pub fn instantiate(
        &self,
        tree: &mut UiTree,
        parent: UiNodeId,
        factory: &WidgetFactory,
        props: &TemplateProps,
    ) -> Result<(UiNodeId, UiBindings), UiError> {
        self.validate()?;
        let mut bindings = UiBindings::default();
        for name in self.entities() {
            let entity = props
                .entities
                .get(&name)
                .ok_or_else(|| UiError::Template(format!("no entity named `{name}` was passed")))?;
            bindings.entities.insert(name, *entity);
        }
        let mut made = None;
        let result = build(
            tree,
            parent,
            &self.root,
            factory,
            props,
            &mut bindings,
            &mut made,
        );
        match result {
            Ok(root) => Ok((root, bindings)),
            Err(err) => {
                if let Some(root) = made {
                    tree.remove(root);
                }
                Err(err)
            }
        }
    }
}

fn visit<'a>(node: &'a TemplateNode, f: &mut impl FnMut(&'a TemplateNode)) {
    f(node);
    for child in &node.children {
        visit(child, f);
    }
}

fn validate_node(node: &TemplateNode, depth: usize, count: &mut usize) -> Result<(), UiError> {
    *count += 1;
    if *count > MAX_TEMPLATE_NODES {
        return Err(UiError::Template(format!(
            "more than {MAX_TEMPLATE_NODES} nodes"
        )));
    }
    if depth > MAX_TEMPLATE_DEPTH {
        return Err(UiError::Template(format!(
            "deeper than {MAX_TEMPLATE_DEPTH} levels"
        )));
    }
    if node.widget.is_empty() {
        return Err(UiError::Template("a node has no widget type".into()));
    }
    for binding in &node.bind {
        let path = match &binding.source {
            BindSource::Component { entity, path } => {
                if entity.is_empty() {
                    return Err(UiError::Template(format!(
                        "binding `{path}` names no entity"
                    )));
                }
                path
            }
            BindSource::Resource { path } => path,
        };
        let main = BoundPath::parse(path)?;
        if let Some(over) = &binding.over {
            let over = BoundPath::parse(over)?;
            if over.type_name != main.type_name {
                return Err(UiError::Template(format!(
                    "`over` path {} must read the same type as {path}",
                    over.type_name
                )));
            }
            if matches!(binding.kind, Some(kind) if kind != BindKind::Float) {
                return Err(UiError::Template(format!(
                    "binding `{path}` with `over` makes a number"
                )));
            }
        }
    }
    for child in &node.children {
        validate_node(child, depth + 1, count)?;
    }
    Ok(())
}

fn check_binding(world: &World, binding: &TemplateBinding) -> Result<(), UiError> {
    let (text, info) = match &binding.source {
        BindSource::Component { path, .. } => {
            let bound = BoundPath::parse(path)?;
            let info = world
                .reflected_info(&bound.type_name)
                .map_err(|err| name_error(path, &bound.type_name, "component", err))?;
            (path, info)
        }
        BindSource::Resource { path } => {
            let bound = BoundPath::parse(path)?;
            let info = world
                .reflected_resource_info(&bound.type_name)
                .map_err(|err| name_error(path, &bound.type_name, "resource", err))?;
            (path, info)
        }
    };
    let kind = if binding.over.is_some() {
        Some(BindKind::Float)
    } else {
        binding.kind
    };
    let mut paths = vec![text.as_str()];
    paths.extend(binding.over.as_deref());
    for text in paths {
        let bound = BoundPath::parse(text)?;
        let Some(PathSeg::Field(first)) = bound.path.segments().first() else {
            continue;
        };
        if !matches!(info.kind, TypeKind::Struct | TypeKind::TupleStruct) {
            continue;
        }
        let field = info.field(first).ok_or_else(|| {
            UiError::Template(format!("`{text}`: {} has no field {first}", info.name))
        })?;
        if bound.path.segments().len() > 1 {
            continue;
        }
        if let Some(kind) = kind
            && !type_suits(field.type_name, kind)
        {
            return Err(UiError::BindingType {
                path: text.to_string(),
                expected: kind.name(),
                found: field.type_name.to_string(),
            });
        }
    }
    Ok(())
}

/// A binding's type name the world does not resolve: unknown, or a short name more than one
/// reflected type has, naming their paths (ECS-22).
fn name_error(path: &str, type_name: &str, what: &str, err: EcsError) -> UiError {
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

fn build(
    tree: &mut UiTree,
    parent: UiNodeId,
    node: &TemplateNode,
    factory: &WidgetFactory,
    props: &TemplateProps,
    bindings: &mut UiBindings,
    made: &mut Option<UiNodeId>,
) -> Result<UiNodeId, UiError> {
    let widget = factory
        .make(&node.widget)
        .ok_or_else(|| UiError::Template(format!("no widget type is called {}", node.widget)))?;
    let id = tree.insert_boxed(parent, widget)?;
    made.get_or_insert(id);
    if let Some(name) = &node.id {
        tree.set_id(id, name);
    }
    for class in &node.classes {
        tree.add_class(id, class);
    }
    for (prop, value) in &node.props {
        tree.set_prop(id, prop, prop_value(value, props)?);
    }
    if let Some(a11y) = &node.a11y {
        if let Some(label) = &a11y.label {
            let PropValue::Text(text) = prop_value(label, props)? else {
                return Err(UiError::Template(
                    "an a11y label is text: a Key, Raw or a text Prop".into(),
                ));
            };
            tree.set_a11y_label(id, Some(text));
        }
        if a11y.hidden {
            tree.set_a11y_hidden(id, true);
        }
    }
    for binding in &node.bind {
        let (source, path) = match &binding.source {
            BindSource::Component { entity, path } => (RowSource::Entity(entity.clone()), path),
            BindSource::Resource { path } => (RowSource::Resource, path),
        };
        bindings.rows.push(BindingRow {
            source,
            path: BoundPath::parse(path)?,
            over: binding.over.as_deref().map(BoundPath::parse).transpose()?,
            resolved: None,
            kind: binding.kind,
            node: id,
            prop: binding.prop.clone(),
            signal: None,
        });
    }
    for child in &node.children {
        build(tree, id, child, factory, props, bindings, made)?;
    }
    Ok(id)
}

fn prop_value(value: &TemplateValue, props: &TemplateProps) -> Result<PropValue, UiError> {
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
        TemplateValue::Prop(name) => props
            .values
            .get(name)
            .cloned()
            .ok_or_else(|| UiError::Template(format!("no value named `{name}` was passed")))?,
    })
}

/// Makes widgets by type name for templates. [`WidgetFactory::standard`] knows the engine's
/// widgets; a game registers its own.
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

#[derive(Clone, Debug, PartialEq)]
enum RowSource {
    Entity(String),
    Resource,
}

/// One row of the binding table.
#[derive(Clone, Debug)]
struct BindingRow {
    source: RowSource,
    path: BoundPath,
    over: Option<BoundPath>,
    /// The type's path, resolved from `path.type_name` by the first extract, so later extracts
    /// look up by exact path (ECS-22). [`UiTemplate::check`] reports a name that does not
    /// resolve.
    resolved: Option<&'static str>,
    kind: Option<BindKind>,
    node: UiNodeId,
    prop: String,
    /// Made by the first extract that finds a value; it drives a tree binding on `node`.
    signal: Option<Signal<PropValue>>,
}

/// The binding table an instantiated template returns: a flat list of
/// `(entity or resource, type, field path, node, property)` rows.
#[derive(Clone, Debug, Default)]
pub struct UiBindings {
    entities: BTreeMap<String, Entity>,
    rows: Vec<BindingRow>,
    /// The world tick of the last extract; `None` before the first.
    since: Option<u64>,
    /// The world and its `reflected_epoch` the rows' cached paths were resolved in. Another
    /// world, or new reflected registrations, clear every cached path (ECS-22).
    resolved_in: Option<(WorldId, u64)>,
}

/// What one [`UiBindings::extract`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtractStats {
    /// Rows whose field was read.
    pub read: usize,
    /// Rows whose value changed, so their signal was written.
    pub written: usize,
    /// Rows skipped because their component did not change.
    pub skipped: usize,
    /// Rows whose type name did not resolve in this world: unknown, or a short name more than
    /// one reflected type has. They read nothing. [`UiTemplate::check`] names them; a caller
    /// seeing this above 0 runs it.
    pub unresolved: usize,
}

impl UiBindings {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Points the bindings that use `name` at another entity, such as a respawned pawn. They
    /// are read again on the next extract.
    pub fn set_entity(&mut self, name: &str, entity: Entity) {
        if let Some(slot) = self.entities.get_mut(name)
            && *slot != entity
        {
            *slot = entity;
            self.since = None;
        }
    }

    /// The signal behind a node's bound property, once an extract has given it a value. Code
    /// can read it in memos and effects.
    pub fn signal(&self, node: UiNodeId, prop: &str) -> Option<Signal<PropValue>> {
        self.rows
            .iter()
            .find(|row| row.node == node && row.prop == prop)
            .and_then(|row| row.signal)
    }

    /// Copies bound fields that changed since the last extract into their signals. A component
    /// field is read only when its component's change tick moved; a resource field is read every
    /// time. A field that is missing or cannot make the property's kind leaves the property as
    /// it was. Call [`UiTree::update`] after it.
    ///
    /// Each row resolves its type name once, by the world's rule (a path, or a unique short
    /// name), and reads by the path after that. When the world or its `reflected_epoch` changes,
    /// every row resolves again and is read. A row whose name does not resolve reads nothing
    /// and counts in [`ExtractStats::unresolved`]; [`UiTemplate::check`] reports why. A game's
    /// UI loader calls `UiTemplate::check(&world)` once the world has its registrations, in
    /// development builds and in tests.
    pub fn extract(
        &mut self,
        world: &World,
        tree: &mut UiTree,
        cx: &mut ReactiveCx,
    ) -> ExtractStats {
        let mut stats = ExtractStats::default();
        let key = (world.id(), world.reflected_epoch());
        if self.resolved_in != Some(key) {
            for row in &mut self.rows {
                row.resolved = None;
            }
            self.resolved_in = Some(key);
            self.since = None;
        }
        let since = self.since;
        for row in &mut self.rows {
            let resolved = match row.resolved {
                Some(path) => path,
                None => {
                    let found = match &row.source {
                        RowSource::Entity(_) => world.reflected_path(&row.path.type_name),
                        RowSource::Resource => world.reflected_resource_path(&row.path.type_name),
                    };
                    // An unknown or ambiguous name reads nothing, as a missing field does, and is
                    // counted.
                    let Ok(path) = found else {
                        stats.unresolved += 1;
                        continue;
                    };
                    row.resolved = Some(path);
                    path
                }
            };
            let whole = match &row.source {
                RowSource::Entity(name) => {
                    let Some(&entity) = self.entities.get(name) else {
                        continue;
                    };
                    if let Some(since) = since
                        && !world
                            .value_changed(entity, resolved, since)
                            .unwrap_or(false)
                    {
                        stats.skipped += 1;
                        continue;
                    }
                    world.get_value(entity, resolved)
                }
                RowSource::Resource => world.resource_value(resolved),
            };
            stats.read += 1;
            let Some(value) = whole
                .ok()
                .flatten()
                .and_then(|whole| row_value(row, &whole))
            else {
                continue;
            };
            match row.signal {
                Some(signal) => {
                    if signal.get_untracked(cx) != value {
                        signal.set(cx, value);
                        stats.written += 1;
                    }
                }
                None => {
                    let signal = cx.signal(value);
                    if tree
                        .bind(cx, row.node, row.prop.clone(), move |cx| signal.get(cx))
                        .is_ok()
                    {
                        row.signal = Some(signal);
                        stats.written += 1;
                    }
                }
            }
        }
        // Writes stamped at the current tick are still to come in this tick, so the next
        // extract looks from the tick before it.
        self.since = Some(world.change_tick().saturating_sub(1));
        stats
    }
}

fn row_value(row: &BindingRow, whole: &Value) -> Option<PropValue> {
    let value = row.path.path.get(whole)?;
    if let Some(over) = &row.over {
        let over = over.path.get(whole)?.as_f64()?;
        let ratio = if over == 0.0 {
            0.0
        } else {
            value.as_f64()? / over
        };
        return Some(PropValue::Float(ratio as f32));
    }
    to_prop(value, row.kind)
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
