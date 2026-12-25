//! The retained widget tree: styles, flex and grid layout (taffy, wrapped here), signal
//! bindings, focus and spatial navigation, screens and the draw list.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use euc_kernel::JobSystem;
use taffy::prelude::{
    AvailableSpace, Dimension, LengthPercentage, LengthPercentageAuto, NodeId, TaffyTree,
};
use taffy::style_helpers::{fr, length, line, span, TaffyAuto};

use crate::anim::{self, Anim, Playing};
use crate::draw::{DrawCmd, DrawList, ImageStore, Placement};
use crate::geom::{Dir, Rect, Size};
use crate::loc::Strings;
use crate::reactive::ReactiveCx;
use crate::style::{
    Align, Display, FlexDirection, Justify, Length, Selector, States, Style, StyleSheet,
    StyleTarget, Track, DEFAULT_THEME,
};
use crate::text::TextSystem;
use crate::widget::TextSource;
use crate::widget::{
    A11yRole, EditKey, EventResult, MeasureCx, Motion, PaintCx, PropValue, Screen, TextEdit,
    UiEvent, Widget,
};
use crate::UiError;
use euc_platform::a11y::A11yRequest;

// The accessibility tree of a `UiTree` and the requests that come back from it (UI-12).
mod a11y;
mod loc_audit;

pub use loc_audit::{LocAudit, LocAuditIssue, LocAuditKind};

/// A node in a [`UiTree`]. Stale ids (of removed nodes) are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiNodeId {
    pub index: u32,
    pub generation: u32,
}

/// Screen layers, drawn bottom to top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScreenLayer {
    /// Nameplates and world prompts, under the HUD. A renderer that runs the UI after the 3D
    /// scene draws this layer before post's output is overlaid with the rest, hiding what
    /// [`crate::DrawCmd::Occlude`] says is behind the scene. Never takes input or focus.
    World,
    /// Always drawn, never takes focus. Its enabled widgets take the pointer while no menu
    /// or modal is open (UI-21).
    Hud,
    /// Pages of a menu. Only the top one is drawn and focused.
    Menu,
    /// Dialogs over a menu. All are drawn; the top one traps focus.
    Modal,
}

impl ScreenLayer {
    /// Every layer, bottom to top.
    pub const ALL: [ScreenLayer; 4] = [
        ScreenLayer::World,
        ScreenLayer::Hud,
        ScreenLayer::Menu,
        ScreenLayer::Modal,
    ];

    /// Menus and modals take input and focus; the world and HUD layers never do. HUD widgets
    /// still take the pointer while no menu or modal is open (UI-21): hover, press and click,
    /// never focus or navigation.
    pub fn takes_focus(self) -> bool {
        matches!(self, ScreenLayer::Menu | ScreenLayer::Modal)
    }
}

/// A pushed screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScreenId(pub u32);

/// How a tree is set up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiRootDesc {
    pub width: f32,
    pub height: f32,
    /// UI scale: the `ui.scale` setting times the display's scale factor.
    pub scale: f32,
}

impl Default for UiRootDesc {
    fn default() -> Self {
        Self {
            width: 1280.0,
            height: 720.0,
            scale: 1.0,
        }
    }
}

/// One frame of UI input, already mapped from actions (see `euc_ui::UiInputBridge`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFrameInput {
    /// A navigation step this frame (already repeat-limited).
    pub navigate: Option<Dir>,
    pub accept: bool,
    pub back: bool,
    /// Pointer position in pixels, when there is a pointer.
    pub pointer: Option<(f32, f32)>,
    /// True while the primary pointer button is held.
    pub pointer_down: bool,
    /// Text editing for the focused text field (see `euc_ui::TextInput`). While a text field
    /// has focus, a frame with text edits ignores left, right and accept: they came from the
    /// same keys. Up and down, and every direction on a controller, still leave the field.
    pub text: Vec<TextEdit>,
    /// Requests from a screen reader (UI-12), applied first, in arrival order. Each makes the
    /// command the same key or click would.
    pub a11y: Vec<A11yRequest>,
}

/// What the UI asks of the game this frame. More are added over time, so match the ones you
/// use and leave the rest to a `_` arm.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum UiAction {
    /// A button was activated.
    Activated,
    /// A control's value changed.
    Changed(PropValue),
    /// Back closed this screen.
    Closed,
    /// The node's keyframe animation of this name ran to its end (UI-42).
    AnimationEnded(String),
    /// A widget that moves by itself got where it was going (UI-43): a counter reached its
    /// value, a reel stopped.
    Finished,
}

/// A UI to game command, handled by game code.
#[derive(Clone, Debug, PartialEq)]
pub struct UiCommand {
    pub screen: Option<ScreenId>,
    pub node: UiNodeId,
    /// The node's `#id`, when it has one.
    pub id: Option<String>,
    pub action: UiAction,
}

/// The result of [`UiTree::update`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFrameOutput {
    pub commands: Vec<UiCommand>,
    /// True when the draw list changed.
    pub repainted: bool,
}

/// Work counters, for tests and the debugger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiStats {
    pub bindings_run: u64,
    pub layouts: u64,
    pub nodes_styled: u64,
    pub nodes_painted: u64,
}

type BindFn = Box<dyn Fn(&ReactiveCx) -> PropValue>;

struct BindingSlot {
    node: UiNodeId,
    prop: Cow<'static, str>,
    f: BindFn,
    deps: Vec<u32>,
    alive: bool,
}

struct Node {
    generation: u32,
    alive: bool,
    parent: Option<u32>,
    children: Vec<u32>,
    widget: Box<dyn Widget>,
    id: Option<String>,
    classes: Vec<String>,
    inline: Vec<(String, String)>,
    taffy: NodeId,
    /// The style the sheet gives, which layout uses.
    style: Style,
    /// What is painted: `style` with running transitions' current values.
    shown: Style,
    anims: Vec<Anim>,
    /// The keyframe animations of its style's `animation`, ended ones too (UI-42).
    playing: Vec<Playing>,
    /// The widget is new or changed, so the next update asks whether it moves (UI-43).
    due: bool,
    /// Its last [`Widget::advance`] said it is moving.
    moving: bool,
    /// Styled at least once, so a change can transition.
    styled: bool,
    taffy_style: taffy::Style,
    /// Layout position relative to the parent's border box.
    local: Rect,
    /// Absolute border box after scrolling.
    rect: Rect,
    disabled: bool,
    nav: [Option<UiNodeId>; 4],
    scroll: f32,
    screen: Option<ScreenId>,
    style_dirty: bool,
    paint_dirty: bool,
    paint: Vec<DrawCmd>,
    /// Its last paint drew text from bitmaps while fields it needs were made on jobs; it
    /// paints again when fields land (UI-18).
    awaits_fields: bool,
    /// The screen-reader name, over the widget's label (UI-12).
    a11y_label: Option<TextSource>,
    /// Left out of the accessibility tree, with everything under it (UI-12).
    a11y_hidden: bool,
}

struct ScreenEntry {
    id: ScreenId,
    layer: ScreenLayer,
    node: u32,
    /// Where focus was when another screen covered this one.
    focus: Option<UiNodeId>,
}

/// A retained UI: one per screen-space root (or world panel, or split-screen viewport).
pub struct UiTree {
    nodes: Vec<Node>,
    free: Vec<u32>,
    layout: TaffyTree<u32>,
    sheet: StyleSheet,
    text: TextSystem,
    strings: Strings,
    images: ImageStore,
    desc: UiRootDesc,
    focus: Option<u32>,
    hover: Option<u32>,
    pressed: Option<u32>,
    pointer_was_down: bool,
    screens: Vec<ScreenEntry>,
    next_screen: u32,
    bindings: Vec<BindingSlot>,
    by_signal: HashMap<u32, Vec<usize>>,
    /// Slots of `bindings` whose node is gone, to use again.
    free_bindings: Vec<usize>,
    layout_dirty: bool,
    order_dirty: bool,
    /// The set of drawn nodes changed (insert, remove, screens); the list is rebuilt.
    emit_dirty: bool,
    strings_revision: u64,
    draw: DrawList,
    /// The atlas epoch the cached paint refers to; a newer one means a page was evicted.
    drawn_epoch: u64,
    /// The draw list of each screen layer, bottom to top, and a revision that bumps when it
    /// changes, so a renderer rebuilds only the layers that changed.
    layers: [(DrawList, u64); ScreenLayer::ALL.len()],
    /// `ui.reduced_motion`: style changes take effect at once.
    reduced_motion: bool,
    /// [`UiTree::advance`] was called since the last update.
    advanced: bool,
    /// What ended in `advance`, for the next update to report.
    ended: Vec<(UiNodeId, UiAction)>,
    stats: UiStats,
    /// `ui.debug.layout`: outline every visible widget's box.
    debug_layout: bool,
    /// What copy and cut put here and paste reads. The app can sync it with the OS.
    clipboard: String,
    /// Rises whenever the accessibility tree may have changed (UI-12).
    a11y_revision: u64,
    /// The focus when the last update ended, to see focus moves between updates.
    a11y_focus_seen: Option<u32>,
}

/// Outline colour of the layout debug view.
const DEBUG_OUTLINE: crate::geom::Color = crate::geom::Color::rgba(1.0, 0.0, 1.0, 0.8);

