//! Content: every asset in the active game and the shared engine content, by folder and
//! kind, with thumbnails.

mod tree;

use std::collections::HashSet;
use std::sync::Arc;

use egui::{
    pos2, vec2, Align, Color32, FontId, Galley, Layout, Painter, Rect, Sense, Stroke, StrokeKind,
    TextureOptions, Ui, UiBuilder, Vec2,
};
use mer_agents::TaskKind;
use mer_asset_pipeline::{decode_png, decode_wav, AssetFormat, AssetKind, MAX_WALK};

pub use tree::{game_of, in_scope, is_guid, is_world_data, Row, Tree};

use crate::icons::{self, Icon};
use crate::project::Asset;
use crate::shell::{self, matches};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::viewport::{self, load_mesh, LoadedMesh, MeshView, Thumb, Thumbnails};
use crate::widgets::{self, Tone};

/// What a person browses by: the kind chips above the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shelf {
    Meshes,
    Images,
    Audio,
    Data,
    /// Quests, dialogue and sequences (`.mquest`, `.mdlg`, `.mseq`).
    Story,
    /// Network captures and input recordings (`.mnetcap`, `.mrec`).
    Captures,
    /// World cell files: terrain tiles, foliage and the world index.
    Cells,
}

impl Shelf {
    pub const ALL: [Shelf; 7] = [
        Shelf::Meshes,
        Shelf::Images,
        Shelf::Audio,
        Shelf::Data,
        Shelf::Story,
        Shelf::Captures,
        Shelf::Cells,
    ];

    pub fn of(format: AssetFormat) -> Shelf {
        match format {
            AssetFormat::Gltf | AssetFormat::Glb | AssetFormat::Fbx => Shelf::Meshes,
            AssetFormat::Png | AssetFormat::Exr => Shelf::Images,
            AssetFormat::Wav => Shelf::Audio,
            AssetFormat::Ron | AssetFormat::Graph | AssetFormat::AnimGraph => Shelf::Data,
            AssetFormat::Quest | AssetFormat::Dialogue | AssetFormat::Sequence => Shelf::Story,
            AssetFormat::NetCapture | AssetFormat::InputRecording => Shelf::Captures,
            AssetFormat::Compressed | AssetFormat::Foliage | AssetFormat::WorldIndex => {
                Shelf::Cells
            }
        }
    }

    /// The shelf for an asset. Every scanned asset has a format; data is the fallback.
    pub fn of_asset(asset: &Asset) -> Shelf {
        asset.format().map_or(Shelf::Data, Shelf::of)
    }

    pub fn label(self) -> &'static str {
        match self {
            Shelf::Meshes => "Meshes",
            Shelf::Images => "Images",
            Shelf::Audio => "Audio",
            Shelf::Data => "Data",
            Shelf::Story => "Story",
            Shelf::Captures => "Captures",
            Shelf::Cells => "World cells",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Shelf::Meshes => Icon::Mesh,
            Shelf::Images => Icon::Image,
            Shelf::Audio => Icon::Audio,
            Shelf::Data => Icon::Data,
            Shelf::Story => Icon::Book,
            Shelf::Captures => Icon::Signal,
            Shelf::Cells => Icon::Map,
        }
    }

    fn index(self) -> usize {
        Shelf::ALL
            .iter()
            .position(|shelf| *shelf == self)
            .unwrap_or(0)
    }
}

/// The icon for an asset kind, for lists that know only the kind.
pub fn kind_icon(kind: AssetKind) -> Icon {
    match kind {
        AssetKind::Mesh => Icon::Mesh,
        AssetKind::Image => Icon::Image,
        AssetKind::Audio => Icon::Audio,
        AssetKind::Data => Icon::Data,
    }
}

/// The module that will read a format the studio only lists, and the phase it arrives in.
fn reader(format: AssetFormat) -> Option<(&'static str, &'static str)> {
    match format {
        AssetFormat::Quest | AssetFormat::Dialogue | AssetFormat::Sequence => {
            Some(("narrative-cinematics v2 and graph-tools v2", "P5"))
        }
        AssetFormat::NetCapture => Some(("the network debug view (netcode)", "P3")),
        AssetFormat::InputRecording => Some(("replays in World (input)", "P6")),
        AssetFormat::Compressed => Some(("terrain-foliage in world-editor v2", "P4")),
        AssetFormat::Foliage | AssetFormat::WorldIndex => Some(("world-editor v2", "P4")),
        _ => None,
    }
}

const IMPORT_LATER: &str = "Importing FBX, EXR and other formats is not built yet. Copy .gltf, .png, .wav or .ron files into the project.";
const GENERATE_LATER: &str =
    "Your agent makes assets and the studio imports them. Importing them is not built yet.";
const AUDIO_LATER: &str =
    "Playback needs an audio output; mer_audio has no output device yet (P1).";
const WORLD_DATA: &str = "World data: files in world cells and one-file-per-actor files named by a GUID. They are hidden so art is not buried under them.";

const CARD: Vec2 = vec2(176.0, 178.0);
const GAP: f32 = 14.0;
const TREE_ROW: f32 = 28.0;

#[derive(Default)]
pub struct State {
    pub selected: Option<String>,
    pub filter: String,
    pub shelf: Option<Shelf>,
    /// The folder the grid shows, with everything below it.
    pub folder: Option<String>,
    /// Search only inside `folder`. Off, a search covers everything in scope.
    pub only_in_folder: bool,
    /// Every game's content, not only the active game's and the shared engine's.
    pub all_games: bool,
    /// Show world cell files and one-file-per-actor files.
    pub world_data: bool,
    /// Tree folders opened or closed against their default.
    flipped: HashSet<String>,
    /// The selection the page last brought into view, so a selection made elsewhere, such
    /// as from Ctrl K, is revealed once.
    revealed: Option<String>,
    /// A folder to open the tree to and scroll to on the next frame.
    reveal_folder: Option<String>,
    /// Scroll the grid to the selection on the next frame.
    reveal_card: bool,
    base: Option<Base>,
    view: Option<View>,
    /// What the grid showed last frame; when it changes the grid starts at the top.
    grid_key: Option<ViewKey>,
    thumbs: Thumbnails,
    preview: MeshView,
    facts: Option<Facts>,
}

