//! World: the level editor. A level opens in the GPU viewport with its outliner; the Preview tab
//! shows one mesh at its real size, in 3D or side-on 2D, and the Map tab maps the cells the
//! game's world has on disk.

use std::collections::{BTreeMap, HashSet};

mod level;
mod outline;
mod tools;
mod view;

use egui::{
    pos2, vec2, Align, Align2, Color32, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder,
    Vec2,
};
use mer_asset_pipeline::AssetKind;
use mer_editor_world::outliner::Outliner;
use mer_editor_world::{LevelPath, WorldEdit};

pub(crate) use level::{selected as selected_actors, Level, Tool};

use crate::icons::{self, Icon};
use crate::pages::content::{self, game_of, in_scope, is_guid, paint_tree_row, root_label};
use crate::pages::content::{Row, Tree};
use crate::shell::{self, Planned};
use crate::studio::Studio;
use crate::theme::{self, radius, size};
use crate::viewport::{load_mesh, metres, LoadedMesh, MeshView, Projection, Scale};
use crate::widgets::{self, Tone};

/// What the page shows beside the outliner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    /// The open level.
    #[default]
    Level,
    Preview,
    Map,
}

#[derive(Default)]
pub struct State {
    pub view: MeshView,
    /// The mesh in view, relative to the project root.
    pub path: Option<String>,
    pub tab: Tab,
    /// Narrows the mesh list.
    pub filter: String,
    /// List every game's meshes, not only the active game's and the shared engine's.
    pub all_games: bool,
    mesh: Option<(String, Result<LoadedMesh, String>)>,
    /// Mesh folders opened or closed against their default.
    flipped: HashSet<String>,
    list: Option<MeshList>,
    cells: Option<Cells>,
    /// The world and level the map shows.
    map: Option<(String, String)>,
    /// The level being edited.
    pub level: Option<Level>,
    /// The studio window's GPU device, for the level viewport. None in tests.
    pub device: Option<mer_rhi::Device>,
    pub nav: view::Nav,
    pub outliner: Outliner,
    /// The outliner's search line.
    pub search: String,
    /// The outliner row a shift-click extends from.
    anchor: Option<usize>,
    /// Actors copied with Ctrl C, as level text.
    pub clipboard: Option<String>,
    /// Levels on disk, by project scan.
    levels: Option<(u64, Vec<LevelPath>)>,
    /// Counts opened levels, so each has its own undo history.
    serial: u64,
    /// The New level form, while it is open.
    new_level: Option<NewLevel>,
    /// Where the level view was drawn last frame.
    pub(crate) view_rect: Option<Rect>,
    /// A gizmo drag in progress.
    pub(crate) drag: Option<tools::ToolDrag>,
    /// A paint stroke in progress.
    pub(crate) stroke: Option<tools::PaintStroke>,
    /// Where a marquee drag in the viewport started.
    marquee: Option<egui::Pos2>,
    /// The selected actor the outliner last scrolled to.
    revealed: Option<u64>,
    /// The outliner rows on screen last frame.
    outliner_rows: std::ops::Range<usize>,
}

/// A mesh dragged from Content, dropped in the level view to place it.
#[derive(Clone, Debug)]
pub(crate) struct PlaceAsset(pub String);

/// The New level form.
#[derive(Clone, Debug, Default)]
struct NewLevel {
    world: String,
    level: String,
    /// In the active game's folder rather than `engine/content`.
    in_game: bool,
}

impl State {
    pub(crate) fn mesh(&mut self, root: &std::path::Path) -> Option<&LoadedMesh> {
        let path = self.path.clone()?;
        if self.mesh.as_ref().is_none_or(|(loaded, _)| *loaded != path) {
            self.mesh = Some((path.clone(), load_mesh(root, &path)));
        }
        self.mesh.as_ref()?.1.as_ref().ok()
    }
}

/// The meshes in scope and their folders, rebuilt when the scan or the scope changes.
struct MeshList {
    key: (u64, usize, Option<String>),
    /// Indices into `project.assets`.
    meshes: Vec<usize>,
    tree: Tree,
}

/// The cells each world of the active game has on disk, from
/// `world/<world>/cells/<level>/<x>_<y>/` (world-partition).
struct Cells {
    key: (u64, usize, Option<String>),
    /// By world folder, then level.
    worlds: BTreeMap<String, BTreeMap<String, Vec<Cell>>>,
}

/// One cell folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
    /// The cell's folder, relative to the project root.
    pub path: String,
    pub files: usize,
    /// One-file-per-actor files, named by their entity GUID.
    pub actors: usize,
}

/// Where a path sits in a world: (world folder, level, cell x, cell y, cell folder).
pub fn cell_of(path: &str) -> Option<(String, String, i32, i32, String)> {
    let segments: Vec<&str> = path.split('/').collect();
    let world = segments.iter().position(|segment| *segment == "world")?;
    if segments.get(world + 2) != Some(&"cells") || segments.len() <= world + 5 {
        return None;
    }
    let mut coords = segments[world + 4].split('_');
    let x = coords.next()?.parse().ok()?;
    let y = coords.next()?.parse().ok()?;
    Some((
        segments[..=world + 1].join("/"),
        segments[world + 3].to_string(),
        x,
        y,
        segments[..=world + 4].join("/"),
    ))
}

const TOOLS_LATER: &str = "Open a level first: the tools move actors in the open level.";
const MEASURE_LATER: &str = "Measure. A measuring tool in the viewport comes later; agents measure with world_editor_measure meanwhile.";
const SPRITES_LATER: &str = "Pixel-true sprites in the 2D view arrive with 2D levels. Content shows each sprite at 1:1 meanwhile.";
const ROW: f32 = 28.0;

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    update_list(studio);
    if studio.world.path.is_none() {
        studio.world.path = first_mesh(studio);
    }
    let editing = studio.world.tab == Tab::Level && studio.world.level.is_some();
    if editing {
        view::shortcuts(ui.ctx(), studio);
    }

    shell::header(
        ui,
        "World",
        "Build levels: place, move and light actors. Preview meshes at real size and map the cells.",
        |ui| {
            play_menu(ui);
            crate::dock::menu(ui, studio, "world");
            if widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "New level")
                .on_hover_text("Start an empty level in a world folder")
                .clicked()
            {
                studio.world.new_level = Some(NewLevel {
                    world: "main".into(),
                    level: "level".into(),
                    in_game: studio.game().is_some(),
                });
            }
            ui.add_space(6.0);
            ui.add_enabled_ui(false, |ui| ruler_button(ui, MEASURE_LATER));
            let current = studio.world.level.as_ref().map(|l| l.tool);
            ui.add_enabled_ui(editing, |ui| {
                for (tool, icon, name) in [
                    (Tool::Place, Icon::Leaf, "Place (P): click or paint the Content mesh or a shape onto surfaces"),
                    (Tool::Scale, Icon::Scale, "Scale (R)"),
                    (Tool::Rotate, Icon::Refresh, "Rotate (E)"),
                    (Tool::Move, Icon::Move, "Move (W)"),
                    (Tool::Select, Icon::Cursor, "Select (Q)"),
                ] {
                    let tip = if editing {
                        name.to_string()
                    } else {
                        format!("{name}. {TOOLS_LATER}")
                    };
                    if tool_button(ui, icon, &tip, editing && current == Some(tool)).clicked() {
                        if let Some(level) = studio.world.level.as_mut() {
                            level.tool = tool;
                        }
                    }
                }
            });
        },
    );

    crate::dock::show(ui, studio, "world");
    new_level_form(ui.ctx(), studio);
}

