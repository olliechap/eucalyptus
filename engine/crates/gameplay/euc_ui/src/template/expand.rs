//! Expansion (UI-44): a template with its parts written in and every name resolved, before
//! anything is built. A name stands for a scope and not for its text, so a part may call its
//! rows by a name its caller uses too.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_reflect::{Path, PathSeg};

use super::{
    is_name, relative, BindKind, BindSource, BoundPath, TemplateA11y, TemplateBinding,
    TemplateNode, TemplateValue, UiTemplate, WhenTest, MAX_TEMPLATE_DEPTH, MAX_TEMPLATE_NODES,
    MAX_TEMPLATE_PARTS,
};
use crate::UiError;

/// Where a value is read from: a whole component, resource or list element, then a path.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Source {
    pub base: Base,
    pub path: Path,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Base {
    Component {
        entity: String,
        type_name: String,
    },
    Resource {
        type_name: String,
    },
    /// The element of the row that the `each` with this scope is building.
    Item(usize),
    /// That element's place in its list.
    Index(usize),
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.base {
            Base::Component { type_name, .. } | Base::Resource { type_name } => {
                f.write_str(type_name)?;
            }
            Base::Item(_) => f.write_str("item")?,
            Base::Index(_) => f.write_str("index")?,
        }
        for segment in self.path.segments() {
            match segment {
                PathSeg::Field(name) => write!(f, ".{name}")?,
                PathSeg::Index(index) => write!(f, ".{index}")?,
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(super) struct PlanBind {
    pub prop: String,
    pub source: Source,
    /// Read from the same component, resource or element as `source`.
    pub over: Option<Path>,
    pub kind: Option<BindKind>,
}

#[derive(Clone, Debug)]
pub(super) struct PlanEach {
    pub source: Source,
    pub scope: usize,
    pub item: String,
    pub key: Option<Path>,
    pub max: usize,
}

#[derive(Clone, Debug)]
pub(super) struct PlanWhen {
    pub source: Source,
    pub test: WhenTest,
}

/// One widget to build, once or for each row.
#[derive(Clone, Debug)]
pub(super) struct PlanNode {
    pub widget: String,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub props: Vec<(String, TemplateValue)>,
    pub binds: Vec<PlanBind>,
    pub a11y: Option<TemplateA11y>,
    pub children: Vec<Arc<PlanNode>>,
    pub each: Option<PlanEach>,
    pub when: Option<PlanWhen>,
    /// Levels from here down.
    height: usize,
    /// Widgets built with this one: it and its children that are always there.
    pub size: usize,
}

impl PlanNode {
    /// Built by the bindings, not with its parent.
    pub fn is_dynamic(&self) -> bool {
        self.each.is_some() || self.when.is_some()
    }

    /// This node and all under it, parents first.
    pub fn nodes(&self) -> Vec<&PlanNode> {
        let mut out = vec![self];
        let mut next = 0;
        while let Some(node) = out.get(next).copied() {
            next += 1;
            out.extend(node.children.iter().map(|c| &**c));
        }
        out
    }

    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        self.binds
            .iter()
            .map(|b| &b.source)
            .chain(self.each.iter().map(|e| &e.source))
            .chain(self.when.iter().map(|w| &w.source))
    }
}

/// What a part was given for one of its props.
#[derive(Clone)]
enum Given {
    Value(TemplateValue),
    Bound {
        source: Source,
        over: Option<Path>,
        kind: Option<BindKind>,
    },
    /// Checking a part nobody uses here: it could be either.
    Any,
}

/// The names in use where a node is written.
#[derive(Clone, Default)]
struct Names {
    items: BTreeMap<String, usize>,
    /// Inside a part: its props. A template's own `Prop`s are the caller's, looked up when it
    /// is built.
    props: Option<Arc<BTreeMap<String, Given>>>,
}

/// What fills the slots of the part being written in.
type Fills = BTreeMap<String, Vec<Arc<PlanNode>>>;

struct Expander<'a> {
    template: &'a UiTemplate,
    count: usize,
    scopes: usize,
    /// The parts being written in, outermost first.
    open: Vec<&'a str>,
}

fn err<T>(text: impl Into<String>) -> Result<T, UiError> {
    Err(UiError::Template(text.into()))
}

/// Writes the parts into the template's tree and checks every part, used or not.
pub(super) fn expand(template: &UiTemplate) -> Result<Arc<PlanNode>, UiError> {
    if template.parts.len() > MAX_TEMPLATE_PARTS {
        return err(format!("more than {MAX_TEMPLATE_PARTS} parts"));
    }
    let new = || Expander {
        template,
        count: 0,
        scopes: 0,
        open: Vec::new(),
    };
    for (name, part) in &template.parts {
        let mut given = BTreeMap::new();
        for (prop, default) in &part.props {
            match default {
                Some(TemplateValue::Prop(_)) => {
                    return err(format!(
                        "part `{name}`: the default of `{prop}` is itself a Prop"
                    ));
                }
                Some(value) => given.insert(prop.clone(), Given::Value(value.clone())),
                None => given.insert(prop.clone(), Given::Any),
            };
        }
        let mut slots = Vec::new();
        slot_names(&part.root, &mut slots);
        slots.sort_unstable();
        if let Some(twice) = slots.windows(2).find(|w| w[0] == w[1]) {
            return err(format!("part `{name}` has the slot `{}` twice", twice[0]));
        }
        new().part(name, given, &mut Fills::new(), 1)?;
    }
    if is_dynamic(&template.root) {
        return err("the root cannot have `each` or `when`");
    }
    if template.root.fill.is_some() {
        return err("`fill` is for the children of a part's use");
    }
    new().node(&template.root, &Names::default(), &mut Fills::new(), 1)
}

fn is_dynamic(node: &TemplateNode) -> bool {
    node.each.is_some() || node.when.is_some()
}

fn slot_names<'a>(node: &'a TemplateNode, out: &mut Vec<&'a str>) {
    out.extend(node.slot.as_deref());
    for child in &node.children {
        slot_names(child, out);
    }
}