/// The assets in scope and their folder tree, rebuilt when the scan or the scope changes.
struct Base {
    key: BaseKey,
    /// Indices into `project.assets`.
    scoped: Vec<usize>,
    hidden_world: usize,
    tree: Tree,
}

#[derive(Clone, Debug, PartialEq)]
struct BaseKey {
    generation: u64,
    assets: usize,
    game: Option<String>,
    world_data: bool,
}

/// What the grid shows, rebuilt when a filter changes.
struct View {
    key: ViewKey,
    shown: Vec<usize>,
    /// Matches per shelf before the shelf chip applies, in [`Shelf::ALL`] order.
    counts: [usize; 7],
    matching: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct ViewKey {
    base: BaseKey,
    shelf: Option<Shelf>,
    folder: Option<String>,
    filter: String,
    only_in_folder: bool,
}

/// What the detail panel shows for one asset, read once per selection.
struct Facts {
    path: String,
    rows: Vec<(&'static str, String)>,
    text: Option<String>,
    problem: Option<RonProblem>,
    image: Option<egui::TextureHandle>,
    wave: Option<Vec<f32>>,
    mesh: Option<LoadedMesh>,
}

/// Where a RON file stops parsing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RonProblem {
    /// From 1.
    pub line: usize,
    /// From 1.
    pub column: usize,
    pub message: String,
}

/// `None` when `text` parses as RON, else where and why it does not.
pub fn check_ron(text: &str) -> Option<RonProblem> {
    let err = ron::from_str::<ron::Value>(text).err()?;
    Some(RonProblem {
        line: err.span.start.line.max(1),
        column: err.span.start.col.max(1),
        message: err.code.to_string(),
    })
}

/// The scope a person picked: the active game, or every game.
fn scope_game(studio: &Studio) -> Option<String> {
    if studio.content.all_games {
        None
    } else {
        studio.game().map(str::to_string)
    }
}

/// "two-up and shared engine content", or "all games".
fn scope_words(game: Option<&str>) -> String {
    match game {
        Some(game) => format!("{game} and shared engine content"),
        None => "all games".to_string(),
    }
}

/// Shows `folder` in Content: the grid lists it and the tree opens to it.
pub fn open_folder(studio: &mut Studio, folder: &str) {
    let game = studio.game().map(str::to_string);
    let state = &mut studio.content;
    if !in_scope(&format!("{folder}/"), game.as_deref()) {
        state.all_games = true;
    }
    if is_world_data(&format!("{folder}/x")) {
        state.world_data = true;
    }
    state.folder = Some(folder.to_string());
    state.filter.clear();
    state.shelf = None;
    state.only_in_folder = false;
    state.reveal_folder = Some(folder.to_string());
    studio.run(Command::Go(Page::Content));
}

/// Opens the Home composer with a content task about `path`: the title starts with the
/// file's name, the full path follows, and the cursor waits after the name.
pub fn ask_for_change(ctx: &egui::Context, studio: &mut Studio, path: &str) {
    let name = path.rsplit('/').next().unwrap_or(path);
    let head = format!("{name}: ");
    studio.home.draft = format!("{head}\n\nFile: {path}");
    studio.home.kind = TaskKind::Content;
    studio.home.focus = true;
    let id = egui::Id::new("composer");
    let mut edit = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let at = egui::text::CCursor::new(head.chars().count());
    edit.cursor
        .set_char_range(Some(egui::text::CCursorRange::one(at)));
    edit.store(ctx, id);
    studio.run(Command::Go(Page::Home));
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    reveal_selection(studio);
    update_base(studio);
    update_view(studio);
    let (scoped, hidden) = studio
        .content
        .base
        .as_ref()
        .map_or((0, 0), |base| (base.scoped.len(), base.hidden_world));
    let game = scope_game(studio);
    shell::header(
        ui,
        "Content",
        &format!(
            "{} {} in {}.",
            thousands(scoped),
            if scoped == 1 { "asset" } else { "assets" },
            scope_words(game.as_deref())
        ),
        |ui| {
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Agents),
                "Generate",
                GENERATE_LATER,
            );
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Plus),
                "Import",
                IMPORT_LATER,
            );
            if widgets::icon_button(ui, Icon::Refresh, "Scan again").clicked() {
                studio.project.refresh_assets();
            }
            widgets::search_field(ui, &mut studio.content.filter, "Search all assets", 220.0);
        },
    );

    chips(ui, studio, hidden);
    if studio.project.assets_truncated {
        ui.horizontal(|ui| {
            ui.add_space(28.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Info, p.review);
            widgets::text(
                ui,
                &format!(
                    "Showing the first {} files; the scan stops at {} entries, so files later in name order are not listed.",
                    thousands(studio.project.assets.len()),
                    thousands(MAX_WALK)
                ),
                size::SMALL,
                p.text2,
            );
        });
        ui.add_space(4.0);
    }
    ui.add_space(8.0);

    let body = ui.available_rect_before_wrap();
    let tree = Rect::from_min_max(body.min, pos2(body.left() + 268.0, body.bottom()));
    let right = Rect::from_min_max(
        pos2(tree.right() + 4.0, body.top()),
        body.max - vec2(20.0, 0.0),
    );
    let crumbs = Rect::from_min_size(right.min, vec2(right.width(), 34.0));
    let grid = Rect::from_min_max(pos2(right.left(), crumbs.bottom() + 8.0), right.max);
    let mut child = ui.new_child(UiBuilder::new().max_rect(tree.shrink2(vec2(16.0, 0.0))));
    folders(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(crumbs));
    breadcrumbs(&mut child, studio);
    let mut child = ui.new_child(UiBuilder::new().max_rect(grid));
    cards(&mut child, studio, &p);
    ui.allocate_rect(body, Sense::hover());
}