/// A tool button that shows when its tool is on.
fn tool_button(ui: &mut Ui, icon: Icon, tooltip: &str, on: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let hovered = response.hovered() && ui.is_enabled();
    if on {
        ui.painter()
            .rect_filled(rect, radius::CONTROL, p.accent_soft);
    } else if hovered {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    let color = if on {
        p.accent
    } else if hovered {
        p.text
    } else {
        p.text2
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(17.0)),
        icon,
        color,
    );
    response
        .on_hover_text(tooltip)
        .on_disabled_hover_text(tooltip)
}

/// The viewport panel: the Level, Preview and Map switch, then the level, the mesh preview or
/// the world map.
pub(crate) fn viewport(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let area = ui.available_rect_before_wrap();
    let bar = Rect::from_min_size(area.min, vec2(area.width(), 32.0));
    let view = Rect::from_min_max(pos2(area.left(), bar.bottom() + 10.0), area.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(bar));
    toolbar(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(view));
    match studio.world.tab {
        Tab::Level => view::show(&mut child, studio),
        Tab::Preview => preview(&mut child, studio, &p),
        Tab::Map => map(&mut child, studio),
    }
    ui.allocate_rect(area, Sense::hover());
}

/// The outliner panel: the level's actors, or the meshes to preview.
pub(crate) fn outliner(ui: &mut Ui, studio: &mut Studio) {
    if studio.world.tab == Tab::Level {
        outline::show(ui, studio);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("world_outliner")
        .auto_shrink([false, false])
        .show(ui, |ui| outline(ui, studio));
}

/// The active game's first mesh, else the first in scope.
fn first_mesh(studio: &Studio) -> Option<String> {
    let list = studio.world.list.as_ref()?;
    let assets = &studio.project.assets;
    let game = studio.game();
    list.meshes
        .iter()
        .map(|index| &assets[*index].path)
        .find(|path| game.is_some() && game_of(path) == game)
        .or_else(|| list.meshes.first().map(|index| &assets[*index].path))
        .cloned()
}

fn scope_game(studio: &Studio) -> Option<String> {
    if studio.world.all_games {
        None
    } else {
        studio.game().map(str::to_string)
    }
}

fn update_list(studio: &mut Studio) {
    let key = (
        studio.project.generation,
        studio.project.assets.len(),
        scope_game(studio),
    );
    if studio
        .world
        .list
        .as_ref()
        .is_some_and(|list| list.key == key)
    {
        return;
    }
    let assets = &studio.project.assets;
    let meshes: Vec<usize> = assets
        .iter()
        .enumerate()
        .filter(|(_, asset)| asset.kind == AssetKind::Mesh)
        .filter(|(_, asset)| in_scope(&asset.path, key.2.as_deref()))
        .map(|(index, _)| index)
        .collect();
    let tree = Tree::build(
        meshes
            .iter()
            .map(|index| (*index, assets[*index].path.as_str())),
    );
    // A mesh from a game that is no longer in scope gives way to one that is.
    if studio
        .world
        .path
        .as_deref()
        .is_some_and(|path| !in_scope(path, key.2.as_deref()))
    {
        studio.world.path = None;
    }
    studio.world.list = Some(MeshList { key, meshes, tree });
}

/// Play, with every way to play listed and what each waits on.
fn play_menu(ui: &mut Ui) {
    let response = widgets::button(ui, Tone::Primary, Some(Icon::Play), "Play")
        .on_hover_text("Ways to play, and when each arrives");
    egui::Popup::menu(&response)
        .width(320.0)
        .show(|ui| {
            ui.set_min_width(320.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            widgets::section(ui, "PLAY IN THE STUDIO");
            ui.add_space(2.0);
            let runtime = "the game runtime hosted in the studio";
            let network = "multi-client Play with network conditions, and a network debug view";
            menu_row(ui, Icon::Play, "Standalone", "P2", runtime);
            menu_row(ui, Icon::People, "Listen server + 2 clients", "P3", network);
            menu_row(ui, Icon::Signal, "Dedicated server + 2 clients", "P3", network);
            menu_row(ui, Icon::Signal, "Network conditions...", "P3", network);
            ui.add_space(4.0);
            widgets::divider(ui);
            ui.add_space(4.0);
            menu_row(ui, Icon::Refresh, "Open a replay...", "P6", "replays in World");
            ui.add_space(6.0);
            let p = theme::palette(ui.ctx());
            // A left-aligned layout, so the menu's justified layout does not stretch the words.
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                widgets::paragraph(
                    ui,
                    "None of these run yet. Until Play arrives, the game runs from its own folder outside the studio.",
                    p.text3,
                );
            });
        });
}

/// A menu entry that cannot be used yet, with its phase.
fn menu_row(ui: &mut Ui, icon: Icon, label: &str, phase: &str, needs: &str) {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 12.0, rect.center().y), Vec2::splat(15.0)),
        icon,
        p.text3,
    );
    ui.painter().text(
        pos2(rect.left() + 28.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::body(size::SMALL + 0.5),
        p.text3,
    );
    phase_tag(ui, pos2(rect.right() - 4.0, rect.center().y), phase);
    response.on_hover_text(format!("Arrives in {phase} with {needs}."));
}

/// A small "P3" tag ending at `right_center`.
fn phase_tag(ui: &Ui, right_center: egui::Pos2, phase: &str) {
    let p = theme::palette(ui.ctx());
    let galley = ui
        .painter()
        .layout_no_wrap(phase.to_string(), theme::strong(size::TINY), p.text2);
    let rect = Rect::from_min_max(
        right_center - vec2(galley.size().x + 14.0, 10.0),
        right_center + vec2(0.0, 10.0),
    );
    ui.painter().rect_filled(rect, radius::PILL, p.raised);
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, p.text2);
}

/// A disabled ruler button for the Measure tool.
fn ruler_button(ui: &mut Ui, tooltip: &str) {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let r = Rect::from_center_size(rect.center(), vec2(19.0, 8.0));
    let stroke = Stroke::new(1.6, p.text2);
    let painter = ui.painter();
    // A ruler turned a little, with ticks along its top edge.
    let angle = egui::emath::Rot2::from_angle(-0.6);
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ]
    .map(|corner| rect.center() + angle * (corner - rect.center()))
    .to_vec();
    painter.add(egui::Shape::closed_line(corners, stroke));
    for i in 1..5 {
        let x = r.left() + i as f32 * r.width() / 5.0;
        let long = if i % 2 == 0 { 3.5 } else { 2.0 };
        let a = rect.center() + angle * (pos2(x, r.top()) - rect.center());
        let b = rect.center() + angle * (pos2(x, r.top() + long) - rect.center());
        painter.line_segment([a, b], stroke);
    }
    response.on_disabled_hover_text(tooltip);
}

