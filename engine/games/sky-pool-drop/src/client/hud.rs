//! The HUD and the menus, drawn with `mer_ui`. Everything goes through [`hud_frame`]: it reads
//! the session and the menu state, updates the widgets, and returns what the player chose.
//!
//! The HUD screen's root carries the `hud` class, so `content/ui/theme.uss` styles everything
//! under it as `07-look.md` asks: white type with a soft shadow, no panels, and the grip as a
//! ring. The menus keep their panels.

use std::path::Path;

use mer_input::StickPreview;
use mer_math::{Vec2, Vec3};
use mer_platform::Side;
use mer_reflect::LocKey;
use mer_settings::Page;
use mer_ui::{
    Button, Choice, Compass, List, LocArg, Panel, Prompt, PropValue, ReactiveCx, RingMeter,
    ScreenId, ScreenLayer, Slider, StickView, StringTable, Subtitle, SubtitleSettings, Text,
    TextSource, Toast, Toggle, UiAction, UiError, UiFrameInput, UiNodeId, UiRootDesc, UiTree,
};

use crate::client::settings::{Control, Input, SettingsView};
use crate::progress::Progress;
use crate::round::{Phase, Round};
use crate::session::{GameEvent, RoundResult, Session, Start};

/// Which screen the client shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    Title,
    Rounds,
    Playing,
    Paused,
    Result(Box<RoundResult>),
    /// The Settings screen on one page, from the title or the pause menu.
    Settings(Page),
}

impl Screen {
    /// The round whose light the backdrop shows: the round in play, or on the result screen the
    /// round just played (the client quits a round before it shows the result). The title and
    /// round select keep the menus' mid-morning.
    pub fn lit_round(&self, playing: Option<Round>) -> Option<Round> {
        match self {
            Screen::Result(result) => Some(result.round),
            _ => playing,
        }
    }
}

/// What the player chose in a menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuCommand {
    Play,
    Quit,
    Start(Round, Start),
    Resume,
    Checkpoint,
    Restart,
    RoundSelect,
    TitleScreen,
    Back,
    /// Open the Settings screen.
    Settings,
    SettingsPage(Page),
    /// A row of the Settings page changed: its index in the view, and the control's value.
    Setting(usize, Input),
    /// Keep the display mode on screen, or go back to the last one kept.
    KeepDisplay,
    RevertDisplay,
}

/// What the HUD reads each frame besides the session.
pub struct HudInput<'a> {
    pub screen: &'a Screen,
    pub events: &'a [GameEvent],
    /// The camera's heading in degrees, clockwise from north.
    pub heading_deg: f32,
    /// Key or button labels for prompts.
    pub interact: String,
    pub jump: String,
    pub moving: String,
    pub dt: f32,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// The Settings screen, while it is open.
    pub settings: Option<&'a SettingsView>,
    /// Seconds before a staged display change reverts.
    pub confirm_s: Option<f32>,
    /// Each stick through the player's dead zone, left then right, for the visualiser.
    pub sticks: [StickPreview; 2],
    pub subtitles: SubtitleSettings,
}

fn key(id: &str) -> TextSource {
    TextSource::key(id)
}

fn args(id: &str, list: &[(&str, LocArg)]) -> TextSource {
    TextSource::Loc(
        LocKey::from_id(id),
        list.iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    )
}

fn round_key(round: Round) -> String {
    format!("round.{}", round.index() + 1)
}

/// The round's title as an argument, already looked up.
fn round_arg(ui: &UiTree, round: Round) -> LocArg {
    LocArg::Str(ui.strings().get(LocKey::from_id(&round_key(round))))
}

fn one_decimal(v: f32) -> LocArg {
    LocArg::Str(format!("{v:.1}"))
}

/// The UI tree, its HUD widgets and the open menu.
pub struct Hud {
    pub ui: UiTree,
    cx: ReactiveCx,
    top_left: UiNodeId,
    round_text: UiNodeId,
    height_text: UiNodeId,
    top_right: UiNodeId,
    wind_text: UiNodeId,
    compass_row: UiNodeId,
    compass: UiNodeId,
    toast_row: UiNodeId,
    toast: UiNodeId,
    prompt_row: UiNodeId,
    prompt: UiNodeId,
    meter_row: UiNodeId,
    meter: UiNodeId,
    subtitle_row: UiNodeId,
    subtitle: UiNodeId,
    card_fill: UiNodeId,
    card_score: UiNodeId,
    card_lines: [UiNodeId; 4],
    menu: Option<(ScreenId, Screen)>,
    toast_left: f32,
    shown: Vec<(UiNodeId, String)>,
    /// The Settings page as built, its rows' nodes by index, the stick visualiser and its
    /// label, and the countdown line.
    settings_built: Option<SettingsView>,
    setting_nodes: Vec<(UiNodeId, usize)>,
    stick: Option<(UiNodeId, UiNodeId)>,
    confirm_text: Option<UiNodeId>,
    subtitles: Option<SubtitleSettings>,
}