fn idx(dir: Dir) -> usize {
    match dir {
        Dir::Up => 0,
        Dir::Down => 1,
        Dir::Left => 2,
        Dir::Right => 3,
    }
}

impl UiTree {
    /// A tree with the default theme and no fonts. Without fonts text measures at half its
    /// size per character and draws nothing.
    pub fn new(desc: UiRootDesc) -> Self {
        let sheet = StyleSheet::parse(DEFAULT_THEME).unwrap_or_default();
        let mut tree = Self {
            nodes: Vec::new(),
            free: Vec::new(),
            layout: TaffyTree::new(),
            sheet,
            text: TextSystem::new(),
            strings: Strings::new(),
            images: ImageStore::new(),
            desc,
            focus: None,
            hover: None,
            pressed: None,
            pointer_was_down: false,
            screens: Vec::new(),
            next_screen: 0,
            bindings: Vec::new(),
            by_signal: HashMap::new(),
            free_bindings: Vec::new(),
            layout_dirty: true,
            order_dirty: false,
            emit_dirty: true,
            strings_revision: 0,
            draw: DrawList::new(),
            drawn_epoch: 0,
            layers: Default::default(),
            reduced_motion: false,
            advanced: false,
            ended: Vec::new(),
            debug_layout: false,
            stats: UiStats::default(),
            clipboard: String::new(),
            a11y_revision: 0,
            a11y_focus_seen: None,
        };
        let root = tree.alloc(None, Box::new(crate::widget::Panel));
        tree.nodes[root as usize].inline = vec![
            ("width".into(), "100%".into()),
            ("height".into(), "100%".into()),
        ];
        tree
    }

    pub fn root(&self) -> UiNodeId {
        self.id_of(0)
    }

    pub fn desc(&self) -> UiRootDesc {
        self.desc
    }

    /// Resizes the viewport or changes the scale. Everything is laid out again.
    pub fn set_viewport(&mut self, width: f32, height: f32, scale: f32) {
        let old_scale = self.desc.scale;
        self.desc = UiRootDesc {
            width: width.max(0.0),
            height: height.max(0.0),
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
        };
        self.restyle_all();
        // Text is measured in pixels, which a style in units does not show. A game may call this
        // every frame, so only a new scale measures again.
        if self.desc.scale != old_scale {
            self.remeasure_all();
        }
    }

    pub fn text_system(&mut self) -> &mut TextSystem {
        &mut self.text
    }

    pub fn text(&self) -> &TextSystem {
        &self.text
    }

    pub fn strings(&self) -> &Strings {
        &self.strings
    }

    /// The string tables. Changing locale lays the tree out again on the next update.
    pub fn strings_mut(&mut self) -> &mut Strings {
        &mut self.strings
    }

    pub fn images(&self) -> &ImageStore {
        &self.images
    }

    pub fn images_mut(&mut self) -> &mut ImageStore {
        &mut self.images
    }

    /// Adds a style sheet after the default theme; its rules win ties.
    pub fn add_style_sheet(&mut self, src: &str) -> Result<(), UiError> {
        let sheet = StyleSheet::parse(src).map_err(|errs| {
            UiError::Style(
                errs.iter()
                    .map(|e| format!("line {}: {}", e.line, e.message))
                    .collect::<Vec<_>>()
                    .join("; "),
            )
        })?;
        self.sheet.extend(sheet);
        self.restyle_all();
        Ok(())
    }

    pub fn stats(&self) -> UiStats {
        self.stats
    }

    /// The draw list from the last update: every layer's, bottom to top.
    pub fn draw_list(&self) -> &DrawList {
        &self.draw
    }

    /// One layer's draw list from the last update, and its revision, which changes whenever
    /// the list does.
    pub fn layer_list(&self, layer: ScreenLayer) -> (&DrawList, u64) {
        let (list, revision) = &self.layers[layer as usize];
        (list, *revision)
    }