/// Level, Preview or Map on the left; the level's or the preview's controls beside it.
fn toolbar(ui: &mut Ui, studio: &mut Studio) {
    ui.horizontal_centered(|ui| {
        let mut tab = studio.world.tab;
        if widgets::segmented(
            ui,
            &mut tab,
            &[
                (Tab::Level, "Level"),
                (Tab::Preview, "Preview"),
                (Tab::Map, "Map"),
            ],
        ) {
            studio.world.tab = tab;
        }
        if tab == Tab::Level {
            ui.add_space(8.0);
            view::toolbar(ui, studio);
            return;
        }
        if tab != Tab::Preview {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let view = &mut studio.world.view;
            let mut scale = view.scale;
            if widgets::segmented(
                ui,
                &mut scale,
                &[(Scale::Fit, "Fit to view"), (Scale::Real, "Real size")],
            ) {
                view.scale = scale;
                view.reset();
            }
            ui.add_space(6.0);
            let mut projection = view.projection;
            if widgets::segmented(
                ui,
                &mut projection,
                &[(Projection::Orbit, "3D"), (Projection::Side, "2D side-on")],
            ) {
                view.projection = projection;
            }
        });
    });
}

fn preview(ui: &mut Ui, studio: &mut Studio, p: &theme::Palette) {
    let root = studio.root().clone();
    let state = &mut studio.world;
    let mesh = state.mesh(&root).cloned();
    let error = state
        .mesh
        .as_ref()
        .and_then(|(_, result)| result.as_ref().err().cloned());
    let rounded = Frame::new()
        .corner_radius(14)
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::ZERO);
    rounded.show(ui, |ui| {
        let inner = ui.available_rect_before_wrap();
        let response = state.view.show(ui, inner, mesh.as_ref(), p);
        let painter = ui.painter_at(inner);
        let chip = |at: egui::Pos2, align_right: bool, text: &str| {
            let galley = painter.layout_no_wrap(text.to_string(), theme::body(size::TINY), p.text2);
            let size = galley.size() + vec2(16.0, 8.0);
            let min = if align_right {
                at - vec2(size.x, 0.0)
            } else {
                at
            };
            let rect = Rect::from_min_size(min, size);
            painter.rect_filled(rect, 255, p.surface.gamma_multiply(0.85));
            painter.galley(rect.min + vec2(8.0, 4.0), galley, p.text2);
            (rect.left() - 6.0, rect.right() + 6.0)
        };
        let side = state.view.projection == Projection::Side;
        let real =
            state.view.scale == Scale::Real && mesh.as_ref().is_some_and(|m| m.bounds.is_some());
        let (_, x) = chip(
            inner.min + vec2(12.0, 12.0),
            false,
            if side {
                "Orthographic, side-on"
            } else {
                "Perspective"
            },
        );
        chip(pos2(x, inner.top() + 12.0), false, "CPU preview");
        let mut right = inner.right_top() + vec2(-12.0, 12.0);
        if !real {
            chip(right, true, "Fitted to view, not to scale");
        } else {
            if let Some(step) = state.view.grid_step {
                let (left, _) = chip(right, true, &format!("Grid squares: {}", metres(step)));
                right.x = left;
            }
            if let Some(per_unit) = state.view.pixels_per_unit.filter(|_| side) {
                chip(right, true, &format!("1 px = {}", metres(1.0 / per_unit)));
            }
        }
        painter.text(
            inner.center_bottom() + vec2(0.0, -16.0),
            Align2::CENTER_BOTTOM,
            if side {
                "Drag to pan · scroll to zoom · double-click to frame"
            } else {
                "Drag to orbit · scroll to zoom · double-click to reset"
            },
            theme::body(size::TINY),
            p.text3,
        );
        if let Some(error) = &error {
            painter.text(
                inner.center(),
                Align2::CENTER_CENTER,
                format!("This mesh did not load: {error}"),
                theme::body(size::SMALL),
                p.danger,
            );
        } else if mesh.is_none() {
            painter.text(
                inner.center(),
                Align2::CENTER_CENTER,
                "No meshes here yet",
                theme::body(size::BODY),
                p.text3,
            );
        }
        response.on_hover_cursor(if side {
            egui::CursorIcon::Move
        } else {
            egui::CursorIcon::Grab
        });
    });
}

fn outline(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.spacing_mut().item_spacing.y = 2.0;
    widgets::section(ui, "LEVEL");
    ui.add_space(2.0);
    widgets::paragraph(
        ui,
        "No level yet. The outliner fills in when levels exist (P2).",
        p.text3,
    );
    ui.add_space(14.0);
    let count = studio
        .world
        .list
        .as_ref()
        .map_or(0, |list| list.meshes.len());
    widgets::section(ui, &format!("MESHES  {}", content::thousands(count)));
    ui.add_space(6.0);
    let width = ui.available_width();
    widgets::search_field(ui, &mut studio.world.filter, "Filter meshes", width);
    ui.add_space(6.0);
    let game = studio.game().map(str::to_string);
    let mut all = studio.world.all_games;
    let this = game.as_deref().unwrap_or("This game");
    if widgets::segmented(ui, &mut all, &[(false, this), (true, "All games")]) {
        studio.world.all_games = all;
    }
    ui.add_space(8.0);
    let Some(list) = studio.world.list.take() else {
        return;
    };
    let filter = studio.world.filter.trim().to_string();
    if filter.is_empty() {
        mesh_tree(ui, studio, &list);
    } else {
        mesh_matches(ui, studio, &list, &filter);
    }
    if list.meshes.is_empty() {
        widgets::paragraph(ui, "Add a .gltf file to see it here.", p.text3);
    }
    studio.world.list = Some(list);
}