impl Hud {
    /// Builds the HUD with the game's font, strings and theme from `content`, and `extra`
    /// strings (the settings rows' names from the engine's catalogue).
    pub fn new(
        content: &Path,
        width: f32,
        height: f32,
        scale: f32,
        extra: &[(String, String)],
    ) -> Result<Self, UiError> {
        let mut ui = UiTree::new(UiRootDesc {
            width,
            height,
            scale,
        });
        // The theme picks between the two by weight; bold heads the chain.
        for face in ["Bold", "Regular"] {
            ui.text_system()
                .load_font(&content.join(format!("fonts/BarlowCondensed-{face}.ttf")))?;
        }
        let strings = std::fs::read_to_string(content.join("ui/strings.en.ron"))
            .map_err(|e| UiError::Strings(e.to_string()))?;
        let mut table = StringTable::from_ron("en", &strings)?;
        for (id, text) in extra {
            table.insert(id, text.clone())?;
        }
        ui.strings_mut().add(table);
        let theme = std::fs::read_to_string(content.join("ui/theme.uss"))
            .map_err(|e| UiError::Style(e.to_string()))?;
        ui.add_style_sheet(&theme)?;
        let cx = ReactiveCx::new();
        let (_, root) = ui.push_screen(ScreenLayer::Hud);
        ui.add_class(root, HUD_CLASS);
        let panel = |ui: &mut UiTree, class: &str| -> Result<UiNodeId, UiError> {
            let node = ui.insert(root, Panel)?;
            ui.add_class(node, class);
            Ok(node)
        };
        let top_left = panel(&mut ui, "top-left")?;
        let round_text = ui.insert(top_left, Text::new(TextSource::Raw(String::new())))?;
        ui.add_class(round_text, "big");
        let height_text = ui.insert(top_left, Text::new(TextSource::Raw(String::new())))?;
        let top_right = panel(&mut ui, "top-right")?;
        let wind_text = ui.insert(top_right, Text::new(TextSource::Raw(String::new())))?;
        let compass_row = panel(&mut ui, "top-centre")?;
        let compass = ui.insert(
            compass_row,
            Compass::new(160.0)
                .with_mark(0.0, Some(TextSource::Raw("N".into())))
                .with_mark(90.0, Some(TextSource::Raw("E".into())))
                .with_mark(180.0, Some(TextSource::Raw("S".into())))
                .with_mark(270.0, Some(TextSource::Raw("W".into()))),
        )?;
        let toast_row = panel(&mut ui, "toast-row")?;
        let toast = ui.insert(toast_row, Toast::new(TextSource::Raw(String::new())))?;
        let prompt_row = panel(&mut ui, "prompt-row")?;
        let prompt = ui.insert(
            prompt_row,
            Prompt::new(
                TextSource::Raw(String::new()),
                TextSource::Raw(String::new()),
            ),
        )?;
        let meter_row = panel(&mut ui, "meter-row")?;
        let meter = ui.insert(meter_row, RingMeter::new(1.0, 0.25))?;
        let grip = ui.insert(meter_row, Text::new(key("hud.stamina")))?;
        ui.add_class(grip, "small");
        let subtitle_row = panel(&mut ui, "subtitle-row")?;
        let subtitle = ui.insert(
            subtitle_row,
            Subtitle::new(
                TextSource::Raw(String::new()),
                TextSource::Raw(String::new()),
            ),
        )?;
        let card_fill = panel(&mut ui, "fill")?;
        let card = ui.insert(card_fill, Panel)?;
        ui.add_class(card, "card");
        let card_score = ui.insert(card, Text::new(TextSource::Raw(String::new())))?;
        ui.add_class(card_score, "score");
        let mut card_lines = [card_score; 4];
        for line in &mut card_lines {
            *line = ui.insert(card, Text::new(TextSource::Raw(String::new())))?;
        }
        let mut hud = Self {
            ui,
            cx,
            top_left,
            round_text,
            height_text,
            top_right,
            wind_text,
            compass_row,
            compass,
            toast_row,
            toast,
            prompt_row,
            prompt,
            meter_row,
            meter,
            subtitle_row,
            subtitle,
            card_fill,
            card_score,
            card_lines,
            menu: None,
            toast_left: 0.0,
            shown: Vec::new(),
            settings_built: None,
            setting_nodes: Vec::new(),
            stick: None,
            confirm_text: None,
            subtitles: None,
        };
        for node in [
            hud.top_left,
            hud.top_right,
            hud.compass_row,
            hud.toast_row,
            hud.prompt_row,
            hud.meter_row,
            hud.subtitle_row,
            hud.card_fill,
        ] {
            hud.show(node, false);
        }
        Ok(hud)
    }

    fn show(&mut self, node: UiNodeId, on: bool) {
        let value = if on { "flex" } else { "none" };
        if let Some(entry) = self.shown.iter_mut().find(|(n, _)| *n == node) {
            if entry.1 == value {
                return;
            }
            entry.1 = value.to_string();
        } else {
            self.shown.push((node, value.to_string()));
        }
        self.ui.set_style(node, "display", value);
    }