/// Brings a selection made elsewhere (Ctrl K, World, Story) into view once: its scope, its
/// folder in the tree, and its card in the grid.
fn reveal_selection(studio: &mut Studio) {
    let Some(path) = studio.content.selected.clone() else {
        studio.content.revealed = None;
        return;
    };
    if studio.content.revealed.as_deref() == Some(path.as_str()) {
        return;
    }
    studio.content.revealed = Some(path.clone());
    let Some(asset) = studio.project.assets.iter().find(|a| a.path == path) else {
        return;
    };
    let folder = asset.folder().to_string();
    let shelf = Shelf::of_asset(asset);
    let game = studio.game().map(str::to_string);
    let state = &mut studio.content;
    if !in_scope(&path, game.as_deref()) {
        state.all_games = true;
    }
    if is_world_data(&path) {
        state.world_data = true;
    }
    if state.shelf.is_some_and(|on| on != shelf) {
        state.shelf = None;
    }
    state.filter.clear();
    state.only_in_folder = false;
    state.folder = (!folder.is_empty()).then(|| folder.clone());
    state.reveal_folder = Some(folder);
    state.reveal_card = true;
}

fn update_base(studio: &mut Studio) {
    let key = BaseKey {
        generation: studio.project.generation,
        assets: studio.project.assets.len(),
        game: scope_game(studio),
        world_data: studio.content.world_data,
    };
    if studio
        .content
        .base
        .as_ref()
        .is_some_and(|base| base.key == key)
    {
        return;
    }
    let mut hidden_world = 0;
    let scoped: Vec<usize> = studio
        .project
        .assets
        .iter()
        .enumerate()
        .filter(|(_, asset)| in_scope(&asset.path, key.game.as_deref()))
        .filter(|(_, asset)| {
            let keep = key.world_data || !is_world_data(&asset.path);
            hidden_world += usize::from(!keep);
            keep
        })
        .map(|(index, _)| index)
        .collect();
    let assets = &studio.project.assets;
    let tree = Tree::build(
        scoped
            .iter()
            .map(|index| (*index, assets[*index].path.as_str())),
    );
    studio.content.base = Some(Base {
        key,
        scoped,
        hidden_world,
        tree,
    });
}

fn update_view(studio: &mut Studio) {
    let Some(base) = &studio.content.base else {
        return;
    };
    let state = &studio.content;
    let key = ViewKey {
        base: base.key.clone(),
        shelf: state.shelf,
        folder: state.folder.clone(),
        filter: state.filter.trim().to_string(),
        only_in_folder: state.only_in_folder,
    };
    if state.view.as_ref().is_some_and(|view| view.key == key) {
        return;
    }
    let assets = &studio.project.assets;
    let folder_applies = key.filter.is_empty() || key.only_in_folder;
    let mut counts = [0; 7];
    let mut matching = 0;
    let mut shown = Vec::new();
    for index in &base.scoped {
        let asset = &assets[*index];
        if folder_applies && !key.folder.as_deref().is_none_or(|f| inside(asset, f)) {
            continue;
        }
        if !matches(&asset.path, &key.filter) {
            continue;
        }
        let shelf = Shelf::of_asset(asset);
        counts[shelf.index()] += 1;
        matching += 1;
        if key.shelf.is_none_or(|on| on == shelf) {
            shown.push(*index);
        }
    }
    studio.content.view = Some(View {
        key,
        shown,
        counts,
        matching,
    });
}