impl<'a> Expander<'a> {
    /// The root of part `name` with its props filled in.
    fn part(
        &mut self,
        name: &'a str,
        props: BTreeMap<String, Given>,
        fills: &mut Fills,
        depth: usize,
    ) -> Result<Arc<PlanNode>, UiError> {
        let Some(part) = self.template.parts.get(name) else {
            return err(format!("no part is called `{name}`"));
        };
        if self.open.contains(&name) {
            return err(format!("part `{name}` uses itself"));
        }
        if part.root.slot.is_some() || part.root.fill.is_some() || is_dynamic(&part.root) {
            return err(format!(
                "part `{name}`: the root is a widget or a part, without `each` or `when`"
            ));
        }
        let names = Names {
            items: BTreeMap::new(),
            props: Some(Arc::new(props)),
        };
        self.open.push(name);
        let root = self.node(&part.root, &names, fills, depth)?;
        self.open.pop();
        Ok(root)
    }

    /// A widget or a part's use. `fills` is what fills the slots of the part `node` is written
    /// in.
    fn node(
        &mut self,
        node: &'a TemplateNode,
        names: &Names,
        fills: &mut Fills,
        depth: usize,
    ) -> Result<Arc<PlanNode>, UiError> {
        if depth > MAX_TEMPLATE_DEPTH {
            return err(format!("deeper than {MAX_TEMPLATE_DEPTH} levels"));
        }
        // A row is named for its own condition, bindings and children, not for its list.
        let mut inner = names.clone();
        let each = match &node.each {
            None => None,
            Some(each) => {
                if !is_name(&each.item) || each.item.is_empty() {
                    return err(format!("`{}` does not name a list's item", each.item));
                }
                if names.items.contains_key(&each.item) {
                    return err(format!(
                        "a list inside a list needs a name of its own, not `{}` again",
                        each.item
                    ));
                }
                if each.max == 0 {
                    return err("an `each` with `max` 0 shows nothing");
                }
                let source = whole(&each.source, names)?;
                let scope = self.scopes;
                self.scopes += 1;
                inner.items.insert(each.item.clone(), scope);
                Some(PlanEach {
                    source,
                    scope,
                    item: each.item.clone(),
                    key: each.key.as_deref().map(relative).transpose()?,
                    max: each.max as usize,
                })
            }
        };
        let when = match &node.when {
            None => None,
            Some(when) => Some(PlanWhen {
                source: whole(&when.source, &inner)?,
                test: test(&when.test, &inner)?,
            }),
        };
        let names = &inner;

        let mut made = match (&node.part, node.widget.is_empty()) {
            (None, true) => return err("a node has no widget type"),
            (None, false) => self.widget(node, names, fills, depth)?,
            (Some(_), false) => return err("a node is a widget or a part, not both"),
            (Some(part), true) => self.part_use(part, node, names, fills, depth)?,
        };
        made.each = each;
        made.when = when;
        Ok(Arc::new(made))
    }

