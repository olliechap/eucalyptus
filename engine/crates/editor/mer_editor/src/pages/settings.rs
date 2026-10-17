//! Settings: every engine module's settings, drawn from the `.settings.ron` files beside the
//! specs (`docs/game-engine/settings.md`), the game's player menu, and the studio's own
//! preferences.
//!
//! A setting the engine does not read yet is drawn greyed out with the phase it arrives in. The
//! preset preview shows every module at Low, Medium, High or Ultra without saving anything, and
//! a rule the values break is listed at the top with the change that fixes it.

use std::collections::BTreeSet;

use egui::{pos2, vec2, Align, Frame, Layout, Margin, Rect, Sense, Shape, Ui, UiBuilder};
use mer_knowledge::settings::config_dir;
use mer_reflect::settings::{
    Kind, ModuleSettings, PlayerScope, Resolved, Rule, Scope, Setting, SettingValue, Source, Tier,
    Violation, PRESET_KEY,
};

use crate::icons::Icon;
use crate::shell::{self, matches};
use crate::studio::{Command, Page, Settings, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

const SHORTCUTS: [(&str, &str); 10] = [
    (
        "Ctrl K",
        "Search tasks, assets, modules, settings and actions",
    ),
    ("Ctrl N", "New task"),
    ("Ctrl B", "Show or hide the sidebar"),
    (
        "Ctrl 1 to 9",
        "Go to Home, Tasks, Review, Changes, Agents, Engine, World, Story, Content",
    ),
    ("Ctrl ,", "Settings"),
    (
        "Enter",
        "Add the task in the composer (Shift Enter for a new line)",
    ),
    ("Esc", "Close the detail panel or the search"),
    ("F5", "Look for changes on disk now"),
    ("Ctrl Z", "Undo your last edit in the focused document"),
    ("Ctrl Shift Z or Ctrl Y", "Redo"),
];

/// Studio preferences kept in `studio.json`: `crate::editing` reads and writes them.
use crate::editing::{studio_values, UI_SCALE};

/// Module groups in the order the page lists them, with the names people read.
const GROUPS: [(&str, &str, Icon); 12] = [
    ("rendering", "Rendering", Icon::Image),
    ("audio", "Audio", Icon::Audio),
    ("gameplay", "Gameplay", Icon::Play),
    ("world", "World", Icon::World),
    ("simulation", "Simulation", Icon::Move),
    ("game-ai", "Game AI", Icon::Cursor),
    ("networking", "Networking", Icon::Send),
    ("assets", "Assets", Icon::Content),
    ("core", "Core", Icon::Layers),
    ("editor", "Editor", Icon::Settings),
    ("ai-tooling", "AI tooling", Icon::Agents),
    ("build-ops", "Build and ops", Icon::Build),
];

/// Where the page is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// The studio's preferences, the project, shortcuts.
    #[default]
    Studio,
    /// Every row in the game's own settings menu.
    Player,
    /// One module group, such as `rendering`.
    Group(String),
}

#[derive(Default)]
pub struct State {
    pub place: Place,
    /// The setting the detail panel shows.
    pub selected: Option<String>,
    filter: String,
    /// A quality preset shown instead of the saved one. Nothing is saved.
    preview: Option<Tier>,
    scope: Option<Scope>,
}

impl State {
    /// Opens a setting: its group, and the setting in the detail panel.
    pub fn open(&mut self, group: &str, key: String) {
        self.place = Place::Group(group.to_string());
        self.filter.clear();
        self.scope = None;
        self.selected = Some(key);
    }
}

/// Something the page asks for while it draws. Applied after drawing, when the studio can
/// change.
enum Action {
    Go(Place),
    Select(String),
    Set(String, SettingValue),
    Reset(String),
    Preview(Option<Tier>),
    Game(String),
    Scope(Option<Scope>),
    Run(Command),
    FileTask(String),
    Name(String),
}

/// The values the page shows this frame: the chosen game's saved values, the studio's
/// preferences, the preset in force or previewed, and the rules they break.
struct View {
    game: Option<String>,
    resolved: Resolved,
    /// The saved preset, whatever the preview shows.
    saved_tier: Option<Tier>,
    broken: Vec<Violation>,
    /// Settings a broken rule asks to change.
    broken_keys: BTreeSet<String>,
}

impl View {
    fn new(studio: &Studio) -> Self {
        let project = &studio.project;
        let catalogue = &project.settings;
        let game = studio.game().map(str::to_string);
        let mut saved = project.saved_values(game.as_deref());
        let prefs = studio_values(&studio.settings);
        for (key, value) in prefs.iter() {
            if catalogue
                .setting(key)
                .is_some_and(|setting| &setting.default != value)
            {
                saved.set(key.clone(), value.clone());
            }
        }
        let saved_tier = catalogue.resolve(&saved, None).tier;
        let resolved = catalogue.resolve(&saved, studio.settings_page.preview);
        let broken = catalogue.violations(&resolved);
        let broken_keys = broken
            .iter()
            .flat_map(|violation| violation.rule.then.keys())
            .map(str::to_string)
            .collect();
        Self {
            game,
            resolved,
            saved_tier,
            broken,
            broken_keys,
        }
    }

    fn value<'a>(&'a self, setting: &'a Setting) -> &'a SettingValue {
        self.resolved.get(&setting.key).unwrap_or(&setting.default)
    }
}

fn group_label(group: &str) -> &str {
    GROUPS
        .iter()
        .find(|(name, _, _)| *name == group)
        .map_or(group, |(_, label, _)| label)
}

fn group_order(group: &str) -> usize {
    GROUPS
        .iter()
        .position(|(name, _, _)| *name == group)
        .unwrap_or(GROUPS.len())
}

/// The module's title from its spec: `Lighting and GI`.
fn module_title(studio: &Studio, module: &str) -> String {
    studio
        .project
        .modules
        .iter()
        .find(|spec| spec.name == module)
        .map_or_else(|| module.to_string(), |spec| spec.title.clone())
}

/// Modules in reading order inside each group: the one most people look for first. A module
/// missing here sorts last in its group.
const MODULE_ORDER: [&str; 52] = [
    "rhi",
    "renderer",
    "lighting-gi",
    "post-upscaling",
    "geometry",
    "materials-shaders",
    "environment",
    "character-rendering",
    "vfx",
    "audio-engine",
    "player-settings",
    "gameplay-framework",
    "input",
    "ui-runtime",
    "scripting",
    "narrative-cinematics",
    "world-partition",
    "terrain-foliage",
    "time-weather",
    "procedural-generation",
    "physics",
    "animation",
    "vehicles",
    "destruction",
    "behavior",
    "navigation",
    "population",
    "transport",
    "replication",
    "prediction-lag-compensation",
    "anti-cheat",
    "online-services",
    "asset-database",
    "asset-pipeline",
    "io-streaming",
    "runtime-kernel",
    "platform",
    "memory",
    "ecs",
    "reflection",
    "diagnostics",
    "math",
    "editor-shell",
    "world-editor",
    "graph-tools",
    "collaboration",
    "engine-mcp",
    "agent-orchestration",
    "verification",
    "build-system",
    "packaging-deployment",
    "telemetry-liveops",
];

