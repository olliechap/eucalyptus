//! A Rust port of [shadcn/ui Resizable](https://ui.shadcn.com/docs/components/resizable)
//! (react-resizable-panels), drawn with Mira spacing and color.
//!
//! A group is a row or a column of panels with a separator between each pair. The separator
//! is a 1px line in the studio's border token (Mira's `--border`, white at 10% in the dark
//! theme). The pointer target is 10px. `Handle::with_handle` draws Mira's grip on that line:
//! a 4×24 bar, fully rounded, in the same token. Dragging moves the split. Arrow keys move it
//! by 5% of the group. Home and End jump the following panel to its maximum and minimum.
//! Double-click clears a resize so that panel returns to its default size.
//!
//! The group is not mounted when it has nothing to split. The caller simply does not call
//! [`show`], and the saved sizes stay put for the next time.

use egui::{pos2, vec2, Context, CursorIcon, Id, Key, Modifiers, Pos2, Rect, Sense, Ui};

use crate::theme::{self, radius};
use crate::widgets;

/// The separator's painted thickness, in points.
const SEPARATOR: f32 = 1.0;
/// The separator's pointer target, in points. It is centered on the line.
const HIT: f32 = 10.0;
/// Mira's grip is 4×24 (`w-1` by `h-6`).
const GRIP_THICK: f32 = 4.0;
const GRIP_LONG: f32 = 24.0;
/// Arrow keys move the split by this fraction of the group.
const KEY_FRACTION: f32 = 0.05;

/// Which way the panels sit beside each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Panels in a row. The separator is a vertical line.
    Horizontal,
    /// Panels in a column. The separator is a horizontal line.
    Vertical,
}

/// A length along the group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    /// Whatever is left after the panels that have a size.
    Auto,
    /// Points.
    Px(f32),
    /// A percentage of the whole group, from 0 to 100. The separators sit between panels,
    /// so two panels at 50% share the group and the line takes a pixel from between them.
    Percent(f32),
}

/// One panel in a group. Ids are unique inside the group.
#[derive(Clone, Copy, Debug)]
pub struct Panel {
    id: Id,
    default: Size,
    min: Size,
    max: Size,
}

impl Panel {
    /// An [`Size::Auto`] panel with no minimum and no maximum below the group itself.
    pub fn new(id: impl std::hash::Hash + std::fmt::Debug) -> Self {
        Self {
            id: Id::new(id),
            default: Size::Auto,
            min: Size::Px(0.0),
            max: Size::Percent(100.0),
        }
    }

    /// The size used until someone drags the handle, and the size a double-click restores.
    pub fn default_size(mut self, size: Size) -> Self {
        self.default = size;
        self
    }

    pub fn min_size(mut self, size: Size) -> Self {
        self.min = size;
        self
    }

    pub fn max_size(mut self, size: Size) -> Self {
        self.max = size;
        self
    }
}

/// The separator between two panels.
#[derive(Clone, Copy, Debug)]
pub struct Handle {
    with_handle: bool,
}

impl Default for Handle {
    fn default() -> Self {
        Self { with_handle: false }
    }
}

impl Handle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Draw Mira's grip on the line.
    pub fn with_handle(mut self, with_handle: bool) -> Self {
        self.with_handle = with_handle;
        self
    }
}

/// Where the pointer grabs a separator, so the line stays under the cursor.
#[derive(Clone, Copy, Debug)]
struct Grab {
    handle: usize,
    /// Pointer position minus the separator's center, along the group, at the moment the
    /// drag began.
    offset: f32,
}

#[derive(Clone, Debug, Default)]
struct State {
    /// Pixel sizes a drag or a key set. A panel with no entry still uses its default.
    requested: Vec<(Id, f32)>,
    grab: Option<Grab>,
}

/// The rects from the last time [`show`] ran, so a test can see the split.
#[cfg(test)]
#[derive(Clone, Debug)]
pub struct Shown {
    /// [`Context::cumulative_pass_nr`] while the group was drawn. That counter ticks at the
    /// end of the pass, so after `run_ui` this is one behind.
    pub pass: u64,
    pub panels: Vec<Rect>,
    /// Pointer targets, one per separator. Each is [`HIT`] points thick.
    pub hits: Vec<Rect>,
}