    fn widget(
        &mut self,
        node: &'a TemplateNode,
        names: &Names,
        fills: &mut Fills,
        depth: usize,
    ) -> Result<PlanNode, UiError> {
        self.count += 1;
        if self.count > MAX_TEMPLATE_NODES {
            return err(format!("more than {MAX_TEMPLATE_NODES} nodes"));
        }
        let mut props = Vec::new();
        let mut binds = Vec::new();
        for (prop, value) in &node.props {
            match value_of(value, names)? {
                Given::Value(value) => props.push((prop.clone(), value)),
                Given::Bound { source, over, kind } => binds.push(PlanBind {
                    prop: prop.clone(),
                    source,
                    over,
                    kind,
                }),
                Given::Any => {}
            }
        }
        for binding in &node.bind {
            if let Given::Bound { source, over, kind } = bound(binding, names)? {
                binds.push(PlanBind {
                    prop: binding.prop.clone(),
                    source,
                    over,
                    kind,
                });
            }
        }
        let children = self.children(&node.children, names, fills, depth)?;
        let height = 1 + children.iter().map(|c| c.height).max().unwrap_or(0);
        if height + depth > MAX_TEMPLATE_DEPTH + 1 {
            return err(format!("deeper than {MAX_TEMPLATE_DEPTH} levels"));
        }
        let always = children.iter().filter(|c| !c.is_dynamic());
        Ok(PlanNode {
            widget: node.widget.clone(),
            id: node.id.clone(),
            classes: node.classes.clone(),
            props,
            binds,
            a11y: a11y(node.a11y.as_ref(), names)?,
            size: 1 + always.map(|c| c.size).sum::<usize>(),
            children,
            each: None,
            when: None,
            height,
        })
    }

    /// The children of a node, with the slots among them filled.
    fn children(
        &mut self,
        nodes: &'a [TemplateNode],
        names: &Names,
        fills: &mut Fills,
        depth: usize,
    ) -> Result<Vec<Arc<PlanNode>>, UiError> {
        let mut out = Vec::new();
        for child in nodes {
            if child.fill.is_some() {
                return err("`fill` is for the children of a part's use");
            }
            let Some(slot) = &child.slot else {
                out.push(self.node(child, names, fills, depth + 1)?);
                continue;
            };
            if names.props.is_none() {
                return err(format!("the slot `{slot}` is not in a part"));
            }
            let only_slot = TemplateNode {
                slot: child.slot.clone(),
                children: child.children.clone(),
                ..TemplateNode::default()
            };
            if *child != only_slot {
                return err(format!("the slot `{slot}` has only `slot` and `children`"));
            }
            match fills.remove(slot) {
                Some(given) => out.extend(given),
                None => out.extend(self.children(&child.children, names, fills, depth)?),
            }
        }
        Ok(out)
    }

    /// A part written in where `node` uses it.
    fn part_use(
        &mut self,
        name: &'a str,
        node: &'a TemplateNode,
        names: &Names,
        outer: &mut Fills,
        depth: usize,
    ) -> Result<PlanNode, UiError> {
        let Some(part) = self.template.parts.get(name) else {
            return err(format!("no part is called `{name}`"));
        };
        let mut given = BTreeMap::new();
        for (prop, value) in &node.props {
            given.insert(prop.clone(), value_of(value, names)?);
        }
        for binding in &node.bind {
            if given
                .insert(binding.prop.clone(), bound(binding, names)?)
                .is_some()
            {
                return err(format!(
                    "part `{name}` is given `{}` more than once",
                    binding.prop
                ));
            }
        }
        if let Some(odd) = given.keys().find(|prop| !part.props.contains_key(*prop)) {
            return err(format!("part `{name}` has no prop `{odd}`"));
        }
        for (prop, default) in &part.props {
            if given.contains_key(prop) {
                continue;
            }
            let Some(value) = default else {
                return err(format!("part `{name}` needs `{prop}`"));
            };
            given.insert(prop.clone(), Given::Value(value.clone()));
        }

        // What fills the slots is written with the caller's names.
        let mut slots = Vec::new();
        slot_names(&part.root, &mut slots);
        let mut fills = Fills::new();
        for child in &node.children {
            let slot = child.fill.as_deref().unwrap_or(DEFAULT_SLOT);
            if !slots.contains(&slot) {
                return err(format!("part `{name}` has no slot `{slot}`"));
            }
            let made = if child.slot.is_some() {
                // A slot of the part this use is written in, passed on.
                let bare = TemplateNode {
                    fill: None,
                    ..child.clone()
                };
                self.passed_slot(&bare, child, names, outer, depth)?
            } else {
                vec![self.node(child, names, outer, depth + 1)?]
            };
            fills.entry(slot.to_string()).or_default().extend(made);
        }

        let root = self.part(name, given, &mut fills, depth + 1)?;
        if let Some(slot) = fills.keys().next() {
            return err(format!(
                "part `{name}`: the slot `{slot}` is inside another slot that is filled too"
            ));
        }
        let mut root = Arc::unwrap_or_clone(root);
        if node.id.is_some() {
            root.id.clone_from(&node.id);
        }
        root.classes.extend(node.classes.iter().cloned());
        if let Some(a11y) = a11y(node.a11y.as_ref(), names)? {
            root.a11y = Some(a11y);
        }
        Ok(root)
    }