fn module_order(module: &str) -> usize {
    MODULE_ORDER
        .iter()
        .position(|name| *name == module)
        .unwrap_or(MODULE_ORDER.len())
}

/// Modules in page order: by group, then in reading order.
fn modules_in_order(studio: &Studio) -> Vec<&ModuleSettings> {
    let mut modules: Vec<&ModuleSettings> = studio.project.settings.modules().iter().collect();
    modules.sort_by_key(|module| (group_order(&module.group), module_order(&module.module)));
    modules
}

/// Turns "Ray tracing is on" into "Ray tracing must be on".
fn must(condition: &str) -> String {
    condition
        .replace(" is not ", " must not be ")
        .replace(" is ", " must be ")
}

/// A rule in one sentence: "When X is Y, Z must be on."
fn rule_sentence(studio: &Studio, rule: &Rule) -> String {
    let catalogue = &studio.project.settings;
    let then = must(&rule.then.describe(catalogue));
    if rule.when.keys().is_empty() {
        format!("{then}.")
    } else {
        format!("When {}, {then}.", rule.when.describe(catalogue))
    }
}

/// Why a setting cannot be changed here, or `None` when it can.
fn blocked(studio: &Studio, view: &View, setting: &Setting) -> Option<String> {
    let owner = studio
        .project
        .settings
        .owner(&setting.key)
        .map(|module| module_title(studio, &module.module))
        .unwrap_or_default();
    if !setting.live {
        return Some(format!(
            "Not built yet. It arrives with {owner} in phase {}.",
            setting.phase
        ));
    }
    if studio.settings_page.preview.is_some() {
        return Some("You are previewing a preset. Choose Saved to change values.".into());
    }
    match setting.scope {
        Scope::Session => {
            Some("Set while playing, in a play or headless session. Never saved.".into())
        }
        Scope::Game if view.game.is_none() => {
            Some("Add a game under engine/games to save game settings.".into())
        }
        _ => None,
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let total = studio.project.settings.len();
    let modules = studio.project.settings.modules().len();
    let live = studio
        .project
        .settings
        .settings()
        .filter(|(_, setting)| setting.live)
        .count();
    shell::header(
        ui,
        "Settings",
        &format!("{total} settings in {modules} modules. {live} work today; the rest arrive with their module."),
        |ui| {
            widgets::search_field(ui, &mut studio.settings_page.filter, "Find a setting", 240.0);
        },
    );
    let view = View::new(studio);
    let mut actions = Vec::new();
    // Two columns: the places, then the settings. Laid out by hand so the second column ends
    // where the page does, beside the detail panel.
    let area = ui.available_rect_before_wrap();
    let nav = Rect::from_min_max(area.min, pos2(area.min.x + 220.0, area.max.y));
    let main = Rect::from_min_max(pos2(nav.max.x, area.min.y), area.max);
    let mut nav_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_places")
            .max_rect(nav.shrink2(vec2(10.0, 0.0)).translate(vec2(8.0, 0.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    places(&mut nav_ui, studio, &view, &mut actions);
    let mut main_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("settings_main")
            .max_rect(main)
            .layout(Layout::top_down(Align::Min)),
    );
    ui.allocate_rect(area, Sense::hover());

    let place = studio.settings_page.place.clone();
    let query = studio.settings_page.filter.trim().to_string();
    egui::ScrollArea::vertical()
        .id_salt(("settings_page", format!("{place:?}"), query.is_empty()))
        .auto_shrink([false, false])
        .show(&mut main_ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 8,
                    right: 28,
                    top: 0,
                    bottom: 32,
                })
                .show(ui, |ui| {
                    // At most 880 points wide; `set_max_width` alone would widen a narrow page.
                    ui.set_max_width(ui.available_width().min(880.0));
                    if !query.is_empty() {
                        context_bar(ui, studio, &view, &mut actions);
                        attention(ui, studio, &view, &mut actions);
                        found(ui, studio, &view, &query, &mut actions);
                        return;
                    }
                    match &place {
                        Place::Studio => {
                            attention(ui, studio, &view, &mut actions);
                            studio_place(ui, studio, &view, &mut actions);
                        }
                        Place::Player => {
                            context_bar(ui, studio, &view, &mut actions);
                            attention(ui, studio, &view, &mut actions);
                            player_place(ui, studio, &view, &mut actions);
                        }
                        Place::Group(group) => {
                            context_bar(ui, studio, &view, &mut actions);
                            attention(ui, studio, &view, &mut actions);
                            group_place(ui, studio, &view, group, &mut actions);
                        }
                    }
                });
        });
    apply(ui.ctx(), studio, &view, actions);
}

fn apply(ctx: &egui::Context, studio: &mut Studio, view: &View, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Go(place) => {
                studio.settings_page.place = place;
                studio.settings_page.filter.clear();
            }
            Action::Select(key) => {
                let again = studio.settings_page.selected.as_deref() == Some(&key);
                studio.settings_page.selected = if again { None } else { Some(key) };
            }
            Action::Preview(tier) => studio.settings_page.preview = tier,
            Action::Game(game) => studio.run(Command::SetGame(game)),
            Action::Scope(scope) => studio.settings_page.scope = scope,
            Action::Run(command) => studio.run(command),
            Action::Name(name) => studio.change_settings(ctx, |prefs| prefs.name = name),
            Action::FileTask(key) => {
                if let Some(setting) = studio.project.settings.setting(&key) {
                    let module = studio
                        .project
                        .settings
                        .owner(&key)
                        .map(|module| (module.module.clone(), module.group.clone()))
                        .unwrap_or_default();
                    studio.home.draft = format!(
                        "Make the {} setting work in {}: read {key} in the module's crate and set live: true in docs/game-engine/modules/{}/{}.settings.ron.",
                        setting.name.to_lowercase(),
                        module_title(studio, &module.0),
                        module.1,
                        module.0
                    );
                    studio.home.focus = true;
                    studio.run(Command::Go(Page::Home));
                }
            }
            Action::Set(key, value) => save(ctx, studio, view, &key, Some(value)),
            Action::Reset(key) => save(ctx, studio, view, &key, None),
        }
    }
}