    fn text(&mut self, node: UiNodeId, prop: &'static str, text: TextSource) {
        self.ui.set_prop(node, prop, PropValue::Text(text));
    }

    fn close_menu(&mut self) {
        if let Some((id, _)) = self.menu.take() {
            self.ui.pop_screen(id);
        }
        self.settings_built = None;
        self.setting_nodes.clear();
        self.stick = None;
        self.confirm_text = None;
    }

    /// Shows the values of `view`, which has the layout already built, without building the
    /// page again.
    fn settings_values(&mut self, view: &SettingsView) {
        for (node, i) in self.setting_nodes.clone() {
            let value = match view.rows.get(i).map(|r| &r.control) {
                Some(Control::Toggle(on)) => PropValue::Bool(*on),
                Some(Control::Slider { value, .. }) => PropValue::Float(*value),
                Some(Control::Choice { index, .. }) => PropValue::Int(*index as i64),
                None => continue,
            };
            self.ui.set_prop(node, "value", value);
        }
        self.settings_built = Some(view.clone());
    }

    /// The Settings row that has focus, by its index in the view.
    fn focused_row(&self) -> Option<usize> {
        let node = self.ui.focused()?;
        self.setting_nodes
            .iter()
            .find(|(n, _)| *n == node)
            .map(|(_, i)| *i)
    }

    /// The Settings page: page tabs, a countdown while a display change waits, the rows, the
    /// stick visualiser on a page with dead-zone rows, and Back. `focus` is the key of the row
    /// to focus again after a rebuild.
    fn settings_page(
        &mut self,
        menu: UiNodeId,
        view: &SettingsView,
        focus: Option<&str>,
    ) -> Result<Option<UiNodeId>, UiError> {
        let title = self.ui.insert(menu, Text::new(key("settings.title")))?;
        self.ui.add_class(title, "big");
        let tabs = self.ui.insert(menu, Panel)?;
        self.ui.add_class(tabs, "tabs");
        let mut first = None;
        for page in &view.pages {
            let tab = self
                .ui
                .insert(tabs, Button::new(TextSource::from(page.title())))?;
            self.ui.set_id(tab, &format!("page.{}", page.id()));
            self.ui.add_class(tab, "tab");
            if *page == view.page {
                self.ui.add_class(tab, "tab-current");
                first = Some(tab);
            }
        }
        if view.confirming {
            let panel = self.ui.insert(menu, Panel)?;
            self.ui.add_class(panel, "confirm");
            let text = self
                .ui
                .insert(panel, Text::new(TextSource::Raw(String::new())))?;
            self.confirm_text = Some(text);
            let buttons = self.ui.insert(panel, Panel)?;
            self.ui.add_class(buttons, "tabs");
            let keep = self.button(buttons, "display.keep", key("settings.keep"))?;
            self.button(buttons, "display.revert", key("settings.revert"))?;
            first = Some(keep);
        }
        // The rows scroll in a list, so a long page keeps the tabs and Back on screen.
        let list = self.ui.insert(menu, List)?;
        self.ui.add_class(list, "setting-list");
        let mut sticks = false;
        for (i, row) in view.rows.iter().enumerate() {
            let label = TextSource::from(row.name);
            let node = match &row.control {
                Control::Toggle(on) => self.ui.insert(list, Toggle::new(label, *on))?,
                Control::Slider {
                    value,
                    min,
                    max,
                    step,
                } => self
                    .ui
                    .insert(list, Slider::new(label, *value, *min, *max, *step))?,
                Control::Choice { options, index } => self
                    .ui
                    .insert(list, Choice::new(label, options.clone(), *index))?,
            };
            self.ui.add_class(node, "setting");
            self.setting_nodes.push((node, i));
            if focus == Some(row.key.as_str()) && !view.confirming {
                first = Some(node);
            }
            if let Some(note) = &row.note {
                let n = self.ui.insert(list, Text::new(note.clone()))?;
                self.ui.add_class(n, "hint");
            }
            sticks |= row.stick.is_some();
        }
        if sticks {
            let panel = self.ui.insert(menu, Panel)?;
            self.ui.add_class(panel, "stick-row");
            let label = self
                .ui
                .insert(panel, Text::new(key("settings.stick.left")))?;
            self.ui.add_class(label, "small");
            let still = mer_input::InputTuning::default().preview(Side::Left, Vec2::ZERO);
            let view = self.ui.insert(panel, StickView::new(still))?;
            self.ui.add_class(view, "stick");
            self.stick = Some((view, label));
        }
        self.button(menu, "back", key("menu.back"))?;
        Ok(first)
    }

    fn button(
        &mut self,
        parent: UiNodeId,
        id: &str,
        label: TextSource,
    ) -> Result<UiNodeId, UiError> {
        let node = self.ui.insert(parent, Button::new(label))?;
        self.ui.set_id(node, id);
        self.ui.add_class(node, "menu-button");
        Ok(node)
    }