/// The meshes by folder, virtualised.
fn mesh_tree(ui: &mut Ui, studio: &mut Studio, list: &MeshList) {
    let p = studio.palette;
    let tree = &list.tree;
    let rows = tree.rows(&studio.world.flipped, true);
    let assets = &studio.project.assets;
    let mut pick = None;
    let mut toggle = None;
    egui::ScrollArea::vertical()
        .id_salt("world-meshes")
        .auto_shrink([false, false])
        .show_rows(ui, ROW, rows.len(), |ui, range| {
            for row in &rows[range] {
                match *row {
                    Row::Folder { depth, first, last } => {
                        let node = &tree.nodes[last];
                        let (rect, response) = widgets::row(ui, ROW, false);
                        let open = tree.is_open(last, &studio.world.flipped);
                        let icon = if depth == 0 && node.is_game() {
                            Icon::World
                        } else if depth == 0 && node.path == "engine" {
                            Icon::Engine
                        } else {
                            Icon::Folder
                        };
                        let label = root_label(tree, first, last);
                        paint_tree_row(
                            ui,
                            rect,
                            depth,
                            Some(open),
                            icon,
                            &label,
                            node.total,
                            false,
                            &p,
                        );
                        if response.on_hover_text(&node.path).clicked() {
                            toggle = Some(last);
                        }
                    }
                    Row::File { depth, item, via } => {
                        let path = &assets[item].path;
                        let selected = studio.world.path.as_deref() == Some(path.as_str());
                        let (rect, response) = widgets::row(ui, ROW, selected);
                        let name = assets[item].name();
                        let label = match via {
                            Some((first, last)) => format!("{} / {name}", tree.label(first, last)),
                            None => name.to_string(),
                        };
                        mesh_row(ui, rect, depth, &label, selected, &p);
                        if response.on_hover_text(path).clicked() {
                            pick = Some(path.clone());
                        }
                    }
                }
            }
        });
    if let Some(node) = toggle {
        tree.toggle(node, &mut studio.world.flipped);
    }
    if let Some(path) = pick {
        select(studio, path);
    }
}

/// Meshes whose path matches the filter, each with its folder.
fn mesh_matches(ui: &mut Ui, studio: &mut Studio, list: &MeshList, filter: &str) {
    let p = studio.palette;
    let assets = &studio.project.assets;
    let found: Vec<usize> = list
        .meshes
        .iter()
        .copied()
        .filter(|index| shell::matches(&assets[*index].path, filter))
        .collect();
    if found.is_empty() {
        widgets::paragraph(ui, "No mesh matches.", p.text3);
        return;
    }
    let mut pick = None;
    egui::ScrollArea::vertical()
        .id_salt("world-mesh-matches")
        .auto_shrink([false, false])
        .show_rows(ui, 40.0, found.len(), |ui, range| {
            for index in &found[range] {
                let asset = &assets[*index];
                let selected = studio.world.path.as_deref() == Some(asset.path.as_str());
                let (rect, response) = widgets::row(ui, 40.0, selected);
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        pos2(rect.left() + 14.0, rect.center().y),
                        Vec2::splat(15.0),
                    ),
                    Icon::Mesh,
                    if selected { p.accent } else { p.text2 },
                );
                let width = rect.width() - 40.0;
                let name = content::middle_truncated(
                    ui.painter(),
                    asset.name(),
                    theme::body(size::SMALL + 0.5),
                    p.text,
                    width,
                );
                ui.painter()
                    .galley(pos2(rect.left() + 30.0, rect.top() + 4.0), name, p.text);
                let folder = content::middle_truncated(
                    ui.painter(),
                    asset.folder(),
                    theme::body(size::TINY),
                    p.text3,
                    width,
                );
                ui.painter()
                    .galley(pos2(rect.left() + 30.0, rect.top() + 22.0), folder, p.text3);
                if response.on_hover_text(&asset.path).clicked() {
                    pick = Some(asset.path.clone());
                }
            }
        });
    if let Some(path) = pick {
        select(studio, path);
    }
}

pub(crate) fn select(studio: &mut Studio, path: String) {
    studio.run(crate::studio::Command::Edit(
        "selection.set".into(),
        serde_json::json!({"items": [{"kind": "asset", "path": path}]}),
    ));
    use mer_editor_world::placement::Source;
    let source = Source::parse(&path).unwrap_or_else(|| Source::Mesh(path.clone()));
    let prefab = matches!(source, Source::Prefab(_));
    // With a level open the asset becomes what the Place tool places; otherwise a mesh previews.
    match studio.world.level.as_mut() {
        Some(level) => level.place.source = source,
        None if prefab => return,
        None => studio.world.tab = Tab::Preview,
    }
    if !prefab {
        studio.world.view.reset();
        studio.world.path = Some(path);
    }
}

fn mesh_row(ui: &Ui, rect: Rect, depth: usize, label: &str, selected: bool, p: &theme::Palette) {
    let x = rect.left() + 4.0 + depth as f32 * 12.0;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(x + 25.0, rect.center().y), Vec2::splat(14.0)),
        Icon::Mesh,
        if selected { p.accent } else { p.text2 },
    );
    let galley = content::middle_truncated(
        ui.painter(),
        label,
        theme::body(size::SMALL + 0.5),
        if selected { p.text } else { p.text2 },
        (rect.right() - x - 46.0).max(20.0),
    );
    ui.painter().galley(
        pos2(x + 38.0, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
}

fn update_cells(studio: &mut Studio) {
    let game = studio.game().map(str::to_string);
    let key = (
        studio.project.generation,
        studio.project.assets.len(),
        game.clone(),
    );
    if studio
        .world
        .cells
        .as_ref()
        .is_some_and(|cells| cells.key == key)
    {
        return;
    }
    let mut found: BTreeMap<String, BTreeMap<String, BTreeMap<String, Cell>>> = BTreeMap::new();
    for asset in &studio.project.assets {
        if game.is_some() && game_of(&asset.path) != game.as_deref() {
            continue;
        }
        let Some((world, level, x, y, folder)) = cell_of(&asset.path) else {
            continue;
        };
        let cell = found
            .entry(world)
            .or_default()
            .entry(level)
            .or_default()
            .entry(folder.clone())
            .or_insert(Cell {
                x,
                y,
                path: folder,
                files: 0,
                actors: 0,
            });
        cell.files += 1;
        let stem = asset.name().split('.').next().unwrap_or("");
        cell.actors += usize::from(is_guid(stem));
    }
    let worlds = found
        .into_iter()
        .map(|(world, levels)| {
            let levels = levels
                .into_iter()
                .map(|(level, cells)| (level, cells.into_values().collect()))
                .collect();
            (world, levels)
        })
        .collect();
    studio.world.cells = Some(Cells { key, worlds });
}

/// The map: the world's cells from disk, then what the map gains in later phases.
fn map(ui: &mut Ui, studio: &mut Studio) {
    update_cells(studio);
    let mut file = None;
    egui::ScrollArea::vertical()
        .id_salt("world-map")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            world_map(ui, studio, &mut file);
            plans(ui, &mut file);
            ui.add_space(20.0);
        });
    if let Some((title, intent)) = file {
        shell::file_task(studio, &title, &intent);
    }
}

const WORLD_MAP: Planned<'static> = Planned {
    icon: Icon::Map,
    title: "World map",
    body: "The whole world from its index: every cell, the loaded editing region, data layers and bookmarks, with Ctrl K finding places.",
    phase: "P4",
    needs: "world-partition v2 and the world index from world-editor v2",
    controls: &["Load region", "Layers", "Bookmarks"],
};