/// Saves a value, or the default with `None`, as a command: one undo step in the edit
/// history. Studio preferences go to the studio's file, game and project settings through
/// `settings_set`.
fn save(
    ctx: &egui::Context,
    studio: &mut Studio,
    view: &View,
    key: &str,
    value: Option<SettingValue>,
) {
    let Some(setting) = studio.project.settings.setting(key).cloned() else {
        return;
    };
    let game = match setting.scope {
        Scope::Game => view.game.clone(),
        _ => None,
    };
    let reset = value.is_none();
    let (id, mut args) = match value {
        Some(value) => (
            "settings.set",
            serde_json::json!({"key": key, "value": value.to_json(), "label": format!("Set {}", setting.name)}),
        ),
        None => (
            "settings.reset",
            serde_json::json!({"key": key, "label": format!("Reset {}", setting.name)}),
        ),
    };
    if let Some(game) = game {
        args["game"] = game.into();
    }
    match studio.edit(Some(ctx), id, args) {
        Ok(invoked) if invoked.tx.is_none() => {}
        Ok(_) if setting.scope == Scope::Studio => {}
        Ok(_) if reset => studio.toast(format!("{} is back to its default", setting.name)),
        Ok(_) => studio.toast(format!("Saved {}", setting.name.to_lowercase())),
        Err(error) => studio.toast_failure(format!("{} was not saved. {error}", setting.name)),
    }
}

fn places(ui: &mut Ui, studio: &Studio, view: &View, actions: &mut Vec<Action>) {
    let p = studio.palette;
    let catalogue = &studio.project.settings;
    let place = &studio.settings_page.place;
    let searching = !studio.settings_page.filter.trim().is_empty();
    let count = |filter: &dyn Fn(&ModuleSettings, &Setting) -> bool| {
        catalogue
            .settings()
            .filter(|(module, setting)| filter(module, setting))
            .count()
    };
    let broken_in = |filter: &dyn Fn(&ModuleSettings, &Setting) -> bool| {
        catalogue.settings().any(|(module, setting)| {
            filter(module, setting) && view.broken_keys.contains(&setting.key)
        })
    };
    let badge = |count: usize, broken: bool| {
        Some((count.to_string(), if broken { p.danger } else { p.text3 }))
    };
    egui::ScrollArea::vertical()
        .id_salt("settings_places")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let studio_rows = |_: &ModuleSettings, s: &Setting| s.scope == Scope::Studio;
            if widgets::nav_item(
                ui,
                Icon::Settings,
                "This studio",
                !searching && *place == Place::Studio,
                badge(count(&studio_rows), broken_in(&studio_rows)),
                false,
            )
            .clicked()
            {
                actions.push(Action::Go(Place::Studio));
            }
            let player_rows = |_: &ModuleSettings, s: &Setting| s.player.is_some();
            if widgets::nav_item(
                ui,
                Icon::People,
                "Player menu",
                !searching && *place == Place::Player,
                badge(count(&player_rows), broken_in(&player_rows)),
                false,
            )
            .on_hover_text("What players can change in the game's own settings menu")
            .clicked()
            {
                actions.push(Action::Go(Place::Player));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                widgets::section(ui, "ENGINE MODULES");
            });
            ui.add_space(2.0);
            for (group, label, icon) in GROUPS {
                let in_group = |m: &ModuleSettings, _: &Setting| m.group == group;
                let total = count(&in_group);
                if total == 0 {
                    continue;
                }
                let here = Place::Group(group.to_string());
                if widgets::nav_item(
                    ui,
                    icon,
                    label,
                    !searching && *place == here,
                    badge(total, broken_in(&in_group)),
                    false,
                )
                .clicked()
                {
                    actions.push(Action::Go(here));
                }
            }
        });
}

/// The game, the preset preview and the scope filter.
fn context_bar(ui: &mut Ui, studio: &Studio, view: &View, actions: &mut Vec<Action>) {
    let p = studio.palette;
    let state = &studio.settings_page;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let games = &studio.project.games;
        match (games.len(), &view.game) {
            (0, _) | (_, None) => {
                widgets::text(
                    ui,
                    "No game yet, so these are the engine's defaults",
                    size::SMALL,
                    p.text3,
                );
            }
            (1, Some(game)) => {
                widgets::text(
                    ui,
                    &format!("Values for {game}"),
                    size::SMALL + 0.5,
                    p.text2,
                );
            }
            (_, Some(current)) => {
                widgets::text(ui, "Game", size::SMALL + 0.5, p.text2);
                egui::ComboBox::from_id_salt("settings_game")
                    .selected_text(current.as_str())
                    .show_ui(ui, |ui| {
                        for game in games {
                            if ui.selectable_label(game == current, game).clicked() {
                                actions.push(Action::Game(game.clone()));
                            }
                        }
                    });
            }
        }
        ui.add_space(14.0);
        widgets::text(ui, "Preset", size::SMALL + 0.5, p.text2);
        let saved = format!("Saved ({})", view.saved_tier.map_or("none", Tier::label));
        let mut preview = state.preview;
        let options: Vec<(Option<Tier>, &str)> = std::iter::once((None, saved.as_str()))
            .chain(Tier::ALL.iter().map(|tier| (Some(*tier), tier.label())))
            .collect();
        if widgets::segmented(ui, &mut preview, &options) {
            actions.push(Action::Preview(preview));
        }
        ui.add_space(14.0);
        for (label, scope) in [
            ("All", None),
            ("Game", Some(Scope::Game)),
            ("Project", Some(Scope::Project)),
            ("Studio", Some(Scope::Studio)),
            ("While playing", Some(Scope::Session)),
        ] {
            if widgets::chip(ui, label, state.scope == scope).clicked() {
                actions.push(Action::Scope(scope));
            }
        }
    });
    if let Some(tier) = state.preview {
        ui.add_space(2.0);
        widgets::text(
            ui,
            &format!("Previewing {}: every module at that preset, with saved values on top. Nothing is saved.", tier.label()),
            size::SMALL,
            p.accent,
        );
    }
    ui.add_space(12.0);
}