    /// Opens the menu for `screen`, replacing any other. The Settings screen draws `settings`
    /// and focuses the row `focus` again.
    fn open_menu(
        &mut self,
        screen: &Screen,
        progress: &Progress,
        current: Option<Round>,
        settings: Option<&SettingsView>,
        focus: Option<&str>,
    ) -> Result<(), UiError> {
        self.close_menu();
        if *screen == Screen::Playing {
            return Ok(());
        }
        let (id, root) = self.ui.push_screen(ScreenLayer::Menu);
        let fill = self.ui.insert(root, Panel)?;
        self.ui.add_class(fill, "fill");
        let menu = self.ui.insert(fill, Panel)?;
        self.ui.add_class(menu, "menu");
        let mut first = None;
        let title = |hud: &mut Self, text: TextSource, class: &str| -> Result<(), UiError> {
            let node = hud.ui.insert(menu, Text::new(text))?;
            hud.ui.add_class(node, class);
            Ok(())
        };
        match screen {
            Screen::Title => {
                title(self, key("menu.title"), "title")?;
                title(self, key("menu.tagline"), "hint")?;
                first = Some(self.button(menu, "play", key("menu.play"))?);
                self.button(menu, "settings", key("menu.settings"))?;
                self.button(menu, "quit", key("menu.quit"))?;
                title(self, key("menu.controls"), "hint")?;
            }
            Screen::Rounds => {
                title(self, key("menu.rounds"), "big")?;
                for round in Round::ALL {
                    let name = round_arg(&self.ui, round);
                    let i = round.index();
                    let label = if !progress.is_unlocked(round) {
                        args("menu.round_locked", &[("round", name)])
                    } else if let Some(best) = progress.best[i] {
                        args(
                            "menu.round_best",
                            &[("round", name), ("score", one_decimal(best))],
                        )
                    } else {
                        args("menu.round", &[("round", name)])
                    };
                    let b = self.button(menu, &format!("round.{}", i + 1), label)?;
                    if !progress.is_unlocked(round) {
                        self.ui.set_disabled(b, true);
                    } else if first.is_none() || current == Some(round) {
                        first = Some(b);
                    }
                    let ask = self
                        .ui
                        .insert(menu, Text::new(key(&format!("round.ask.{}", i + 1))))?;
                    self.ui.add_class(ask, "hint");
                }
                self.button(menu, "back", key("menu.back"))?;
            }
            Screen::Paused => {
                title(self, key("pause.title"), "big")?;
                first = Some(self.button(menu, "resume", key("pause.resume"))?);
                self.button(menu, "checkpoint", key("pause.checkpoint"))?;
                self.button(menu, "restart", key("pause.restart"))?;
                self.button(menu, "rounds", key("pause.rounds"))?;
                self.button(menu, "settings", key("menu.settings"))?;
                self.button(menu, "title", key("pause.title_screen"))?;
                title(self, key("menu.controls"), "hint")?;
            }
            Screen::Result(result) => {
                let name = round_arg(&self.ui, result.round);
                title(self, args("result.title", &[("round", name)]), "big")?;
                let score = result.card.shown();
                let score_text = if result.card.ten {
                    key("card.ten")
                } else {
                    args("card.score", &[("score", one_decimal(score))])
                };
                title(self, score_text, "score")?;
                for line in card_lines(result) {
                    title(self, line, "small")?;
                }
                if progress.finished && result.round == Round::NightRun {
                    title(self, key("result.finished"), "hint")?;
                }
                if let Some(next) = result.round.next().filter(|r| progress.is_unlocked(*r)) {
                    first = Some(self.button(menu, "next", key("result.next"))?);
                    let _ = next;
                }
                let again = self.button(menu, "again", key("result.again"))?;
                first.get_or_insert(again);
                self.button(menu, "rounds", key("result.rounds"))?;
            }
            Screen::Settings(_) => {
                self.ui.add_class(menu, "settings");
                if let Some(view) = settings {
                    first = self.settings_page(menu, view, focus)?;
                    self.settings_built = Some(view.clone());
                }
            }
            Screen::Playing => {}
        }
        if let Some(node) = first {
            self.ui.focus(node);
        }
        self.menu = Some((id, screen.clone()));
        Ok(())
    }
}

/// The class on the HUD screen's root that the theme styles the HUD under.
const HUD_CLASS: &str = "hud";

/// Seconds after a splash before the score card shows.
const CARD_DELAY_S: f32 = 0.8;

/// The score card's lines under the score.
fn card_lines(result: &RoundResult) -> Vec<TextSource> {
    let c = &result.card;
    let mut lines = vec![
        args(
            "card.line",
            &[("m", LocArg::Str(format!("{:.2}", c.offset_m)))],
        ),
        args("card.speed", &[("v", one_decimal(c.speed_m_s))]),
        args(
            "card.tilt",
            &[("deg", LocArg::Int(c.tilt_deg.round() as i64))],
        ),
    ];
    if result.cards.len() >= 3 {
        let card = |i: usize| LocArg::Int(result.cards[i].1 as i64);
        lines.push(args(
            "card.judges",
            &[("a", card(0)), ("b", card(1)), ("c", card(2))],
        ));
    }
    lines
}