fn world_map(ui: &mut Ui, studio: &mut Studio, file: &mut Option<(String, String)>) {
    let p = studio.palette;
    let game = studio.game().unwrap_or("this project").to_string();
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        plan_heading(ui, &WORLD_MAP, file);
        ui.add_space(10.0);
        let Some(cells) = studio.world.cells.as_ref() else {
            return;
        };
        if cells.worlds.is_empty() {
            widgets::paragraph(
                ui,
                &format!("No world cells in {game} yet. A world's cells live in world/<world>/cells/<level>/<x>_<y>/ (world-partition); they show here from disk when they exist."),
                p.text3,
            );
            return;
        }
        let chosen = studio
            .world
            .map
            .clone()
            .filter(|(world, level)| {
                cells
                    .worlds
                    .get(world)
                    .is_some_and(|levels| levels.contains_key(level))
            })
            .or_else(|| {
                let (world, levels) = cells.worlds.iter().next()?;
                Some((world.clone(), levels.keys().next()?.clone()))
            });
        let Some((world, level)) = chosen else {
            return;
        };
        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (name, levels) in &cells.worlds {
                for at in levels.keys() {
                    let on = *name == world && *at == level;
                    let short = name.rsplit('/').next().unwrap_or(name);
                    if widgets::chip(ui, &format!("{short} · {at}"), on)
                        .on_hover_text(name)
                        .clicked()
                    {
                        pick = Some((name.clone(), at.clone()));
                    }
                }
            }
        });
        let list = &cells.worlds[&world][&level];
        let files: usize = list.iter().map(|cell| cell.files).sum();
        let actors: usize = list.iter().map(|cell| cell.actors).sum();
        ui.add_space(4.0);
        widgets::text(
            ui,
            &format!(
                "{} cells on disk at {level} · {} actor files · {} files. Click a cell to open its files in Content.",
                content::thousands(list.len()),
                content::thousands(actors),
                content::thousands(files)
            ),
            size::SMALL,
            p.text2,
        );
        ui.add_space(6.0);
        if let Some(path) = cell_grid(ui, list, &p) {
            content::open_folder(studio, &path);
        }
        if let Some(choice) = pick {
            studio.world.map = Some(choice);
        }
    });
}

/// The cells as squares at their grid coordinates, north up. Returns a clicked cell's folder.
fn cell_grid(ui: &mut Ui, cells: &[Cell], p: &theme::Palette) -> Option<String> {
    let (min_x, max_x) = cells.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| {
        (lo.min(c.x), hi.max(c.x))
    });
    let (min_y, max_y) = cells.iter().fold((i32::MAX, i32::MIN), |(lo, hi), c| {
        (lo.min(c.y), hi.max(c.y))
    });
    let columns = (max_x - min_x + 1).max(1) as f32;
    let rows = (max_y - min_y + 1).max(1) as f32;
    let width = ui.available_width();
    let cell = (width / columns).min(360.0 / rows).clamp(3.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, cell * rows + 8.0), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, radius::CONTROL, p.raised);
    let origin = pos2(rect.center().x - cell * columns / 2.0, rect.top() + 4.0);
    let most = cells.iter().map(|c| c.files).max().unwrap_or(1).max(1) as f32;
    let mut hovered = None;
    for c in cells {
        let min = origin + vec2((c.x - min_x) as f32 * cell, (max_y - c.y) as f32 * cell);
        let square =
            Rect::from_min_size(min, Vec2::splat(cell)).shrink(if cell > 6.0 { 1.0 } else { 0.0 });
        let strength = 0.35 + 0.65 * (c.files as f32 / most);
        painter.rect_filled(square, 2, p.accent.gamma_multiply(strength * 0.8));
        if response.hover_pos().is_some_and(|at| square.contains(at)) {
            painter.rect_stroke(
                square,
                2,
                Stroke::new(1.5, p.text),
                egui::StrokeKind::Outside,
            );
            hovered = Some(c);
        }
    }
    let hovered = hovered?;
    let text = format!(
        "Cell {}_{} · {} files · {} actors\n{}",
        hovered.x, hovered.y, hovered.files, hovered.actors, hovered.path
    );
    let clicked = response.clicked();
    response.on_hover_text(text);
    clicked.then(|| hovered.path.clone())
}

/// A plan's title, phase and needs, with "File a task" on the right.
fn plan_heading(ui: &mut Ui, plan: &Planned<'_>, file: &mut Option<(String, String)>) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        ui.painter().rect_filled(tile, 8, p.raised);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(tile.center(), Vec2::splat(16.0)),
            plan.icon,
            p.text2,
        );
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.horizontal(|ui| {
                widgets::strong(ui, plan.title, size::BODY);
                widgets::pill(ui, &format!("Coming in {}", plan.phase), p.text3);
            });
            widgets::text(ui, &format!("Needs {}", plan.needs), size::SMALL, p.text3);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Tone::Ghost, Some(Icon::Plus), "File a task")
                .on_hover_text("File a task to build this, for an agent to pick up")
                .clicked()
            {
                *file = Some(plan.task());
            }
        });
    });
    ui.add_space(6.0);
    widgets::paragraph(ui, plan.body, p.text2);
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let reason = format!("Arrives in {} with {}.", plan.phase, plan.needs);
        for control in plan.controls {
            shell::soon(ui, Tone::Secondary, None, control, &reason);
        }
    });
}

const PLANS: [Planned<'static>; 4] = [
    Planned {
        icon: Icon::Contrast,
        title: "Time of day and weather",
        body: "Scrub the time of day and set the weather in the view, to check light, shadows and readability.",
        phase: "P4",
        needs: "world-editor v2",
        controls: &["Time of day", "Weather"],
    },
    Planned {
        icon: Icon::Layers,
        title: "Procgen preview",
        body: "See what a procedural graph change makes before it is committed, and compare two seeds side by side.",
        phase: "P4",
        needs: "procedural-generation and world-editor v2",
        controls: &["Preview", "Compare seeds"],
    },
    Planned {
        icon: Icon::Chart,
        title: "City overlays",
        body: "Colour the map by build-out at each chapter, streaming and memory budgets, population and heat.",
        phase: "P5",
        needs: "world-editor v2 and per-chapter game data",
        controls: &["Chapter", "Build-out", "Budgets", "Population", "Heat"],
    },
    Planned {
        icon: Icon::Flag,
        title: "District panel",
        body: "One district's cells, budgets and open tasks, with its named approver and a sign-off a person gives.",
        phase: "P5",
        needs: "world-editor v2 and approver roles from agents/people.ron",
        controls: &["Sign off district"],
    },
];

/// What the map gains later, in one card with a row each.
fn plans(ui: &mut Ui, file: &mut Option<(String, String)>) {
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        let p = theme::palette(ui.ctx());
        widgets::section(ui, "LATER ON THE MAP");
        ui.add_space(8.0);
        for (index, plan) in PLANS.iter().enumerate() {
            if index > 0 {
                ui.add_space(10.0);
                widgets::divider(ui);
                ui.add_space(10.0);
            }
            plan_heading(ui, plan, file);
        }
        let _ = p;
    });
}