    /// A slot written as the child of a part's use: what fills it goes on to that part.
    fn passed_slot(
        &mut self,
        bare: &TemplateNode,
        child: &'a TemplateNode,
        names: &Names,
        outer: &mut Fills,
        depth: usize,
    ) -> Result<Vec<Arc<PlanNode>>, UiError> {
        let slot = child.slot.as_deref().unwrap_or_default();
        if names.props.is_none() {
            return err(format!("the slot `{slot}` is not in a part"));
        }
        let only_slot = TemplateNode {
            slot: bare.slot.clone(),
            children: bare.children.clone(),
            ..TemplateNode::default()
        };
        if *bare != only_slot {
            return err(format!("the slot `{slot}` has only `slot` and `children`"));
        }
        match outer.remove(slot) {
            Some(given) => Ok(given),
            None => self.children(&child.children, names, outer, depth),
        }
    }
}

/// The slot a use's children go to without a `fill`.
const DEFAULT_SLOT: &str = "children";

/// A constant, or what the part was given for it.
fn value_of(value: &TemplateValue, names: &Names) -> Result<Given, UiError> {
    match (value, &names.props) {
        (TemplateValue::Prop(name), Some(props)) => match props.get(name) {
            Some(given) => Ok(given.clone()),
            None => err(format!("the part has no prop `{name}`")),
        },
        _ => Ok(Given::Value(value.clone())),
    }
}

/// A binding with its names resolved.
fn bound(binding: &TemplateBinding, names: &Names) -> Result<Given, UiError> {
    let over = |text: &str| match &binding.source {
        BindSource::Component { .. } | BindSource::Resource { .. } => {
            BoundPath::parse(text).map(|p| (Some(p.type_name), p.path))
        }
        _ => relative(text).map(|p| (None, p)),
    };
    let mut new_over = binding.over.as_deref().map(over).transpose()?;
    if binding.over.is_some() && matches!(binding.kind, Some(kind) if kind != BindKind::Float) {
        return err(format!(
            "the binding of `{}` with `over` makes a number",
            binding.prop
        ));
    }
    let (source, over, kind) = match source(&binding.source, names)? {
        Given::Any => return Ok(Given::Any),
        Given::Value(_) => {
            return err(format!(
                "`{}` is bound to a prop that was given a constant: write it in `props`",
                binding.prop
            ));
        }
        Given::Bound { source, over, kind } => (source, over, kind),
    };
    if let (
        Some((Some(over_type), _)),
        Base::Component { type_name, .. } | Base::Resource { type_name },
    ) = (&new_over, &source.base)
        && over_type != type_name
    {
        return err(format!(
            "`over` path {over_type} must read the same type as {source}"
        ));
    }
    if matches!(source.base, Base::Index(_)) && new_over.is_some() {
        return err("an `Index` has no `over`");
    }
    // The `over` of a prop is a path in the prop.
    if let (BindSource::Prop { name, .. }, Some((_, path))) = (&binding.source, &mut new_over)
        && let Given::Bound { source, .. } = prop_source(name, "", names)?
    {
        *path = join(&source.path, path);
    }
    let over = match (over, new_over) {
        (Some(_), Some(_)) => {
            return err(format!("`{}` has two `over` paths", binding.prop));
        }
        (Some(over), None) => Some(over),
        (None, new) => new.map(|(_, path)| path),
    };
    let kind = binding.kind.or(kind);
    if over.is_some() && matches!(kind, Some(kind) if kind != BindKind::Float) {
        return err(format!(
            "the binding of `{}` with `over` makes a number",
            binding.prop
        ));
    }
    Ok(Given::Bound { source, over, kind })
}