/// Broken rules and files that did not read, above everything else.
fn attention(ui: &mut Ui, studio: &Studio, view: &View, actions: &mut Vec<Action>) {
    let p = studio.palette;
    let problems = &studio.project.settings_problems;
    if view.broken.is_empty() && problems.is_empty() {
        return;
    }
    let catalogue = &studio.project.settings;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        if !view.broken.is_empty() {
            let count = view.broken.len();
            widgets::pill(
                ui,
                &format!("{count} rule{} broken", if count == 1 { "" } else { "s" }),
                p.danger,
            );
            ui.add_space(4.0);
            for violation in &view.broken {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(ui.available_width() - 200.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        widgets::paragraph(ui, &rule_sentence(studio, &violation.rule), p.text);
                        widgets::text(ui, &violation.rule.why, size::SMALL, p.text3);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let Some((key, value)) = violation.rule.then.fix() else {
                            return;
                        };
                        let Some(setting) = catalogue.setting(key) else {
                            return;
                        };
                        let label = format!("Set {}", setting.display(&value));
                        let why = blocked(studio, view, setting);
                        let usable = why.is_none()
                            && value
                                .as_str()
                                .and_then(|v| setting.kind.choice(v))
                                .is_none_or(|option| setting.option_live(option));
                        let response = ui
                            .add_enabled_ui(usable, |ui| {
                                widgets::button(ui, Tone::Secondary, Some(Icon::Check), &label)
                            })
                            .inner;
                        let response = match why {
                            Some(why) => response.on_disabled_hover_text(why),
                            None => response.on_hover_text(format!("Change {}", setting.name)),
                        };
                        if response.clicked() {
                            actions.push(Action::Set(key.to_string(), value.clone()));
                        }
                    });
                });
                ui.add_space(6.0);
            }
        }
        if !problems.is_empty() {
            widgets::pill(
                ui,
                &format!("{} settings file problems", problems.len()),
                p.review,
            );
            ui.add_space(4.0);
            for problem in problems.iter().take(8) {
                widgets::text(ui, &problem.to_string(), size::SMALL, p.text2);
            }
            if problems.len() > 8 {
                widgets::text(
                    ui,
                    "Run cargo run -p xtask -- check-settings for the rest.",
                    size::SMALL,
                    p.text3,
                );
            }
        }
    });
    ui.add_space(12.0);
}

fn studio_place(ui: &mut Ui, studio: &Studio, view: &View, actions: &mut Vec<Action>) {
    let p = studio.palette;
    widgets::text(
        ui,
        &format!(
            "Your own preferences, kept in {} for every project and not shared. Settings the studio does not read yet are greyed out.",
            Settings::location()
        ),
        size::SMALL + 0.5,
        p.text2,
    );
    ui.add_space(10.0);
    you(ui, studio, actions);
    ui.add_space(12.0);
    let mut modules = modules_in_order(studio);
    // The shell's own preferences first: theme and size.
    modules.sort_by_key(|module| module.module != "editor-shell");
    for module in modules {
        let rows: Vec<&Setting> = module
            .settings
            .iter()
            .filter(|setting| setting.scope == Scope::Studio)
            .collect();
        if !rows.is_empty() {
            module_card(ui, studio, view, module, rows, actions);
        }
    }
    project(ui, studio, actions);
    ui.add_space(12.0);
    keyboard(ui, studio);
    ui.add_space(12.0);
    later(ui);
    ui.add_space(12.0);
    about(ui, studio, actions);
}

/// The name field on Settings, under Studio.
fn name_field() -> egui::Id {
    egui::Id::new("settings-you-name")
}

/// The person at the studio: their name, and the roles `agents/people.ron` gives them.
fn you(ui: &mut Ui, studio: &Studio, actions: &mut Vec<Action>) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "You", size::BODY);
        ui.add_space(2.0);
        widgets::text(
            ui,
            "Tasks you file and changes you approve carry this name. Without one they say studio, and work that needs a named person cannot be approved.",
            size::SMALL,
            p.text2,
        );
        ui.add_space(8.0);
        // The draft lives in egui's memory while the field has focus, so typing survives the
        // frames before it is saved when the field loses focus.
        let mut name = ui
            .data(|data| data.get_temp::<String>(name_field()))
            .unwrap_or_else(|| studio.settings.name.clone());
        ui.horizontal(|ui| {
            widgets::text(ui, "Name", size::SMALL + 0.5, p.text2);
            let field = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .id(name_field())
                    .hint_text("Your name")
                    .desired_width(220.0),
            );
            if field.has_focus() {
                ui.data_mut(|data| data.insert_temp(name_field(), name.clone()));
            } else {
                ui.data_mut(|data| data.remove::<String>(name_field()));
            }
            if field.lost_focus() && name.trim() != studio.settings.name {
                actions.push(Action::Name(name.trim().to_string()));
            }
        });
        ui.add_space(6.0);
        let people = &studio.project.people;
        let roles = people.roles_of(&studio.settings.name);
        let line = if studio.settings.name.trim().is_empty() {
            "No name yet.".to_string()
        } else if roles.is_empty() {
            format!(
                "No roles. Roles come from {} in the project.",
                crate::people::People::ROLES
            )
        } else {
            format!("Roles: {}", roles.join(", "))
        };
        widgets::text(ui, &line, size::SMALL, p.text3);
        for problem in &people.problems {
            widgets::text(ui, problem, size::SMALL, p.danger);
        }
    });
}

fn player_place(ui: &mut Ui, studio: &Studio, view: &View, actions: &mut Vec<Action>) {
    let p = studio.palette;
    widgets::text(
        ui,
        "What players can change in the game's own settings menu. The game's values here are where every new player starts.",
        size::SMALL + 0.5,
        p.text2,
    );
    ui.add_space(10.0);
    for (player, title, hint) in [
        (
            PlayerScope::Machine,
            "Saved on each machine",
            "Display, graphics, performance and sound devices",
        ),
        (
            PlayerScope::Profile,
            "Saved with each player",
            "Controls, audio levels, accessibility, interface and language",
        ),
    ] {
        let mut parts: Vec<(String, Vec<&Setting>)> = Vec::new();
        let mut modules = modules_in_order(studio);
        // The quality preset, then the display, lead the game's own menu.
        modules.sort_by_key(|module| match module.module.as_str() {
            "player-settings" => 0,
            "platform" => 1,
            _ => 2,
        });
        for module in modules {
            let rows: Vec<&Setting> = module
                .settings
                .iter()
                .filter(|setting| setting.player == Some(player) && in_scope(studio, setting))
                .collect();
            if !rows.is_empty() {
                parts.push((module_title(studio, &module.module), rows));
            }
        }
        if !parts.is_empty() {
            settings_card(ui, studio, view, title, hint, None, parts, actions);
        }
    }
}

fn group_place(ui: &mut Ui, studio: &Studio, view: &View, group: &str, actions: &mut Vec<Action>) {
    let mut shown = false;
    for module in modules_in_order(studio) {
        if module.group != group {
            continue;
        }
        let rows: Vec<&Setting> = module
            .settings
            .iter()
            .filter(|setting| in_scope(studio, setting))
            .collect();
        if !rows.is_empty() {
            module_card(ui, studio, view, module, rows, actions);
            shown = true;
        }
    }
    if !shown {
        widgets::text(
            ui,
            &format!("No {} settings match the filter.", group_label(group)),
            size::BODY,
            studio.palette.text3,
        );
    }
}

