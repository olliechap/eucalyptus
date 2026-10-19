//! The Settings screen: a [`PlayerSettings`](crate::PlayerSettings) view drawn with `euc_ui`
//! widgets on a menu screen, for a game to open from its title and pause menus.
//!
//! The screen has a title, a tab per page, a Keep or Revert line while a display change waits,
//! the page's rows in a list that scrolls, a note under a row that has one (Custom and
//! Recommended on the preset), the stick visualiser on a page with dead-zone rows, and Back.
//! Each frame [`SettingsScreen::show`] takes the [`ScreenState`]: when only values changed it
//! sets them in place, so the list keeps its scroll and focus; otherwise it builds the page
//! again, focused on the row that had focus. [`SettingsScreen::command`] turns what the player
//! did into a [`ScreenCommand`] for [`PlayerSettings::run`](crate::PlayerSettings::run).
//!
//! The game styles the screen through the class names in [`ScreenStyle`]. The defaults are
//! styled by [`SCREEN_STYLE`], which a game adds to its tree when it has no styling of its own.
//! Text comes from the string table: [`SCREEN_STRINGS`] are the English defaults, and a game
//! string with the same id wins.

use euc_input::StickPreview;
use euc_math::Vec2;
use euc_platform::Side;
use euc_ui::{
    Button, Choice, List, LocArg, Panel, PropValue, ScreenId, ScreenLayer, Slider, StickView, Text,
    TextSource, Toggle, UiAction, UiCommand, UiError, UiNodeId, UiTree,
};

use crate::menu::Page;
use crate::player::{RowControl, RowInput, SettingsView};

/// The screen's English text by string id. `settings.confirm` takes `{s}`, the seconds left;
/// `settings.recommended` takes `{preset}`.
pub const SCREEN_STRINGS: [(&str, &str); 11] = [
    ("settings.title", "Settings"),
    ("settings.back", "Back"),
    ("settings.keep", "Keep"),
    ("settings.revert", "Revert"),
    (
        "settings.confirm",
        "Keep this display mode? It goes back in {s} s.",
    ),
    (
        "settings.custom",
        "Custom: rows were changed after choosing the preset.",
    ),
    ("settings.recommended", "Recommended for this GPU: {preset}"),
    ("settings.refresh_highest", "Highest"),
    (
        "settings.look.counts",
        "{counts} mouse counts per full turn at this DPI",
    ),
    (
        "settings.stick.left",
        "Left stick: the ring is the dead zone, the dot what the game gets",
    ),
    (
        "settings.stick.right",
        "Right stick: the ring is the dead zone, the dot what the game gets",
    ),
];