struct Geom {
    panels: Vec<Rect>,
    /// Panel lengths along the group, in the same order as `panels`.
    sizes: Vec<f32>,
    visuals: Vec<Rect>,
    hits: Vec<Rect>,
    centers: Vec<f32>,
}

/// Lay the panels out in the space the parent still has, then run `add_contents` with one
/// rect per panel. Separators are drawn after the contents, so the grip sits on top.
pub fn show(
    ui: &mut Ui,
    id: impl Into<Id>,
    orientation: Orientation,
    panels: &[Panel],
    handles: &[Handle],
    add_contents: impl FnOnce(&mut Ui, &[Rect]),
) {
    let id = id.into();
    if panels.is_empty() {
        return;
    }
    let area = ui.available_rect_before_wrap();
    ui.advance_cursor_after_rect(area);

    let mut state = load(ui.ctx(), id);
    let preview = layout(area, orientation, panels, &state.requested);
    apply_input(ui, id, area, orientation, panels, &preview, &mut state);
    let geom = layout(area, orientation, panels, &state.requested);

    add_contents(ui, &geom.panels);
    paint(ui, id, orientation, handles, &geom);

    #[cfg(test)]
    let shown = Shown {
        pass: ui.ctx().cumulative_pass_nr(),
        panels: geom.panels,
        hits: geom.hits,
    };
    ui.ctx().data_mut(|data| {
        data.insert_persisted(id, state);
        #[cfg(test)]
        data.insert_persisted(shown_id(id), shown);
    });
}

/// The rects from the last [`show`] of `id`, if it has been shown in this context.
#[cfg(test)]
pub fn shown(ctx: &Context, id: impl Into<Id>) -> Option<Shown> {
    let id = shown_id(id.into());
    ctx.data_mut(|data| data.get_persisted(id))
}

#[cfg(test)]
fn shown_id(id: Id) -> Id {
    id.with("shown")
}

/// The separator widget's id, stable for the life of the group.
pub fn handle_id(group: impl Into<Id>, index: usize) -> Id {
    group.into().with("handle").with(index)
}

fn load(ctx: &Context, id: Id) -> State {
    ctx.data_mut(|data| data.get_persisted(id).unwrap_or_default())
}

fn handles_for(panels: usize, handles: &[Handle]) -> Vec<Handle> {
    let need = panels.saturating_sub(1);
    let mut out: Vec<Handle> = handles.iter().copied().take(need).collect();
    out.resize(need, Handle::new());
    out
}

fn paint(ui: &mut Ui, group: Id, orientation: Orientation, handles: &[Handle], geom: &Geom) {
    let color = theme::palette(ui.ctx()).border;
    let handles = handles_for(geom.panels.len(), handles);
    let cursor = match orientation {
        Orientation::Horizontal => CursorIcon::ResizeHorizontal,
        Orientation::Vertical => CursorIcon::ResizeVertical,
    };
    for (index, handle) in handles.iter().enumerate() {
        let visual = geom.visuals[index];
        let hit = geom.hits[index];
        ui.painter().rect_filled(visual, 0.0, color);
        let grip = handle.with_handle.then(|| {
            let rect = grip_rect(visual.center(), orientation);
            ui.painter().rect_filled(rect, radius::PILL, color);
            rect
        });
        let response = ui.interact(hit, handle_id(group, index), Sense::click_and_drag());
        // A click focuses the edge, the way a button does, so arrow keys resize it.
        // A drag does not: the text field in the detail keeps the keyboard, including undo.
        if response.clicked() {
            response.request_focus();
        }
        if response.has_focus() {
            ui.memory_mut(|memory| {
                memory.set_focus_lock_filter(
                    response.id,
                    egui::EventFilter {
                        horizontal_arrows: orientation == Orientation::Horizontal,
                        vertical_arrows: orientation == Orientation::Vertical,
                        ..Default::default()
                    },
                );
            });
        }
        if response.hovered() || response.dragged() || response.is_pointer_button_down_on() {
            ui.ctx().set_cursor_icon(cursor);
        }
        widgets::focus_ring(ui, &response, grip.unwrap_or(visual), radius::PILL);
    }
}