/// Search results from every module.
fn found(ui: &mut Ui, studio: &Studio, view: &View, query: &str, actions: &mut Vec<Action>) {
    let mut any = false;
    for module in modules_in_order(studio) {
        let title = module_title(studio, &module.module);
        let rows: Vec<&Setting> = module
            .settings
            .iter()
            .filter(|setting| in_scope(studio, setting))
            .filter(|setting| {
                matches(
                    &format!(
                        "{} {} {} {} {title} {}",
                        setting.key,
                        setting.name,
                        setting.help,
                        setting.section,
                        group_label(&module.group)
                    ),
                    query,
                )
            })
            .collect();
        if !rows.is_empty() {
            module_card(ui, studio, view, module, rows, actions);
            any = true;
        }
    }
    if !any {
        widgets::empty_state(
            ui,
            Icon::Search,
            "No setting matches",
            "Try other words, or All in the scope filter.",
        );
    }
}

fn in_scope(studio: &Studio, setting: &Setting) -> bool {
    studio
        .settings_page
        .scope
        .is_none_or(|scope| setting.scope == scope)
}

/// One module's settings, grouped by section.
fn module_card(
    ui: &mut Ui,
    studio: &Studio,
    view: &View,
    module: &ModuleSettings,
    rows: Vec<&Setting>,
    actions: &mut Vec<Action>,
) {
    let mut parts: Vec<(String, Vec<&Setting>)> = Vec::new();
    for setting in rows {
        match parts
            .iter_mut()
            .find(|(section, _)| *section == setting.section)
        {
            Some((_, list)) => list.push(setting),
            None => parts.push((setting.section.clone(), vec![setting])),
        }
    }
    let all = &module.settings;
    let live = all.iter().filter(|setting| setting.live).count();
    let first = all.iter().map(|setting| setting.phase).min().unwrap_or(1);
    let summary = match live {
        0 => format!("{} settings, arriving from phase {first}", all.len()),
        live if live == all.len() => format!("{} settings, all working", all.len()),
        live => format!("{} settings, {live} working now", all.len()),
    };
    settings_card(
        ui,
        studio,
        view,
        &module_title(studio, &module.module),
        &summary,
        Some(&module.module),
        parts,
        actions,
    );
}

/// A card of setting rows under subheadings.
#[allow(clippy::too_many_arguments)]
fn settings_card(
    ui: &mut Ui,
    studio: &Studio,
    view: &View,
    title: &str,
    subtitle: &str,
    module: Option<&str>,
    parts: Vec<(String, Vec<&Setting>)>,
    actions: &mut Vec<Action>,
) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                widgets::strong(ui, title, size::HEADING);
                widgets::text(ui, subtitle, size::SMALL, p.text3);
            });
            if let Some(module) = module {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if widgets::icon_button(ui, Icon::Engine, "Open the module on the Engine page")
                        .clicked()
                    {
                        actions.push(Action::Run(Command::OpenModule(module.to_string())));
                    }
                });
            }
        });
        ui.spacing_mut().item_spacing.y = 2.0;
        for (heading, rows) in parts {
            ui.add_space(10.0);
            if !heading.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    widgets::section(ui, &heading.to_uppercase());
                });
            }
            for setting in rows {
                setting_row(ui, studio, view, setting, actions);
            }
        }
    });
    ui.add_space(12.0);
}

/// A setting: its name, help and facts on the left, its control on the right. Clicking the
/// row opens it in the detail panel.
fn setting_row(
    ui: &mut Ui,
    studio: &Studio,
    view: &View,
    setting: &Setting,
    actions: &mut Vec<Action>,
) {
    let p = studio.palette;
    let selected = studio.settings_page.selected.as_deref() == Some(&setting.key);
    let broken = view.broken_keys.contains(&setting.key);
    let why = blocked(studio, view, setting);
    let fill = ui.painter().add(Shape::Noop);
    let response = ui
        .scope_builder(
            UiBuilder::new().id_salt(&setting.key).sense(Sense::click()),
            |ui| {
                Frame::new()
                    .inner_margin(Margin::symmetric(8, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let text_width = (ui.available_width() - 270.0).max(220.0);
                            ui.allocate_ui_with_layout(
                                vec2(text_width, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_width(text_width);
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    label(ui, &setting.name, theme::strong(size::BODY), p.text);
                                    label(ui, &setting.help, theme::body(size::SMALL), p.text2);
                                    ui.add_space(1.0);
                                    let facts = facts(view, setting);
                                    if !facts.is_empty() {
                                        let facts: Vec<&str> =
                                            facts.iter().map(String::as_str).collect();
                                        widgets::meta(ui, &facts, p.text3);
                                    }
                                    if broken {
                                        label(
                                            ui,
                                            "A rule needs this changed. See the top of the page.",
                                            theme::body(size::SMALL),
                                            p.danger,
                                        );
                                    }
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                control(ui, studio, view, setting, why.as_deref(), actions);
                            });
                        });
                    });
            },
        )
        .response;
    let color = if selected {
        Some(p.selected)
    } else if response.hovered() {
        Some(p.hover)
    } else {
        None
    };
    if let Some(color) = color {
        ui.painter().set(
            fill,
            Shape::rect_filled(response.rect, radius::CONTROL, color),
        );
    }
    if broken {
        ui.painter().set(
            fill,
            Shape::rect_filled(
                response.rect,
                radius::CONTROL,
                p.danger.gamma_multiply(0.08),
            ),
        );
    }
    let response = match &why {
        Some(why) if !setting.live => response.on_hover_text(why.as_str()),
        _ => response,
    };
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::Select(setting.key.clone()));
    }
}

/// Wrapping text that does not take clicks, so the row under it does.
fn label(ui: &mut Ui, text: &str, font: egui::FontId, color: egui::Color32) {
    ui.add(
        egui::Label::new(egui::RichText::new(text).font(font).color(color))
            .wrap()
            .selectable(false),
    );
}

/// The small facts under a setting: when it arrives, where its value comes from, its cost.
fn facts(view: &View, setting: &Setting) -> Vec<String> {
    let mut parts = Vec::new();
    if !setting.live {
        parts.push(format!("Arrives in phase {}", setting.phase));
    }
    match view.resolved.source(&setting.key) {
        Some(Source::Saved) => parts.push("Saved".into()),
        Some(Source::Preset(_)) => parts.push("Follows the preset".into()),
        _ => {}
    }
    match setting.player {
        Some(PlayerScope::Machine) => parts.push("Player menu, per machine".into()),
        Some(PlayerScope::Profile) => parts.push("Player menu, per player".into()),
        None => {}
    }
    if setting.scope == Scope::Session {
        parts.push("While playing".into());
    }
    if !setting.cost.is_empty() {
        let costs: Vec<&str> = setting.cost.iter().map(|cost| cost.label()).collect();
        parts.push(format!("Costs {}", costs.join(", ")));
    }
    if setting.restart {
        parts.push("Needs a restart".into());
    }
    parts
}