/// The inspector for what is in view.
/// How the viewport shows the mesh: scale, direction and distance. The inspector draws it
/// under a selected mesh's facts.
pub(crate) fn view_facts(ui: &mut Ui, studio: &mut Studio) {
    let root = studio.root().clone();
    let Some(mesh) = studio.world.mesh(&root).cloned() else {
        return;
    };
    widgets::section(ui, "VIEW");
    ui.add_space(2.0);
    let view = &studio.world.view;
    let real = view.scale == Scale::Real;
    widgets::fact(
        ui,
        "Shown",
        if real {
            "Real size"
        } else {
            "Fitted to view, not to scale"
        },
    );
    let extent = mesh
        .size()
        .map_or(1.0, |size| size.into_iter().fold(1e-4, f32::max));
    let length = |units: f32| {
        if real {
            metres(units)
        } else {
            format!("{units:.2} view units")
        }
    };
    match (view.projection, view.side) {
        (Projection::Side, Some(side)) => {
            widgets::fact(ui, "Looking", "Along +Z, side-on: X right, Y up");
            widgets::fact(ui, "View height", &length(side.height));
            ui.add_space(6.0);
            shell::soon(
                ui,
                Tone::Ghost,
                Some(Icon::Image),
                "Place sprites",
                SPRITES_LATER,
            );
        }
        _ => {
            let camera = view.orbit.camera();
            let offset = camera.eye - camera.target;
            let ground = (offset.x * offset.x + offset.z * offset.z).sqrt();
            let yaw = offset.x.atan2(offset.z).to_degrees().rem_euclid(360.0);
            let pitch = offset.y.atan2(ground).to_degrees();
            widgets::fact(ui, "Yaw", &format!("{yaw:.0}°"));
            widgets::fact(ui, "Pitch", &format!("{pitch:.0}°"));
            let distance = view.orbit.distance * if real { extent } else { 1.0 };
            widgets::fact(ui, "Distance", &length(distance));
        }
    }
}

/// The levels on disk: `world/<world>/cells/<level>/` under the project, `engine/content` and
/// each game's folder.
pub(crate) fn levels(studio: &mut Studio) -> Vec<LevelPath> {
    let generation = studio.project.generation;
    if studio.world.levels.as_ref().map(|(g, _)| *g) != Some(generation) {
        let found = mer_editor_world::find_levels(studio.root());
        studio.world.levels = Some((generation, found));
    }
    studio
        .world
        .levels
        .as_ref()
        .map(|(_, levels)| levels.clone())
        .unwrap_or_default()
}

/// Opens the level at `path` in the Level tab. A level with unsaved changes stays open.
pub(crate) fn open_level(studio: &mut Studio, path: LevelPath) {
    if studio
        .world
        .level
        .as_ref()
        .is_some_and(|l| l.doc.is_dirty())
    {
        studio.toast("Save or revert the open level first: it has changes that are not saved.");
        return;
    }
    studio.world.serial += 1;
    let root = studio.root().clone();
    match Level::open(&root, path, studio.world.serial) {
        Ok(level) => {
            if let Some(problem) = level.doc.problems.first() {
                studio.toast_failure(format!(
                    "{} actor files did not load; they are left as they are on disk. {problem}",
                    level.doc.problems.len()
                ));
            }
            replace_level(studio, level);
        }
        Err(error) => studio.toast_failure(format!("The level did not open. {error}")),
    }
}

fn replace_level(studio: &mut Studio, mut level: Level) {
    let settings = level::settings(studio);
    level.mode = settings.view_mode;
    level.preview.night = settings.preview_night;
    studio.world.level = Some(level);
    studio.world.outliner = Outliner::new(settings.outliner_bucket_size);
    studio.world.anchor = None;
    studio.world.tab = Tab::Level;
    studio.world.nav = view::Nav::default();
    studio.run(crate::studio::Command::Edit(
        "selection.clear".into(),
        serde_json::json!({}),
    ));
}

/// Writes the open level's changed actors.
pub(crate) fn save_level(studio: &mut Studio) {
    let Some(level) = studio.world.level.as_mut() else {
        return;
    };
    let title = level.title();
    match level.doc.save() {
        Ok(report) => {
            studio.world.levels = None;
            studio.toast(format!(
                "Saved {title}: {} files written, {} removed",
                report.written.len(),
                report.removed.len()
            ));
        }
        Err(error) => studio.toast_failure(format!("{title} did not save. {error}")),
    }
}

/// Opens the level again from disk, dropping unsaved changes.
pub(crate) fn revert_level(studio: &mut Studio) {
    let Some(path) = studio.world.level.as_ref().and_then(|l| l.doc.path.clone()) else {
        return;
    };
    studio.world.level = None;
    open_level(studio, path);
}

/// Points the level's sun the way the time-of-day preview does, as one undo step; a level
/// without a sun gets one.
pub(crate) fn save_sun(studio: &mut Studio, hour: f64) {
    use mer_editor_world::viewport::{rotation_for_direction, sun_at, DEFAULT_SUN_LUX};
    use mer_editor_world::{Actor, Light, LightKind, Transform, Xform, LIGHT};
    let Some(level) = studio.world.level.as_ref() else {
        return;
    };
    let (direction, _) = sun_at(hour, DEFAULT_SUN_LUX);
    let rotation = rotation_for_direction(direction);
    let sun = level.doc.actors().find(|a| {
        a.component(LIGHT)
            .and_then(Light::from_value)
            .is_some_and(|l| l.kind == LightKind::Directional)
    });
    let edit = match sun {
        Some(sun) => {
            let world = level.doc.world_xform(sun.guid);
            mer_editor_world::edit::set_world_transforms(
                &level.doc,
                &format!("Point {} for {}", sun.name, clock(hour)),
                &[(sun.guid, Xform { rotation, ..world })],
            )
        }
        None => {
            let guid = mer_editor_world::fresh_guid();
            let world = Xform {
                rotation,
                ..Xform::at(mer_editor_world::Vec3d::new(0.0, 10.0, 0.0))
            };
            let mut edit = WorldEdit::new(format!("Add a sun for {}", clock(hour)));
            edit.spawn.push(
                Actor::new(guid, "Sun")
                    .with_transform(Transform::from_xform(&world, None))
                    .with(LIGHT, Light::sun().to_value()),
            );
            edit.select = Some(vec![guid]);
            edit
        }
    };
    apply(studio, None, edit);
}