fn grip_rect(center: Pos2, orientation: Orientation) -> Rect {
    let size = match orientation {
        // The line is vertical, so the bar stands upright.
        Orientation::Horizontal => vec2(GRIP_THICK, GRIP_LONG),
        Orientation::Vertical => vec2(GRIP_LONG, GRIP_THICK),
    };
    Rect::from_center_size(center, size)
}

fn apply_input(
    ui: &Ui,
    group: Id,
    area: Rect,
    orientation: Orientation,
    panels: &[Panel],
    preview: &Geom,
    state: &mut State,
) {
    let group_len = length(area, orientation);
    for index in 0..panels.len().saturating_sub(1) {
        let id = handle_id(group, index);
        let response = ui.ctx().read_response(id);
        let focused = ui.memory(|memory| memory.has_focus(id));
        if response
            .as_ref()
            .is_some_and(|response| response.double_clicked())
        {
            forget(&mut state.requested, panels[index + 1].id);
            state.grab = None;
            continue;
        }
        if let Some(response) = response.as_ref() {
            let down = response.is_pointer_button_down_on();
            // egui withholds `dragged` until the pointer has moved past the click
            // distance. Follow from the press, or those first pixels stay as a gap.
            let following =
                down || response.dragged() || response.drag_stopped() || response.clicked();
            let ours = state.grab.is_some_and(|grab| grab.handle == index);
            if following || ours {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let pointer = coord(pointer, orientation);
                    if down && !ours {
                        state.grab = Some(Grab {
                            handle: index,
                            offset: pointer - preview.centers[index],
                        });
                    }
                    if let Some(grab) = state.grab.filter(|grab| grab.handle == index && following)
                    {
                        let center = pointer - grab.offset;
                        let next =
                            following_from_center(area, orientation, &preview.sizes, index, center);
                        // Store the size the panel actually took, so a later, larger
                        // window does not spring open to a width the drag never showed.
                        let content = content_len(group_len, panels.len());
                        let (min, max) = limits(&panels[index + 1], group_len, content);
                        remember(
                            &mut state.requested,
                            panels[index + 1].id,
                            next.clamp(min, max),
                        );
                    }
                }
                if !down {
                    state.grab = None;
                }
                if following {
                    continue;
                }
            }
        }
        if focused {
            match read_keys(ui, orientation, group_len) {
                KeyMove::None => {}
                KeyMove::Nudge(delta) => {
                    state.requested = nudge(group_len, panels, &state.requested, index, delta);
                    // begin_pass already recorded this arrow as a focus move. The handle owns it.
                    ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                }
                KeyMove::Max => {
                    state.requested = jump(group_len, panels, &state.requested, index, true);
                }
                KeyMove::Min => {
                    state.requested = jump(group_len, panels, &state.requested, index, false);
                }
            }
        }
    }
}

enum KeyMove {
    None,
    /// Points. Positive moves the separator toward the end of the group.
    Nudge(f32),
    Max,
    Min,
}

fn read_keys(ui: &Ui, orientation: Orientation, group_len: f32) -> KeyMove {
    let step = group_len * KEY_FRACTION;
    ui.input_mut(|input| {
        let nudge = match orientation {
            Orientation::Horizontal => key_pair(input, Key::ArrowLeft, Key::ArrowRight),
            Orientation::Vertical => key_pair(input, Key::ArrowUp, Key::ArrowDown),
        };
        if let Some(sign) = nudge {
            return KeyMove::Nudge(sign * step);
        }
        if input.consume_key(Modifiers::NONE, Key::Home) {
            return KeyMove::Max;
        }
        if input.consume_key(Modifiers::NONE, Key::End) {
            return KeyMove::Min;
        }
        KeyMove::None
    })
}