/// The control for a setting's kind, greyed out with `why` when it cannot be changed.
fn control(
    ui: &mut Ui,
    studio: &Studio,
    view: &View,
    setting: &Setting,
    why: Option<&str>,
    actions: &mut Vec<Action>,
) {
    let value = view.value(setting).clone();
    let enabled = why.is_none();
    let saved = view.resolved.source(&setting.key) == Some(Source::Saved);
    if enabled
        && saved
        && setting.default != value
        && widgets::icon_button(ui, Icon::Refresh, "Back to the default").clicked()
    {
        actions.push(Action::Reset(setting.key.clone()));
    }
    ui.add_enabled_ui(enabled, |ui| {
        let changed = match &setting.kind {
            Kind::Toggle => {
                let mut on = value.as_bool().unwrap_or(false);
                let response = widgets::switch(ui, &mut on);
                let changed = response.changed().then_some(SettingValue::Bool(on));
                hint(response, why);
                changed
            }
            Kind::Choice(options) => choice(ui, studio, setting, &value, options, why),
            Kind::Int { min, max } => {
                number(ui, setting, &value, *min as f64, *max as f64, true, why)
            }
            Kind::Float { min, max } => number(ui, setting, &value, *min, *max, false, why),
            Kind::Text => text(ui, setting, &value, why),
        };
        if let Some(changed) = changed {
            if changed != value {
                actions.push(Action::Set(setting.key.clone(), changed));
            }
        }
    });
}

fn hint(response: egui::Response, why: Option<&str>) {
    if let Some(why) = why {
        response.on_disabled_hover_text(why);
    }
}

fn choice(
    ui: &mut Ui,
    studio: &Studio,
    setting: &Setting,
    value: &SettingValue,
    options: &[mer_reflect::settings::Choice],
    why: Option<&str>,
) -> Option<SettingValue> {
    let p = studio.palette;
    let current = value.as_str().unwrap_or("");
    let available =
        |option: &mer_reflect::settings::Choice| !setting.live || setting.option_live(option);
    let reasons: Vec<String> = options
        .iter()
        .map(|option| {
            format!(
                "Not built yet. It arrives in phase {}.",
                option.phase.unwrap_or(setting.phase)
            )
        })
        .collect();
    let width: f32 = options
        .iter()
        .map(|option| {
            ui.painter()
                .layout_no_wrap(option.name.clone(), theme::body(size::SMALL + 0.5), p.text)
                .size()
                .x
                + 22.0
        })
        .sum();
    if options.len() <= 3 && width <= 250.0 {
        let bar: Vec<(&str, bool, &str)> = options
            .iter()
            .zip(&reasons)
            .map(|(option, why)| (option.name.as_str(), available(option), why.as_str()))
            .collect();
        let selected = options.iter().position(|option| option.value == current);
        let (clicked, response) = widgets::choice_bar(ui, selected, &bar);
        hint(response, why);
        return clicked.map(|index| SettingValue::Text(options[index].value.clone()));
    }
    let mut picked = None;
    let response = egui::ComboBox::from_id_salt(("setting", &setting.key))
        .selected_text(setting.display(value))
        .width(210.0)
        .show_ui(ui, |ui| {
            for (option, reason) in options.iter().zip(&reasons) {
                let usable = available(option);
                ui.add_enabled_ui(usable, |ui| {
                    let response = ui.selectable_label(option.value == current, &option.name);
                    if response.clicked() {
                        picked = Some(SettingValue::Text(option.value.clone()));
                    }
                    response.on_disabled_hover_text(reason.as_str());
                });
            }
        })
        .response;
    hint(response, why);
    picked
}

/// A number field. Dragging applies on release, so a change such as the interface size does
/// not move the field under the pointer.
fn number(
    ui: &mut Ui,
    setting: &Setting,
    value: &SettingValue,
    min: f64,
    max: f64,
    whole: bool,
    why: Option<&str>,
) -> Option<SettingValue> {
    if setting.key == UI_SCALE {
        return scale(ui, value, why);
    }
    let id = ui.id().with(("number", &setting.key));
    let current = value.as_f64().unwrap_or(min);
    let mut number = ui.data(|data| data.get_temp::<f64>(id)).unwrap_or(current);
    let mut field = egui::DragValue::new(&mut number)
        .range(min..=max)
        .speed(((max - min) / 300.0).max(if whole { 0.05 } else { 0.0 }))
        .update_while_editing(false);
    field = if whole {
        field.max_decimals(0)
    } else {
        field.max_decimals(3)
    };
    if let Some(unit) = &setting.unit {
        field = field.suffix(if unit == "%" {
            "%".to_string()
        } else {
            format!(" {unit}")
        });
    }
    let response = ui.add_sized(vec2(130.0, 28.0), field);
    let dragging = response.dragged();
    let done = response.drag_stopped() || (response.changed() && !dragging);
    if dragging {
        ui.data_mut(|data| data.insert_temp(id, number));
    } else {
        ui.data_mut(|data| data.remove::<f64>(id));
    }
    hint(response, why);
    done.then(|| {
        if whole {
            SettingValue::Int(number.round() as i64)
        } else {
            SettingValue::Float(number)
        }
    })
}

/// The interface size as the steps the studio offers.
fn scale(ui: &mut Ui, value: &SettingValue, why: Option<&str>) -> Option<SettingValue> {
    const STEPS: [(u32, &str); 5] = [
        (90, "90%"),
        (100, "100%"),
        (110, "110%"),
        (125, "125%"),
        (150, "150%"),
    ];
    let current = (value.as_f64().unwrap_or(1.0) * 100.0).round() as u32;
    let options: Vec<(&str, bool, &str)> =
        STEPS.iter().map(|(_, label)| (*label, true, "")).collect();
    let selected = STEPS.iter().position(|(step, _)| *step == current);
    let (clicked, response) = widgets::choice_bar(ui, selected, &options);
    hint(response, why);
    clicked.map(|index| SettingValue::Float(f64::from(STEPS[index].0) / 100.0))
}

