//! The live side of a template (UI-44): the binding rows, and the lists and conditions that
//! build and remove widgets as the values behind them change.

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use euc_ecs::{Entity, World, WorldId};
use euc_reflect::{Path, Value};

use super::expand::{Base, PlanNode, Source};
use super::{prop_value, to_prop, BindKind, TemplateValue, WhenTest, WidgetFactory};
use crate::keyed::{pair, pass_focus, remove_rows, Nth};
use crate::{PropValue, ReactiveCx, Signal, UiError, UiNodeId, UiTree};

/// The most widgets one instantiated template may have alive, however its lists nest.
pub const MAX_LIVE_NODES: usize = 16_384;

/// What tells a list's rows apart: the value at the `key` path of an `each`, or the place in
/// the list without one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum RowKey {
    Index(usize),
    /// A whole number, or a toggle as 0 or 1.
    Int(i64),
    /// Text, or an enum's variant name.
    Text(String),
}

/// The row of an `each` a widget is in, from [`UiBindings::row`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TemplateRow {
    /// The `item` name of the `each`.
    pub item: String,
    /// The element's place in the list it came from, from 0.
    pub index: usize,
    pub key: RowKey,
    /// The row's own widget. For the row of a list around this one, ask again with its
    /// [`UiTree::parent`].
    pub node: UiNodeId,
}

/// Reads one [`Source`], and only when it may have changed.
#[derive(Debug)]
struct Reader {
    source: Source,
    /// The type's path, resolved from its name by the first read, so later reads look up by
    /// exact path (ECS-22).
    resolved: Option<&'static str>,
    /// Never read, or to be read again whatever changed.
    fresh: bool,
    /// The component was there at the last read.
    present: bool,
}

enum Read<'a> {
    /// Nothing was written since the last read.
    Same,
    Unresolved,
    Value(Option<Held<'a>>),
}

/// A value a source is in, shared by everything that reads it.
enum Held<'a> {
    Element(&'a Value),
    Index(Value),
    Whole(Rc<Value>),
}

impl Deref for Held<'_> {
    type Target = Value;

    fn deref(&self) -> &Value {
        match self {
            Self::Element(value) => value,
            Self::Index(value) => value,
            Self::Whole(value) => value,
        }
    }
}

/// The components (with their entity) and resources one extract has copied out of the world,
/// by type path.
type Fetched = HashMap<(Option<Entity>, &'static str), Option<Rc<Value>>>;

/// The rows around the widget being read, innermost last.
type Items<'a> = Vec<Item<'a>>;

#[derive(Clone, Copy)]
struct Item<'a> {
    scope: usize,
    value: &'a Value,
    index: usize,
    /// The element, and its place, differ from the last extract.
    changed: bool,
    moved: bool,
}

/// What one extract reads from.
struct From<'a> {
    world: &'a World,
    entities: &'a BTreeMap<String, Entity>,
    since: Option<u64>,
}

impl Reader {
    fn new(source: Source) -> Self {
        Self {
            source,
            resolved: None,
            fresh: true,
            present: false,
        }
    }