/// The look of [`ScreenStyle::default`]'s class names over the engine's default theme (whose
/// colours it repeats): a panel in the middle of the screen, tabs in a row, compact rows in a
/// list that scrolls and gives up height first on a short window, and the stick visualiser
/// beside its label.
pub const SCREEN_STYLE: &str = r#"
.settings-fill { position: absolute; left: 0; top: 0; width: 100%; height: 100%; padding: 0; gap: 0;
        background: #00000000; corner-radius: 0; align-items: center; justify-content: center; }
.settings-panel { padding: 28 36; gap: 6; align-items: stretch; min-width: 620; max-width: 760; max-height: 96%; }
.settings-title { font-size: 30; }
.settings-tabs { flex-direction: row; gap: 6; padding: 0; background: #00000000; corner-radius: 0; justify-content: center; }
.settings-tab { font-size: 18; min-height: 34; }
.settings-tab-current { color: #ffd24a; }
.settings-confirm { gap: 6; align-items: center; background: #2b3140; }
.settings-button { font-size: 22; min-height: 44; }
.settings-list { gap: 6; max-height: 330; min-height: 0; }
.settings-list Text { flex-shrink: 0; }
.settings-row { font-size: 20; min-height: 32; flex-shrink: 0; }
.settings-note { font-size: 15; color: #9aa0ae; }
.settings-stick-row { flex-direction: row; gap: 12; padding: 4 0; background: #00000000; align-items: center; }
.settings-stick-label { font-size: 15; color: #9aa0ae; }
.settings-stick { width: 96; height: 96; }
"#;

/// The class names the screen puts on its parts: the game's styling hooks. Each is one or more
/// classes separated by spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenStyle {
    /// The full-screen panel the screen's panel sits in.
    pub fill: String,
    /// The screen's panel.
    pub panel: String,
    pub title: String,
    /// The row of page tabs.
    pub tabs: String,
    /// Each page tab.
    pub tab: String,
    /// Added to the open page's tab.
    pub tab_current: String,
    /// The Keep or Revert panel while a display change waits.
    pub confirm: String,
    /// The row of the Keep and Revert buttons.
    pub confirm_buttons: String,
    /// Keep, Revert and Back.
    pub button: String,
    /// The list the rows scroll in.
    pub list: String,
    /// Each row's control.
    pub row: String,
    /// A note under a row.
    pub note: String,
    /// The stick visualiser and its label.
    pub stick_row: String,
    pub stick_label: String,
    pub stick: String,
}

impl Default for ScreenStyle {
    fn default() -> Self {
        Self {
            fill: "settings-fill".into(),
            panel: "settings-panel".into(),
            title: "settings-title".into(),
            tabs: "settings-tabs".into(),
            tab: "settings-tab".into(),
            tab_current: "settings-tab-current".into(),
            confirm: "settings-confirm".into(),
            confirm_buttons: "settings-tabs".into(),
            button: "settings-button".into(),
            list: "settings-list".into(),
            row: "settings-row".into(),
            note: "settings-note".into(),
            stick_row: "settings-stick-row".into(),
            stick_label: "settings-stick-label".into(),
            stick: "settings-stick".into(),
        }
    }
}

/// What the screen shows this frame ([`PlayerSettings::screen_state`](crate::PlayerSettings::screen_state)).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenState {
    pub view: SettingsView,
    /// Seconds before a staged display change reverts.
    pub confirm_s: Option<f32>,
    /// Each stick through the player's dead zone, left then right, for the visualiser.
    pub sticks: [StickPreview; 2],
}

/// What the player did on the Settings screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScreenCommand {
    /// A page tab.
    Page(Page),
    /// A row's control changed: the row's index in the view and the control's value.
    Edit {
        row: usize,
        input: RowInput,
    },
    /// Keep the display mode on screen, or go back to the last one kept.
    KeepDisplay,
    RevertDisplay,
    /// Back, or the UI's back action, which closed the screen.
    Back,
}

/// Button ids: Keep, Revert, Back and each page's tab (`settings-page-<page id>`).
pub const KEEP_ID: &str = "settings-keep";
pub const REVERT_ID: &str = "settings-revert";
pub const BACK_ID: &str = "settings-back";
const PAGE_ID: &str = "settings-page-";

/// The Settings screen's widgets in a [`UiTree`].
#[derive(Clone, Debug, Default)]
pub struct SettingsScreen {
    style: ScreenStyle,
    screen: Option<ScreenId>,
    /// The view as built, its rows' nodes by index, the stick visualiser and its label, and
    /// the countdown line.
    built: Option<SettingsView>,
    rows: Vec<(UiNodeId, usize)>,
    stick: Option<(UiNodeId, UiNodeId)>,
    confirm: Option<UiNodeId>,
}

fn add_classes(ui: &mut UiTree, node: UiNodeId, classes: &str) {
    for class in classes.split_whitespace() {
        ui.add_class(node, class);
    }
}

impl SettingsScreen {
    pub fn new(style: ScreenStyle) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }

    pub fn style(&self) -> &ScreenStyle {
        &self.style
    }

    /// The menu screen while the Settings screen is open.
    pub fn screen(&self) -> Option<ScreenId> {
        self.screen
    }

    pub fn is_open(&self) -> bool {
        self.screen.is_some()
    }

    /// The view the widgets show.
    pub fn built(&self) -> Option<&SettingsView> {
        self.built.as_ref()
    }

    /// The widget of a row, by its index in the view.
    pub fn row_node(&self, row: usize) -> Option<UiNodeId> {
        self.rows.iter().find(|(_, i)| *i == row).map(|(n, _)| *n)
    }

    /// The rows' widgets in the order of the view.
    pub fn row_nodes(&self) -> Vec<UiNodeId> {
        self.rows.iter().map(|(n, _)| *n).collect()
    }

    /// The stick visualiser, on a page with dead-zone rows.
    pub fn stick_view(&self) -> Option<UiNodeId> {
        self.stick.map(|(view, _)| view)
    }

    /// The row that has focus, by its index in the view.
    pub fn focused_row(&self, ui: &UiTree) -> Option<usize> {
        let node = ui.focused()?;
        self.rows.iter().find(|(n, _)| *n == node).map(|(_, i)| *i)
    }

    /// Shows `state`: opens the screen, sets the values in place when only values changed, or
    /// builds the page again focused on the row that had focus. Then the display countdown,
    /// and the stick of the focused dead-zone row (the left one otherwise).
    pub fn show(&mut self, ui: &mut UiTree, state: &ScreenState) -> Result<ScreenId, UiError> {
        let view = &state.view;
        match (&self.built, self.screen) {
            (Some(built), Some(_)) if built == view => {}
            (Some(built), Some(_)) if built.same_layout(view) => self.set_values(ui, view),
            _ => {
                let focus = self
                    .focused_row(ui)
                    .and_then(|i| self.built.as_ref()?.rows.get(i))
                    .map(|r| r.key.clone());
                self.open(ui, view, focus.as_deref())?;
            }
        }
        if let (Some(node), Some(left)) = (self.confirm, state.confirm_s) {
            let secs = LocArg::Int(left.ceil() as i64);
            let text = TextSource::Loc(
                euc_ui::LocKey::from_id("settings.confirm"),
                vec![("s".to_string(), secs)],
            );
            ui.set_prop(node, "text", PropValue::Text(text));
        }
        if let Some((stick, label)) = self.stick {
            let side = self
                .focused_row(ui)
                .and_then(|i| self.built.as_ref()?.rows.get(i)?.stick)
                .unwrap_or(Side::Left);
            let (preview, name) = match side {
                Side::Left => (state.sticks[0], "settings.stick.left"),
                Side::Right => (state.sticks[1], "settings.stick.right"),
            };
            ui.set_prop(stick, "stick", PropValue::Stick(preview));
            ui.set_prop(label, "text", PropValue::Text(TextSource::key(name)));
        }
        self.screen.ok_or(UiError::DeadNode)
    }

    /// Pops the screen, if it is open.
    pub fn close(&mut self, ui: &mut UiTree) {
        if let Some(id) = self.screen {
            ui.pop_screen(id);
        }
        self.forget();
    }

    fn forget(&mut self) {
        self.screen = None;
        self.built = None;
        self.rows.clear();
        self.stick = None;
        self.confirm = None;
    }

    /// What `command` means on this screen; `None` for a command from another screen. The UI's
    /// back action has closed the screen already, and reads as [`ScreenCommand::Back`].
    pub fn command(&mut self, command: &UiCommand) -> Option<ScreenCommand> {
        if self.screen.is_none() || command.screen != self.screen {
            return None;
        }
        match (&command.action, command.id.as_deref()) {
            (UiAction::Closed, _) => {
                self.forget();
                Some(ScreenCommand::Back)
            }
            (UiAction::Changed(value), _) => {
                let row = self
                    .rows
                    .iter()
                    .find(|(n, _)| *n == command.node)
                    .map(|(_, i)| *i)?;
                let input = match value {
                    PropValue::Bool(on) => RowInput::Bool(*on),
                    PropValue::Float(v) => RowInput::Float(*v),
                    PropValue::Int(i) => RowInput::Index((*i).max(0) as usize),
                    _ => return None,
                };
                Some(ScreenCommand::Edit { row, input })
            }
            (UiAction::Activated, Some(KEEP_ID)) => Some(ScreenCommand::KeepDisplay),
            (UiAction::Activated, Some(REVERT_ID)) => Some(ScreenCommand::RevertDisplay),
            (UiAction::Activated, Some(BACK_ID)) => Some(ScreenCommand::Back),
            (UiAction::Activated, Some(id)) => {
                let page = id.strip_prefix(PAGE_ID)?;
                Page::ALL
                    .into_iter()
                    .find(|p| p.id() == page)
                    .map(ScreenCommand::Page)
            }
            _ => None,
        }
    }

    /// Shows the values of `view`, which has the layout already built.
    fn set_values(&mut self, ui: &mut UiTree, view: &SettingsView) {
        for (node, i) in &self.rows {
            let value = match view.rows.get(*i).map(|r| &r.control) {
                Some(RowControl::Toggle(on)) => PropValue::Bool(*on),
                Some(RowControl::Slider { value, .. }) => PropValue::Float(*value),
                Some(RowControl::Choice { index, .. }) => PropValue::Int(*index as i64),
                None => continue,
            };
            ui.set_prop(*node, "value", value);
        }
        self.built = Some(view.clone());
    }

    /// Opens the screen on `view`, replacing what it showed, and focuses the row `focus`, else
    /// Keep while a display change waits, else the open page's tab.
    fn open(
        &mut self,
        ui: &mut UiTree,
        view: &SettingsView,
        focus: Option<&str>,
    ) -> Result<(), UiError> {
        self.close(ui);
        let (id, root) = ui.push_screen(ScreenLayer::Menu);
        self.screen = Some(id);
        let style = self.style.clone();
        let fill = ui.insert(root, Panel)?;
        add_classes(ui, fill, &style.fill);
        let panel = ui.insert(fill, Panel)?;
        add_classes(ui, panel, &style.panel);
        let title = ui.insert(panel, Text::new(TextSource::key("settings.title")))?;
        add_classes(ui, title, &style.title);
        let tabs = ui.insert(panel, Panel)?;
        add_classes(ui, tabs, &style.tabs);
        let mut first = None;
        for page in &view.pages {
            let tab = ui.insert(tabs, Button::new(TextSource::from(page.title())))?;
            ui.set_id(tab, &format!("{PAGE_ID}{}", page.id()));
            add_classes(ui, tab, &style.tab);
            if *page == view.page {
                add_classes(ui, tab, &style.tab_current);
                first = Some(tab);
            }
        }
        if view.confirming {
            let confirm = ui.insert(panel, Panel)?;
            add_classes(ui, confirm, &style.confirm);
            let text = ui.insert(confirm, Text::new(TextSource::Raw(String::new())))?;
            self.confirm = Some(text);
            let buttons = ui.insert(confirm, Panel)?;
            add_classes(ui, buttons, &style.confirm_buttons);
            let keep = self.button(ui, buttons, KEEP_ID, "settings.keep")?;
            self.button(ui, buttons, REVERT_ID, "settings.revert")?;
            first = Some(keep);
        }
        // The rows scroll in a list, so a long page keeps the tabs and Back on screen.
        let list = ui.insert(panel, List)?;
        add_classes(ui, list, &style.list);
        let mut sticks = false;
        for (i, row) in view.rows.iter().enumerate() {
            let label = TextSource::from(row.name);
            let node = match &row.control {
                RowControl::Toggle(on) => ui.insert(list, Toggle::new(label, *on))?,
                RowControl::Slider {
                    value,
                    min,
                    max,
                    step,
                } => ui.insert(list, Slider::new(label, *value, *min, *max, *step))?,
                RowControl::Choice { options, index } => {
                    ui.insert(list, Choice::new(label, options.clone(), *index))?
                }
            };
            add_classes(ui, node, &style.row);
            if row.locked {
                ui.set_disabled(node, true);
            }
            self.rows.push((node, i));
            if focus == Some(row.key.as_str()) && !view.confirming {
                first = Some(node);
            }
            if let Some(note) = &row.note {
                let n = ui.insert(list, Text::new(note.clone()))?;
                add_classes(ui, n, &style.note);
            }
            sticks |= row.stick.is_some();
        }
        if sticks {
            let row = ui.insert(panel, Panel)?;
            add_classes(ui, row, &style.stick_row);
            let label = ui.insert(row, Text::new(TextSource::key("settings.stick.left")))?;
            add_classes(ui, label, &style.stick_label);
            let still = euc_input::InputTuning::default().preview(Side::Left, Vec2::ZERO);
            let view = ui.insert(row, StickView::new(still))?;
            add_classes(ui, view, &style.stick);
            self.stick = Some((view, label));
        }
        self.button(ui, panel, BACK_ID, "settings.back")?;
        self.built = Some(view.clone());
        if let Some(node) = first {
            ui.focus(node);
        }
        Ok(())
    }

    /// A button with an id, labelled with the string `label`.
    fn button(
        &self,
        ui: &mut UiTree,
        parent: UiNodeId,
        id: &str,
        label: &str,
    ) -> Result<UiNodeId, UiError> {
        let node = ui.insert(parent, Button::new(TextSource::key(label)))?;
        ui.set_id(node, id);
        add_classes(ui, node, &self.style.button);
        Ok(node)
    }
}