    /// Moves everything that runs by itself on by `dt` seconds: style transitions, keyframe
    /// animations and widgets that move ([`Widget::advance`]). Call it once a frame, before
    /// [`UiTree::update`], which reports what ended. `euc_client`'s `Client::update_ui` calls
    /// it with its own `dt` when the game has not; `advance(0.0)` holds the UI still.
    ///
    /// Animations on a screen that is not shown wait. One on an element that is not displayed,
    /// or is under one that is not, goes back to its start and plays when it shows again.
    pub fn advance(&mut self, dt: f32) {
        self.advanced = true;
        let reduced = self.reduced_motion;
        let mut shown_screens: Option<Vec<u32>> = None;
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            if !n.alive || (n.anims.is_empty() && n.playing.is_empty() && !n.moving) {
                continue;
            }
            let id = self.id_of(i as u32);
            let mut repaint = !self.nodes[i].anims.is_empty();
            anim::advance(&mut self.nodes[i].anims, dt);
            if !self.nodes[i].playing.is_empty() {
                let screens = shown_screens.get_or_insert_with(|| self.visible_screens());
                let (on_screen, displayed) = Self::showing(&self.nodes, screens, i);
                for p in &mut self.nodes[i].playing {
                    if !displayed {
                        repaint |= p.rewind();
                    } else if on_screen && p.moving(reduced) {
                        repaint = true;
                        if p.advance(dt) {
                            let action = UiAction::AnimationEnded(p.name().to_string());
                            self.ended.push((id, action));
                        }
                    }
                }
            }
            let n = &mut self.nodes[i];
            if repaint {
                n.shown = anim::shown(&n.style, &n.anims, &n.playing, reduced);
            }
            n.paint_dirty |= repaint;
            if n.moving {
                self.move_widget(i, dt.max(0.0));
            }
        }
    }

    /// [`Widget::advance`] on node `i`, with what follows from its answer.
    fn move_widget(&mut self, i: usize, dt: f32) {
        let id = self.id_of(i as u32);
        let n = &mut self.nodes[i];
        let motion = n.widget.advance(dt, self.reduced_motion);
        n.due = false;
        n.moving = motion == Motion::Moving;
        n.paint_dirty |= motion != Motion::Still;
        if motion == Motion::Ended {
            self.ended.push((id, UiAction::Finished));
        }
    }

    /// Whether node `i` is on one of the shown `screens`, and whether it and every element it
    /// is in are displayed.
    fn showing(nodes: &[Node], screens: &[u32], i: usize) -> (bool, bool) {
        let mut cur = Some(i as u32);
        let mut on_screen = false;
        while let Some(c) = cur {
            let n = &nodes[c as usize];
            if n.style.display == Display::None {
                return (on_screen, false);
            }
            on_screen |= screens.contains(&c);
            cur = n.parent;
        }
        (on_screen, true)
    }

    /// True once [`UiTree::advance`] has been called since the last [`UiTree::update`].
    pub fn has_advanced(&self) -> bool {
        self.advanced
    }

    /// Plays the node's keyframe animations again from the start.
    pub fn replay(&mut self, node: UiNodeId) {
        let reduced = self.reduced_motion;
        if let Some(n) = self.node_mut(node) {
            for p in &mut n.playing {
                p.rewind();
            }
            n.shown = anim::shown(&n.style, &n.anims, &n.playing, reduced);
            n.paint_dirty = true;
        }
    }

    /// True while a transition, a keyframe animation or a widget is moving.
    pub fn animating(&self) -> bool {
        self.nodes.iter().any(|n| {
            n.alive
                && (n.moving
                    || !n.anims.is_empty()
                    || n.playing.iter().any(|p| p.moving(self.reduced_motion)))
        })
    }

    /// `ui.reduced_motion`: with it on, style changes take effect at once and running
    /// transitions jump to their end. Keyframe animations keep their time but move nothing,
    /// and those without an end do not play.
    pub fn set_reduced_motion(&mut self, on: bool) {
        if self.reduced_motion == on {
            return;
        }
        self.reduced_motion = on;
        for n in &mut self.nodes {
            if on && !n.anims.is_empty() {
                n.anims.clear();
            } else if n.playing.is_empty() {
                continue;
            }
            n.shown = anim::shown(&n.style, &n.anims, &n.playing, on);
            n.paint_dirty = true;
        }
    }

    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// `ui.msdf.min_px`: text at or above this many pixels (font size times the UI scale) is
    /// drawn from distance-field glyphs where its style says `text-rendering: auto`. Every
    /// element repaints when it changes.
    pub fn set_field_min_px(&mut self, px: f32) {
        let before = self.text.field_min_px();
        self.text.set_field_min_px(px);
        if self.text.field_min_px() != before {
            for n in &mut self.nodes {
                n.paint_dirty = n.alive;
            }
        }
    }

    /// Makes distance fields on `jobs` (UI-18): text whose fields are not ready draws from
    /// hinted bitmaps and swaps to fields, a whole run at once, in the frame after they land.
    /// `None` makes them on the painting thread. `euc_client` hands its pool over itself.
    pub fn set_field_jobs(&mut self, jobs: Option<Arc<JobSystem>>) {
        self.text.set_field_jobs(jobs);
    }

    /// `ui.msdf.prewarm`: with a job pool, each font's printable ASCII fields are made on jobs
    /// as it loads (or as the pool is set).
    pub fn set_field_prewarm(&mut self, on: bool) {
        self.text.set_field_prewarm(on);
    }

    /// Waits for every field being made on a job and lands it, so the next [`Self::update`]
    /// draws what a tree without jobs would: for tests that compare frames, and loading
    /// screens. Returns how many landed.
    pub fn wait_fields(&mut self) -> usize {
        let landed = self.text.wait_fields();
        self.fields_landed(landed);
        landed
    }

    /// Repaints the nodes that drew bitmaps for fields once some have landed.
    fn fields_landed(&mut self, landed: usize) {
        if landed > 0 {
            for n in &mut self.nodes {
                if n.alive && n.awaits_fields {
                    n.paint_dirty = true;
                }
            }
        }
    }

    /// The style a node is painted with now: its style with running transitions applied.
    pub fn shown_style(&self, node: UiNodeId) -> Option<&Style> {
        self.node(node).map(|n| &n.shown)
    }

    // ----- building -----

    /// Adds `widget` as the last child of `parent`.
    pub fn insert(
        &mut self,
        parent: UiNodeId,
        widget: impl Widget + 'static,
    ) -> Result<UiNodeId, UiError> {
        self.insert_boxed(parent, Box::new(widget))
    }

    pub fn insert_boxed(
        &mut self,
        parent: UiNodeId,
        widget: Box<dyn Widget>,
    ) -> Result<UiNodeId, UiError> {
        let p = self.index(parent).ok_or(UiError::DeadNode)?;
        if !self.nodes[p as usize].widget.is_container() {
            return Err(UiError::NotAContainer(
                self.nodes[p as usize].widget.type_name(),
            ));
        }
        let child = self.alloc(Some(p), widget);
        let (pt, ct) = (
            self.nodes[p as usize].taffy,
            self.nodes[child as usize].taffy,
        );
        self.layout
            .add_child(pt, ct)
            .map_err(|e| UiError::Layout(e.to_string()))?;
        self.nodes[p as usize].children.push(child);
        self.nodes[child as usize].screen = self.nodes[p as usize].screen;
        self.layout_dirty = true;
        self.emit_dirty = true;
        Ok(self.id_of(child))
    }

    /// Removes a node and everything under it, with its bindings.
    pub fn remove(&mut self, node: UiNodeId) {
        let Some(i) = self.index(node) else {
            return;
        };
        if i == 0 {
            return;
        }
        let parent = self.nodes[i as usize].parent;
        if let Some(p) = parent {
            self.nodes[p as usize].children.retain(|c| *c != i);
            let (pt, ct) = (self.nodes[p as usize].taffy, self.nodes[i as usize].taffy);
            let _ = self.layout.remove_child(pt, ct);
        }
        let mut stack = vec![i];
        while let Some(n) = stack.pop() {
            stack.extend(self.nodes[n as usize].children.iter().copied());
            let node = &mut self.nodes[n as usize];
            node.alive = false;
            node.generation = node.generation.wrapping_add(1);
            node.children.clear();
            node.paint.clear();
            let _ = self.layout.remove(node.taffy);
            for f in [&mut self.focus, &mut self.hover, &mut self.pressed] {
                if *f == Some(n) {
                    *f = None;
                }
            }
            self.free.push(n);
        }
        if let Some(p) = parent {
            self.renew_emptied_layout_node(p);
        }
        for slot in 0..self.bindings.len() {
            let binding = &self.bindings[slot];
            if binding.alive && self.index(binding.node).is_none() {
                self.free_binding(slot);
            }
        }
        self.layout_dirty = true;
        self.order_dirty = true;
        self.emit_dirty = true;
    }

    /// A binding whose node is gone runs no more, and its slot is used again.
    fn free_binding(&mut self, slot: usize) {
        let binding = &mut self.bindings[slot];
        binding.alive = false;
        for d in std::mem::take(&mut binding.deps) {
            if let Some(slots) = self.by_signal.get_mut(&d) {
                slots.retain(|s| *s != slot);
                if slots.is_empty() {
                    self.by_signal.remove(&d);
                }
            }
        }
        self.free_bindings.push(slot);
    }

    /// The node this one is in; `None` for the root and for a node that was removed.
    pub fn parent(&self, node: UiNodeId) -> Option<UiNodeId> {
        self.node(node)?.parent.map(|p| self.id_of(p))
    }

    /// Puts `nodes`, all children of `parent`, in this order right after the child `after`
    /// (first of all with `None`). Its other children keep their order. The nodes keep their
    /// state and focus, and an order that is already so changes nothing.
    pub fn reorder(
        &mut self,
        parent: UiNodeId,
        after: Option<UiNodeId>,
        nodes: &[UiNodeId],
    ) -> Result<(), UiError> {
        let p = self.index(parent).ok_or(UiError::DeadNode)?;
        let not_a_child = || UiError::Layout("reorder takes each child of the parent once".into());
        let mut moved = BTreeSet::new();
        for node in nodes {
            let i = self.index(*node).ok_or(UiError::DeadNode)?;
            if self.nodes[i as usize].parent != Some(p) || !moved.insert(i) {
                return Err(not_a_child());
            }
        }
        let old = &self.nodes[p as usize].children;
        let mut order: Vec<u32> = old.iter().copied().filter(|c| !moved.contains(c)).collect();
        let at = match after {
            None => 0,
            Some(after) => {
                let a = self.index(after).ok_or(UiError::DeadNode)?;
                order.iter().position(|c| *c == a).ok_or_else(not_a_child)? + 1
            }
        };
        order.splice(at..at, nodes.iter().map(|n| n.index));
        if *old == order {
            return Ok(());
        }
        let taffy: Vec<NodeId> = order
            .iter()
            .map(|c| self.nodes[*c as usize].taffy)
            .collect();
        self.layout
            .set_children(self.nodes[p as usize].taffy, &taffy)
            .map_err(|e| UiError::Layout(e.to_string()))?;
        self.nodes[p as usize].children = order;
        self.layout_dirty = true;
        self.order_dirty = true;
        self.emit_dirty = true;
        Ok(())
    }

    /// Sets the node's `#id` for style sheets, [`UiTree::find`] and commands.
    pub fn set_id(&mut self, node: UiNodeId, id: &str) {
        if let Some(i) = self.index(node) {
            self.nodes[i as usize].id = Some(id.to_string());
            self.selector_changed(i);
        }
    }

    pub fn add_class(&mut self, node: UiNodeId, class: &str) {
        if let Some(i) = self.index(node) {
            let n = &mut self.nodes[i as usize];
            if !n.classes.iter().any(|c| c == class) {
                n.classes.push(class.to_string());
                self.selector_changed(i);
            }
        }
    }

    pub fn remove_class(&mut self, node: UiNodeId, class: &str) {
        if let Some(i) = self.index(node) {
            self.nodes[i as usize].classes.retain(|c| c != class);
            self.selector_changed(i);
        }
    }

    /// What a selector can see of node `i` changed (id, classes or a state): restyle it, and
    /// everything under it when a rule has combinators.
    fn selector_changed(&mut self, i: u32) {
        if !self.sheet.has_combinators() {
            self.nodes[i as usize].style_dirty = true;
            return;
        }
        let mut stack = vec![i];
        while let Some(n) = stack.pop() {
            let node = &mut self.nodes[n as usize];
            node.style_dirty = true;
            stack.extend(node.children.iter().copied());
        }
    }

    /// An inline style property, which wins over the sheets.
    pub fn set_style(&mut self, node: UiNodeId, property: &str, value: &str) {
        if let Some(n) = self.node_mut(node) {
            n.inline.retain(|(k, _)| k != property);
            n.inline.push((property.to_string(), value.to_string()));
            n.style_dirty = true;
        }
    }

    /// Disabled widgets are drawn with `:disabled` and skipped by navigation and pointer.
    pub fn set_disabled(&mut self, node: UiNodeId, disabled: bool) {
        if let Some(i) = self.index(node) {
            self.nodes[i as usize].disabled = disabled;
            self.a11y_revision += 1;
            self.selector_changed(i);
        }
    }

    /// An explicit navigation target, which wins over spatial navigation.
    pub fn set_nav(&mut self, node: UiNodeId, dir: Dir, target: UiNodeId) {
        if let Some(n) = self.node_mut(node) {
            n.nav[idx(dir)] = Some(target);
        }
    }

    /// Sets a widget property directly.
    pub fn set_prop(&mut self, node: UiNodeId, prop: &str, value: PropValue) {
        if let Some(i) = self.index(node) {
            self.apply_prop(i, prop, value);
        }
    }

    // ----- reading -----

    pub fn is_alive(&self, node: UiNodeId) -> bool {
        self.index(node).is_some()
    }

    pub fn widget(&self, node: UiNodeId) -> Option<&dyn Widget> {
        self.node(node).map(|n| n.widget.as_ref())
    }

    /// The widget as its concrete type.
    pub fn widget_as<W: Widget>(&self, node: UiNodeId) -> Option<&W> {
        self.node(node)?.widget.as_any().downcast_ref::<W>()
    }

    /// The border box from the last layout, in pixels.
    pub fn layout_rect(&self, node: UiNodeId) -> Option<Rect> {
        self.node(node).map(|n| n.rect)
    }

    /// The resolved style.
    pub fn style(&self, node: UiNodeId) -> Option<&Style> {
        self.node(node).map(|n| &n.style)
    }

    pub fn children(&self, node: UiNodeId) -> Vec<UiNodeId> {
        self.node(node)
            .map(|n| n.children.iter().map(|c| self.id_of(*c)).collect())
            .unwrap_or_default()
    }

    /// The node's `#id`, when it has one.
    pub fn node_id(&self, node: UiNodeId) -> Option<&str> {
        self.node(node)?.id.as_deref()
    }

    pub fn is_disabled(&self, node: UiNodeId) -> bool {
        self.node(node).is_some_and(|n| n.disabled)
    }

    /// The label or text in the current locale.
    pub fn label(&self, node: UiNodeId) -> Option<String> {
        let n = self.node(node)?;
        n.widget.label().map(|t| t.resolve(&self.strings))
    }

    /// Nodes matching a selector: `#id`, `.class`, or a type name, with an optional `:focus`
    /// or `:disabled`; or a style-sheet selector with descendant or child combinators, such as
    /// `.hud Text` or `List > Button:focus`. A selector that does not parse matches nothing.
    pub fn find(&self, selector: &str) -> Vec<UiNodeId> {
        if selector.contains('>') || selector.trim().contains(char::is_whitespace) {
            let Ok(sel) = Selector::parse(selector) else {
                return Vec::new();
            };
            return (0..self.nodes.len() as u32)
                .filter(|i| self.nodes[*i as usize].alive)
                .filter(|i| sel.matches(&self.target(*i), &self.ancestor_targets(*i)))
                .map(|i| self.id_of(i))
                .collect();
        }
        let (base, state) = match selector.split_once(':') {
            Some((b, s)) => (b, Some(s)),
            None => (selector, None),
        };
        let mut out = Vec::new();
        for (i, n) in self.nodes.iter().enumerate() {
            if !n.alive {
                continue;
            }
            let hit = if let Some(id) = base.strip_prefix('#') {
                n.id.as_deref() == Some(id)
            } else if let Some(class) = base.strip_prefix('.') {
                n.classes.iter().any(|c| c == class)
            } else {
                base.is_empty() || n.widget.type_name() == base
            };
            let state_ok = match state {
                None => true,
                Some("focus") => self.focus == Some(i as u32),
                Some("disabled") => n.disabled,
                Some(_) => false,
            };
            if hit && state_ok {
                out.push(self.id_of(i as u32));
            }
        }
        out
    }

    // ----- bindings -----

    /// Binds a widget property to signals: `f` runs now and again whenever a signal it read
    /// changes. Only the bound node is touched.
    pub fn bind(
        &mut self,
        cx: &ReactiveCx,
        node: UiNodeId,
        prop: impl Into<Cow<'static, str>>,
        f: impl Fn(&ReactiveCx) -> PropValue + 'static,
    ) -> Result<(), UiError> {
        let prop = prop.into();
        let i = self.index(node).ok_or(UiError::DeadNode)?;
        let (value, deps) = cx.track(|cx| f(cx));
        self.apply_prop(i, &prop, value);
        let binding = BindingSlot {
            node,
            prop,
            f: Box::new(f),
            deps,
            alive: true,
        };
        let slot = self.free_bindings.pop().unwrap_or(self.bindings.len());
        for d in &binding.deps {
            self.by_signal.entry(*d).or_default().push(slot);
        }
        if slot < self.bindings.len() {
            self.bindings[slot] = binding;
        } else {
            self.bindings.push(binding);
        }
        Ok(())
    }

    fn run_bindings(&mut self, cx: &mut ReactiveCx) {
        cx.run_effects();
        let changed = cx.take_changed();
        if changed.is_empty() {
            return;
        }
        let mut due = BTreeSet::new();
        for id in changed {
            if let Some(list) = self.by_signal.get(&id) {
                due.extend(list.iter().copied());
            }
        }
        for slot in due {
            if !self.bindings[slot].alive {
                continue;
            }
            let Some(i) = self.index(self.bindings[slot].node) else {
                continue;
            };
            let (value, deps) = cx.track(|cx| (self.bindings[slot].f)(cx));
            self.stats.bindings_run += 1;
            for d in &deps {
                if !self.bindings[slot].deps.contains(d) {
                    self.by_signal.entry(*d).or_default().push(slot);
                }
            }
            self.bindings[slot].deps = deps;
            let prop = self.bindings[slot].prop.clone();
            self.apply_prop(i, &prop, value);
        }
    }

    fn apply_prop(&mut self, i: u32, prop: &str, value: PropValue) {
        let node = &mut self.nodes[i as usize];
        let relayout = node.widget.set_prop(prop, value);
        node.paint_dirty = true;
        node.due = true;
        if relayout {
            let t = node.taffy;
            let _ = self.layout.mark_dirty(t);
            self.layout_dirty = true;
        }
    }

    // ----- screens -----

    /// Pushes a screen and returns it with its root node, to fill with widgets.
    pub fn push_screen(&mut self, layer: ScreenLayer) -> (ScreenId, UiNodeId) {
        let id = ScreenId(self.next_screen);
        self.next_screen += 1;
        let covered = self.focus_screen_index();
        let root = self
            .insert(self.root(), Screen)
            .expect("the root is a live container");
        let i = root.index;
        self.nodes[i as usize].screen = Some(id);
        self.screens.push(ScreenEntry {
            id,
            layer,
            node: i,
            focus: None,
        });
        // A HUD, or a menu under an open dialog, covers nothing: focus stays where it is.
        if self.focus_screen_index() == Some(self.screens.len() - 1) {
            if let Some(covered) = covered {
                self.screens[covered].focus = self.focused();
            }
            self.focus = None;
            self.restyle_all();
        }
        self.order_dirty = true;
        (id, root)
    }

    /// Removes a screen. Focus returns to where it was on the screen below.
    pub fn pop_screen(&mut self, id: ScreenId) -> bool {
        let Some(pos) = self.screens.iter().position(|s| s.id == id) else {
            return false;
        };
        let had_focus = self.focus_screen_index() == Some(pos);
        let entry = self.screens.remove(pos);
        let node = self.id_of(entry.node);
        self.remove(node);
        if had_focus {
            self.focus = self
                .focus_screen_index()
                .and_then(|s| self.screens[s].focus.take())
                .and_then(|f| self.index(f));
            self.restyle_all();
        }
        true
    }

    /// Back: closes the top menu or modal screen. Returns it.
    pub fn back(&mut self) -> Option<ScreenId> {
        let top = self.focus_screen_index()?;
        let id = self.screens[top].id;
        self.pop_screen(id);
        Some(id)
    }

    /// The top screen of a layer.
    pub fn top_screen(&self, layer: ScreenLayer) -> Option<ScreenId> {
        self.screens
            .iter()
            .rev()
            .find(|s| s.layer == layer)
            .map(|s| s.id)
    }

    /// The root node of a screen.
    pub fn screen_root(&self, id: ScreenId) -> Option<UiNodeId> {
        self.screens
            .iter()
            .find(|s| s.id == id)
            .map(|s| self.id_of(s.node))
    }

    /// True while a menu or modal screen is open (the game pushes the menu input context).
    pub fn wants_input(&self) -> bool {
        self.focus_screen_index().is_some()
    }

    fn focus_screen_index(&self) -> Option<usize> {
        let modal = self
            .screens
            .iter()
            .rposition(|s| s.layer == ScreenLayer::Modal);
        modal.or_else(|| {
            self.screens
                .iter()
                .rposition(|s| s.layer == ScreenLayer::Menu)
        })
    }

    /// Screens drawn this frame, bottom to top.
    /// [`UiTree::visible_screens`] with each screen's layer.
    fn visible_screens_by_layer(&self) -> Vec<(ScreenLayer, u32)> {
        let layer_of = |node: u32| {
            self.screens
                .iter()
                .find(|s| s.node == node)
                .map_or(ScreenLayer::Hud, |s| s.layer)
        };
        self.visible_screens()
            .into_iter()
            .map(|n| (layer_of(n), n))
            .collect()
    }

    fn visible_screens(&self) -> Vec<u32> {
        let top_menu = self
            .screens
            .iter()
            .rposition(|s| s.layer == ScreenLayer::Menu);
        let mut list: Vec<(ScreenLayer, usize, u32)> = self
            .screens
            .iter()
            .enumerate()
            .filter(|(i, s)| s.layer != ScreenLayer::Menu || Some(*i) == top_menu)
            .map(|(i, s)| (s.layer, i, s.node))
            .collect();
        list.sort();
        list.into_iter().map(|(_, _, n)| n).collect()
    }

    // ----- focus -----

    pub fn focused(&self) -> Option<UiNodeId> {
        self.focus.map(|f| self.id_of(f))
    }

    /// Focuses a node in the focus scope.
    pub fn focus(&mut self, node: UiNodeId) -> bool {
        let Some(i) = self.index(node) else {
            return false;
        };
        if !self.candidates().contains(&i) {
            return false;
        }
        self.set_focus(Some(i));
        true
    }

    /// Whether focus is on `node` or under it, or comes back there when the screens over it
    /// close. Ask before removing a node, and give the focus on with [`UiTree::hand_focus`].
    pub fn holds_focus(&self, node: UiNodeId) -> bool {
        let Some(n) = self.index(node) else {
            return false;
        };
        let kept = self.screens.iter().filter_map(|s| s.focus);
        self.focused().into_iter().chain(kept).any(|f| {
            std::iter::successors(self.index(f), |i| self.nodes[*i as usize].parent).any(|i| i == n)
        })
    }

    /// Focuses the first widget at or under `node` that can take focus. On a screen that
    /// another covers, that is where focus comes back to. False when there is none.
    pub fn hand_focus(&mut self, node: UiNodeId) -> bool {
        let Some(i) = self.index(node) else {
            return false;
        };
        let mut found = Vec::new();
        self.collect_focusable(i, &mut found);
        let id = self.nodes[i as usize].screen;
        let (Some(&first), Some(s)) = (
            found.first(),
            self.screens.iter().position(|s| Some(s.id) == id),
        ) else {
            return false;
        };
        if self.focus_screen_index() == Some(s) {
            self.set_focus(Some(first));
        } else if self.screens[s].layer.takes_focus() {
            self.screens[s].focus = Some(self.id_of(first));
        } else {
            return false;
        }
        true
    }

    fn set_focus(&mut self, next: Option<u32>) {
        if self.focus == next {
            return;
        }
        for n in [self.focus, next].into_iter().flatten() {
            self.selector_changed(n);
        }
        self.focus = next;
        if let Some(n) = next {
            self.scroll_into_view(n);
        }
    }

    /// Focusable, enabled, displayed nodes in the focus scope, in tree order.
    fn candidates(&self) -> Vec<u32> {
        let Some(s) = self.focus_screen_index() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        self.collect_focusable(self.screens[s].node, &mut out);
        out
    }

    /// Moves focus in tree order (keyboard tab order). `delta` is -1 or 1.
    pub fn move_focus(&mut self, delta: i32) -> Option<UiNodeId> {
        let list = self.candidates();
        if list.is_empty() {
            self.set_focus(None);
            return None;
        }
        let pos = self.focus.and_then(|f| list.iter().position(|c| *c == f));
        let next = match pos {
            Some(p) => (p as i32 + delta).rem_euclid(list.len() as i32) as usize,
            None if delta < 0 => list.len() - 1,
            None => 0,
        };
        self.set_focus(Some(list[next]));
        self.focused()
    }

    /// Moves focus spatially: the nearest candidate in `dir`, scored
    /// `along + 2 * across - overlap`. Explicit overrides win. Returns the new focus.
    pub fn navigate(&mut self, dir: Dir) -> Option<UiNodeId> {
        let list = self.candidates();
        let Some(cur) = self.focus.filter(|f| list.contains(f)) else {
            let first = list.first().copied();
            self.set_focus(first);
            return self.focused();
        };
        if let Some(target) = self.nodes[cur as usize].nav[idx(dir)]
            && let Some(t) = self.index(target).filter(|t| list.contains(t))
        {
            self.set_focus(Some(t));
            return self.focused();
        }
        let from = self.nodes[cur as usize].rect;
        let mut best: Option<(f32, u32)> = None;
        for &c in &list {
            if c == cur {
                continue;
            }
            let Some(score) = nav_score(from, self.nodes[c as usize].rect, dir) else {
                continue;
            };
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, c));
            }
        }
        if let Some((_, c)) = best {
            self.set_focus(Some(c));
        }
        self.focused()
    }

    /// Sends Accept to the focused widget, as the controller's accept button does.
    pub fn activate_focused(&mut self) -> Option<UiCommand> {
        let f = self.focus?;
        self.send(f, UiEvent::Activate)
    }

    /// Clicks at a point: focuses and activates the front-most enabled widget there.
    pub fn click(&mut self, x: f32, y: f32) -> Option<UiCommand> {
        let hit = self.hit(x, y)?;
        self.set_focus(Some(hit));
        self.send(hit, UiEvent::Activate)
    }

    fn send(&mut self, i: u32, ev: UiEvent) -> Option<UiCommand> {
        let content = self.content_rect(i);
        let scale = self.desc.scale;
        let node = &mut self.nodes[i as usize];
        if node.disabled {
            return None;
        }
        node.due = true;
        let action = match node.widget.event(&ev, content, scale) {
            EventResult::Ignored | EventResult::Handled => return None,
            EventResult::Activated => UiAction::Activated,
            EventResult::Changed(v) => UiAction::Changed(v),
        };
        node.paint_dirty = true;
        self.selector_changed(i);
        Some(UiCommand {
            screen: self.nodes[i as usize].screen,
            node: self.id_of(i),
            id: self.nodes[i as usize].id.clone(),
            action,
        })
    }

    fn content_rect(&self, i: u32) -> Rect {
        let n = &self.nodes[i as usize];
        let s = self.desc.scale;
        let p = n.style.padding;
        let b = n.style.border_width * s;
        Rect::new(
            n.rect.x + p.left * s + b,
            n.rect.y + p.top * s + b,
            (n.rect.w - (p.left + p.right) * s - 2.0 * b).max(0.0),
            (n.rect.h - (p.top + p.bottom) * s - 2.0 * b).max(0.0),
        )
    }

    /// The front-most enabled focusable widget under a point: in the focus scope while a menu
    /// or modal is open, else on the HUD screens.
    fn hit(&self, x: f32, y: f32) -> Option<u32> {
        self.pointer_candidates()
            .into_iter()
            .rev()
            .find(|c| self.nodes[*c as usize].rect.contains(x, y))
    }

    /// What the pointer can reach: the focus scope while a menu or modal is open, else every
    /// HUD screen's enabled, displayed focusable widgets, bottom screen first and in tree order,
    /// so the last is drawn on top.
    fn pointer_candidates(&self) -> Vec<u32> {
        if self.focus_screen_index().is_some() {
            return self.candidates();
        }
        let mut out = Vec::new();
        for screen in self.screens.iter().filter(|s| s.layer == ScreenLayer::Hud) {
            self.collect_focusable(screen.node, &mut out);
        }
        out
    }

    fn collect_focusable(&self, root: u32, out: &mut Vec<u32>) {
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            let node = &self.nodes[n as usize];
            if node.style.display == Display::None {
                continue;
            }
            if node.widget.focusable() && !node.disabled {
                out.push(n);
            }
            stack.extend(node.children.iter().rev().copied());
        }
    }

    /// The front-most enabled widget the pointer would press at `(x, y)` (pixels, as
    /// [`UiFrameInput::pointer`]): on the open menu or modal, else on the HUD (UI-21). `None`
    /// over empty space and over panels and text that take no pointer.
    pub fn widget_under(&self, x: f32, y: f32) -> Option<UiNodeId> {
        self.hit(x, y).map(|i| self.id_of(i))
    }

    /// Whether a click at `(x, y)` belongs to the UI and not the world: a menu or modal is
    /// open (it takes all input), or a HUD widget is under the point. A game asks this before
    /// acting on its own action bound to the same button (UI-21).
    pub fn pointer_over(&self, x: f32, y: f32) -> bool {
        self.wants_input() || self.hit(x, y).is_some()
    }

    fn scroll_into_view(&mut self, n: u32) {
        let mut child = n;
        let mut cur = self.nodes[n as usize].parent;
        while let Some(p) = cur {
            if self.nodes[p as usize].widget.type_name() == "List" {
                let list = self.nodes[p as usize].rect;
                let item = self.nodes[child as usize].rect;
                let mut scroll = self.nodes[p as usize].scroll;
                if item.is_empty() {
                    // Not laid out yet: it has no place to scroll to.
                } else if item.y < list.y {
                    scroll -= list.y - item.y;
                } else if item.bottom() > list.bottom() {
                    scroll += item.bottom() - list.bottom();
                }
                if scroll != self.nodes[p as usize].scroll {
                    self.nodes[p as usize].scroll = scroll.max(0.0);
                    self.order_dirty = true;
                }
            }
            child = p;
            cur = self.nodes[p as usize].parent;
        }
    }

    // ----- the frame -----

    /// Runs one UI frame: bindings, input, style, layout and paint.
    pub fn update(&mut self, cx: &mut ReactiveCx, input: &UiFrameInput) -> UiFrameOutput {
        let mut out = UiFrameOutput::default();
        let layouts = self.stats.layouts;
        self.advanced = false;
        self.run_bindings(cx);
        for i in 0..self.nodes.len() {
            if self.nodes[i].alive && self.nodes[i].due {
                self.move_widget(i, 0.0);
            }
        }
        for (node, action) in std::mem::take(&mut self.ended) {
            if let Some(n) = self.node(node) {
                out.commands.push(UiCommand {
                    screen: n.screen,
                    node,
                    id: n.id.clone(),
                    action,
                });
            }
        }
        self.text.begin_frame();
        let landed = self.text.collect_fields();
        self.fields_landed(landed);
        if self.strings.revision() != self.strings_revision {
            self.strings_revision = self.strings.revision();
            self.a11y_revision += 1;
            self.restyle_all();
            self.remeasure_all();
            // Text can change under the same style and box.
            for n in &mut self.nodes {
                n.paint_dirty = n.alive;
            }
        }
        // Layout first so input sees this frame's rects.
        self.restyle();
        self.relayout();
        self.handle_input(input, &mut out.commands);
        self.restyle();
        self.relayout();
        out.repainted = self.repaint();
        if out.repainted || self.stats.layouts != layouts || self.focus != self.a11y_focus_seen {
            self.a11y_focus_seen = self.focus;
            self.a11y_revision += 1;
        }
        out
    }

    /// The focused text field's box, for placing the IME's candidate window; `None` when no
    /// text field has focus (turn text input off then).
    pub fn text_input_area(&self) -> Option<Rect> {
        let f = self.focus?;
        let n = &self.nodes[f as usize];
        (n.alive && n.widget.accepts_text()).then_some(n.rect)
    }

    pub fn clipboard(&self) -> &str {
        &self.clipboard
    }

    pub fn set_clipboard(&mut self, text: impl Into<String>) {
        self.clipboard = text.into();
    }

    /// Sends one text edit to node `i`, handling the clipboard keys here.
    fn send_text(&mut self, i: u32, edit: &TextEdit) -> Option<UiCommand> {
        let edit = match edit {
            TextEdit::Key {
                key: EditKey::Copy | EditKey::Cut,
                ..
            } => {
                let selected = self.nodes[i as usize].widget.selected_text()?;
                self.clipboard = selected;
                if matches!(
                    edit,
                    TextEdit::Key {
                        key: EditKey::Copy,
                        ..
                    }
                ) {
                    return None;
                }
                TextEdit::Key {
                    key: EditKey::Backspace,
                    select: false,
                }
            }
            TextEdit::Key {
                key: EditKey::Paste,
                ..
            } => TextEdit::Insert(self.clipboard.clone()),
            other => other.clone(),
        };
        let content = self.content_rect(i);
        let scale = self.desc.scale;
        let node = &mut self.nodes[i as usize];
        if node.disabled {
            return None;
        }
        let result = node.widget.event(&UiEvent::Text(edit), content, scale);
        if result != EventResult::Ignored {
            // A caret move or a preedit changes what is drawn without changing the value.
            node.paint_dirty = true;
            self.layout_dirty = true;
        }
        let action = match result {
            EventResult::Ignored | EventResult::Handled => return None,
            EventResult::Activated => UiAction::Activated,
            EventResult::Changed(v) => UiAction::Changed(v),
        };
        Some(UiCommand {
            screen: self.nodes[i as usize].screen,
            node: self.id_of(i),
            id: self.nodes[i as usize].id.clone(),
            action,
        })
    }

    fn handle_input(&mut self, input: &UiFrameInput, commands: &mut Vec<UiCommand>) {
        for request in &input.a11y {
            if let Some(cmd) = self.apply_a11y(*request) {
                commands.push(cmd);
            }
        }
        let text_focus = self
            .focus
            .filter(|f| self.nodes[*f as usize].widget.accepts_text());
        let typing = text_focus.is_some() && !input.text.is_empty();
        if let Some(f) = text_focus {
            for edit in &input.text {
                if let Some(cmd) = self.send_text(f, edit) {
                    commands.push(cmd);
                }
            }
        }
        if input.back {
            if let Some(top) = self.focus_screen_index() {
                let entry_node = self.screens[top].node;
                let screen = self.screens[top].id;
                commands.push(UiCommand {
                    screen: Some(screen),
                    node: self.id_of(entry_node),
                    id: None,
                    action: UiAction::Closed,
                });
                self.back();
            }
            return;
        }
        let navigate = input
            .navigate
            .filter(|d| !(typing && matches!(d, Dir::Left | Dir::Right)));
        if let Some(dir) = navigate {
            let adjust = match dir {
                Dir::Left => Some(-1),
                Dir::Right => Some(1),
                _ => None,
            };
            let consumed = match (adjust, self.focus) {
                (Some(d), Some(f)) => {
                    let before = commands.len();
                    if let Some(cmd) = self.send(f, UiEvent::Adjust(d)) {
                        commands.push(cmd);
                    }
                    commands.len() > before
                        || matches!(
                            self.nodes[f as usize].widget.role(),
                            A11yRole::Slider | A11yRole::ComboBox
                        )
                }
                _ => false,
            };
            if !consumed {
                self.navigate(dir);
            }
        }
        if input.accept && !typing {
            if self.focus.is_none() {
                self.navigate(Dir::Down);
            } else if let Some(cmd) = self.activate_focused() {
                commands.push(cmd);
            }
        }
        // Pointer: hover, press, drag (sliders), release to activate.
        let hover = input.pointer.and_then(|(x, y)| self.hit(x, y));
        if hover != self.hover {
            for n in [self.hover, hover].into_iter().flatten() {
                self.selector_changed(n);
            }
            self.hover = hover;
        }
        let down = input.pointer_down;
        if let Some((x, y)) = input.pointer {
            if down && !self.pointer_was_down {
                self.pressed = hover;
                if let Some(h) = hover {
                    self.selector_changed(h);
                    // A HUD press takes no focus: the HUD is never navigated (UI-21).
                    if self.wants_input() {
                        self.set_focus(Some(h));
                    }
                }
            }
            if down
                && let Some(p) = self.pressed
                && let Some(cmd) = self.send(p, UiEvent::Pointer { x, y })
            {
                commands.push(cmd);
            }
            if !down
                && self.pointer_was_down
                && let Some(p) = self.pressed.take()
            {
                self.selector_changed(p);
                if hover == Some(p)
                    && let Some(cmd) = self.send(p, UiEvent::Activate)
                {
                    commands.push(cmd);
                }
            }
        } else if let Some(p) = self.pressed.take() {
            self.selector_changed(p);
        }
        self.pointer_was_down = down;
    }

    fn restyle_all(&mut self) {
        for n in &mut self.nodes {
            if n.alive {
                n.style_dirty = true;
            }
        }
        self.layout_dirty = true;
    }

    /// Measures every leaf again at the next layout: its text or the scale changed under unchanged
    /// styles.
    fn remeasure_all(&mut self) {
        for n in &self.nodes {
            if n.alive && !n.widget.is_container() {
                let _ = self.layout.mark_dirty(n.taffy);
            }
        }
        self.layout_dirty = true;
    }

    /// The interaction states of node `i`, as selectors see them.
    fn states(&self, i: u32) -> States {
        let n = &self.nodes[i as usize];
        States {
            focus: self.focus == Some(i),
            hover: self.hover == Some(i),
            pressed: self.pressed == Some(i),
            disabled: n.disabled,
            checked: n.widget.checked().unwrap_or(false),
        }
    }

    /// What a selector sees of node `i`.
    fn target(&self, i: u32) -> StyleTarget<'_> {
        let n = &self.nodes[i as usize];
        StyleTarget {
            type_name: n.widget.type_name(),
            id: n.id.as_deref(),
            classes: &n.classes,
            states: self.states(i),
        }
    }

    /// How many ancestors node `i` has.
    fn depth(&self, i: u32) -> u32 {
        let mut depth = 0;
        let mut cur = self.nodes[i as usize].parent;
        while let Some(p) = cur {
            depth += 1;
            cur = self.nodes[p as usize].parent;
        }
        depth
    }

    /// What selectors see of node `i`'s ancestors, nearest first.
    fn ancestor_targets(&self, i: u32) -> Vec<StyleTarget<'_>> {
        let mut out = Vec::new();
        let mut cur = self.nodes[i as usize].parent;
        while let Some(p) = cur {
            out.push(self.target(p));
            cur = self.nodes[p as usize].parent;
        }
        out
    }

    fn restyle(&mut self) {
        let scale = self.desc.scale;
        let combinators = self.sheet.has_combinators();
        let reduced_motion = self.reduced_motion;
        // Parents before children, since slots are reused: by depth, then slot.
        let mut work: BTreeSet<(u32, u32)> = (0..self.nodes.len() as u32)
            .filter(|&i| self.nodes[i as usize].alive && self.nodes[i as usize].style_dirty)
            .map(|i| (self.depth(i), i))
            .collect();
        let sheet_inherits = self.sheet.uses_inherit();
        let default = Style::default();
        while let Some((depth, i)) = work.pop_first() {
            let i = i as usize;
            let target = self.target(i as u32);
            let ancestors = if combinators {
                self.ancestor_targets(i as u32)
            } else {
                Vec::new()
            };
            let parent = match self.nodes[i].parent {
                Some(p) => &self.nodes[p as usize].style,
                None => &default,
            };
            let style =
                self.sheet
                    .resolve_under(&target, &ancestors, parent, &self.nodes[i].inline);
            // Children inherit from the computed style, so they restyle only when an inherited
            // property changed, or any property when they may take it with `inherit`.
            let inherited = self.nodes[i].style.inherited_differs(&style) || !self.nodes[i].styled;
            let changed = self.nodes[i].style != style;
            if inherited || changed {
                for k in 0..self.nodes[i].children.len() {
                    let c = self.nodes[i].children[k];
                    let child = &self.nodes[c as usize];
                    let takes = inherited
                        || sheet_inherits
                        || child.inline.iter().any(|(_, v)| v.trim() == "inherit");
                    if child.alive && takes {
                        self.nodes[c as usize].style_dirty = true;
                        work.insert((depth + 1, c));
                    }
                }
            }
            let mut ts = to_taffy(&style, scale);
            if i == 0 {
                ts.size = taffy::Size {
                    width: Dimension::length(self.desc.width),
                    height: Dimension::length(self.desc.height),
                };
            }
            self.stats.nodes_styled += 1;
            let node = &mut self.nodes[i];
            node.style_dirty = false;
            let plays = !(style.animations.is_empty() && node.playing.is_empty());
            if plays {
                anim::follow(&style.animations, &mut node.playing, |name| {
                    self.sheet.tracks(name)
                });
            }
            let restyled = node.style != style;
            if restyled {
                // Text measures by font, so a font change lays the leaf out again.
                let remeasure = node.style.font_size != style.font_size
                    || node.style.font_family != style.font_family
                    || node.style.font_weight != style.font_weight;
                if remeasure && !node.widget.is_container() {
                    let _ = self.layout.mark_dirty(node.taffy);
                    self.layout_dirty = true;
                }
                let old = std::mem::replace(&mut node.style, style);
                if node.styled {
                    anim::restyled(
                        &old,
                        &node.shown,
                        &node.style,
                        &mut node.anims,
                        reduced_motion,
                    );
                }
            }
            if restyled || plays {
                node.shown = anim::shown(&node.style, &node.anims, &node.playing, reduced_motion);
                node.paint_dirty = true;
            }
            node.styled = true;
            if node.taffy_style != ts {
                let _ = self.layout.set_style(node.taffy, ts.clone());
                node.taffy_style = ts;
                self.layout_dirty = true;
            }
        }
    }

    fn relayout(&mut self) {
        if self.layout_dirty {
            self.layout_dirty = false;
            self.stats.layouts += 1;
            let root = self.nodes[0].taffy;
            let avail = taffy::Size {
                width: AvailableSpace::Definite(self.desc.width),
                height: AvailableSpace::Definite(self.desc.height),
            };
            let scale = self.desc.scale;
            let Self {
                layout,
                nodes,
                text,
                strings,
                ..
            } = self;
            let result =
                layout.compute_layout_with_measure(root, avail, |inputs, _, ctx, style| {
                    let index = ctx.map(|c| *c);
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known, avail| {
                            let Some(node) = index.and_then(|i| nodes.get(i as usize)) else {
                                return taffy::Size::ZERO;
                            };
                            if node.widget.is_container() {
                                return taffy::Size::ZERO;
                            }
                            let max_w = known.width.or(match avail.width {
                                AvailableSpace::Definite(w) => Some(w),
                                _ => None,
                            });
                            let mut mcx = MeasureCx {
                                text,
                                strings,
                                style: &node.style,
                                scale,
                            };
                            let s: Size = node.widget.measure(&mut mcx, max_w);
                            taffy::Size {
                                width: known.width.unwrap_or(s.w),
                                height: known.height.unwrap_or(s.h),
                            }
                        },
                    )
                });
            if result.is_err() {
                return;
            }
            for i in 0..self.nodes.len() {
                if !self.nodes[i].alive {
                    continue;
                }
                if let Ok(l) = self.layout.layout(self.nodes[i].taffy) {
                    let local = Rect::new(l.location.x, l.location.y, l.size.width, l.size.height);
                    if local != self.nodes[i].local {
                        self.nodes[i].local = local;
                    }
                }
            }
            self.order_dirty = true;
        }
        if self.order_dirty {
            self.order_dirty = false;
            self.place(0, 0.0, 0.0);
        }
    }

    /// Absolute rects from local ones, with list scrolling. Moved nodes repaint.
    fn place(&mut self, i: u32, ox: f32, oy: f32) {
        let local = self.nodes[i as usize].local;
        let rect = local.translate(ox, oy);
        if rect != self.nodes[i as usize].rect {
            self.nodes[i as usize].rect = rect;
            self.nodes[i as usize].paint_dirty = true;
        }
        let scroll = self.nodes[i as usize].scroll;
        let children = self.nodes[i as usize].children.clone();
        for c in children {
            self.place(c, rect.x, rect.y - scroll);
        }
    }

    fn repaint(&mut self) -> bool {
        let mut any = self.paint_nodes();
        // A page evicted since the cached paint (or while painting) may have held glyphs that
        // paint still points at: paint everything again, a few times at most if the frame
        // itself needs more than the atlas holds.
        for _ in 0..3 {
            if self.text.atlas().epoch() == self.drawn_epoch {
                break;
            }
            self.drawn_epoch = self.text.atlas().epoch();
            for n in &mut self.nodes {
                n.paint_dirty = n.alive;
            }
            self.paint_nodes();
            any = true;
        }
        if !any && !self.emit_dirty && self.draw.atlas_generation == self.text.atlas().generation()
        {
            return false;
        }
        self.emit_dirty = false;
        let generation = self.text.atlas().generation();
        let mut lists: [DrawList; ScreenLayer::ALL.len()] = Default::default();
        let screens = self.visible_screens_by_layer();
        for &(layer, s) in &screens {
            self.emit(s, Placement::IDENTITY, 1.0, &mut lists[layer as usize]);
        }
        if self.debug_layout {
            let top = &mut lists[ScreenLayer::Modal as usize];
            for &(_, s) in &screens {
                self.emit_outlines(s, top);
            }
        }
        self.draw.clear();
        self.draw.atlas_generation = generation;
        for (list, (old, revision)) in lists.iter_mut().zip(&mut self.layers) {
            list.atlas_generation = generation;
            self.draw.cmds.extend(list.cmds.iter().cloned());
            if *list != *old {
                *old = std::mem::take(list);
                *revision += 1;
            }
        }
        // What this frame draws from is used now, so eviction leaves it to last.
        self.text.touch_pages(&self.draw.cmds);
        true
    }

    /// Turns the layout debug view (`ui.debug.layout`) on or off.
    pub fn set_debug_layout(&mut self, on: bool) {
        if self.debug_layout != on {
            self.debug_layout = on;
            self.emit_dirty = true;
        }
    }

    pub fn debug_layout(&self) -> bool {
        self.debug_layout
    }

    fn emit_outlines(&self, i: u32, out: &mut DrawList) {
        let node = &self.nodes[i as usize];
        if node.style.display == Display::None {
            return;
        }
        let rect = node.rect;
        let children = node.children.clone();
        out.push(DrawCmd::RoundedRect {
            rect,
            radius: 0.0,
            color: crate::geom::Color::TRANSPARENT,
            border_width: 1.0,
            border_color: DEBUG_OUTLINE,
        });
        for c in children {
            self.emit_outlines(c, out);
        }
    }

    fn paint_nodes(&mut self) -> bool {
        let scale = self.desc.scale;
        let mut any = false;
        for i in 0..self.nodes.len() {
            if !self.nodes[i].alive || !self.nodes[i].paint_dirty {
                continue;
            }
            any = true;
            self.stats.nodes_painted += 1;
            let content = self.content_rect(i as u32);
            let states = States {
                focus: self.focus == Some(i as u32),
                hover: self.hover == Some(i as u32),
                pressed: self.pressed == Some(i as u32),
                disabled: self.nodes[i].disabled,
                checked: false,
            };
            let mut list = DrawList::new();
            self.text.take_awaiting();
            let node = &self.nodes[i];
            let mut pcx = PaintCx {
                list: &mut list,
                text: &mut self.text,
                strings: &self.strings,
                style: &node.shown,
                states,
                rect: node.rect,
                content,
                scale,
            };
            node.widget.paint(&mut pcx);
            self.nodes[i].paint = list.cmds;
            self.nodes[i].paint_dirty = false;
            self.nodes[i].awaits_fields = self.text.take_awaiting();
        }
        any
    }

    /// Appends node `i` and everything under it to `out`, placed by its ancestors'
    /// transforms (`outer`) and its own, and faded by its ancestors' opacity (`fade`); its own
    /// opacity is in its paint already.
    fn emit(&self, i: u32, outer: Placement, fade: f32, out: &mut DrawList) {
        let node = &self.nodes[i as usize];
        let shown = &node.shown;
        if shown.display == Display::None {
            return;
        }
        let place = if shown.scale != 1.0 || shown.translate != (0.0, 0.0) {
            // About the box's centre, then moved; translation is in UI pixels.
            let (cx, cy) = (
                node.rect.x + node.rect.w / 2.0,
                node.rect.y + node.rect.h / 2.0,
            );
            let s = self.desc.scale;
            outer.then(Placement {
                scale: shown.scale,
                offset: (
                    cx * (1.0 - shown.scale) + shown.translate.0 * s,
                    cy * (1.0 - shown.scale) + shown.translate.1 * s,
                ),
            })
        } else {
            outer
        };
        let start = out.cmds.len();
        if place.is_identity() {
            out.cmds.extend(node.paint.iter().cloned());
        } else {
            out.cmds.extend(node.paint.iter().map(|c| c.placed(&place)));
        }
        if fade != 1.0 {
            for cmd in &mut out.cmds[start..] {
                *cmd = cmd.clone().faded(fade);
            }
        }
        let clip = shown.clip || node.widget.type_name() == "List";
        if clip {
            // The children follow the box's rounded corners, as CSS clips them (UI-46).
            let radius = shown.radius * self.desc.scale * place.scale;
            out.push_clip(place.rect(node.rect), radius);
        }
        for &c in &node.children {
            self.emit(c, place, fade * shown.opacity, out);
        }
        if clip {
            out.push(DrawCmd::PopClip);
        }
    }

    // ----- arena -----

    fn alloc(&mut self, parent: Option<u32>, widget: Box<dyn Widget>) -> u32 {
        let style = Style::default();
        let ts = to_taffy(&style, self.desc.scale);
        let index = self.free.pop().unwrap_or(self.nodes.len() as u32);
        let taffy = self
            .layout
            .new_leaf_with_context(ts.clone(), index)
            .unwrap_or_else(|_| NodeId::from(u64::MAX));
        let node = Node {
            generation: 1,
            alive: true,
            parent,
            children: Vec::new(),
            widget,
            id: None,
            classes: Vec::new(),
            inline: Vec::new(),
            taffy,
            shown: style.clone(),
            style,
            anims: Vec::new(),
            playing: Vec::new(),
            due: true,
            moving: false,
            styled: false,
            taffy_style: ts,
            local: Rect::ZERO,
            rect: Rect::ZERO,
            disabled: false,
            nav: [None; 4],
            scroll: 0.0,
            screen: None,
            style_dirty: true,
            paint_dirty: true,
            paint: Vec::new(),
            awaits_fields: false,
            a11y_label: None,
            a11y_hidden: false,
        };
        if (index as usize) < self.nodes.len() {
            let generation = self.nodes[index as usize].generation;
            self.nodes[index as usize] = Node { generation, ..node };
        } else {
            self.nodes.push(node);
        }
        index
    }

    /// Gives node `i` a new layout node when it has lost its last child and its old one still
    /// lists absolutely positioned children. Taffy refreshes that list only when it lays the
    /// node out as a container, so a node left with no children would keep the removed boxes
    /// and the next layout would round them and panic: popping the only screen did this.
    fn renew_emptied_layout_node(&mut self, i: u32) {
        let old = self.nodes[i as usize].taffy;
        let stale = self.nodes[i as usize].children.is_empty()
            && self
                .layout
                .hoisted_children(old)
                .is_ok_and(|hoisted| !hoisted.is_empty());
        if !stale {
            return;
        }
        let style = self.nodes[i as usize].taffy_style.clone();
        let Ok(fresh) = self.layout.new_leaf_with_context(style, i) else {
            return;
        };
        if let Some(p) = self.nodes[i as usize].parent {
            let pt = self.nodes[p as usize].taffy;
            let at = self
                .layout
                .children(pt)
                .ok()
                .and_then(|c| c.iter().position(|c| *c == old));
            if let Some(at) = at {
                let _ = self.layout.replace_child_at_index(pt, at, fresh);
            }
        }
        let _ = self.layout.remove(old);
        self.nodes[i as usize].taffy = fresh;
    }

    fn id_of(&self, index: u32) -> UiNodeId {
        UiNodeId {
            index,
            generation: self.nodes[index as usize].generation,
        }
    }

    fn index(&self, id: UiNodeId) -> Option<u32> {
        let n = self.nodes.get(id.index as usize)?;
        (n.alive && n.generation == id.generation).then_some(id.index)
    }

    fn node(&self, id: UiNodeId) -> Option<&Node> {
        self.index(id).map(|i| &self.nodes[i as usize])
    }

    fn node_mut(&mut self, id: UiNodeId) -> Option<&mut Node> {
        let i = self.index(id)?;
        Some(&mut self.nodes[i as usize])
    }
}