    /// The whole component, resource or element. `watch` also reports a component that was
    /// taken away.
    fn read<'i>(
        &mut self,
        from: &From,
        fetched: &mut Fetched,
        items: &Items<'i>,
        watch: bool,
    ) -> Read<'i> {
        let (entity, resolved) = match &self.source.base {
            Base::Item(scope) | Base::Index(scope) => {
                let Some(item) = items.iter().rev().find(|i| i.scope == *scope) else {
                    return Read::Unresolved;
                };
                let index = matches!(self.source.base, Base::Index(_));
                let changed = if index { item.moved } else { item.changed };
                if !std::mem::take(&mut self.fresh) && !changed {
                    return Read::Same;
                }
                return Read::Value(Some(if index {
                    Held::Index(Value::I64(item.index as i64))
                } else {
                    Held::Element(item.value)
                }));
            }
            Base::Component { entity, type_name } => {
                let found = match self.resolved {
                    Some(path) => Ok(path),
                    None => from.world.reflected_path(type_name),
                };
                (Some(entity), found)
            }
            Base::Resource { type_name } => {
                let found = match self.resolved {
                    Some(path) => Ok(path),
                    None => from.world.reflected_resource_path(type_name),
                };
                (None, found)
            }
        };
        // An unknown or ambiguous name reads nothing, and is counted.
        let Ok(resolved) = resolved else {
            return Read::Unresolved;
        };
        self.resolved = Some(resolved);
        let Some(name) = entity else {
            self.fresh = false;
            let whole = fetched.entry((None, resolved)).or_insert_with(|| {
                let value = from.world.resource_value(resolved);
                value.ok().flatten().map(Rc::new)
            });
            return Read::Value(whole.clone().map(Held::Whole));
        };
        let Some(&entity) = from.entities.get(name) else {
            return Read::Same;
        };
        let written = |since| {
            from.world
                .value_changed(entity, resolved, since)
                .unwrap_or(false)
        };
        if let Some(since) = from.since
            && !self.fresh
            && !written(since)
        {
            // Every component there is was written after tick 0.
            if !(watch && self.present && !written(0)) {
                return Read::Same;
            }
        }
        self.fresh = false;
        let whole = fetched.entry((Some(entity), resolved)).or_insert_with(|| {
            let value = from.world.get_value(entity, resolved);
            value.ok().flatten().map(Rc::new)
        });
        self.present = whole.is_some();
        Read::Value(whole.clone().map(Held::Whole))
    }
}

/// One row of the binding table.
#[derive(Debug)]
struct BindingRow {
    reader: Reader,
    over: Option<Path>,
    kind: Option<BindKind>,
    node: UiNodeId,
    prop: String,
    /// Made by the first extract that finds a value; it drives a tree binding on `node`.
    signal: Option<Signal<PropValue>>,
}

/// Widgets built together: the template's own, or one row's.
#[derive(Debug, Default)]
struct Instance {
    rows: Vec<BindingRow>,
    groups: Vec<Group>,
    /// Widgets built, without those of its groups.
    nodes: usize,
}

/// A node with `each` or `when`, and the rows it has now. Without `each` it has one row.
#[derive(Debug)]
struct Group {
    plan: Arc<PlanNode>,
    parent: UiNodeId,
    /// The nearest child before it that is always there.
    after: Option<UiNodeId>,
    /// How many groups are between that child and this one.
    between: usize,
    list: Option<Reader>,
    rows: Vec<(Nth<RowKey>, Row)>,
}

#[derive(Debug)]
struct Row {
    index: usize,
    value: Value,
    changed: bool,
    moved: bool,
    when: Option<Reader>,
    holds: bool,
    made: Option<(UiNodeId, Instance)>,
}

impl Row {
    fn new(group: &PlanNode, index: usize, value: Value) -> Self {
        Self {
            index,
            value,
            changed: true,
            moved: true,
            when: group.when.as_ref().map(|w| Reader::new(w.source.clone())),
            holds: group.when.is_none(),
            made: None,
        }
    }
}

impl Group {
    /// Its rows' widgets in order, without any the game removed itself.
    fn shown<'a>(&'a self, tree: &'a UiTree) -> impl DoubleEndedIterator<Item = UiNodeId> + 'a {
        self.rows
            .iter()
            .filter_map(|(_, row)| row.made.as_ref().map(|(node, _)| *node))
            .filter(|node| tree.is_alive(*node))
    }
}

/// What building a widget needs besides its plan.
#[derive(Debug)]
struct Shared {
    factory: WidgetFactory,
    values: BTreeMap<String, PropValue>,
}

/// The live bindings an instantiated template returns: its table of `(entity, resource or list
/// element, field path, node, property)` rows, and its lists and conditions.
#[derive(Debug)]
pub struct UiBindings {
    entities: BTreeMap<String, Entity>,
    shared: Shared,
    root: Instance,
    /// The world tick of the last extract; `None` before the first.
    since: Option<u64>,
    /// The world and its `reflected_epoch` the rows' cached paths were resolved in. Another
    /// world, or new reflected registrations, clear every cached path (ECS-22).
    resolved_in: Option<(WorldId, u64)>,
    /// Signals of rows that went, for the next rows: a [`ReactiveCx`] never frees one.
    spare: Vec<Signal<PropValue>>,
}