/// `-1` when `shrink` is pressed, `1` when `grow` is pressed. `shrink` moves the separator
/// toward the start, which grows the following panel.
fn key_pair(input: &mut egui::InputState, shrink: Key, grow: Key) -> Option<f32> {
    if input.consume_key(Modifiers::NONE, shrink) {
        Some(-1.0)
    } else if input.consume_key(Modifiers::NONE, grow) {
        Some(1.0)
    } else {
        None
    }
}

fn forget(requested: &mut Vec<(Id, f32)>, id: Id) {
    requested.retain(|(known, _)| *known != id);
}

fn remember(requested: &mut Vec<(Id, f32)>, id: Id, px: f32) {
    if let Some(slot) = requested.iter_mut().find(|(known, _)| *known == id) {
        slot.1 = px;
    } else {
        requested.push((id, px));
    }
}

fn nudge(
    group: f32,
    panels: &[Panel],
    requested: &[(Id, f32)],
    handle: usize,
    delta: f32,
) -> Vec<(Id, f32)> {
    let sizes = solve(group, panels, requested);
    let content = content_len(group, panels.len());
    let (min, max) = limits(&panels[handle + 1], group, content);
    let mut requested = requested.to_vec();
    remember(
        &mut requested,
        panels[handle + 1].id,
        (sizes[handle + 1] - delta).clamp(min, max),
    );
    requested
}

fn jump(
    group: f32,
    panels: &[Panel],
    requested: &[(Id, f32)],
    handle: usize,
    to_max: bool,
) -> Vec<(Id, f32)> {
    let content = content_len(group, panels.len());
    let (min, max) = limits(&panels[handle + 1], group, content);
    let mut requested = requested.to_vec();
    remember(
        &mut requested,
        panels[handle + 1].id,
        if to_max { max } else { min },
    );
    requested
}

/// The following panel's size when the separator's center is `center`.
fn following_from_center(
    area: Rect,
    orientation: Orientation,
    sizes: &[f32],
    handle: usize,
    center: f32,
) -> f32 {
    let end = match orientation {
        Orientation::Horizontal => area.right(),
        Orientation::Vertical => area.bottom(),
    };
    let after = handle + 1;
    let tail: f32 = sizes.iter().skip(after + 1).sum::<f32>()
        + SEPARATOR * sizes.len().saturating_sub(after + 1) as f32;
    end - (center + SEPARATOR * 0.5) - tail
}

fn layout(area: Rect, orientation: Orientation, panels: &[Panel], requested: &[(Id, f32)]) -> Geom {
    let sizes = solve(length(area, orientation), panels, requested);
    let mut cursor = match orientation {
        Orientation::Horizontal => area.left(),
        Orientation::Vertical => area.top(),
    };
    let end = match orientation {
        Orientation::Horizontal => area.right(),
        Orientation::Vertical => area.bottom(),
    };
    let mut geom = Geom {
        panels: Vec::with_capacity(panels.len()),
        sizes,
        visuals: Vec::new(),
        hits: Vec::new(),
        centers: Vec::new(),
    };
    let count = geom.sizes.len();
    for index in 0..count {
        let size = geom.sizes[index];
        let panel_end = if index + 1 == count {
            end
        } else {
            cursor + size
        };
        geom.panels.push(span(area, orientation, cursor, panel_end));
        cursor = panel_end;
        if index + 1 != count {
            let sep_end = cursor + SEPARATOR;
            let visual = span(area, orientation, cursor, sep_end);
            geom.centers.push(cursor + SEPARATOR * 0.5);
            geom.hits
                .push(hit_rect(visual, orientation).intersect(area));
            geom.visuals.push(visual);
            cursor = sep_end;
        }
    }
    geom
}

fn span(area: Rect, orientation: Orientation, start: f32, end: f32) -> Rect {
    match orientation {
        Orientation::Horizontal => {
            Rect::from_min_max(pos2(start, area.top()), pos2(end, area.bottom()))
        }
        Orientation::Vertical => {
            Rect::from_min_max(pos2(area.left(), start), pos2(area.right(), end))
        }
    }
}

fn hit_rect(visual: Rect, orientation: Orientation) -> Rect {
    let pad = (HIT - SEPARATOR) * 0.5;
    match orientation {
        Orientation::Horizontal => visual.expand2(vec2(pad, 0.0)),
        Orientation::Vertical => visual.expand2(vec2(0.0, pad)),
    }
}