/// The spatial navigation score of moving from `from` to `to` in `dir`, or `None` when `to`
/// is not in that direction. Lower is better.
pub fn nav_score(from: Rect, to: Rect, dir: Dir) -> Option<f32> {
    let (fc, tc) = (from.center(), to.center());
    let (along, across, overlap) = match dir {
        Dir::Right | Dir::Left => {
            let ahead = if dir == Dir::Right {
                tc.0 > fc.0 + 0.5
            } else {
                tc.0 < fc.0 - 0.5
            };
            if !ahead {
                return None;
            }
            let along = if dir == Dir::Right {
                (to.x - from.right()).max(0.0)
            } else {
                (from.x - to.right()).max(0.0)
            };
            let overlap = (from.bottom().min(to.bottom()) - from.y.max(to.y)).max(0.0);
            (along, (tc.1 - fc.1).abs(), overlap)
        }
        Dir::Down | Dir::Up => {
            let ahead = if dir == Dir::Down {
                tc.1 > fc.1 + 0.5
            } else {
                tc.1 < fc.1 - 0.5
            };
            if !ahead {
                return None;
            }
            let along = if dir == Dir::Down {
                (to.y - from.bottom()).max(0.0)
            } else {
                (from.y - to.bottom()).max(0.0)
            };
            let overlap = (from.right().min(to.right()) - from.x.max(to.x)).max(0.0);
            (along, (tc.0 - fc.0).abs(), overlap)
        }
    };
    Some(along + 2.0 * across - overlap)
}