/// What one [`UiBindings::extract`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExtractStats {
    /// Bindings, lists and conditions that were read.
    pub read: usize,
    /// Components and resources copied out of the world for them: each once, however many read
    /// it.
    pub fetched: usize,
    /// Bindings whose value changed, so their signal was written.
    pub written: usize,
    /// Bindings, lists and conditions skipped because their component or list element did not
    /// change.
    pub skipped: usize,
    /// Bindings, lists and conditions whose type name did not resolve in this world: unknown,
    /// or a short name more than one reflected type has. They read nothing.
    /// [`super::UiTemplate::check`] names them; a caller seeing this above 0 runs it.
    pub unresolved: usize,
    /// Rows built for lists and conditions.
    pub built: usize,
    /// Rows removed.
    pub removed: usize,
    /// Rows left out now, over an `each`'s `max` or [`MAX_LIVE_NODES`].
    pub cut: usize,
}

/// Builds `plan`'s widget and what is always under it.
fn build(
    tree: &mut UiTree,
    parent: UiNodeId,
    plan: &PlanNode,
    shared: &Shared,
    out: &mut Instance,
    made: &mut Option<UiNodeId>,
) -> Result<UiNodeId, UiError> {
    let widget = shared
        .factory
        .make(&plan.widget)
        .ok_or_else(|| UiError::Template(format!("no widget type is called {}", plan.widget)))?;
    let id = tree.insert_boxed(parent, widget)?;
    made.get_or_insert(id);
    out.nodes += 1;
    if let Some(name) = &plan.id {
        tree.set_id(id, name);
    }
    for class in &plan.classes {
        tree.add_class(id, class);
    }
    for (prop, value) in &plan.props {
        tree.set_prop(id, prop, prop_value(value, &shared.values)?);
    }
    if let Some(a11y) = &plan.a11y {
        if let Some(label) = &a11y.label {
            tree.set_a11y_label(id, Some(label_text(label, shared)?));
        }
        if a11y.hidden {
            tree.set_a11y_hidden(id, true);
        }
    }
    for bind in &plan.binds {
        out.rows.push(BindingRow {
            reader: Reader::new(bind.source.clone()),
            over: bind.over.clone(),
            kind: bind.kind,
            node: id,
            prop: bind.prop.clone(),
            signal: None,
        });
    }
    let mut after = None;
    let mut between = 0;
    for child in &plan.children {
        if child.is_dynamic() {
            out.groups.push(Group {
                plan: Arc::clone(child),
                parent: id,
                after,
                between,
                list: child.each.as_ref().map(|e| Reader::new(e.source.clone())),
                rows: match &child.each {
                    Some(_) => Vec::new(),
                    None => vec![((RowKey::Index(0), 0), Row::new(child, 0, Value::Unit))],
                },
            });
            between += 1;
        } else {
            after = Some(build(tree, id, child, shared, out, made)?);
            between = 0;
        }
    }
    Ok(id)
}

fn label_text(label: &TemplateValue, shared: &Shared) -> Result<crate::TextSource, UiError> {
    match prop_value(label, &shared.values)? {
        PropValue::Text(text) => Ok(text),
        _ => Err(UiError::Template(
            "an a11y label is text: a Key, Raw or a text Prop".into(),
        )),
    }
}

/// Everything that could fail when a row is built later fails now.
fn check_plan(plan: &PlanNode, shared: &Shared) -> Result<(), UiError> {
    plan.nodes()
        .into_iter()
        .try_for_each(|node| check_node(node, shared))
}

fn check_node(node: &PlanNode, shared: &Shared) -> Result<(), UiError> {
    let widget = shared
        .factory
        .make(&node.widget)
        .ok_or_else(|| UiError::Template(format!("no widget type is called {}", node.widget)))?;
    if !node.children.is_empty() && !widget.is_container() {
        return Err(UiError::NotAContainer(widget.type_name()));
    }
    for (_, value) in &node.props {
        prop_value(value, &shared.values)?;
    }
    if let Some(label) = node.a11y.as_ref().and_then(|a| a.label.as_ref()) {
        label_text(label, shared)?;
    }
    Ok(())
}