fn length(area: Rect, orientation: Orientation) -> f32 {
    match orientation {
        Orientation::Horizontal => area.width(),
        Orientation::Vertical => area.height(),
    }
}

fn coord(pos: Pos2, orientation: Orientation) -> f32 {
    match orientation {
        Orientation::Horizontal => pos.x,
        Orientation::Vertical => pos.y,
    }
}

fn content_len(group: f32, panels: usize) -> f32 {
    let separators = SEPARATOR * panels.saturating_sub(1) as f32;
    (group - separators).max(0.0)
}

fn size_px(size: Size, group: f32) -> Option<f32> {
    match size {
        Size::Auto => None,
        Size::Px(px) => Some(px.max(0.0)),
        Size::Percent(percent) => Some((group * percent / 100.0).max(0.0)),
    }
}

/// Minimum and maximum for one panel. A maximum below the minimum, which happens when the
/// group is shorter than the minimum, collapses to the maximum so the panel still fits.
fn limits(panel: &Panel, group: f32, content: f32) -> (f32, f32) {
    let content = content.max(0.0);
    let mut max = size_px(panel.max, group)
        .unwrap_or(content)
        .min(content)
        .max(0.0);
    let mut min = size_px(panel.min, group).unwrap_or(0.0).max(0.0);
    if min > max {
        min = max;
    }
    max = max.max(min);
    (min, max)
}

/// Pixel size of each panel. The sizes plus the separators add up to `group`.
fn solve(group: f32, panels: &[Panel], requested: &[(Id, f32)]) -> Vec<f32> {
    let n = panels.len();
    if n == 0 {
        return Vec::new();
    }
    let group = group.max(0.0);
    let content = content_len(group, n);
    let limits: Vec<(f32, f32)> = panels
        .iter()
        .map(|panel| limits(panel, group, content))
        .collect();
    let mut sizes = vec![0.0; n];
    let mut auto = vec![false; n];
    for (index, panel) in panels.iter().enumerate() {
        let (min, max) = limits[index];
        if let Some((_, px)) = requested.iter().find(|(id, _)| *id == panel.id) {
            sizes[index] = px.clamp(min, max);
        } else if let Some(px) = size_px(panel.default, group) {
            sizes[index] = px.clamp(min, max);
        } else {
            auto[index] = true;
            sizes[index] = min;
        }
    }
    let mut rest = content - sizes.iter().sum::<f32>();
    if rest > 0.0 {
        give(&mut sizes, &mut rest, &limits, &auto);
    } else if rest < 0.0 {
        take(&mut sizes, &mut rest, &limits, &auto);
    }
    // A fraction of a point left over lands on a panel that can still move, so the rects tile.
    let order: Vec<usize> = auto
        .iter()
        .enumerate()
        .filter(|(_, flexible)| **flexible)
        .map(|(index, _)| index)
        .chain((0..n).rev())
        .collect();
    for index in order {
        let (min, max) = limits[index];
        let next = (sizes[index] + rest).clamp(min, max);
        rest -= next - sizes[index];
        sizes[index] = next;
        if rest.abs() < 0.05 {
            break;
        }
    }
    sizes
}

fn give(sizes: &mut [f32], rest: &mut f32, limits: &[(f32, f32)], auto: &[bool]) {
    for flexible_only in [true, false] {
        if *rest <= 0.05 {
            return;
        }
        loop {
            let roomy: Vec<usize> = (0..sizes.len())
                .filter(|&index| {
                    (!flexible_only || auto[index]) && sizes[index] < limits[index].1 - 0.05
                })
                .collect();
            if roomy.is_empty() {
                break;
            }
            let share = *rest / roomy.len() as f32;
            let mut moved = 0.0;
            for index in roomy {
                let add = share.min(limits[index].1 - sizes[index]).max(0.0);
                sizes[index] += add;
                moved += add;
            }
            *rest -= moved;
            if moved <= 0.05 {
                break;
            }
        }
    }
}