fn text(
    ui: &mut Ui,
    setting: &Setting,
    value: &SettingValue,
    why: Option<&str>,
) -> Option<SettingValue> {
    let id = ui.id().with(("text", &setting.key));
    let current = value.as_str().unwrap_or("").to_string();
    let mut text = ui
        .data(|data| data.get_temp::<String>(id))
        .unwrap_or_else(|| current.clone());
    let response = ui.add(
        egui::TextEdit::singleline(&mut text)
            .desired_width(210.0)
            .hint_text("not set"),
    );
    let done = response.lost_focus() && text != current;
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(id, text.clone()));
    } else {
        ui.data_mut(|data| data.remove::<String>(id));
    }
    hint(response, why);
    done.then_some(SettingValue::Text(text))
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let Some(key) = studio.settings_page.selected.clone() else {
        return;
    };
    let catalogue = &studio.project.settings;
    let (Some(setting), Some(module)) = (catalogue.setting(&key).cloned(), catalogue.owner(&key))
    else {
        studio.settings_page.selected = None;
        return;
    };
    let (module_name, group) = (module.module.clone(), module.group.clone());
    let view = View::new(studio);
    let p = studio.palette;
    let title = module_title(studio, &module_name);
    if crate::pages::detail_header(
        ui,
        &setting.name,
        &format!("{title} · {}", group_label(&group)),
    ) {
        studio.settings_page.selected = None;
        return;
    }
    let mut actions = Vec::new();
    ui.horizontal_wrapped(|ui| {
        if setting.live {
            widgets::pill(ui, "Works now", p.accent);
        } else {
            widgets::pill(ui, &format!("Arrives in phase {}", setting.phase), p.text3);
        }
        widgets::pill(ui, setting.scope.label(), p.text2);
        if let Some(player) = setting.player {
            widgets::pill(ui, player.label(), p.running);
        }
    });
    ui.add_space(8.0);
    widgets::paragraph(ui, &setting.help, p.text);
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if !setting.live
            && widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "File a task")
                .on_hover_text("A task to make this setting work")
                .clicked()
        {
            actions.push(Action::FileTask(key.clone()));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Copy), "Copy key").clicked() {
            actions.push(Action::Run(Command::Copy(key.clone(), "the setting's key")));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Engine), "Module").clicked() {
            actions.push(Action::Run(Command::OpenModule(module_name.clone())));
        }
    });
    ui.add_space(12.0);
    let value = view.value(&setting).clone();
    let source = match view.resolved.source(&key) {
        Some(Source::Saved) => "saved".to_string(),
        Some(Source::Preset(tier)) => format!("{} preset", tier.label()),
        _ => "default".to_string(),
    };
    egui::ScrollArea::vertical()
        .id_salt("settings_detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, "VALUE");
            ui.add_space(2.0);
            widgets::fact(ui, "Now", &format!("{} ({source})", setting.display(&value)));
            widgets::fact(ui, "Default", &setting.display(&setting.default));
            widgets::fact(ui, "Kind", &setting.kind.summary());
            if let Some(unit) = &setting.unit {
                widgets::fact(ui, "Unit", unit);
            }
            widgets::fact(ui, "Key", &key);
            let kept = match setting.scope {
                Scope::Studio => Settings::location(),
                Scope::Session => "Never saved".to_string(),
                scope => config_dir(scope, view.game.as_deref()).map_or_else(
                    || "In each game's config folder".to_string(),
                    |dir| {
                        format!("{}/{module_name}.ron", dir.display()).replace('\\', "/")
                    },
                ),
            };
            widgets::fact(ui, "Saved in", &kept);
            widgets::fact(ui, "Restart", if setting.restart { "Needed" } else { "Not needed" });
            widgets::fact(
                ui,
                "Spec",
                &format!("\"{}\" in {module_name}.md", setting.spec),
            );
            if let Some(tiers) = &setting.tiers {
                ui.add_space(12.0);
                widgets::section(ui, "PRESETS");
                ui.add_space(2.0);
                for tier in Tier::ALL {
                    let current = view.resolved.tier == Some(tier);
                    let shown = setting.display(tiers.get(tier));
                    let shown = if current {
                        format!("{shown}  (in force)")
                    } else {
                        shown
                    };
                    widgets::fact(ui, tier.label(), &shown);
                }
            }
            if let Kind::Choice(options) = &setting.kind {
                ui.add_space(12.0);
                widgets::section(ui, "OPTIONS");
                ui.add_space(2.0);
                for option in options {
                    let state = if setting.option_live(option) {
                        "works now".to_string()
                    } else {
                        format!("phase {}", option.phase.unwrap_or(setting.phase))
                    };
                    widgets::fact(ui, &option.name, &format!("{} · {state}", option.value));
                }
            }
            let rules = studio.project.settings.rules_for(&key);
            if !rules.is_empty() {
                ui.add_space(12.0);
                widgets::section(ui, "RULES");
                ui.add_space(2.0);
                for (owner, rule) in rules {
                    let broken = view.broken.iter().any(|violation| &violation.rule == rule);
                    widgets::paragraph(
                        ui,
                        &rule_sentence(studio, rule),
                        if broken { p.danger } else { p.text },
                    );
                    widgets::text(
                        ui,
                        &format!("{} From {}.", rule.why, module_title(studio, &owner.module)),
                        size::SMALL,
                        p.text3,
                    );
                    ui.add_space(6.0);
                }
            }
            if key == PRESET_KEY {
                ui.add_space(12.0);
                let count = studio
                    .project
                    .settings
                    .settings()
                    .filter(|(_, setting)| setting.tiers.is_some())
                    .count();
                widgets::paragraph(
                    ui,
                    &format!("{count} settings follow the preset. Preview any preset from the bar at the top of the page."),
                    p.text2,
                );
            }
        });
    let ctx = ui.ctx().clone();
    apply(&ctx, studio, &view, actions);
}

fn project(ui: &mut Ui, studio: &Studio, actions: &mut Vec<Action>) {
    let root = studio.root().display().to_string();
    let games = if studio.project.games.is_empty() {
        "None yet".to_string()
    } else {
        studio.project.games.join(", ")
    };
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Project", size::HEADING);
        ui.add_space(6.0);
        setting(ui, "Folder", &root, |ui| {
            if widgets::icon_button(ui, Icon::Copy, "Copy").clicked() {
                actions.push(Action::Run(Command::Copy(root.clone(), "the folder")));
            }
        });
        setting(ui, "Games", &games, |_| {});
        setting(
            ui,
            "Settings",
            "Declared beside each spec as <module>.settings.ron. Saved in config/ and engine/games/<game>/config/",
            |_| {},
        );
        setting(
            ui,
            "Task board",
            ".eucalyptus/tasks/, one JSON file per task",
            |_| {},
        );
        setting(
            ui,
            "Agent activity",
            ".eucalyptus/audit.jsonl, every tool call",
            |_| {},
        );
        setting(
            ui,
            "Switch project",
            "Open another Eucalyptus project",
            |ui| {
                shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Folder),
                "Open",
                "Opening other projects from the studio is not built yet. Start the studio with --root <folder>.",
            );
            },
        );
    });
}