impl UiBindings {
    /// Builds the expanded template under `parent`; on an error nothing is left in the tree.
    pub(super) fn build(
        tree: &mut UiTree,
        parent: UiNodeId,
        plan: &PlanNode,
        factory: &WidgetFactory,
        values: &BTreeMap<String, PropValue>,
        entities: BTreeMap<String, Entity>,
    ) -> Result<(UiNodeId, Self), UiError> {
        let shared = Shared {
            factory: factory.clone(),
            values: values.clone(),
        };
        check_plan(plan, &shared)?;
        let mut root = Instance::default();
        let mut made = None;
        match build(tree, parent, plan, &shared, &mut root, &mut made) {
            Ok(node) => Ok((
                node,
                Self {
                    entities,
                    shared,
                    root,
                    since: None,
                    resolved_in: None,
                    spare: Vec::new(),
                },
            )),
            Err(err) => {
                if let Some(node) = made {
                    tree.remove(node);
                }
                Err(err)
            }
        }
    }

    /// How many bound properties there are now, in the rows of lists too.
    pub fn len(&self) -> usize {
        fn count(instance: &Instance) -> usize {
            instance.rows.len() + instance.children().map(count).sum::<usize>()
        }
        count(&self.root)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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
    /// can read it in memos and effects. In a list's row it is that row's only while the row
    /// is there: a later row uses it again.
    pub fn signal(&self, node: UiNodeId, prop: &str) -> Option<Signal<PropValue>> {
        fn find(instance: &Instance, node: UiNodeId, prop: &str) -> Option<Signal<PropValue>> {
            instance
                .rows
                .iter()
                .find(|row| row.node == node && row.prop == prop)
                .and_then(|row| row.signal)
                .or_else(|| instance.children().find_map(|i| find(i, node, prop)))
        }
        find(&self.root, node, prop)
    }

    /// The innermost row of an `each` that `node` is in, such as the node of a
    /// [`crate::UiCommand`]: which item of the bag was clicked.
    pub fn row(&self, tree: &UiTree, node: UiNodeId) -> Option<TemplateRow> {
        let path: Vec<UiNodeId> = std::iter::successors(Some(node), |n| tree.parent(*n)).collect();
        let mut at = &self.root;
        let mut found = None;
        loop {
            let next = at.groups.iter().find_map(|group| {
                group.rows.iter().find_map(|(key, row)| {
                    let (node, instance) = row.made.as_ref()?;
                    path.contains(node)
                        .then_some((group, key, row, *node, instance))
                })
            });
            let Some((group, key, row, node, instance)) = next else {
                return found;
            };
            if let Some(each) = &group.plan.each {
                found = Some(TemplateRow {
                    item: each.item.clone(),
                    index: row.index,
                    key: key.0.clone(),
                    node,
                });
            }
            at = instance;
        }
    }

    /// Copies bound fields that changed since the last extract into their signals, and builds,
    /// removes and orders the rows of lists and conditions. A component is read only when its
    /// change tick moved, a list element's bindings only when the element changed, and a
    /// resource every time. A bound field that is missing or cannot make the property's kind
    /// leaves the property as it was; a list that is missing is empty. Call [`UiTree::update`]
    /// after it.
    ///
    /// Each row resolves its type name once, by the world's rule (a path, or a unique short
    /// name), and reads by the path after that. When the world or its `reflected_epoch` changes,
    /// every row resolves again and is read. A row whose name does not resolve reads nothing
    /// and counts in [`ExtractStats::unresolved`]; [`super::UiTemplate::check`] reports why. A
    /// game's UI loader calls `UiTemplate::check(&world)` once the world has its registrations,
    /// in development builds and in tests.
    pub fn extract(
        &mut self,
        world: &World,
        tree: &mut UiTree,
        cx: &mut ReactiveCx,
    ) -> ExtractStats {
        let key = (world.id(), world.reflected_epoch());
        if self.resolved_in != Some(key) {
            self.root.forget_paths();
            self.resolved_in = Some(key);
            self.since = None;
        }
        let mut pass = Pass {
            from: From {
                world,
                entities: &self.entities,
                since: self.since,
            },
            shared: &self.shared,
            spare: &mut self.spare,
            live: self.root.live(),
            fetched: Fetched::new(),
            stats: ExtractStats::default(),
        };
        pass.instance(&mut self.root, &Items::new(), tree, cx);
        let mut stats = pass.stats;
        stats.fetched = pass.fetched.len();
        // Writes stamped at the current tick are still to come in this tick, so the next
        // extract looks from the tick before it.
        self.since = Some(world.change_tick().saturating_sub(1));
        stats
    }
}

impl Instance {
    fn children(&self) -> impl Iterator<Item = &Instance> {
        let rows = self.groups.iter().flat_map(|group| &group.rows);
        rows.filter_map(|(_, row)| row.made.as_ref().map(|(_, instance)| instance))
    }