/// True when `asset` sits in `folder` or below it.
fn inside(asset: &Asset, folder: &str) -> bool {
    asset
        .path
        .strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The shelf chips, then scope and the World data switch on the right.
fn chips(ui: &mut Ui, studio: &mut Studio, hidden: usize) {
    let p = studio.palette;
    let Some(view) = &studio.content.view else {
        return;
    };
    let counts = view.counts;
    let matching = view.matching;
    ui.horizontal(|ui| {
        ui.add_space(28.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        let all = studio.content.shelf.is_none();
        if widgets::chip(ui, &format!("All {}", thousands(matching)), all).clicked() {
            studio.content.shelf = None;
        }
        for shelf in Shelf::ALL {
            let count = counts[shelf.index()];
            let on = studio.content.shelf == Some(shelf);
            if count == 0 && !on {
                continue;
            }
            let label = format!("{} {}", shelf.label(), thousands(count));
            if widgets::chip(ui, &label, on).clicked() {
                studio.content.shelf = if on { None } else { Some(shelf) };
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(20.0);
            let game = studio.game().map(str::to_string);
            let mut all = studio.content.all_games;
            let this = game.as_deref().unwrap_or("This game");
            if widgets::segmented(ui, &mut all, &[(false, this), (true, "All games")]) {
                studio.content.all_games = all;
            }
            ui.add_space(12.0);
            let mut on = studio.content.world_data;
            if widgets::switch(ui, &mut on)
                .on_hover_text(WORLD_DATA)
                .changed()
            {
                studio.content.world_data = on;
            }
            let label = if on || hidden == 0 {
                "World data".to_string()
            } else {
                format!("World data ({} hidden)", thousands(hidden))
            };
            widgets::text(ui, &label, size::SMALL + 0.5, p.text2).on_hover_text(WORLD_DATA);
        });
    });
}

/// The folder tree: one root per game and one for the shared engine content, virtualised.
fn folders(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(base) = studio.content.base.take() else {
        return;
    };
    folder_rows(ui, &mut studio.content, &base, &p);
    studio.content.base = Some(base);
}

fn folder_rows(ui: &mut Ui, state: &mut State, base: &Base, p: &theme::Palette) {
    let tree = &base.tree;
    let mut scroll_to = None;
    if let Some(folder) = state.reveal_folder.take() {
        tree.reveal(&folder, &mut state.flipped);
        let rows = tree.rows(&state.flipped, false);
        scroll_to = tree.row_of(&rows, &folder).map(|row| row + 1);
    }
    let rows = tree.rows(&state.flipped, false);
    widgets::section(ui, "FOLDERS");
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("content-folders")
        .auto_shrink([false, false]);
    if let Some(row) = scroll_to {
        let height = ui.available_height();
        let row_h = TREE_ROW + 2.0;
        area = area.vertical_scroll_offset((row as f32 * row_h - height / 2.0).max(0.0));
    }
    let mut pick: Option<Option<String>> = None;
    let mut toggle = None;
    area.show_rows(ui, TREE_ROW, rows.len() + 1, |ui, range| {
        for at in range {
            if at == 0 {
                let selected = state.folder.is_none();
                let (rect, response) = widgets::row(ui, TREE_ROW, selected);
                paint_tree_row(
                    ui,
                    rect,
                    0,
                    None,
                    Icon::Layers,
                    "All folders",
                    base.scoped.len(),
                    selected,
                    p,
                );
                if response.clicked() {
                    pick = Some(None);
                }
                continue;
            }
            let Row::Folder { depth, first, last } = rows[at - 1] else {
                continue;
            };
            let node = &tree.nodes[last];
            let selected = state.folder.as_deref() == Some(node.path.as_str());
            let (rect, response) = widgets::row(ui, TREE_ROW, selected);
            let open = tree.is_open(last, &state.flipped);
            let expandable = !node.children.is_empty();
            let label = root_label(tree, first, last);
            let icon = if depth == 0 && node.is_game() {
                Icon::World
            } else if depth == 0 && node.path == "engine" {
                Icon::Engine
            } else {
                Icon::Folder
            };
            paint_tree_row(
                ui,
                rect,
                depth,
                expandable.then_some(open),
                icon,
                &label,
                node.total,
                selected,
                p,
            );
            let chevron = Rect::from_center_size(
                pos2(rect.left() + 12.0 + depth as f32 * 12.0, rect.center().y),
                Vec2::splat(18.0),
            );
            let on_chevron = response
                .interact_pointer_pos()
                .is_some_and(|at| chevron.contains(at));
            let response = response.on_hover_text(&node.path);
            if response.clicked() {
                if expandable && (on_chevron || selected) {
                    toggle = Some(last);
                }
                if !on_chevron {
                    pick = Some(Some(node.path.clone()));
                    if expandable && !open {
                        toggle = Some(last);
                    }
                }
            }
            if response.double_clicked() && expandable {
                toggle = Some(last);
            }
        }
    });
    if let Some(node) = toggle {
        tree.toggle(node, &mut state.flipped);
    }
    if let Some(folder) = pick {
        state.folder = folder;
    }
}

/// A root's label says whose content it is (a game's name, or the shared engine); deeper
/// rows show their folder chain.
pub(crate) fn root_label(tree: &Tree, first: usize, last: usize) -> String {
    let node = &tree.nodes[last];
    if node.parent != 0 {
        return tree.label(first, last);
    }
    if node.path == "engine" {
        return "Engine (shared)".to_string();
    }
    node.name.clone()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_tree_row(
    ui: &Ui,
    rect: Rect,
    depth: usize,
    open: Option<bool>,
    icon: Icon,
    label: &str,
    count: usize,
    selected: bool,
    p: &theme::Palette,
) {
    let painter = ui.painter();
    let x = rect.left() + 4.0 + depth as f32 * 12.0;
    if let Some(open) = open {
        let center = pos2(x + 8.0, rect.center().y);
        let points = if open {
            vec![
                center + vec2(-3.5, -1.5),
                center + vec2(0.0, 2.0),
                center + vec2(3.5, -1.5),
            ]
        } else {
            vec![
                center + vec2(-1.5, -3.5),
                center + vec2(2.0, 0.0),
                center + vec2(-1.5, 3.5),
            ]
        };
        painter.add(egui::Shape::line(points, Stroke::new(1.4, p.text3)));
    }
    icons::paint(
        painter,
        Rect::from_center_size(pos2(x + 25.0, rect.center().y), Vec2::splat(14.0)),
        icon,
        if selected { p.accent } else { p.text3 },
    );
    let count = thousands(count);
    let count_galley = painter.layout_no_wrap(count, theme::body(size::TINY), p.text3);
    let count_w = count_galley.size().x;
    painter.galley(
        pos2(
            rect.right() - 8.0 - count_w,
            rect.center().y - count_galley.size().y / 2.0,
        ),
        count_galley,
        p.text3,
    );
    let left = x + 38.0;
    let galley = middle_truncated(
        painter,
        label,
        theme::body(size::SMALL + 0.5),
        if selected { p.text } else { p.text2 },
        (rect.right() - 16.0 - count_w - left).max(20.0),
    );
    painter.galley(
        pos2(left, rect.center().y - galley.size().y / 2.0),
        galley,
        p.text,
    );
}

/// Where the grid is: "All folders › two-up › assets › sprites", each part clickable, and
/// the "Only in" chip while searching.
fn breadcrumbs(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(base) = &studio.content.base else {
        return;
    };
    let (shown, matching) = studio
        .content
        .view
        .as_ref()
        .map_or((0, 0), |view| (view.shown.len(), view.matching));
    let folder = studio.content.folder.clone();
    let searching = !studio.content.filter.trim().is_empty();
    let mut crumbs: Vec<(String, String)> = Vec::new();
    if let Some(folder) = &folder {
        if let Some(mut at) = base.tree.find(folder) {
            while at != 0 {
                let node = &base.tree.nodes[at];
                crumbs.push((node.path.clone(), node.name.clone()));
                at = node.parent;
            }
        } else {
            crumbs.push((folder.clone(), folder.clone()));
        }
        crumbs.reverse();
    }
    let mut pick: Option<Option<String>> = None;
    let mut only = studio.content.only_in_folder;
    // The count and the chip first, from the right, so the crumbs get what is left.
    let full = ui.max_rect();
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(full)
            .layout(Layout::right_to_left(Align::Center)),
    );
    {
        let ui = &mut right;
        {
            let count = if searching {
                format!(
                    "{} {}",
                    thousands(shown),
                    if matching == 1 { "match" } else { "matches" }
                )
            } else {
                format!(
                    "{} {}",
                    thousands(shown),
                    if shown == 1 { "asset" } else { "assets" }
                )
            };
            widgets::text(ui, &count, size::SMALL, p.text3);
            if searching {
                if let Some((_, name)) = crumbs.last() {
                    ui.add_space(8.0);
                    let chip = widgets::chip(ui, &format!("Only in {name}"), only)
                        .on_hover_text("Search only inside this folder");
                    if chip.clicked() {
                        only = !only;
                    }
                }
            }
        }
    }
    let left_edge = right.min_rect().left() - 12.0;
    let room = Rect::from_min_max(full.min, pos2(left_edge.max(full.left()), full.bottom()));
    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(room)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.set_clip_rect(room.intersect(ui.clip_rect()));
    {
        let ui = &mut left;
        ui.spacing_mut().item_spacing.x = 4.0;
        let muted = searching && !only;
        let all = crumb(ui, "All folders", crumbs.is_empty() || muted, &p);
        if all.clicked() {
            pick = Some(None);
        }
        // Deep folders keep their root and last two parts; the rest fold into "…".
        let last = crumbs.len().saturating_sub(1);
        let hidden = if crumbs.len() > 4 { 1..last - 1 } else { 0..0 };
        for (index, (path, name)) in crumbs.iter().enumerate() {
            if hidden.contains(&index) && index != hidden.start {
                continue;
            }
            let (rect, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
            icons::paint(ui.painter(), rect.shrink(1.0), Icon::ChevronRight, p.text3);
            let current = index == last && !muted;
            let label = if hidden.contains(&index) { "…" } else { name };
            if crumb(ui, label, current, &p).on_hover_text(path).clicked() {
                pick = Some(Some(path.clone()));
            }
        }
    }
    studio.content.only_in_folder = only;
    if let Some(folder) = pick {
        studio.content.folder = folder;
        studio.content.only_in_folder = false;
    }
}

/// One clickable breadcrumb.
fn crumb(ui: &mut Ui, text: &str, current: bool, p: &theme::Palette) -> egui::Response {
    let font = if current {
        theme::strong(size::SMALL + 0.5)
    } else {
        theme::body(size::SMALL + 0.5)
    };
    let color = if current { p.text } else { p.text2 };
    let galley = middle_truncated(ui.painter(), text, font, color, 220.0);
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(10.0, 8.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    ui.painter()
        .galley(rect.min + vec2(5.0, 4.0), galley, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn cards(ui: &mut Ui, studio: &mut Studio, p: &theme::Palette) {
    let Some(view) = studio.content.view.take() else {
        return;
    };
    let root = studio.project.root.clone();
    let project = &studio.project;
    grid(
        ui,
        &mut studio.content,
        &view,
        &project.assets,
        &root,
        &|path| crate::collab::badges(p, &project.source_state(path)),
        p,
    );
    studio.content.view = Some(view);
}

fn grid(
    ui: &mut Ui,
    state: &mut State,
    view: &View,
    assets: &[Asset],
    root: &std::path::Path,
    badges: &dyn Fn(&str) -> Vec<(String, Color32)>,
    p: &theme::Palette,
) {
    let searching = !view.key.filter.is_empty();
    if view.shown.is_empty() {
        let (title, hint) = if assets.is_empty() {
            ("No assets yet", "Put .gltf, .png, .wav or .ron files anywhere in the project and they show up here.")
        } else if view.key.filter.is_empty() {
            (
                "Nothing here",
                "Pick another folder or kind, or turn on All games or World data.",
            )
        } else {
            (
                "Nothing matches",
                "Clear the search, or turn on All games or World data to search more.",
            )
        };
        widgets::empty_state(ui, Icon::Content, title, hint);
        return;
    }

    let per_row = (((ui.available_width() + GAP) / (CARD.x + GAP)).floor() as usize).max(1);
    let rows = view.shown.len().div_ceil(per_row);
    let row_h = CARD.y + GAP;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("content-assets")
        .auto_shrink([false, false]);
    // A new folder, search or kind starts at the top; a revealed asset scrolls to its row.
    if state.grid_key.as_ref() != Some(&view.key) {
        state.grid_key = Some(view.key.clone());
        area = area.vertical_scroll_offset(0.0);
    }
    if std::mem::take(&mut state.reveal_card) {
        let selected = state.selected.as_deref();
        if let Some(at) = view
            .shown
            .iter()
            .position(|index| Some(assets[*index].path.as_str()) == selected)
        {
            let row = (at / per_row) as f32;
            let offset = row * row_h - (ui.available_height() - row_h) / 2.0;
            area = area.vertical_scroll_offset(offset.max(0.0));
        }
    }
    let mut budget = 3;
    let mut clicked = None;
    area.show_rows(ui, row_h, rows, |ui, range| {
        for row in range {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for index in view.shown.iter().skip(row * per_row).take(per_row) {
                    let asset = &assets[*index];
                    let selected = state.selected.as_deref() == Some(&asset.path);
                    let (rect, response) = ui.allocate_exact_size(CARD, Sense::click());
                    let thumb = state.thumbs.get(ui.ctx(), root, asset, &mut budget);
                    paint_card(
                        ui,
                        rect,
                        asset,
                        thumb,
                        selected,
                        response.hovered(),
                        searching,
                        p,
                    );
                    // Source control: changed, new, and who holds its lock.
                    let mut top = rect.top() + 21.0;
                    for (text, color) in badges(&asset.path) {
                        let width = widgets::pill_width(ui.painter(), &text);
                        let right = rect.right() - 12.0;
                        ui.painter().rect_filled(
                            Rect::from_min_size(pos2(right - width, top - 11.0), vec2(width, 22.0)),
                            radius::PILL,
                            p.surface,
                        );
                        widgets::paint_pill(ui.painter(), pos2(right, top), &text, color);
                        top += 26.0;
                    }
                    if response
                        .on_hover_text(&asset.path)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        clicked = Some(asset.path.clone());
                    }
                }
            });
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
    });
    if let Some(path) = clicked {
        let again = state.selected.as_deref() == Some(&path);
        state.selected = if again { None } else { Some(path) };
        // Picked here, so it is already in view.
        state.revealed = state.selected.clone();
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_card(
    ui: &Ui,
    rect: Rect,
    asset: &Asset,
    thumb: Option<Thumb>,
    selected: bool,
    hovered: bool,
    show_folder: bool,
    p: &theme::Palette,
) {
    let painter = ui.painter();
    let stroke = if selected {
        Stroke::new(1.5, p.accent)
    } else if hovered {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    painter.rect(rect, radius::CARD, p.surface, stroke, StrokeKind::Inside);
    let well = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(rect.width() - 12.0, 118.0));
    painter.rect_filled(well, radius::CONTROL, p.raised);
    match thumb {
        Some(Thumb::Texture(texture)) => {
            let size = texture.size_vec2();
            let scale = (well.width() / size.x).min(well.height() / size.y);
            let fit = Rect::from_center_size(well.center(), size * scale);
            painter.image(
                texture.id(),
                fit,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        Some(Thumb::Wave(peaks)) => {
            viewport::paint_wave(painter, well.shrink2(vec2(14.0, 26.0)), &peaks, p.accent);
        }
        _ => {
            icons::paint(
                painter,
                Rect::from_center_size(well.center(), Vec2::splat(30.0)),
                Shelf::of_asset(asset).icon(),
                p.text3,
            );
        }
    }
    let name = middle_truncated(
        painter,
        asset.name(),
        theme::strong(size::SMALL + 0.5),
        p.text,
        rect.width() - 22.0,
    );
    painter.galley(pos2(rect.left() + 12.0, well.bottom() + 10.0), name, p.text);
    // Search results come from many folders, so they say which; a folder's cards say what
    // they are.
    let line = if show_folder {
        asset.folder().to_string()
    } else {
        let kind = asset
            .format()
            .map_or(asset.kind.as_str(), AssetFormat::label);
        format!("{kind} · {}", widgets::bytes(asset.bytes))
    };
    let line = middle_truncated(
        painter,
        &line,
        theme::body(size::TINY),
        p.text3,
        rect.width() - 22.0,
    );
    painter.galley(
        pos2(rect.left() + 12.0, rect.bottom() - 26.0),
        line,
        p.text3,
    );
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(path) = studio.content.selected.clone() else {
        return;
    };
    let Some(asset) = studio
        .project
        .assets
        .iter()
        .find(|a| a.path == path)
        .cloned()
    else {
        if crate::pages::detail_header(ui, asset_name(&path), "This file is gone") {
            studio.content.selected = None;
        }
        return;
    };
    if crate::pages::detail_header(ui, asset.name(), asset.folder()) {
        studio.content.selected = None;
        return;
    }
    let root = studio.root().clone();
    if studio
        .content
        .facts
        .as_ref()
        .is_none_or(|facts| facts.path != path)
    {
        studio.content.facts = Some(read_facts(ui.ctx(), &root, &asset));
        studio.content.preview = MeshView::default();
    }

    preview(ui, studio, &asset);
    ui.add_space(14.0);

    ui.horizontal_wrapped(|ui| {
        if asset.kind == AssetKind::Audio {
            ui.add_enabled_ui(false, |ui| {
                widgets::icon_button(ui, Icon::Play, AUDIO_LATER);
                widgets::icon_button(ui, Icon::Stop, AUDIO_LATER);
            });
        }
        if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy path").clicked() {
            studio.run(Command::Copy(asset.path.clone(), "the path"));
        }
        lock_button(ui, studio, &asset.path);
        if mer_editor_graph::is_graph_path(&asset.path)
            && widgets::button(
                ui,
                Tone::Secondary,
                Some(Icon::Branch),
                "Open in graph editor",
            )
            .clicked()
        {
            studio.run(Command::OpenGraph(asset.path.clone()));
        }
        if asset.kind == AssetKind::Mesh
            && widgets::button(ui, Tone::Secondary, Some(Icon::World), "View in World").clicked()
        {
            if !in_scope(&asset.path, studio.game()) {
                studio.world.all_games = true;
            }
            studio.world.path = Some(asset.path.clone());
            studio.world.tab = crate::pages::world::Tab::Preview;
            studio.run(Command::Go(Page::World));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Agents), "Ask for a change")
            .on_hover_text("Describe a change to this file and put it on the board")
            .clicked()
        {
            ask_for_change(ui.ctx(), studio, &asset.path);
        }
    });
    ui.add_space(14.0);

    egui::ScrollArea::vertical()
        .id_salt("content-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| facts(ui, studio, &asset, &p));
}

/// Lock or Unlock for the selected asset; a lock someone else holds says who.
fn lock_button(ui: &mut Ui, studio: &mut Studio, path: &str) {
    use mer_collab::LockState;
    let source = studio.project.source_state(path);
    let file = std::path::PathBuf::from(format!("{}{path}", studio.project.repo_prefix));
    let busy = studio.changes.jobs.running.is_some();
    match &source.lock {
        Some(LockState::Theirs { owner, kind }) => {
            ui.add_enabled_ui(false, |ui| {
                widgets::button(
                    ui,
                    Tone::Secondary,
                    Some(Icon::Lock),
                    &format!("Locked by {owner}"),
                )
                .on_disabled_hover_text(format!(
                    "{owner} holds a {}. The studio will not save over it until they unlock it.",
                    kind.label()
                ));
            });
        }
        Some(LockState::Mine(_)) => {
            if ui
                .add_enabled_ui(!busy, |ui| {
                    widgets::button(ui, Tone::Secondary, Some(Icon::Lock), "Unlock")
                })
                .inner
                .on_hover_text("Give the lock back so others can edit it")
                .clicked()
            {
                crate::collab::start(studio, crate::collab::Job::Unlock(file));
            }
        }
        None if source.needs_lock
            || matches!(
                AssetKind::of(std::path::Path::new(path)),
                Some(AssetKind::Image | AssetKind::Audio | AssetKind::Mesh)
            ) =>
        {
            let pressed = ui
                .add_enabled_ui(!busy, |ui| {
                    widgets::button(ui, Tone::Secondary, Some(Icon::Lock), "Lock")
                })
                .inner
                .on_hover_text(
                    "Lock it so nobody else edits it while you do. Binary files cannot be merged.",
                )
                .clicked();
            if pressed {
                crate::collab::start(studio, crate::collab::Job::Lock(file));
            }
        }
        None => {}
    }
}

fn preview(ui: &mut Ui, studio: &mut Studio, asset: &Asset) {
    let p = studio.palette;
    let width = ui.available_width();
    let preview = Rect::from_min_size(ui.cursor().min, vec2(width, (width * 0.72).min(280.0)));
    ui.painter().rect_filled(preview, radius::CARD, p.raised);
    let facts = studio.content.facts.as_ref();
    if asset.kind == AssetKind::Mesh {
        let mesh = facts.and_then(|facts| facts.mesh.clone());
        let mut clip = ui.new_child(UiBuilder::new().max_rect(preview));
        clip.set_clip_rect(preview);
        studio
            .content
            .preview
            .show(&mut clip, preview, mesh.as_ref(), &p);
    } else if let Some(texture) = facts.and_then(|facts| facts.image.as_ref()) {
        let size = texture.size_vec2();
        let scale = ((preview.width() - 24.0) / size.x)
            .min((preview.height() - 24.0) / size.y)
            .min(8.0);
        ui.painter().image(
            texture.id(),
            Rect::from_center_size(preview.center(), size * scale),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else if let Some(wave) = facts.and_then(|facts| facts.wave.as_ref()) {
        viewport::paint_wave(
            ui.painter(),
            preview.shrink2(vec2(20.0, 40.0)),
            wave,
            p.accent,
        );
    } else {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(preview.center(), Vec2::splat(40.0)),
            Shelf::of_asset(asset).icon(),
            p.text3,
        );
    }
    ui.allocate_rect(preview, Sense::hover());
}

fn facts(ui: &mut Ui, studio: &mut Studio, asset: &Asset, p: &theme::Palette) {
    widgets::section(ui, "DETAILS");
    ui.add_space(2.0);
    let format = asset.format();
    widgets::fact(
        ui,
        "Format",
        format.map_or(asset.kind.as_str(), AssetFormat::label),
    );
    widgets::fact(ui, "Size", &widgets::bytes(asset.bytes));
    widgets::fact(ui, "Path", &asset.path);
    let source = studio.project.source_state(&asset.path);
    let mut control: Vec<String> = crate::collab::badges(p, &source)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    if control.is_empty() {
        control.push("Unchanged".into());
    }
    if source.needs_lock && source.lock.is_none() {
        control.push("needs a lock to commit".into());
    }
    widgets::fact(ui, "Source control", &control.join(", "));
    if let Some(game) = game_of(&asset.path) {
        widgets::fact(ui, "Game", game);
    }
    if let Some((reads, phase)) = format.and_then(reader) {
        widgets::fact(ui, "Opens with", &format!("{reads}, in {phase}"));
    }
    let Some(facts) = &studio.content.facts else {
        return;
    };
    for (key, value) in &facts.rows {
        widgets::fact(ui, key, value);
    }
    if let Some(problem) = &facts.problem {
        ui.add_space(12.0);
        widgets::section(ui, "WHERE IT STOPS PARSING");
        ui.add_space(4.0);
        widgets::paragraph(
            ui,
            &format!(
                "Line {}, column {}: {}",
                problem.line, problem.column, problem.message
            ),
            p.danger,
        );
        if let Some(text) = &facts.text {
            ui.add_space(6.0);
            excerpt(ui, text, problem.line, p);
        }
    }
    if let Some(text) = &facts.text {
        ui.add_space(12.0);
        widgets::section(ui, "CONTENTS");
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(p.raised)
            .corner_radius(radius::CONTROL)
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    egui::RichText::new(shown_text(text))
                        .font(theme::mono(12.0))
                        .color(p.text2),
                );
            });
    }
}

/// The first 80 lines, and how many more there are.
fn shown_text(text: &str) -> String {
    let lines: Vec<&str> = text.lines().take(80).collect();
    let more = text.lines().count().saturating_sub(lines.len());
    let mut shown = lines.join("\n");
    if more > 0 {
        shown.push_str(&format!("\n... {more} more lines"));
    }
    shown
}

/// Two lines either side of `line`, numbered, with `line` marked.
fn excerpt(ui: &mut Ui, text: &str, line: usize, p: &theme::Palette) {
    egui::Frame::new()
        .fill(p.raised)
        .corner_radius(radius::CONTROL)
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let first = line.saturating_sub(3);
            for (number, content) in text.lines().enumerate().skip(first).take(5) {
                let number = number + 1;
                let color = if number == line { p.danger } else { p.text2 };
                ui.label(
                    egui::RichText::new(format!("{number:>4}  {content}"))
                        .font(theme::mono(12.0))
                        .color(color),
                );
            }
        });
}

fn asset_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn read_facts(ctx: &egui::Context, root: &std::path::Path, asset: &Asset) -> Facts {
    let mut facts = Facts {
        path: asset.path.clone(),
        rows: Vec::new(),
        text: None,
        problem: None,
        image: None,
        wave: None,
        mesh: None,
    };
    let format = asset.format();
    // Formats the studio only lists are not read: they can be large and binary.
    let readable = asset.kind != AssetKind::Data || format.is_some_and(AssetFormat::is_ron);
    let bytes = if readable {
        std::fs::read(root.join(&asset.path)).unwrap_or_default()
    } else {
        Vec::new()
    };
    match asset.kind {
        AssetKind::Mesh => match load_mesh(root, &asset.path) {
            Ok(mesh) => {
                facts.rows.push(("Vertices", mesh.vertices.to_string()));
                facts.rows.push(("Triangles", mesh.triangles.to_string()));
                if let Some(size) = mesh.size() {
                    facts.rows.push(("Real size", viewport::size_words(size)));
                }
                facts.mesh = Some(mesh);
            }
            Err(err) => facts.rows.push(("Error", err)),
        },
        AssetKind::Image => match decode_png(&bytes) {
            Ok(image) => {
                facts
                    .rows
                    .push(("Pixels", format!("{} × {}", image.width, image.height)));
                facts.image = Some(ctx.load_texture(
                    format!("detail:{}", asset.path),
                    egui::ColorImage::from_rgba_unmultiplied(
                        [image.width as usize, image.height as usize],
                        &image.rgba,
                    ),
                    TextureOptions::NEAREST,
                ));
            }
            Err(err) => facts.rows.push(("Error", err.to_string())),
        },
        AssetKind::Audio => match decode_wav(&bytes) {
            Ok(wav) => {
                let channels = usize::from(wav.channels.max(1));
                let seconds =
                    wav.samples.len() as f32 / channels as f32 / wav.sample_rate.max(1) as f32;
                facts.rows.push(("Channels", wav.channels.to_string()));
                facts
                    .rows
                    .push(("Sample rate", format!("{} Hz", wav.sample_rate)));
                facts.rows.push(("Length", format!("{seconds:.2} s")));
                facts.wave = Some(viewport::peaks(&wav.samples, 96));
            }
            Err(err) => facts.rows.push(("Error", err.to_string())),
        },
        AssetKind::Data if readable => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            facts.problem = check_ron(&text);
            facts.rows.push((
                "RON",
                if facts.problem.is_none() {
                    "Valid".into()
                } else {
                    "Does not parse".into()
                },
            ));
            facts.text = Some(text);
        }
        AssetKind::Data => {
            if let Some(inner) = inner_format(asset.name()) {
                facts.rows.push(("Inside", inner.to_string()));
            }
        }
    }
    facts
}

/// The format inside a compressed file: `r32f` for `height.r32f.zst`.
fn inner_format(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".zst")?;
    let (_, inner) = stem.rsplit_once('.')?;
    Some(inner)
}

/// `text` cut in the middle with an ellipsis to `keep` characters, keeping more of the end,
/// so a file name and its extension stay readable.
pub fn middle(text: &str, keep: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= keep {
        return text.to_string();
    }
    let keep = keep.saturating_sub(1);
    let tail = (keep * 3).div_ceil(5);
    let head = keep - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// One line of `text` cut in the middle to fit `max_width`, so the end of a path or a file
/// name stays visible.
pub fn middle_truncated(
    painter: &Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<Galley> {
    let full = painter.layout_no_wrap(text.to_string(), font.clone(), color);
    if full.size().x <= max_width {
        return full;
    }
    let (mut low, mut high) = (1, text.chars().count());
    while low < high {
        let mid = (low + high).div_ceil(2);
        let width = painter
            .layout_no_wrap(middle(text, mid), font.clone(), color)
            .size()
            .x;
        if width <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    painter.layout_no_wrap(middle(text, low), font, color)
}

/// "18,338".
pub fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ron_problems_say_where() {
        assert_eq!(check_ron("(a: 1, b: [2, 3])"), None);
        let problem = check_ron("(\n  a: 1,\n  b: [2, 3\n)").expect("a problem");
        assert_eq!(problem.line, 4);
        assert!(problem.column >= 1);
        assert!(!problem.message.is_empty());
    }

    #[test]
    fn middles_keep_the_file_name() {
        assert_eq!(middle("short.png", 20), "short.png");
        let cut = middle(
            "engine/games/aus-vegas/content/city/drag-south/facade.png",
            24,
        );
        assert_eq!(cut.chars().count(), 24);
        assert!(cut.ends_with("facade.png"), "{cut}");
        assert!(cut.starts_with("engine"), "{cut}");
        assert_eq!(thousands(18_338), "18,338");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(inner_format("height.r32f.zst"), Some("r32f"));
        assert_eq!(inner_format("a.zst"), None);
    }

    #[test]
    fn shelves_cover_every_format() {
        for format in AssetFormat::ALL {
            let shelf = Shelf::of(format);
            assert!(Shelf::ALL.contains(&shelf));
            if format.imported() {
                assert!(matches!(
                    shelf,
                    Shelf::Meshes | Shelf::Images | Shelf::Audio | Shelf::Data
                ));
            }
        }
        assert_eq!(Shelf::of(AssetFormat::Dialogue), Shelf::Story);
        assert_eq!(Shelf::of(AssetFormat::Foliage), Shelf::Cells);
    }
}