/// Our style to taffy's, in pixels at `scale`.
fn to_taffy(s: &Style, scale: f32) -> taffy::Style {
    use taffy::style::{AlignContent, AlignItems, FlexWrap, GridPlacement, Position};
    let dim = |l: Length| match l {
        Length::Auto => Dimension::auto(),
        Length::Px(v) => Dimension::length(v * scale),
        Length::Percent(p) => Dimension::percent(p),
    };
    let lpa = |l: Length| match l {
        Length::Auto => LengthPercentageAuto::auto(),
        Length::Px(v) => LengthPercentageAuto::length(v * scale),
        Length::Percent(p) => LengthPercentageAuto::percent(p),
    };
    let px = |v: f32| LengthPercentage::length(v * scale);
    let pxa = |v: f32| LengthPercentageAuto::length(v * scale);
    let track = |t: &Track| match t {
        Track::Px(v) => length(v * scale),
        Track::Fr(f) => fr(*f),
        Track::Auto => taffy::GridTemplateComponent::AUTO,
    };
    let place = |p: Option<(i16, u16)>| match p {
        None => taffy::Line {
            start: GridPlacement::AUTO,
            end: GridPlacement::AUTO,
        },
        Some((start, n)) => taffy::Line {
            start: if start == 0 {
                GridPlacement::AUTO
            } else {
                line(start)
            },
            end: span(n.max(1)),
        },
    };
    taffy::Style {
        display: match s.display {
            Display::Flex => taffy::Display::Flex,
            Display::Grid => taffy::Display::Grid,
            Display::None => taffy::Display::None,
        },
        position: if s.absolute {
            Position::Absolute
        } else {
            Position::Relative
        },
        inset: taffy::Rect {
            left: lpa(s.left),
            right: lpa(s.right),
            top: lpa(s.top),
            bottom: lpa(s.bottom),
        },
        size: taffy::Size {
            width: dim(s.width),
            height: dim(s.height),
        },
        min_size: taffy::Size {
            width: lpa(s.min_width),
            height: lpa(s.min_height),
        },
        max_size: taffy::Size {
            width: lpa(s.max_width),
            height: lpa(s.max_height),
        },
        margin: taffy::Rect {
            left: pxa(s.margin.left),
            right: pxa(s.margin.right),
            top: pxa(s.margin.top),
            bottom: pxa(s.margin.bottom),
        },
        padding: taffy::Rect {
            left: px(s.padding.left),
            right: px(s.padding.right),
            top: px(s.padding.top),
            bottom: px(s.padding.bottom),
        },
        border: taffy::Rect {
            left: px(s.border_width),
            right: px(s.border_width),
            top: px(s.border_width),
            bottom: px(s.border_width),
        },
        flex_direction: match s.direction {
            FlexDirection::Row => taffy::FlexDirection::Row,
            FlexDirection::Column => taffy::FlexDirection::Column,
        },
        flex_wrap: if s.wrap {
            FlexWrap::Wrap
        } else {
            FlexWrap::NoWrap
        },
        justify_content: match s.justify {
            Justify::Start => AlignContent::START,
            Justify::Center => AlignContent::CENTER,
            Justify::End => AlignContent::END,
            Justify::SpaceBetween => AlignContent::SPACE_BETWEEN,
            Justify::SpaceAround => AlignContent::SPACE_AROUND,
        },
        align_items: match s.align_items {
            Align::Start => AlignItems::START,
            Align::Center => AlignItems::CENTER,
            Align::End => AlignItems::END,
            Align::Stretch => AlignItems::STRETCH,
        },
        gap: taffy::Size {
            width: px(s.gap),
            height: px(s.gap),
        },
        flex_grow: s.grow,
        flex_shrink: s.shrink,
        grid_template_columns: s.columns.iter().map(track).collect(),
        grid_template_rows: s.rows.iter().map(track).collect(),
        grid_column: place(s.column),
        grid_row: place(s.row),
        ..taffy::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_of_removed_nodes_give_their_slots_back() {
        let mut ui = UiTree::new(UiRootDesc {
            width: 100.0,
            height: 100.0,
            scale: 1.0,
        });
        let mut cx = ReactiveCx::new();
        let kept = cx.signal(1.0f32);
        let (_, screen) = ui.push_screen(ScreenLayer::Hud);
        for _ in 0..100 {
            let node = ui.insert(screen, Screen).unwrap();
            for _ in 0..2 {
                ui.bind(&cx, node, "value", move |cx| PropValue::Float(kept.get(cx)))
                    .unwrap();
            }
            kept.set(&mut cx, 2.0);
            ui.update(&mut cx, &UiFrameInput::default());
            ui.remove(node);
        }
        assert_eq!(ui.bindings.len(), 2);
        assert!(ui.by_signal.is_empty());
    }
}