    /// Widgets it has now, those of its groups too.
    fn live(&self) -> usize {
        self.nodes + self.children().map(Instance::live).sum::<usize>()
    }

    fn forget_paths(&mut self) {
        for row in &mut self.rows {
            row.reader.resolved = None;
        }
        for group in &mut self.groups {
            if let Some(list) = &mut group.list {
                list.resolved = None;
            }
            for (_, row) in &mut group.rows {
                if let Some(when) = &mut row.when {
                    when.resolved = None;
                }
                if let Some((_, instance)) = &mut row.made {
                    instance.forget_paths();
                }
            }
        }
    }

    /// Gives back its signals and counts its widgets.
    fn retire(self, spare: &mut Vec<Signal<PropValue>>) -> usize {
        spare.extend(self.rows.iter().filter_map(|row| row.signal));
        let rows = self.groups.into_iter().flat_map(|group| group.rows);
        self.nodes
            + rows
                .filter_map(|(_, row)| row.made)
                .map(|(_, instance)| instance.retire(spare))
                .sum::<usize>()
    }
}

/// One extract.
struct Pass<'a> {
    from: From<'a>,
    shared: &'a Shared,
    spare: &'a mut Vec<Signal<PropValue>>,
    live: usize,
    fetched: Fetched,
    stats: ExtractStats,
}

