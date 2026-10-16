//! World: the scene view. Until levels exist it previews one mesh at its real size, in 3D or
//! side-on 2D, and maps the cells the game's world has on disk, so the frame is ready for the
//! outliner, tools and play that the world editor will bring.

use std::collections::{BTreeMap, HashSet};

use egui::{
    pos2, vec2, Align, Align2, Frame, Layout, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use mer_asset_pipeline::AssetKind;

use crate::icons::{self, Icon};
use crate::pages::content::{self, game_of, in_scope, is_guid, paint_tree_row, root_label};
use crate::pages::content::{Row, Tree};
use crate::shell::{self, Planned};
use crate::studio::Studio;
use crate::theme::{self, radius, size};
use crate::viewport::{load_mesh, metres, size_words, LoadedMesh, MeshView, Projection, Scale};
use crate::widgets::{self, Tone};

/// What the page shows beside the outliner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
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
}

impl State {
    fn mesh(&mut self, root: &std::path::Path) -> Option<&LoadedMesh> {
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

const TOOLS_LATER: &str =
    "Placing and moving things needs levels, which arrive with the world editor (P2).";
const MEASURE_LATER: &str = "Measure. Measuring arrives with levels in World (P2).";
const SPRITES_LATER: &str = "Pixel-true sprites in the 2D view need levels to place them in (world editor, P2). Content shows each sprite at 1:1 meanwhile.";
const ROW: f32 = 28.0;

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    update_list(studio);
    if studio.world.path.is_none() {
        studio.world.path = first_mesh(studio);
    }

    shell::header(
        ui,
        "World",
        "Until levels arrive (P2), preview any mesh at its real size and map the world's cells.",
        |ui| {
            play_menu(ui);
            shell::soon(ui, Tone::Secondary, Some(Icon::Plus), "Add", TOOLS_LATER);
            ui.add_space(6.0);
            ui.add_enabled_ui(false, |ui| {
                ruler_button(ui, MEASURE_LATER);
                for (icon, name) in [
                    (Icon::Scale, "Scale (R)"),
                    (Icon::Refresh, "Rotate (E)"),
                    (Icon::Move, "Move (W)"),
                    (Icon::Cursor, "Select (Q)"),
                ] {
                    widgets::icon_button(ui, icon, &format!("{name}. {TOOLS_LATER}"));
                }
            });
        },
    );

    let body = ui.available_rect_before_wrap();
    let outliner = Rect::from_min_max(body.min, pos2(body.left() + 264.0, body.bottom()));
    let right = Rect::from_min_max(pos2(outliner.right(), body.top()), body.max)
        .shrink2(vec2(12.0, 0.0))
        .with_max_y(body.bottom() - 12.0);
    let bar = Rect::from_min_size(right.min, vec2(right.width(), 32.0));
    let view = Rect::from_min_max(pos2(right.left(), bar.bottom() + 10.0), right.max);

    let mut child = ui.new_child(UiBuilder::new().max_rect(outliner.shrink2(vec2(16.0, 0.0))));
    outline(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(bar));
    toolbar(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(view));
    match studio.world.tab {
        Tab::Preview => preview(&mut child, studio, &p),
        Tab::Map => map(&mut child, studio),
    }
    ui.allocate_rect(body, Sense::hover());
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

/// Preview or Map on the left; how the preview is drawn on the right.
fn toolbar(ui: &mut Ui, studio: &mut Studio) {
    ui.horizontal_centered(|ui| {
        let mut tab = studio.world.tab;
        if widgets::segmented(
            ui,
            &mut tab,
            &[(Tab::Preview, "Preview"), (Tab::Map, "Map")],
        ) {
            studio.world.tab = tab;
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

fn select(studio: &mut Studio, path: String) {
    studio.world.path = Some(path);
    studio.world.view.reset();
    studio.world.tab = Tab::Preview;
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
pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let root = studio.root().clone();
    let mesh = studio.world.mesh(&root).cloned();
    let Some(mesh) = mesh else {
        crate::pages::detail_header(ui, "Inspector", "Nothing selected");
        return;
    };
    let name = if mesh.name.is_empty() {
        mesh.path
            .rsplit('/')
            .next()
            .unwrap_or(&mesh.path)
            .to_string()
    } else {
        mesh.name.clone()
    };
    ui.horizontal(|ui| {
        widgets::strong(ui, "Inspector", size::HEADING + 2.0);
    });
    widgets::text(ui, &name, size::SMALL, p.text3);
    ui.add_space(14.0);

    widgets::section(ui, "TRANSFORM");
    ui.add_space(2.0);
    for (label, value) in [("Position", "0.0"), ("Rotation", "0.0"), ("Scale", "1.0")] {
        ui.horizontal(|ui| {
            widgets::cell(ui, label, 72.0, theme::body(size::SMALL), p.text2);
            for _ in 0..3 {
                widgets::value_box(ui, value, 58.0).on_hover_text(TOOLS_LATER);
            }
        });
    }
    ui.add_space(14.0);

    widgets::section(ui, "MESH");
    ui.add_space(2.0);
    widgets::fact(ui, "File", &mesh.path);
    widgets::fact(ui, "Vertices", &mesh.vertices.to_string());
    widgets::fact(ui, "Triangles", &mesh.triangles.to_string());
    match mesh.size() {
        Some(size) => {
            widgets::fact(ui, "Real size", &size_words(size));
            if let Some((min, _)) = mesh.bounds {
                widgets::fact(
                    ui,
                    "Lowest point",
                    &format!("{} above the ground", metres(min[1])),
                );
            }
        }
        None => widgets::fact(ui, "Real size", "No vertices to measure"),
    }
    widgets::fact(ui, "Units", "Metres, as glTF defines them");
    ui.add_space(14.0);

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
    ui.add_space(16.0);

    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Content), "Open in Content").clicked() {
            studio.run(crate::studio::Command::OpenAsset(mesh.path.clone()));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Agents), "Ask for a change").clicked() {
            content::ask_for_change(ui.ctx(), studio, &mesh.path);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