fn take(sizes: &mut [f32], rest: &mut f32, limits: &[(f32, f32)], auto: &[bool]) {
    for flexible_only in [true, false] {
        if *rest >= -0.05 {
            return;
        }
        for index in (0..sizes.len()).rev() {
            if *rest >= -0.05 {
                break;
            }
            if flexible_only && !auto[index] {
                continue;
            }
            let room = (sizes[index] - limits[index].0).max(0.0);
            let sub = (-*rest).min(room);
            sizes[index] -= sub;
            *rest += sub;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{vec2, Context, Pos2, Rect};

    fn main_size(rect: Rect, orientation: Orientation) -> f32 {
        match orientation {
            Orientation::Horizontal => rect.width(),
            Orientation::Vertical => rect.height(),
        }
    }

    fn detail_panels(max: f32) -> Vec<Panel> {
        vec![
            Panel::new("page"),
            Panel::new("detail")
                .default_size(Size::Px(360.0))
                .min_size(Size::Px(280.0))
                .max_size(Size::Px(max)),
        ]
    }

    fn sizes_of(group: f32, max: f32, requested: &[(Id, f32)]) -> Vec<f32> {
        solve(group, &detail_panels(max), requested)
    }

    fn detail_id() -> Id {
        Panel::new("detail").id
    }

    #[test]
    fn a_new_detail_is_360_and_the_page_keeps_the_rest() {
        let sizes = sizes_of(1000.0, 500.0, &[]);
        assert!((sizes[1] - 360.0).abs() < 0.1);
        assert!((sizes[0] + sizes[1] + SEPARATOR - 1000.0).abs() < 0.1);
    }

    #[test]
    fn the_detail_stays_between_its_minimum_and_maximum() {
        let id = detail_id();
        let wide = sizes_of(1000.0, 500.0, &[(id, 900.0)]);
        assert!((wide[1] - 500.0).abs() < 0.1, "half the window");
        let narrow = sizes_of(1000.0, 500.0, &[(id, 10.0)]);
        assert!((narrow[1] - 280.0).abs() < 0.1);
        // The group is shorter than the minimum, so the maximum wins.
        let tiny = sizes_of(400.0, 200.0, &[]);
        assert!((tiny[1] - 200.0).abs() < 0.1);
        assert!(tiny[0] >= -0.1);
    }

    #[test]
    fn arrows_move_five_percent_and_home_and_end_jump() {
        let panels = detail_panels(500.0);
        let id = detail_id();
        let nudged = nudge(1000.0, &panels, &[], 0, 50.0);
        let sizes = solve(1000.0, &panels, &nudged);
        assert!((sizes[1] - 310.0).abs() < 0.1, "right shrinks the detail");
        let nudged = nudge(1000.0, &panels, &[], 0, -50.0);
        let sizes = solve(1000.0, &panels, &nudged);
        assert!((sizes[1] - 410.0).abs() < 0.1, "left grows the detail");
        let past = nudge(1000.0, &panels, &[], 0, -10_000.0);
        let stored = past
            .iter()
            .find(|(stored_id, _)| *stored_id == id)
            .unwrap()
            .1;
        assert!(
            (stored - 500.0).abs() < 0.1,
            "a nudge past the maximum is stored at the maximum, got {stored}"
        );
        let at_max = jump(1000.0, &panels, &[], 0, true);
        assert!((solve(1000.0, &panels, &at_max)[1] - 500.0).abs() < 0.1);
        let at_min = jump(1000.0, &panels, &[], 0, false);
        assert!((solve(1000.0, &panels, &at_min)[1] - 280.0).abs() < 0.1);
        let mut dragged = vec![(id, 420.0)];
        forget(&mut dragged, id);
        assert!((solve(1000.0, &panels, &dragged)[1] - 360.0).abs() < 0.1);
    }

    #[test]
    fn three_panels_give_the_spare_room_to_the_flexible_ones() {
        let panels = [
            Panel::new("a"),
            Panel::new("b")
                .default_size(Size::Px(100.0))
                .min_size(Size::Px(50.0))
                .max_size(Size::Px(200.0)),
            Panel::new("c"),
        ];
        let sizes = solve(500.0, &panels, &[]);
        assert!((sizes[1] - 100.0).abs() < 0.1);
        assert!((sizes[0] - sizes[2]).abs() < 0.1);
        assert!((sizes.iter().sum::<f32>() + 2.0 * SEPARATOR - 500.0).abs() < 0.1);
    }

    fn run(ctx: &Context, events: Vec<egui::Event>, add: impl FnMut(&mut Ui)) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 600.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, add).textures_delta.clear();
    }

    fn show_detail(ui: &mut Ui) {
        show(
            ui,
            "group",
            Orientation::Horizontal,
            &detail_panels(500.0),
            &[Handle::new().with_handle(true)],
            |_, _| {},
        );
    }

    #[test]
    fn the_separator_is_a_one_pixel_line_with_a_ten_pixel_target() {
        let ctx = Context::default();
        run(&ctx, vec![], show_detail);
        let shown = shown(&ctx, "group").expect("laid out");
        assert_eq!(shown.pass + 1, ctx.cumulative_pass_nr());
        assert!((main_size(shown.panels[1], Orientation::Horizontal) - 360.0).abs() < 1.0);
        let gap = shown.panels[1].left() - shown.panels[0].right();
        assert!((gap - SEPARATOR).abs() < 0.1);
        assert!((shown.hits[0].width() - HIT).abs() < 0.1);
        assert!((shown.hits[0].center().x - (shown.panels[0].right() + gap * 0.5)).abs() < 0.1);
    }

    #[test]
    fn a_vertical_group_stacks_and_the_target_is_ten_points_tall() {
        let ctx = Context::default();
        run(&ctx, vec![], |ui| {
            show(
                ui,
                "column",
                Orientation::Vertical,
                &detail_panels(500.0),
                &[Handle::new().with_handle(true)],
                |_, _| {},
            );
        });
        let shown = shown(&ctx, "column").expect("laid out");
        assert!(shown.panels[1].top() > shown.panels[0].bottom());
        assert!((shown.hits[0].height() - HIT).abs() < 0.1);
        assert!((main_size(shown.panels[1], Orientation::Vertical) - 360.0).abs() < 1.0);
    }

    #[test]
    fn arrow_keys_resize_once_the_handle_is_focused() {
        let ctx = Context::default();
        run(&ctx, vec![], |ui| {
            show_detail(ui);
            ui.memory_mut(|memory| memory.request_focus(handle_id("group", 0)));
        });
        let before = shown(&ctx, "group").unwrap().panels[1].width();
        let key = egui::Event::Key {
            key: Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        run(&ctx, vec![key], show_detail);
        let after = shown(&ctx, "group").unwrap().panels[1].width();
        assert!(
            (after - before - 50.0).abs() < 1.5,
            "left grows the detail by 5% of the 1000-point group, before {before} after {after}"
        );
    }

    #[test]
    fn an_arrow_resizes_and_stays_on_the_handle() {
        let ctx = Context::default();
        let show = |ui: &mut Ui| {
            // A focusable control to the left, which an arrow would otherwise jump to.
            ui.interact(
                Rect::from_min_size(Pos2::ZERO, vec2(40.0, 40.0)),
                Id::new("left"),
                Sense::click(),
            );
            show_detail(ui);
        };
        run(&ctx, vec![], |ui| {
            show(ui);
            ui.memory_mut(|memory| memory.request_focus(handle_id("group", 0)));
        });
        let before = shown(&ctx, "group").unwrap().panels[1].width();
        let key = egui::Event::Key {
            key: Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        run(&ctx, vec![key], show);
        let after = shown(&ctx, "group").unwrap().panels[1].width();
        assert!((after - before - 50.0).abs() < 1.5);
        assert!(ctx.memory(|memory| memory.has_focus(handle_id("group", 0))));
    }

    #[test]
    fn dragging_the_handle_moves_the_split_and_double_click_restores_it() {
        let ctx = Context::default();
        run(&ctx, vec![], show_detail);
        let hit = shown(&ctx, "group").unwrap().hits[0];
        let start = hit.center();
        // Move left by 40 points: the detail grows by 40.
        let end = pos2(start.x - 40.0, start.y);
        let press = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(
            &ctx,
            vec![egui::Event::PointerMoved(start), press(start, true)],
            show_detail,
        );
        run(&ctx, vec![egui::Event::PointerMoved(end)], show_detail);
        let dragged = shown(&ctx, "group").unwrap().panels[1].width();
        assert!(
            (dragged - 400.0).abs() < 2.0,
            "the detail follows the pointer, got {dragged}"
        );
        // Release the drag. A 40-point move is not a click, so the restore is its own gesture.
        let hit = shown(&ctx, "group").unwrap().hits[0].center();
        run(
            &ctx,
            vec![egui::Event::PointerMoved(hit), press(hit, false)],
            show_detail,
        );
        // Two clicks on the handle, in one frame and on the same point, are the double-click.
        let hit = shown(&ctx, "group").unwrap().hits[0].center();
        run(
            &ctx,
            vec![
                egui::Event::PointerMoved(hit),
                press(hit, true),
                press(hit, false),
                press(hit, true),
                press(hit, false),
            ],
            show_detail,
        );
        let restored = shown(&ctx, "group").unwrap().panels[1].width();
        assert!(
            (restored - 360.0).abs() < 1.5,
            "double-click restores 360, got {restored}"
        );
    }

    #[test]
    fn the_split_follows_the_press_and_a_drag_leaves_focus_alone() {
        let ctx = Context::default();
        let show = |ui: &mut Ui| {
            let _ = ui.button("field");
            show_detail(ui);
        };
        run(&ctx, vec![], |ui| {
            ui.button("field").request_focus();
            show_detail(ui);
        });
        let field = ctx.memory(|memory| memory.focused()).expect("the field");
        let start = shown(&ctx, "group").unwrap().hits[0].center();
        let press = |pos: Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        run(
            &ctx,
            vec![egui::Event::PointerMoved(start), press(start, true)],
            show,
        );
        // Four points is inside egui's click distance, so this is not a drag yet.
        let early_at = pos2(start.x - 4.0, start.y);
        run(&ctx, vec![egui::Event::PointerMoved(early_at)], show);
        let early = shown(&ctx, "group").unwrap().panels[1].width();
        assert!(
            (early - 364.0).abs() < 1.5,
            "the split moves before the gesture counts as a drag, got {early}"
        );
        let end = pos2(start.x - 24.0, start.y);
        run(&ctx, vec![egui::Event::PointerMoved(end)], show);
        let dragged = shown(&ctx, "group").unwrap().panels[1].width();
        assert!(
            (dragged - 384.0).abs() < 1.5,
            "the split stays under the pointer, got {dragged}"
        );
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(field),
            "dragging the edge leaves the keyboard where it was"
        );
    }

    #[test]
    fn unmounting_keeps_the_size_for_the_next_show() {
        let ctx = Context::default();
        run(&ctx, vec![], |ui| {
            show(
                ui,
                "keep",
                Orientation::Horizontal,
                &detail_panels(500.0),
                &[Handle::new()],
                |_, _| {},
            );
            ui.memory_mut(|memory| memory.request_focus(handle_id("keep", 0)));
        });
        let key = egui::Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        run(&ctx, vec![key], |ui| {
            show(
                ui,
                "keep",
                Orientation::Horizontal,
                &detail_panels(500.0),
                &[Handle::new()],
                |_, _| {},
            );
        });
        let shrunk = shown(&ctx, "keep").unwrap().panels[1].width();
        assert!((shrunk - 310.0).abs() < 1.5);
        // A frame that does not mount the group leaves the saved size alone.
        run(&ctx, vec![], |_| {});
        run(&ctx, vec![], |ui| {
            show(
                ui,
                "keep",
                Orientation::Horizontal,
                &detail_panels(500.0),
                &[Handle::new()],
                |_, _| {},
            );
        });
        let again = shown(&ctx, "keep").unwrap().panels[1].width();
        assert!((again - shrunk).abs() < 0.1);
    }
}