/// A title and hint on the left and a control on the right, centred on one row.
fn setting(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    let p = crate::theme::palette(ui.ctx());
    let line = |ui: &Ui, font: egui::FontId| {
        ui.painter()
            .layout_no_wrap("Ag".into(), font, p.text)
            .size()
            .y
    };
    let mut block = line(ui, crate::theme::strong(size::BODY));
    if !hint.is_empty() {
        block += 1.0 + line(ui, crate::theme::body(size::SMALL));
    }
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        // A block of known height, so the row's centre alignment applies to it.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width() * 0.62, block),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                widgets::strong(ui, title, size::BODY);
                if !hint.is_empty() {
                    widgets::text(ui, hint, size::SMALL, p.text3);
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn keyboard(ui: &mut Ui, studio: &Studio) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Keyboard", size::HEADING);
        widgets::text(ui, "Ctrl is Cmd on a Mac.", size::SMALL, p.text3);
        ui.add_space(8.0);
        for (keys, what) in SHORTCUTS {
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                widgets::text(ui, what, size::BODY - 0.5, p.text2);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::kbd(ui, keys);
                });
            });
        }
    });
}

fn later(ui: &mut Ui) {
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Coming later", size::HEADING);
        ui.add_space(6.0);
        // Packaging lives on the Builds page.
        setting(
            ui,
            "Work together",
            "See who else is in the project, with locks and live edits",
            |ui| {
                shell::soon(
                    ui,
                    Tone::Secondary,
                    Some(Icon::People),
                    "Invite",
                    "Needs the collaboration module, which is not built yet.",
                );
            },
        );
    });
}

fn about(ui: &mut Ui, studio: &Studio, actions: &mut Vec<Action>) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "About", size::HEADING);
        widgets::text(
            ui,
            &format!("Eucalyptus studio {}", env!("CARGO_PKG_VERSION")),
            size::SMALL,
            p.text3,
        );
        ui.add_space(6.0);
        for (title, path) in [
            ("Studio guide", "docs/studio.md"),
            ("Agents guide", "docs/agents.md"),
            ("Module settings", "docs/game-engine/settings.md"),
            ("Engine design", "docs/game-engine/README.md"),
        ] {
            setting(ui, title, path, |ui| {
                if widgets::icon_button(ui, Icon::Copy, "Copy path").clicked() {
                    actions.push(Action::Run(Command::Copy(path.to_string(), "the path")));
                }
            });
        }
        widgets::divider(ui);
        ui.add_space(6.0);
        let ui_font = studio
            .fonts
            .ui
            .clone()
            .unwrap_or_else(|| "egui's built-in font".into());
        let mono = studio
            .fonts
            .mono
            .clone()
            .unwrap_or_else(|| "egui's built-in font".into());
        widgets::text(
            ui,
            &format!("Text uses {ui_font} and code uses {mono}, found on this computer."),
            size::SMALL,
            p.text3,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::ThemeChoice;

    #[test]
    fn the_page_shortcuts_list_the_sidebar_order() {
        let (keys, what) = SHORTCUTS
            .iter()
            .find(|(keys, _)| keys.starts_with("Ctrl 1"))
            .unwrap();
        let first_nine: Vec<&str> = Page::MAIN[..9].iter().map(|page| page.label()).collect();
        assert_eq!(*keys, "Ctrl 1 to 9");
        assert_eq!(*what, format!("Go to {}", first_nine.join(", ")));
    }

    #[test]
    fn rules_read_as_sentences() {
        assert_eq!(must("Ray tracing is on"), "Ray tracing must be on");
        assert_eq!(
            must("Graphics API is not wgpu or None (headless)"),
            "Graphics API must not be wgpu or None (headless)"
        );
        assert_eq!(
            must("Frames in flight is at most 1"),
            "Frames in flight must be at most 1"
        );
    }

    /// The name field keeps what is typed over several frames and saves it on Enter.
    #[test]
    fn the_name_field_takes_typing() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.settings.name.clear();
        studio.page = Page::Settings;
        studio.settings_page.place = Place::Studio;
        let frame = |studio: &mut Studio, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        frame(&mut studio, Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(name_field()));
        frame(&mut studio, Vec::new());
        for typed in ["Sam", " ", "Lee"] {
            frame(&mut studio, vec![egui::Event::Text(typed.into())]);
        }
        frame(&mut studio, Vec::new());
        assert_eq!(studio.settings.name, "", "nothing is saved while typing");
        frame(
            &mut studio,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut studio, Vec::new());
        assert_eq!(studio.settings.name, "Sam Lee");
        assert_eq!(studio.project.person, "Sam Lee");
    }

    /// Every place, a search, a preset preview and the detail panel, in both themes.
    #[test]
    fn every_place_draws() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        assert!(studio.project.settings.len() >= 100);
        assert_eq!(studio.project.settings_problems, Vec::new());
        studio.page = Page::Settings;
        let frame = |studio: &mut Studio| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 800.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        let mut places = vec![Place::Studio, Place::Player];
        places.extend(
            GROUPS
                .iter()
                .map(|(group, _, _)| Place::Group(group.to_string())),
        );
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            studio.settings.theme = theme;
            for place in &places {
                studio.settings_page.place = place.clone();
                frame(&mut studio);
            }
        }
        studio.settings_page.preview = Some(Tier::Low);
        studio.settings_page.filter = "ray tracing".into();
        frame(&mut studio);
        studio.run(Command::OpenSetting("r.light.ray_tracing".into()));
        frame(&mut studio);
        frame(&mut studio);
        assert_eq!(studio.settings_page.place, Place::Group("rendering".into()));
        assert_eq!(
            studio.settings_page.selected.as_deref(),
            Some("r.light.ray_tracing")
        );
        assert_eq!(studio.settings_page.preview, Some(Tier::Low));
    }

    #[test]
    fn studio_preferences_map_to_settings() {
        use crate::editing::{set_studio_value, THEME};
        use crate::studio::ThemeChoice;
        let mut prefs = Settings::default();
        set_studio_value(&mut prefs, THEME, &SettingValue::Text("light".into()));
        set_studio_value(&mut prefs, UI_SCALE, &SettingValue::Float(1.25));
        assert_eq!(prefs.theme, ThemeChoice::Light);
        assert_eq!(prefs.scale, 1.25);
        let values = studio_values(&prefs);
        assert_eq!(values.get(THEME), Some(&SettingValue::Text("light".into())));
        assert_eq!(values.get(UI_SCALE), Some(&SettingValue::Float(1.25)));
    }
}