/// A source with nothing divided, for a list or a condition.
fn whole(from: &BindSource, names: &Names) -> Result<Source, UiError> {
    match source(from, names)? {
        Given::Bound {
            source, over: None, ..
        } => Ok(source),
        Given::Bound { .. } => err("a list or a condition cannot read a binding with `over`"),
        Given::Value(_) => err("a list or a condition reads a binding, not a constant"),
        Given::Any => Ok(Source {
            base: Base::Index(0),
            path: Path::root(),
        }),
    }
}

fn source(from: &BindSource, names: &Names) -> Result<Given, UiError> {
    let scope = |name: &str| match names.items.get(name) {
        Some(scope) => Ok(*scope),
        None => err(format!("no `each` around this names its item `{name}`")),
    };
    let source = match from {
        BindSource::Component { entity, path } => {
            if entity.is_empty() {
                return err(format!("binding `{path}` names no entity"));
            }
            let BoundPath { type_name, path } = BoundPath::parse(path)?;
            Source {
                base: Base::Component {
                    entity: entity.clone(),
                    type_name,
                },
                path,
            }
        }
        BindSource::Resource { path } => {
            let BoundPath { type_name, path } = BoundPath::parse(path)?;
            Source {
                base: Base::Resource { type_name },
                path,
            }
        }
        BindSource::Item { name, path } => Source {
            base: Base::Item(scope(name)?),
            path: relative(path)?,
        },
        BindSource::Index { name } => Source {
            base: Base::Index(scope(name)?),
            path: Path::root(),
        },
        BindSource::Prop { name, path } => return prop_source(name, path, names),
    };
    Ok(Given::Bound {
        source,
        over: None,
        kind: None,
    })
}

/// What a part's prop reads, and `path` inside it.
fn prop_source(name: &str, path: &str, names: &Names) -> Result<Given, UiError> {
    let path = relative(path)?;
    let Some(props) = &names.props else {
        return err(format!(
            "`Prop(name: \"{name}\")` is a source only in a part"
        ));
    };
    match props.get(name) {
        None => err(format!("the part has no prop `{name}`")),
        Some(Given::Bound { over: Some(_), .. }) if !path.is_root() => err(format!(
            "`{name}` was given a binding with `over`, which has no `{path}`"
        )),
        Some(Given::Bound { source, over, kind }) => Ok(Given::Bound {
            source: Source {
                base: source.base.clone(),
                path: join(&source.path, &path),
            },
            over: over.clone(),
            // A field of the value is not the kind the whole was bound as.
            kind: kind.filter(|_| path.is_root()),
        }),
        Some(given) => Ok(given.clone()),
    }
}

fn join(a: &Path, b: &Path) -> Path {
    Path(a.segments().iter().chain(b.segments()).cloned().collect())
}

fn a11y(from: Option<&TemplateA11y>, names: &Names) -> Result<Option<TemplateA11y>, UiError> {
    let Some(from) = from else {
        return Ok(None);
    };
    let label = match &from.label {
        None => None,
        Some(label) => match value_of(label, names)? {
            Given::Value(value) => Some(value),
            Given::Any => None,
            Given::Bound { .. } => return err("an a11y label is a constant, not a binding"),
        },
    };
    Ok(Some(TemplateA11y {
        label,
        hidden: from.hidden,
    }))
}

fn test(from: &WhenTest, names: &Names) -> Result<WhenTest, UiError> {
    let constant = |value: &TemplateValue| match value_of(value, names)? {
        Given::Value(
            value @ (TemplateValue::Raw(_)
            | TemplateValue::Bool(_)
            | TemplateValue::Int(_)
            | TemplateValue::Float(_)),
        ) => Ok(value),
        Given::Any => Ok(TemplateValue::Bool(false)),
        _ => err("a condition compares with a Raw, Bool, Int or Float constant"),
    };
    Ok(match from {
        WhenTest::Is(value) => WhenTest::Is(constant(value)?),
        WhenTest::Not(value) => WhenTest::Not(constant(value)?),
        other => other.clone(),
    })
}