impl Pass<'_> {
    fn read<'i>(&mut self, reader: &mut Reader, items: &Items<'i>, watch: bool) -> Read<'i> {
        let read = reader.read(&self.from, &mut self.fetched, items, watch);
        match read {
            Read::Same => self.stats.skipped += 1,
            Read::Unresolved => self.stats.unresolved += 1,
            Read::Value(_) => self.stats.read += 1,
        }
        read
    }

    fn instance(
        &mut self,
        instance: &mut Instance,
        items: &Items,
        tree: &mut UiTree,
        cx: &mut ReactiveCx,
    ) {
        for row in &mut instance.rows {
            self.binding(row, items, tree, cx);
        }
        for i in 0..instance.groups.len() {
            let (before, rest) = instance.groups.split_at_mut(i);
            let group = &mut rest[0];
            let near = before[i - group.between..]
                .iter()
                .rev()
                .find_map(|g| g.shown(tree).next_back());
            let after = near.or(group.after).filter(|node| tree.is_alive(*node));
            self.group(group, after, items, tree, cx);
        }
    }

    fn binding(
        &mut self,
        row: &mut BindingRow,
        items: &Items,
        tree: &mut UiTree,
        cx: &mut ReactiveCx,
    ) {
        let Read::Value(Some(whole)) = self.read(&mut row.reader, items, false) else {
            return;
        };
        let Some(value) = row_value(row, &whole) else {
            return;
        };
        if let Some(signal) = row.signal {
            if signal.get_untracked(cx) != value {
                signal.set(cx, value);
                self.stats.written += 1;
            }
            return;
        }
        if !tree.is_alive(row.node) {
            return;
        }
        let signal = match self.spare.pop() {
            Some(signal) => {
                signal.set(cx, value);
                signal
            }
            None => cx.signal(value),
        };
        if tree
            .bind(cx, row.node, row.prop.clone(), move |cx| signal.get(cx))
            .is_ok()
        {
            row.signal = Some(signal);
            self.stats.written += 1;
        }
    }

    fn group(
        &mut self,
        group: &mut Group,
        after: Option<UiNodeId>,
        items: &Items,
        tree: &mut UiTree,
        cx: &mut ReactiveCx,
    ) {
        if !tree.is_alive(group.parent) {
            return;
        }
        let before: Vec<UiNodeId> = group.shown(tree).collect();
        let mut retired = self.follow_list(group, items);

        // Which rows show: those whose condition holds, up to the most the list may have.
        let plan = Arc::clone(&group.plan);
        let scope = plan.each.as_ref().map(|each| each.scope);
        let max = plan.each.as_ref().map_or(1, |each| each.max);
        let mut held = 0;
        for (_, row) in &mut group.rows {
            if let (Some(when), Some(reader)) = (&plan.when, &mut row.when) {
                let item = scope.map(|scope| Item {
                    scope,
                    value: &row.value,
                    index: row.index,
                    changed: row.changed,
                    moved: row.moved,
                });
                let items: Items = items.iter().copied().chain(item).collect();
                match self.read(reader, &items, true) {
                    Read::Same => {}
                    Read::Unresolved => row.holds = false,
                    Read::Value(whole) => {
                        let value = whole.as_ref().and_then(|w| when.source.path.get(w));
                        row.holds = holds(&when.test, value);
                    }
                }
            }
            held += usize::from(row.holds);
            let show = row.holds && held <= max;
            self.stats.cut += usize::from(row.holds && !show);
            if !show {
                retired.extend(row.made.take());
            }
        }
        let gone: Vec<UiNodeId> = retired.iter().map(|(node, _)| *node).collect();
        self.stats.removed += gone.len();
        for (_, instance) in retired {
            self.live -= instance.retire(self.spare);
        }
        let lost = remove_rows(tree, &before, &gone);

        let mut held = 0;
        for (_, row) in &mut group.rows {
            held += usize::from(row.holds);
            if !row.holds || held > max || row.made.is_some() {
                continue;
            }
            if self.live + plan.size > MAX_LIVE_NODES {
                self.stats.cut += 1;
                continue;
            }
            let mut instance = Instance::default();
            let mut made = None;
            match build(
                tree,
                group.parent,
                &plan,
                self.shared,
                &mut instance,
                &mut made,
            ) {
                Ok(node) => {
                    self.live += instance.nodes;
                    self.stats.built += 1;
                    row.made = Some((node, instance));
                }
                // `check_plan` built every kind of widget once, so this does not happen.
                Err(_) => {
                    if let Some(node) = made {
                        tree.remove(node);
                    }
                    self.stats.cut += 1;
                }
            }
        }
        let shown: Vec<UiNodeId> = group.shown(tree).collect();
        if shown != before {
            // Every node is a live child of the parent, so this does not fail.
            let _ = tree.reorder(group.parent, after, &shown);
        }

        let mut inner = items.clone();
        for (_, row) in &mut group.rows {
            if let Some((_, instance)) = &mut row.made {
                inner.extend(scope.map(|scope| Item {
                    scope,
                    value: &row.value,
                    index: row.index,
                    changed: row.changed,
                    moved: row.moved,
                }));
                self.instance(instance, &inner, tree, cx);
                inner.truncate(items.len());
            }
        }
        pass_focus(tree, &shown, lost);
    }

    /// Makes the group's rows those of its list. Returns what the rows that went had built.
    fn follow_list(&mut self, group: &mut Group, items: &Items) -> Vec<(UiNodeId, Instance)> {
        for (_, row) in &mut group.rows {
            // A row not built has its first read to come, whenever that is.
            row.changed = false;
            row.moved = false;
        }
        let (Some(each), Some(reader)) = (&group.plan.each, &mut group.list) else {
            return Vec::new();
        };
        let Read::Value(whole) = self.read(reader, items, true) else {
            return Vec::new();
        };
        let list = match whole.as_ref().and_then(|w| each.source.path.get(w)) {
            Some(Value::List(list)) => list.as_slice(),
            _ => &[],
        };
        let keys = list.iter().enumerate().map(|(i, value)| {
            each.key
                .as_ref()
                .and_then(|path| row_key(path.get(value)?))
                .unwrap_or(RowKey::Index(i))
        });
        let (rows, gone) = pair(std::mem::take(&mut group.rows), keys);
        group.rows = rows
            .into_iter()
            .zip(list)
            .enumerate()
            .map(|(i, ((key, had), value))| {
                let row = match had {
                    Some(mut row) => {
                        row.moved = row.index != i;
                        row.index = i;
                        row.changed = row.value != *value;
                        if row.changed {
                            row.value = value.clone();
                        }
                        row
                    }
                    None => Row::new(&group.plan, i, value.clone()),
                };
                (key, row)
            })
            .collect();
        gone.into_iter().filter_map(|row| row.made).collect()
    }
}