fn clock(hour: f64) -> String {
    let minutes = (hour.rem_euclid(24.0) * 60.0).round() as u32;
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

/// The document `Ctrl Z` acts on while World shows the open level.
pub(crate) fn edit_focus(studio: &Studio) -> Option<mer_editor_core::DocumentId> {
    (studio.page == crate::studio::Page::World && studio.world.tab == Tab::Level)
        .then(|| studio.world.level.as_ref().map(|l| l.id.clone()))
        .flatten()
}

/// Runs a level edit as one undo step in the open level, and says why when it cannot.
pub(crate) fn apply(studio: &mut Studio, ctx: Option<&egui::Context>, edit: WorldEdit) -> bool {
    let Some(level) = studio.world.level.as_ref() else {
        studio.toast("Open a level first.");
        return false;
    };
    if edit.is_empty() && edit.select.is_none() {
        return false;
    }
    let focus = std::mem::replace(&mut studio.editing.focus, level.id.clone());
    let result = studio.edit_command(ctx, &edit);
    studio.editing.focus = focus;
    match result {
        Ok(_) => true,
        Err(mer_editor_core::EditorError::Disabled { reason, .. }) => {
            studio.toast(reason);
            false
        }
        Err(error) => {
            studio.toast_failure(format!("{} did not happen. {error}", edit.label));
            false
        }
    }
}

/// The New level form: a world and level name, in the active game or the engine's content.
fn new_level_form(ctx: &egui::Context, studio: &mut Studio) {
    let Some(mut form) = studio.world.new_level.take() else {
        return;
    };
    let p = studio.palette;
    let game = studio.game().map(str::to_string);
    let mut create = false;
    let mut close = false;
    let valid = |name: &str| {
        !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let base = match (&game, form.in_game) {
        (Some(game), true) => studio.root().join("engine/games").join(game),
        _ => studio.root().join("engine/content"),
    };
    let target = LevelPath::new(base, &form.world, &form.level);
    let exists = target.dir().exists();
    let modal = egui::Modal::new(egui::Id::new("world-new-level"))
        .backdrop_color(Color32::from_black_alpha(if p.dark { 120 } else { 60 }))
        .frame(
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(14)
                .shadow(p.float_shadow())
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_width(380.0);
            widgets::section(ui, "NEW LEVEL");
            ui.add_space(6.0);
            if let Some(game) = &game {
                let mut in_game = form.in_game;
                if widgets::segmented(
                    ui,
                    &mut in_game,
                    &[(true, game.as_str()), (false, "Engine content")],
                ) {
                    form.in_game = in_game;
                }
                ui.add_space(8.0);
            }
            for (label, value) in [("World", &mut form.world), ("Level", &mut form.level)] {
                ui.horizontal(|ui| {
                    ui.add_sized([60.0, 24.0], egui::Label::new(label));
                    ui.add(
                        egui::TextEdit::singleline(value)
                            .char_limit(64)
                            .desired_width(280.0),
                    );
                });
            }
            ui.add_space(6.0);
            let place = format!(
                "Saves to {}/",
                target
                    .dir()
                    .strip_prefix(studio.root())
                    .unwrap_or(&target.dir())
                    .display()
            );
            widgets::paragraph(ui, &place, p.text3);
            let problem = if !valid(&form.world) || !valid(&form.level) {
                Some("Use letters, digits, - and _ for the world and level names")
            } else if exists {
                Some("That level exists already: open it from the level list")
            } else {
                None
            };
            if let Some(problem) = problem {
                widgets::paragraph(ui, problem, p.danger);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(problem.is_none(), |ui| {
                    if widgets::button(ui, Tone::Primary, Some(Icon::Plus), "Create")
                        .on_disabled_hover_text(problem.unwrap_or_default())
                        .clicked()
                    {
                        create = true;
                    }
                });
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    close = true;
                }
            });
        });
    if modal.should_close() {
        close = true;
    }
    if create {
        if studio
            .world
            .level
            .as_ref()
            .is_some_and(|l| l.doc.is_dirty())
        {
            studio.toast("Save or revert the open level first: it has changes that are not saved.");
        } else {
            studio.world.serial += 1;
            let root = studio.root().clone();
            let level = Level::create(&root, target, studio.world.serial);
            replace_level(studio, level);
            studio.toast("New level started. It is written to disk when you save it.");
        }
        return;
    }
    if !close {
        studio.world.new_level = Some(form);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, studio: &mut Studio, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1440.0, 900.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| studio.show(ui))
            .textures_delta
            .clear();
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// The sample level opens in the Level tab, draws without a GPU, and its edits are one undo
    /// step each in the level's own history, by Ctrl Z. Nothing is saved.
    #[test]
    fn the_level_tab_opens_edits_and_undoes_the_sample_level() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = crate::studio::Page::World;
        let sample = levels(&mut studio)
            .into_iter()
            .find(|p| p.world == "sample" && p.level == "main")
            .expect("the sample level is in engine/content");
        open_level(&mut studio, sample);
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("the level opened");
        assert_eq!(level.doc.len(), 9);
        assert_eq!(edit_focus(&studio), Some(level.id.clone()));
        let before = level.doc.snapshot().hash;
        let box_a = 0x5a4d_0000_0000_0002;
        let dup = mer_editor_world::edit::duplicate(
            &level.doc,
            &[box_a],
            mer_editor_world::Vec3d::new(1.0, 0.0, 0.0),
        );
        assert!(apply(&mut studio, None, dup));
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(level.doc.len(), 10);
        assert!(level.doc.is_dirty());
        assert_eq!(
            studio.world.outliner.total_rows(),
            11,
            "a Props folder and ten actors"
        );
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(
            level.doc.snapshot().hash,
            before,
            "Ctrl Z took the duplicate back"
        );
        // A click picks through the query world when there is no GPU frame; selecting it shows
        // the actor inspector, and a transform field edit is one undo step.
        let level = studio.world.level.as_mut().expect("open");
        let at = level.doc.world_xform(box_a).position;
        level.camera = mer_editor_world::Camera::looking_at(
            at + mer_editor_world::Vec3d::new(0.0, 1.0, 6.0),
            at,
        );
        let size = [400.0, 300.0];
        assert_eq!(level.pick([200.0, 150.0], size), Some(box_a));
        assert!(level
            .marquee([0.0, 0.0], [400.0, 300.0], size)
            .contains(&box_a));
        outline::select(&mut studio, &[box_a], "selection.set");
        frame(&ctx, &mut studio, Vec::new());
        frame(&ctx, &mut studio, Vec::new());
        assert_eq!(level::selected(&studio), [box_a]);
        studio
            .edit(
                None,
                "inspector.set",
                serde_json::json!({
                    "targets": [{"kind": "entity", "entity": box_a, "component": "Transform"}],
                    "path": "/position",
                    "value": [1.0, 2.0, 3.0],
                    "label": "Set Transform",
                }),
            )
            .unwrap();
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(
            level.doc.world_xform(box_a).position,
            mer_editor_world::Vec3d::new(1.0, 2.0, 3.0)
        );
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(level.doc.snapshot().hash, before);
        // A gizmo drag along X moves Box A along X only, and Ctrl Z takes the whole drag back.
        studio.world.level.as_mut().expect("open").tool = Tool::Move;
        frame(&ctx, &mut studio, Vec::new());
        let rect = studio.world.view_rect.expect("the view was drawn");
        let level = studio.world.level.as_ref().expect("open");
        let start = level.doc.world_xform(box_a).position;
        let camera = level.camera;
        let view = mer_editor_world::gizmo::View {
            camera: &camera,
            size: [f64::from(rect.width()), f64::from(rect.height())],
        };
        let gizmo = mer_editor_world::gizmo::Gizmo::new(
            mer_editor_world::gizmo::GizmoMode::Translate,
            &level.doc.world_xform(box_a),
            false,
        );
        let len = gizmo.length(&view);
        let [x, y, _] = camera
            .project(
                start + mer_editor_world::Vec3d::X * len * 0.75,
                view.size[0],
                view.size[1],
            )
            .expect("in view");
        let grab = rect.min + vec2(x as f32, y as f32);
        let button = |pressed| egui::Event::PointerButton {
            pos: grab,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(grab)]);
        frame(&ctx, &mut studio, vec![button(true)]);
        for step in 1..=4 {
            let to = grab + vec2(12.0 * step as f32, 0.0);
            frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(to)]);
        }
        let to = grab + vec2(48.0, 0.0);
        frame(
            &ctx,
            &mut studio,
            vec![egui::Event::PointerButton {
                pos: to,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        let moved = level.doc.world_xform(box_a).position;
        assert!(moved.x != start.x, "the drag moved Box A: {moved:?}");
        assert_eq!((moved.y, moved.z), (start.y, start.z), "along X only");
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(
            level.doc.snapshot().hash,
            before,
            "one Ctrl Z undoes the whole drag"
        );
        // The settings document is the focus again away from World.
        studio.page = crate::studio::Page::Settings;
        frame(&ctx, &mut studio, Vec::new());
        assert_eq!(studio.editing.focus, crate::editing::settings_document());
    }

    #[test]
    fn cells_come_from_world_folders() {
        assert_eq!(
            cell_of("engine/games/sd/world/zone/cells/L0/50_35/actors/ab.ron"),
            Some((
                "engine/games/sd/world/zone".to_string(),
                "L0".to_string(),
                50,
                35,
                "engine/games/sd/world/zone/cells/L0/50_35".to_string()
            ))
        );
        assert_eq!(
            cell_of("w/world/z/cells/L1/-3_4_2/cell.ron").map(|c| (c.2, c.3)),
            Some((-3, 4)),
            "a slab suffix keeps the cell"
        );
        assert_eq!(cell_of("engine/games/sd/world/zone/regions/a.ron"), None);
        assert_eq!(cell_of("world/zone/cells/L0/50_35"), None, "a file inside");
        assert_eq!(cell_of("world/zone/cells/L0/edge/a.ron"), None);
    }

    /// The Place tool: a click places one box on the floor, a paint stroke places several, and
    /// each is one undo step.
    #[test]
    fn placing_by_click_and_paint_is_one_undo_step_each() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = crate::studio::Page::World;
        let sample = levels(&mut studio)
            .into_iter()
            .find(|p| p.world == "sample" && p.level == "main")
            .expect("the sample level");
        open_level(&mut studio, sample);
        let level = studio.world.level.as_mut().expect("open");
        level.tool = Tool::Place;
        // Look straight down at an empty corner of the floor.
        level.camera = mer_editor_world::Camera::looking_at(
            mer_editor_world::Vec3d::new(6.0, 12.0, 6.01),
            mer_editor_world::Vec3d::new(6.0, 0.0, 6.0),
        );
        let before = level.doc.snapshot().hash;
        let count = level.doc.len();
        frame(&ctx, &mut studio, Vec::new());
        let rect = studio.world.view_rect.expect("drawn");
        let at = rect.center();
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut studio, vec![press(at, true)]);
        frame(&ctx, &mut studio, vec![press(at, false)]);
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(level.doc.len(), count + 1, "a click placed one");
        let placed = level
            .doc
            .actors()
            .find(|a| a.name == "Box" && a.guid >> 32 != 0x5a4d_0000)
            .expect("the new box");
        let y = level.doc.world_xform(placed.guid).position.y;
        assert!((y - 0.5).abs() < 0.05, "it rests on the floor: {y}");
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        assert_eq!(
            studio
                .world
                .level
                .as_ref()
                .expect("open")
                .doc
                .snapshot()
                .hash,
            before
        );

        let level = studio.world.level.as_mut().expect("open");
        level.place.mode = level::PlaceMode::Paint;
        level.place.paint.density = 2.0;
        level.place.paint.radius = 1.0;
        level.place.paint.spacing = 0.4;
        frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut studio, vec![press(at, true)]);
        for step in 1..=6 {
            frame(
                &ctx,
                &mut studio,
                vec![egui::Event::PointerMoved(
                    at + vec2(10.0 * step as f32, 0.0),
                )],
            );
        }
        frame(&ctx, &mut studio, vec![press(at + vec2(60.0, 0.0), false)]);
        frame(&ctx, &mut studio, Vec::new());
        let painted = studio.world.level.as_ref().expect("open").doc.len() - count;
        assert!(painted >= 3, "a stroke painted {painted}");
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        assert_eq!(
            studio
                .world
                .level
                .as_ref()
                .expect("open")
                .doc
                .snapshot()
                .hash,
            before,
            "one Ctrl Z takes the whole stroke back"
        );

        // A mesh dragged from Content (the drag starts outside the view) lands where it drops.
        studio.world.level.as_mut().expect("open").tool = Tool::Select;
        let outside = pos2(rect.right() + 40.0, rect.bottom() - 10.0);
        frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(outside)]);
        frame(&ctx, &mut studio, vec![press(outside, true)]);
        egui::DragAndDrop::set_payload(&ctx, PlaceAsset("engine/content/meshes/box.gltf".into()));
        frame(&ctx, &mut studio, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut studio, vec![press(at, false)]);
        frame(&ctx, &mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(level.doc.len(), count + 1, "the drop placed one");
        frame(
            &ctx,
            &mut studio,
            vec![key(egui::Key::Z, egui::Modifiers::COMMAND)],
        );
        assert_eq!(
            studio
                .world
                .level
                .as_ref()
                .expect("open")
                .doc
                .snapshot()
                .hash,
            before
        );
    }

    /// Ctrl-click in the outliner or the view adds and removes one actor at a time.
    #[test]
    fn ctrl_click_toggles_actors_in_the_selection() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = crate::studio::Page::World;
        let sample = levels(&mut studio)
            .into_iter()
            .find(|p| p.world == "sample" && p.level == "main")
            .expect("the sample level");
        open_level(&mut studio, sample);
        frame(&ctx, &mut studio, Vec::new());
        let guids: Vec<u64> = studio
            .world
            .level
            .as_ref()
            .expect("open")
            .doc
            .actors()
            .take(2)
            .map(|a| a.guid)
            .collect();
        let step = |studio: &mut Studio, guids: &[u64], command: &str| {
            outline::select(studio, guids, command);
            frame(&ctx, studio, Vec::new());
            frame(&ctx, studio, Vec::new());
            selected_actors(studio)
        };
        step(&mut studio, &guids[..1], "selection.set");
        assert_eq!(step(&mut studio, &guids[1..], "selection.toggle"), guids);
        assert_eq!(
            step(&mut studio, &guids[..1], "selection.toggle"),
            &guids[1..]
        );
    }
}