fn bearing_deg(v: Vec3) -> f32 {
    v.x.atan2(-v.z).to_degrees().rem_euclid(360.0)
}

/// One frame of HUD and menus: shows what the session and screen call for, runs the UI, and
/// returns the menu choices made this frame.
pub fn hud_frame(
    hud: &mut Hud,
    s: &Session,
    input: &HudInput<'_>,
    ui_input: &UiFrameInput,
) -> Vec<MenuCommand> {
    hud.ui.set_viewport(input.width, input.height, input.scale);
    let progress = s.progress();
    // Menus follow the screen.
    let wanted_menu = !matches!(input.screen, Screen::Playing);
    let open = hud.menu.as_ref().map(|(_, screen)| screen.clone());
    // The Settings page is built again when what it shows changes, focused where it was.
    let mut stale = matches!(input.screen, Screen::Settings(_))
        && hud.settings_built.as_ref() != input.settings;
    // When only values changed they are set in place, so the list keeps its scroll.
    if let (true, Some(built), Some(view)) = (stale, &hud.settings_built, input.settings) {
        if open.as_ref() == Some(input.screen) && built.same_layout(view) {
            hud.settings_values(view);
            stale = false;
        }
    }
    if wanted_menu && (open.as_ref() != Some(input.screen) || stale) {
        let focus = match (&open, &hud.settings_built) {
            (Some(Screen::Settings(_)), Some(built)) => hud
                .focused_row()
                .and_then(|i| built.rows.get(i))
                .map(|r| r.key.clone()),
            _ => None,
        };
        if let Err(e) = hud.open_menu(
            input.screen,
            &progress,
            s.round,
            input.settings,
            focus.as_deref(),
        ) {
            eprintln!("sky-pool-drop: menu: {e}");
        }
    } else if !wanted_menu && open.is_some() {
        hud.close_menu();
    }
    // The countdown, and the stick of the focused dead-zone row (the left one otherwise).
    if let (Some(node), Some(left)) = (hud.confirm_text, input.confirm_s) {
        let secs = LocArg::Int(left.ceil() as i64);
        hud.text(node, "text", args("settings.confirm", &[("s", secs)]));
    }
    if let Some((view, label)) = hud.stick {
        let side = hud
            .focused_row()
            .and_then(|i| hud.settings_built.as_ref()?.rows.get(i)?.stick)
            .unwrap_or(Side::Left);
        let (preview, name) = match side {
            Side::Left => (input.sticks[0], "settings.stick.left"),
            Side::Right => (input.sticks[1], "settings.stick.right"),
        };
        hud.ui.set_prop(view, "stick", PropValue::Stick(preview));
        hud.text(label, "text", key(name));
    }
    if hud.subtitles != Some(input.subtitles) {
        hud.subtitles = Some(input.subtitles);
        input.subtitles.apply(&mut hud.ui, hud.subtitle);
    }

    let playing = s.round.is_some() && matches!(input.screen, Screen::Playing | Screen::Paused);
    let feet = s.feet();
    let movement = s.movement();

    // Round and height, top left.
    hud.show(hud.top_left, playing);
    hud.show(hud.top_right, playing);
    hud.show(hud.compass_row, playing);
    if let Some(round) = s.round.filter(|_| playing) {
        let name = round_arg(&hud.ui, round);
        hud.text(
            hud.round_text,
            "text",
            args("hud.round", &[("round", name)]),
        );
        let m = feet.0.y.max(0.0).round() as i64;
        hud.text(
            hud.height_text,
            "text",
            args("hud.height", &[("m", LocArg::Int(m))]),
        );
        let wind = s.troy_wind;
        let speed = (wind.x * wind.x + wind.z * wind.z).sqrt();
        hud.text(
            hud.wind_text,
            "text",
            args("hud.wind", &[("speed", LocArg::Int(speed.round() as i64))]),
        );
        hud.ui
            .set_prop(hud.compass, "heading", PropValue::Float(input.heading_deg));
        if speed > 0.3 {
            hud.ui
                .set_prop(hud.compass, "target", PropValue::Float(bearing_deg(wind)));
        }
    }

    // Toasts from this frame's events.
    let mut toast = None;
    for event in input.events {
        toast = match event {
            GameEvent::CheckpointReached(_) => Some(key("hud.checkpoint")),
            GameEvent::GustWarning => Some(key("hud.gust")),
            GameEvent::Slab(_) => Some(key("hud.slab")),
            GameEvent::NewBest(_, score) => {
                Some(args("hud.new_best", &[("score", one_decimal(*score))]))
            }
            GameEvent::Unlocked(round) => {
                let name = round_arg(&hud.ui, *round);
                Some(args("hud.unlocked", &[("round", name)]))
            }
            _ => None,
        }
        .or(toast);
    }
    if let Some(text) = toast {
        hud.text(hud.toast, "text", text);
        hud.toast_left = 2.2;
    }
    hud.toast_left = (hud.toast_left - input.dt).max(0.0);
    let alpha = (hud.toast_left / 0.4).min(1.0);
    hud.show(hud.toast_row, playing && hud.toast_left > 0.0);
    hud.ui.set_prop(hud.toast, "alpha", PropValue::Float(alpha));

    // Prompts: the start, tier one's lessons, and the camera beat's skip.
    let taught = progress.taught;
    let tier_one = s.round == Some(Round::TierOne);
    let mode = movement.map(|m| m.mode);
    let near_ladder = tier_one
        && s.phase == Phase::Climbing
        && feet.0.y < 135.5
        && mode.is_some_and(|m| m.is_grounded());
    let at_jump = tier_one && s.beam.is_none() && feet.0.x > 19.0 && feet.0.y > 140.0;
    let prompt = match s.phase {
        Phase::InCage => Some(("prompt.ride", input.interact.clone())),
        Phase::CameraBeat => Some(("prompt.skip", input.jump.clone())),
        Phase::Falling if tier_one && !taught[2] => Some(("prompt.steer", input.moving.clone())),
        _ if near_ladder && !taught[0] => Some(("prompt.climb", input.interact.clone())),
        _ if at_jump && !taught[1] => Some(("prompt.jump", input.jump.clone())),
        _ => None,
    };
    hud.show(
        hud.prompt_row,
        playing && prompt.is_some() && *input.screen == Screen::Playing,
    );
    if let Some((action, control)) = prompt {
        hud.text(hud.prompt, "action", key(action));
        hud.text(hud.prompt, "control", TextSource::Raw(control));
    }

    // Grip, while climbing or getting it back.
    let climbing = mode.is_some_and(|m| {
        matches!(
            m,
            mer_gameplay::MovementMode::Ladder | mer_gameplay::MovementMode::Climbing
        )
    });
    let stamina = movement.map_or(100.0, |m| m.stamina);
    hud.show(hud.meter_row, playing && (climbing || stamina < 99.5));
    hud.ui
        .set_prop(hud.meter, "value", PropValue::Float(stamina / 100.0));

    // Lachie's line.
    hud.show(hud.subtitle_row, playing && s.subtitle.is_some());
    if let Some((speaker, line, _)) = &s.subtitle {
        hud.text(hud.subtitle, "speaker", key(speaker));
        hud.text(hud.subtitle, "text", key(line));
    }

    // The score card while the crowd holds up their cards.
    // The splash reads first; the card comes up after it.
    let landed = match s.phase {
        Phase::Landed { left_s } => left_s < s.tuning.landing.card_s - CARD_DELAY_S,
        _ => false,
    } && s.card.is_some();
    hud.show(hud.card_fill, playing && landed);
    if let (true, Some(card)) = (landed, s.card) {
        let score = if card.ten {
            key("card.ten")
        } else {
            args("card.score", &[("score", one_decimal(card.shown()))])
        };
        hud.text(hud.card_score, "text", score);
        let result = RoundResult {
            round: s.round.unwrap_or(Round::TierOne),
            card,
            cards: s.cards.clone(),
            slabs: s.stats.slabs,
            misses: Vec::new(),
            time_s: 0.0,
            new_best: false,
        };
        for (i, line) in card_lines(&result).into_iter().enumerate() {
            if let Some(node) = hud.card_lines.get(i).copied() {
                hud.text(node, "text", line);
            }
        }
    }

    let out = hud.ui.update(&mut hud.cx, ui_input);
    let mut commands = Vec::new();
    for c in out.commands {
        let row = hud
            .setting_nodes
            .iter()
            .find(|(n, _)| *n == c.node)
            .map(|(_, i)| *i);
        let command = match (&c.action, c.id.as_deref()) {
            (UiAction::Closed, _) => {
                hud.menu = None;
                hud.settings_built = None;
                hud.setting_nodes.clear();
                Some(MenuCommand::Back)
            }
            (UiAction::Changed(value), _) if row.is_some() => {
                let input = match value {
                    PropValue::Bool(on) => Some(Input::Bool(*on)),
                    PropValue::Float(v) => Some(Input::Float(*v)),
                    PropValue::Int(i) => Some(Input::Index((*i).max(0) as usize)),
                    _ => None,
                };
                row.zip(input).map(|(i, v)| MenuCommand::Setting(i, v))
            }
            (UiAction::Activated, Some(id)) => match id {
                "play" => Some(MenuCommand::Play),
                "quit" => Some(MenuCommand::Quit),
                "back" => Some(MenuCommand::Back),
                "resume" => Some(MenuCommand::Resume),
                "checkpoint" => Some(MenuCommand::Checkpoint),
                "restart" => Some(MenuCommand::Restart),
                "rounds" => Some(MenuCommand::RoundSelect),
                "title" => Some(MenuCommand::TitleScreen),
                "settings" => Some(MenuCommand::Settings),
                "display.keep" => Some(MenuCommand::KeepDisplay),
                "display.revert" => Some(MenuCommand::RevertDisplay),
                page if page.starts_with("page.") => Page::ALL
                    .into_iter()
                    .find(|p| page.strip_prefix("page.") == Some(p.id()))
                    .map(MenuCommand::SettingsPage),
                "again" => match input.screen {
                    Screen::Result(r) => Some(MenuCommand::Start(r.round, Start::Hoist)),
                    _ => None,
                },
                "next" => match input.screen {
                    Screen::Result(r) => {
                        r.round.next().map(|n| MenuCommand::Start(n, Start::Hoist))
                    }
                    _ => None,
                },
                other => other
                    .strip_prefix("round.")
                    .and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| Round::from_index(n.wrapping_sub(1)))
                    .map(|r| MenuCommand::Start(r, Start::Hoist)),
            },
            _ => None,
        };
        commands.extend(command);
    }
    commands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hud() -> Hud {
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("content");
        let mut hud = Hud::new(&content, 1280.0, 720.0, 1.0, &[]).unwrap();
        hud.ui.update(&mut hud.cx, &UiFrameInput::default());
        hud
    }

    /// The night run's result screen is lit as the night, not the menus' afternoon.
    #[test]
    fn the_result_screen_is_lit_as_the_round_just_played() {
        use crate::bot::Bot;
        use crate::client::world_view::round_light;
        use crate::session::{SessionDesc, Start};
        use mer_gameplay::MemorySaveStorage;

        let mut s = Session::new(
            SessionDesc::shipped(0, 7).unwrap(),
            MemorySaveStorage::default(),
        )
        .unwrap();
        s.world.insert_resource(Progress {
            unlocked: [true; 4],
            ..Progress::default()
        });
        s.start_round(Round::NightRun, Start::Checkpoint).unwrap();
        let mut bot = Bot::new(Round::NightRun, Start::Checkpoint);
        for _ in 0..60 * 120 {
            let input = bot.act(&s);
            s.step(input);
            if s.phase == Phase::Over {
                break;
            }
        }
        assert_eq!(s.phase, Phase::Over, "the night run did not finish");
        // As the client does: quit the round, then show its result.
        let result = s.results.last().cloned().unwrap();
        s.quit_round();
        let screen = Screen::Result(Box::new(result));
        let lit = screen.lit_round(s.round);
        assert_eq!(lit, Some(Round::NightRun));
        assert!(round_light(lit).night);
        // The menus and play keep their own light.
        assert!(!round_light(Screen::Rounds.lit_round(s.round)).night);
        assert_eq!(
            Screen::Playing.lit_round(Some(Round::TierTwo)),
            Some(Round::TierTwo)
        );
    }

    #[test]
    fn settings_open_from_the_title_and_pause_menus_and_edit_a_row() {
        use crate::client::settings::Settings;
        use crate::session::SessionDesc;
        use mer_gameplay::MemorySaveStorage;
        use mer_ui::Dir;

        let (mut settings, _) = Settings::open(None);
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("content");
        let strings = mer_settings::source_strings(settings.store.catalogue());
        let mut hud = Hud::new(&content, 1280.0, 720.0, 1.0, &strings).unwrap();
        for screen in [Screen::Title, Screen::Paused] {
            hud.open_menu(&screen, &Progress::default(), None, None, None)
                .unwrap();
            hud.ui.update(&mut hud.cx, &UiFrameInput::default());
            assert_eq!(hud.ui.find("#settings").len(), 1, "{screen:?}");
        }
        let s = Session::new(
            SessionDesc::shipped(0, 7).unwrap(),
            MemorySaveStorage::default(),
        )
        .unwrap();
        let still = mer_input::InputTuning::default().preview(Side::Left, Vec2::ZERO);
        let frame = |hud: &mut Hud, view: &SettingsView, screen: &Screen, ui: &UiFrameInput| {
            let input = HudInput {
                screen,
                events: &[],
                heading_deg: 0.0,
                interact: String::new(),
                jump: String::new(),
                moving: String::new(),
                dt: 1.0 / 60.0,
                width: 1280.0,
                height: 720.0,
                scale: 1.0,
                settings: Some(view),
                confirm_s: None,
                sticks: [still, still],
                subtitles: SubtitleSettings::default(),
            };
            hud_frame(hud, &s, &input, ui)
        };

        // The Controls page: a widget per row and the stick visualiser.
        let screen = Screen::Settings(Page::Controls);
        let view = settings.view(Some(Page::Controls), &[]);
        frame(&mut hud, &view, &screen, &UiFrameInput::default());
        assert_eq!(hud.setting_nodes.len(), view.rows.len());
        assert!(hud.stick.is_some());
        assert_eq!(hud.ui.find(".tab").len(), view.pages.len());
        let kinds: Vec<&str> = hud
            .setting_nodes
            .iter()
            .filter_map(|(n, _)| hud.ui.widget(*n).map(|w| w.type_name()))
            .collect();
        for kind in ["Toggle", "Slider", "Choice"] {
            assert!(kinds.contains(&kind), "{kind}");
        }
        assert!(hud.ui.strings().take_missing().is_empty());

        // Left on the master volume (at 100%) asks for 95%; the page comes back focused on it.
        let screen = Screen::Settings(Page::Audio);
        let view = settings.view(Some(Page::Audio), &[]);
        frame(&mut hud, &view, &screen, &UiFrameInput::default());
        let master = view
            .rows
            .iter()
            .position(|r| r.key == "snd.master_db")
            .unwrap();
        let node = hud.setting_nodes[master].0;
        hud.ui.focus(node);
        let left = UiFrameInput {
            navigate: Some(Dir::Left),
            ..UiFrameInput::default()
        };
        let commands = frame(&mut hud, &view, &screen, &left);
        assert_eq!(commands, [MenuCommand::Setting(master, Input::Float(95.0))]);
        settings
            .edit(&view.rows[master], Input::Float(95.0))
            .unwrap();
        let view = settings.view(Some(Page::Audio), &[]);
        frame(&mut hud, &view, &screen, &UiFrameInput::default());
        assert_eq!(hud.focused_row(), Some(master));
        assert_eq!(hud.settings_built.as_ref(), Some(&view));
        // Only the value changed, so the row was not built again and the list kept its scroll.
        assert_eq!(hud.setting_nodes[master].0, node);
    }

    #[test]
    fn the_settings_page_fits_a_short_window_with_back_on_screen() {
        use crate::client::settings::Settings;
        use crate::session::SessionDesc;
        use mer_gameplay::MemorySaveStorage;

        let (settings, _) = Settings::open(None);
        let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("content");
        let strings = mer_settings::source_strings(settings.store.catalogue());
        let (w, h) = (960.0, 540.0);
        let mut hud = Hud::new(&content, w, h, 1.0, &strings).unwrap();
        let s = Session::new(
            SessionDesc::shipped(0, 7).unwrap(),
            MemorySaveStorage::default(),
        )
        .unwrap();
        let still = mer_input::InputTuning::default().preview(Side::Left, Vec2::ZERO);
        for page in [Page::Audio, Page::Controls] {
            let screen = Screen::Settings(page);
            let view = settings.view(Some(page), &[]);
            let input = HudInput {
                screen: &screen,
                events: &[],
                heading_deg: 0.0,
                interact: String::new(),
                jump: String::new(),
                moving: String::new(),
                dt: 1.0 / 60.0,
                width: w,
                height: h,
                scale: 1.0,
                settings: Some(&view),
                confirm_s: None,
                sticks: [still, still],
                subtitles: SubtitleSettings::default(),
            };
            hud_frame(&mut hud, &s, &input, &UiFrameInput::default());
            hud_frame(&mut hud, &s, &input, &UiFrameInput::default());
            let back = hud.ui.find("#back")[0];
            let rect = hud.ui.layout_rect(back).unwrap();
            assert!(
                rect.y >= 0.0 && rect.bottom() <= h,
                "{page:?}: Back at {rect:?}"
            );
            let tab = hud.ui.find(".tab")[0];
            assert!(hud.ui.layout_rect(tab).unwrap().y >= 0.0, "{page:?}");
        }
    }

    #[test]
    fn the_hud_is_shadowed_type_with_no_panels_and_a_grip_ring() {
        let mut hud = hud();
        let text = hud.ui.text();
        let family = ["Barlow Condensed".to_string()];
        let (regular, bold) = (
            text.find_font(&family, Some(400)),
            text.find_font(&family, Some(700)),
        );
        assert!(regular.is_some() && bold.is_some() && regular != bold);
        for node in [hud.top_left, hud.top_right, hud.compass_row, hud.meter_row] {
            let style = hud.ui.style(node).unwrap();
            assert_eq!(style.background.a, 0.0, "a panel behind the HUD");
        }
        for node in [hud.round_text, hud.height_text, hud.wind_text, hud.toast] {
            let style = hud.ui.style(node).unwrap();
            assert!(style.text_shadow.is_some(), "HUD type without a shadow");
            assert_eq!(style.font_weight, Some(400));
            assert_eq!(style.font_family, family);
        }
        for node in [hud.toast, hud.compass] {
            assert_eq!(hud.ui.style(node).unwrap().background.a, 0.0);
        }
        assert_eq!(
            hud.ui.widget(hud.meter).map(|w| w.type_name()),
            Some("RingMeter")
        );
        // The menus keep their panels and bold type.
        hud.open_menu(&Screen::Title, &Progress::default(), None, None, None)
            .unwrap();
        hud.ui.update(&mut hud.cx, &UiFrameInput::default());
        let menu = hud.ui.find(".menu")[0];
        assert!(hud.ui.style(menu).unwrap().background.a > 0.5);
        let play = hud.ui.find("#play")[0];
        assert_eq!(hud.ui.style(play).unwrap().font_weight, Some(700));
        assert!(hud.ui.style(play).unwrap().text_shadow.is_none());
    }
}