fn row_key(value: &Value) -> Option<RowKey> {
    Some(match value {
        Value::I32(v) => RowKey::Int(i64::from(*v)),
        Value::I64(v) => RowKey::Int(*v),
        Value::Bool(v) => RowKey::Int(i64::from(*v)),
        Value::Str(text) => RowKey::Text(text.clone()),
        Value::Enum { variant, .. } => RowKey::Text(variant.clone()),
        _ => return None,
    })
}

/// Whether a condition's test holds. No value counts as empty.
fn holds(test: &WhenTest, value: Option<&Value>) -> bool {
    // An `Option` is what it holds.
    let inner = match value {
        Some(Value::Enum { variant, payload }) if variant == "Some" => Some(&**payload),
        Some(Value::Enum { variant, payload }) if variant == "None" && **payload == Value::Unit => {
            None
        }
        value => value,
    };
    // A game's own enum may have a variant called `None`.
    let is = |want| equals(inner, want) || equals(value, want);
    let number = inner.and_then(Value::as_f64);
    match test {
        WhenTest::Yes => !is_empty(inner),
        WhenTest::No => is_empty(inner),
        WhenTest::Is(want) => is(want),
        WhenTest::Not(want) => !is(want),
        WhenTest::Above(limit) => number.is_some_and(|n| n > f64::from(*limit)),
        WhenTest::Below(limit) => number.is_some_and(|n| n < f64::from(*limit)),
    }
}

fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Unit) => true,
        Some(Value::Bool(v)) => !v,
        Some(Value::Str(text)) => text.is_empty(),
        Some(Value::List(list)) => list.is_empty(),
        Some(value) => value.as_f64() == Some(0.0),
    }
}

fn equals(value: Option<&Value>, want: &TemplateValue) -> bool {
    match (value, want) {
        (Some(Value::Str(text)), TemplateValue::Raw(want)) => text == want,
        (Some(Value::Enum { variant, .. }), TemplateValue::Raw(want)) => variant == want,
        (Some(Value::Bool(v)), TemplateValue::Bool(want)) => v == want,
        (Some(value), TemplateValue::Int(want)) => match value {
            Value::I32(v) => i64::from(*v) == *want,
            Value::I64(v) => v == want,
            _ => value.as_f64() == Some(*want as f64),
        },
        // As the field holds it: 0.1 in the file is the f32 0.1.
        (Some(value), TemplateValue::Float(want)) => {
            value.as_f64().is_some_and(|v| v as f32 == *want)
        }
        _ => false,
    }
}

fn row_value(row: &BindingRow, whole: &Value) -> Option<PropValue> {
    let value = row.reader.source.path.get(whole)?;
    if let Some(over) = &row.over {
        let over = over.get(whole)?.as_f64()?;
        let ratio = if over == 0.0 {
            0.0
        } else {
            value.as_f64()? / over
        };
        return Some(PropValue::Float(ratio as f32));
    }
    to_prop(value, row.kind)
}
