//! The session browser and lobby (UI-09): a model of the sessions a player may join and of
//! their party, and the menu screen that shows it.
//!
//! Nothing here calls a service. The game client passes data in ([`SessionBrowser::set_sessions`],
//! [`SessionBrowser::set_party`], [`SessionBrowser::set_status`]) and carries out what the
//! player asked for, which the screen hands back as a [`BrowserCommand`]. The model keeps the
//! filter, the sort order and the selection, by session key, so a refresh that reorders the
//! list keeps the player on the session they were looking at.
//!
//! [`SessionBrowserScreen`] draws the model with the engine's widgets on a menu screen: a
//! title, the filter row (mode, region, hide full), the sessions in a list that scrolls, a
//! status line, the party with its ready check, and the buttons. A game styles it through
//! [`BrowserStyle`]'s class names; [`BROWSER_STYLE`] styles the defaults, and
//! [`BROWSER_STRINGS`] are the English text by string id.

use crate::loc::{LocArg, StringTable};
use crate::tree::{ScreenId, ScreenLayer, UiAction, UiCommand, UiNodeId, UiTree};
use crate::widget::{List, PropValue};
use crate::widgets::{Button, Choice, Panel, Text, TextSource, Toggle};
use crate::UiError;

/// A session's key, opaque to the UI: the game client maps it to its own session id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionKey(pub u128);

/// One session in the browser. `name`, `mode` and `region` are shown as they are: the game
/// client passes display text (a host's name, a mode's localised name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub key: SessionKey,
    pub name: String,
    pub mode: String,
    pub region: String,
    pub players: u16,
    pub player_cap: u16,
    /// The measured round trip to the session's region, when there is one.
    pub ping_ms: Option<u32>,
    /// Party members already in the session.
    pub party_members: u16,
}

impl SessionRow {
    pub fn is_full(&self) -> bool {
        self.players >= self.player_cap
    }
}

/// The order sessions are listed in. Ties go to the name and then the key, so the order never
/// depends on the order the data arrived in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionSort {
    /// Sessions with party members first, then the lowest ping; unmeasured sessions last.
    #[default]
    Best,
    /// The most players first.
    Players,
    Name,
}

/// Which sessions are listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionFilter {
    /// Text the name has to contain, compared without case. Empty matches all.
    pub search: String,
    pub mode: Option<String>,
    pub region: Option<String>,
    pub hide_full: bool,
    /// Sessions measured above this are left out; unmeasured ones stay.
    pub max_ping_ms: Option<u32>,
}

impl SessionFilter {
    pub fn matches(&self, row: &SessionRow) -> bool {
        let search = self.search.trim().to_lowercase();
        (search.is_empty() || row.name.to_lowercase().contains(&search))
            && self.mode.as_ref().is_none_or(|m| *m == row.mode)
            && self.region.as_ref().is_none_or(|r| *r == row.region)
            && !(self.hide_full && row.is_full())
            && match (self.max_ping_ms, row.ping_ms) {
                (Some(max), Some(ping)) => ping <= max,
                _ => true,
            }
    }
}

/// Where a party member is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemberPresence {
    #[default]
    Offline,
    Online,
    InMatch,
}

/// One party member in the lobby.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LobbyMember {
    /// Opaque to the UI, like [`SessionKey`].
    pub key: u128,
    pub name: String,
    pub leader: bool,
    /// The member is this player.
    pub local: bool,
    pub ready: bool,
    pub presence: MemberPresence,
}

/// What the browser is waiting for or could not do. The game client sets it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BrowserStatus {
    #[default]
    Idle,
    /// A refresh is out.
    Loading,
    /// A join is out for this session.
    Joining(SessionKey),
    /// The last request failed: a string id for the reason (`sessions.error.<reason>`).
    Failed(String),
}

/// What the player asked for. The game client carries it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserCommand {
    Refresh,
    Join(SessionKey),
    /// Start a private session for the party.
    Create,
    /// The player's own ready check.
    SetReady(bool),
    LeaveParty,
    /// Back, or the UI's back action, which closed the screen.
    Back,
}

/// The session browser's state. See the module docs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionBrowser {
    sessions: Vec<SessionRow>,
    party: Vec<LobbyMember>,
    filter: SessionFilter,
    sort: SessionSort,
    selected: Option<SessionKey>,
    status: BrowserStatus,
}

impl SessionBrowser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the sessions. A second row with a key already taken is dropped. The selection
    /// stays on its session while that session is still listed, and otherwise moves to the
    /// first one listed. A join that was out for a session no longer there goes back to idle.
    pub fn set_sessions(&mut self, sessions: Vec<SessionRow>) {
        self.sessions.clear();
        for row in sessions {
            if !self.sessions.iter().any(|r| r.key == row.key) {
                self.sessions.push(row);
            }
        }
        if let BrowserStatus::Joining(key) = self.status
            && !self.sessions.iter().any(|r| r.key == key)
        {
            self.status = BrowserStatus::Idle;
        }
        self.keep_selection();
    }

    /// Replaces the party: the leader first, then the others in the order given.
    pub fn set_party(&mut self, mut party: Vec<LobbyMember>) {
        party.sort_by_key(|m| !m.leader);
        self.party = party;
    }

    pub fn set_status(&mut self, status: BrowserStatus) {
        self.status = status;
    }

    pub fn set_filter(&mut self, filter: SessionFilter) {
        self.filter = filter;
        self.keep_selection();
    }

    pub fn set_sort(&mut self, sort: SessionSort) {
        self.sort = sort;
    }

    pub fn filter(&self) -> &SessionFilter {
        &self.filter
    }

    pub fn sort(&self) -> SessionSort {
        self.sort
    }

    pub fn status(&self) -> &BrowserStatus {
        &self.status
    }

    pub fn party(&self) -> &[LobbyMember] {
        &self.party
    }

    /// Every session passed in, listed or not.
    pub fn sessions(&self) -> &[SessionRow] {
        &self.sessions
    }

    /// The sessions the filter lets through, in the sort order.
    pub fn visible(&self) -> Vec<&SessionRow> {
        let mut rows: Vec<&SessionRow> = self
            .sessions
            .iter()
            .filter(|r| self.filter.matches(r))
            .collect();
        let tie = |a: &SessionRow, b: &SessionRow| a.name.cmp(&b.name).then(a.key.cmp(&b.key));
        match self.sort {
            SessionSort::Best => rows.sort_by(|a, b| {
                (b.party_members > 0)
                    .cmp(&(a.party_members > 0))
                    .then(
                        a.ping_ms
                            .unwrap_or(u32::MAX)
                            .cmp(&b.ping_ms.unwrap_or(u32::MAX)),
                    )
                    .then(tie(a, b))
            }),
            SessionSort::Players => rows.sort_by(|a, b| b.players.cmp(&a.players).then(tie(a, b))),
            SessionSort::Name => rows.sort_by(|a, b| tie(a, b)),
        }
        rows
    }

    /// The modes of the sessions passed in, sorted, each once: the filter's choices.
    pub fn modes(&self) -> Vec<String> {
        distinct(self.sessions.iter().map(|r| &r.mode))
    }

    /// The regions of the sessions passed in, sorted, each once.
    pub fn regions(&self) -> Vec<String> {
        distinct(self.sessions.iter().map(|r| &r.region))
    }

    pub fn selected(&self) -> Option<&SessionRow> {
        let key = self.selected?;
        self.sessions.iter().find(|r| r.key == key)
    }

    /// Selects a listed session; false, and no change, for one that is not listed.
    pub fn select(&mut self, key: SessionKey) -> bool {
        let listed = self.visible().iter().any(|r| r.key == key);
        if listed {
            self.selected = Some(key);
        }
        listed
    }

    /// Moves the selection `delta` rows down the list, stopping at the ends.
    pub fn move_selection(&mut self, delta: i32) {
        let rows = self.visible();
        if rows.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|key| rows.iter().position(|r| r.key == key))
            .unwrap_or(0) as i64;
        let to = (at + i64::from(delta)).clamp(0, rows.len() as i64 - 1) as usize;
        self.selected = Some(rows[to].key);
    }

    /// Whether `key` can be joined now: it is listed, it has room, and no join is out.
    pub fn can_join(&self, key: SessionKey) -> bool {
        !matches!(self.status, BrowserStatus::Joining(_))
            && self.visible().iter().any(|r| r.key == key && !r.is_full())
    }

    /// The join of the selected session, when it can be joined. The browser shows it as
    /// joining until the game client sets another status.
    pub fn join_selected(&mut self) -> Option<BrowserCommand> {
        let key = self.selected?;
        self.join(key)
    }

    fn join(&mut self, key: SessionKey) -> Option<BrowserCommand> {
        if !self.can_join(key) {
            return None;
        }
        self.selected = Some(key);
        self.status = BrowserStatus::Joining(key);
        Some(BrowserCommand::Join(key))
    }

    /// The local member's ready check turned over, when the player is in a party.
    pub fn toggle_ready(&self) -> Option<BrowserCommand> {
        let me = self.party.iter().find(|m| m.local)?;
        Some(BrowserCommand::SetReady(!me.ready))
    }

    /// True when the party has members and every one of them is ready.
    pub fn all_ready(&self) -> bool {
        !self.party.is_empty() && self.party.iter().all(|m| m.ready)
    }

    fn keep_selection(&mut self) {
        let rows = self.visible();
        let kept = self
            .selected
            .filter(|key| rows.iter().any(|r| r.key == *key));
        self.selected = kept.or_else(|| rows.first().map(|r| r.key));
    }
}

fn distinct<'a>(values: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = values.cloned().collect();
    out.sort();
    out.dedup();
    out
}

/// The screen's English text by string id, as MessageFormat 2 messages (UI-11). `sessions.row`
/// takes `$name`, `$mode`, `$region`, `$players`, `$cap` and `$ping`;
/// `sessions.row.unmeasured` all but `$ping`; the `.party` forms are the same rows with the
/// player's party in them, which say so in text as well as by colour (UI-16).
/// `sessions.member` takes `$name` and `$state`, and `sessions.member.leading` the same for the
/// leader, whose label stays whatever the state.
pub const BROWSER_STRINGS: [(&str, &str); 26] = [
    ("sessions.title", "Sessions"),
    ("sessions.filter.mode", "Mode"),
    ("sessions.filter.region", "Region"),
    ("sessions.filter.any", "Any"),
    ("sessions.filter.hide_full", "Hide full"),
    (
        "sessions.row",
        "{$name}  {$mode}  {$region}  {$players}/{$cap}  {$ping} ms",
    ),
    (
        "sessions.row.unmeasured",
        "{$name}  {$mode}  {$region}  {$players}/{$cap}",
    ),
    (
        "sessions.row.party",
        "{$name}  {$mode}  {$region}  {$players}/{$cap}  {$ping} ms  Your party",
    ),
    (
        "sessions.row.unmeasured.party",
        "{$name}  {$mode}  {$region}  {$players}/{$cap}  Your party",
    ),
    ("sessions.empty", "No sessions to show"),
    ("sessions.loading", "Looking for sessions"),
    ("sessions.joining", "Joining"),
    ("sessions.error.full", "That session is full"),
    ("sessions.error.gone", "That session has ended"),
    (
        "sessions.error.denied",
        "You are not in that session's party",
    ),
    ("sessions.error.offline", "The service cannot be reached"),
    ("sessions.party", "Party"),
    ("sessions.party.none", "You are not in a party"),
    ("sessions.member", "{$name}  {$state}"),
    ("sessions.member.leading", "{$name}  Leader  {$state}"),
    ("sessions.member.ready", "Ready"),
    ("sessions.member.not_ready", "Not ready"),
    ("sessions.member.offline", "Offline"),
    ("sessions.member.in_match", "In a match"),
    ("sessions.join", "Join"),
    ("sessions.create", "New session"),
];

/// The rest of the screen's English text: the buttons under the lists.
pub const BROWSER_BUTTON_STRINGS: [(&str, &str); 4] = [
    ("sessions.refresh", "Refresh"),
    ("sessions.ready", "Ready"),
    ("sessions.leave", "Leave party"),
    ("sessions.back", "Back"),
];

/// Adds [`BROWSER_STRINGS`] and [`BROWSER_BUTTON_STRINGS`] to `ui` as locale `locale`.
pub fn add_browser_strings(ui: &mut UiTree, locale: &str) -> Result<(), UiError> {
    let mut table = StringTable::new(locale);
    for (id, text) in BROWSER_STRINGS.iter().chain(&BROWSER_BUTTON_STRINGS) {
        table.insert(id, *text)?;
    }
    ui.strings_mut().add(table);
    Ok(())
}

/// The look of [`BrowserStyle::default`]'s class names over the engine's default theme: a panel
/// in the middle of the screen, the filters in a row, compact session rows in a list that
/// scrolls, the party under it and the buttons in a row.
pub const BROWSER_STYLE: &str = r#"
.sessions-fill { position: absolute; left: 0; top: 0; width: 100%; height: 100%; padding: 0; gap: 0;
        background: #00000000; corner-radius: 0; align-items: center; justify-content: center; }
.sessions-panel { padding: 16 20; gap: 6; align-items: stretch; min-width: 560; max-width: 760; max-height: 98%; }
.sessions-title { font-size: 24; }
.sessions-filters { flex-direction: row; gap: 6; padding: 0; background: #00000000; corner-radius: 0; }
.sessions-filter { font-size: 14; min-height: 28; padding: 4 8; flex-grow: 1; }
.sessions-list { gap: 3; max-height: 132; min-height: 0; }
.sessions-row { font-size: 15; min-height: 28; padding: 4 10; flex-shrink: 0; justify-content: start; }
.sessions-row-full { color: #8a909c; }
.sessions-row-party { background: #2f4a3c; }
.sessions-status { font-size: 14; color: #9aa0ae; }
.sessions-party { gap: 2; padding: 8 10; background: #161a21; corner-radius: 6; }
.sessions-party-title { font-size: 15; }
.sessions-member { font-size: 14; color: #c9ced9; }
.sessions-member-ready { color: #7fe08a; }
.sessions-buttons { flex-direction: row; gap: 6; padding: 0; background: #00000000; corner-radius: 0; justify-content: center; }
.sessions-button { font-size: 14; min-height: 30; padding: 4 10; }
"#;

/// The class names the screen puts on its parts. Each is one or more classes separated by
/// spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserStyle {
    pub fill: String,
    pub panel: String,
    pub title: String,
    pub filters: String,
    /// Each filter control.
    pub filter: String,
    pub list: String,
    /// Each session.
    pub row: String,
    /// Added to a full session.
    pub row_full: String,
    /// Added to a session with party members in it.
    pub row_party: String,
    pub status: String,
    pub party: String,
    pub party_title: String,
    pub member: String,
    /// Added to a member who is ready.
    pub member_ready: String,
    pub buttons: String,
    pub button: String,
}

impl Default for BrowserStyle {
    fn default() -> Self {
        Self {
            fill: "sessions-fill".into(),
            panel: "sessions-panel".into(),
            title: "sessions-title".into(),
            filters: "sessions-filters".into(),
            filter: "sessions-filter".into(),
            list: "sessions-list".into(),
            row: "sessions-row".into(),
            row_full: "sessions-row-full".into(),
            row_party: "sessions-row-party".into(),
            status: "sessions-status".into(),
            party: "sessions-party".into(),
            party_title: "sessions-party-title".into(),
            member: "sessions-member".into(),
            member_ready: "sessions-member-ready".into(),
            buttons: "sessions-buttons".into(),
            button: "sessions-button".into(),
        }
    }
}

/// Widget ids: the filter controls, the status line and the buttons. A session's row is
/// `sessions-row-<index in the list>` and a member's line `sessions-member-<index>`.
pub const MODE_ID: &str = "sessions-mode";
pub const REGION_ID: &str = "sessions-region";
pub const HIDE_FULL_ID: &str = "sessions-hide-full";
pub const STATUS_ID: &str = "sessions-status";
pub const JOIN_ID: &str = "sessions-join";
pub const CREATE_ID: &str = "sessions-create";
pub const REFRESH_ID: &str = "sessions-refresh";
pub const READY_ID: &str = "sessions-ready";
pub const LEAVE_ID: &str = "sessions-leave";
pub const BACK_ID: &str = "sessions-back";
const ROW_ID: &str = "sessions-row-";
const MEMBER_ID: &str = "sessions-member-";

/// The session browser's widgets in a [`UiTree`].
#[derive(Clone, Debug, Default)]
pub struct SessionBrowserScreen {
    style: BrowserStyle,
    screen: Option<ScreenId>,
    /// The model as built, and each session row's node and key.
    built: Option<SessionBrowser>,
    rows: Vec<(UiNodeId, SessionKey)>,
    /// The filter choices as built: index 0 is "any".
    modes: Vec<String>,
    regions: Vec<String>,
}

fn add_classes(ui: &mut UiTree, node: UiNodeId, classes: &str) {
    for class in classes.split_whitespace() {
        ui.add_class(node, class);
    }
}

fn int(value: impl Into<i64>) -> LocArg {
    LocArg::Int(value.into())
}

fn row_text(row: &SessionRow) -> TextSource {
    let mut args = vec![
        ("name".to_string(), LocArg::Str(row.name.clone())),
        ("mode".to_string(), LocArg::Str(row.mode.clone())),
        ("region".to_string(), LocArg::Str(row.region.clone())),
        ("players".to_string(), int(row.players)),
        ("cap".to_string(), int(row.player_cap)),
    ];
    let id = match (row.ping_ms, row.party_members > 0) {
        (Some(ping), party) => {
            args.push(("ping".to_string(), int(ping)));
            if party {
                "sessions.row.party"
            } else {
                "sessions.row"
            }
        }
        (None, false) => "sessions.row.unmeasured",
        (None, true) => "sessions.row.unmeasured.party",
    };
    TextSource::Loc(crate::LocKey::from_id(id), args)
}

impl SessionBrowserScreen {
    pub fn new(style: BrowserStyle) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }

    pub fn screen(&self) -> Option<ScreenId> {
        self.screen
    }

    pub fn is_open(&self) -> bool {
        self.screen.is_some()
    }

    /// The session whose row has focus.
    pub fn focused_session(&self, ui: &UiTree) -> Option<SessionKey> {
        let node = ui.focused()?;
        self.rows.iter().find(|(n, _)| *n == node).map(|(_, k)| *k)
    }

    /// Shows `model`: opens the screen, or builds it again when the model changed since it was
    /// built, keeping focus on the control or the session that had it.
    pub fn show(&mut self, ui: &mut UiTree, model: &SessionBrowser) -> Result<ScreenId, UiError> {
        if self.screen.is_none() || self.built.as_ref() != Some(model) {
            let session = self.focused_session(ui);
            let control = ui
                .focused()
                .and_then(|n| ui.node_id(n).map(String::from))
                .filter(|id| !id.starts_with(ROW_ID));
            self.open(ui, model, session, control.as_deref())?;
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
        self.modes.clear();
        self.regions.clear();
    }

    /// What `command` means on this screen; `None` for a command from another screen and for
    /// one the screen dealt with itself (a filter change goes into `model`, and the next
    /// [`show`](Self::show) lists what it lets through). The selection follows the focused
    /// session, so Join joins the row the player was last on.
    pub fn command(
        &mut self,
        ui: &UiTree,
        model: &mut SessionBrowser,
        command: &UiCommand,
    ) -> Option<BrowserCommand> {
        if self.screen.is_none() || command.screen != self.screen {
            return None;
        }
        if let Some(key) = self.focused_session(ui) {
            model.select(key);
        }
        let pick = |options: &[String], index: i64| {
            usize::try_from(index - 1)
                .ok()
                .and_then(|i| options.get(i).cloned())
        };
        match (&command.action, command.id.as_deref()) {
            (UiAction::Closed, _) => {
                self.forget();
                Some(BrowserCommand::Back)
            }
            (UiAction::Changed(PropValue::Int(i)), Some(MODE_ID)) => {
                let mut filter = model.filter().clone();
                filter.mode = pick(&self.modes, *i);
                model.set_filter(filter);
                None
            }
            (UiAction::Changed(PropValue::Int(i)), Some(REGION_ID)) => {
                let mut filter = model.filter().clone();
                filter.region = pick(&self.regions, *i);
                model.set_filter(filter);
                None
            }
            (UiAction::Changed(PropValue::Bool(on)), Some(HIDE_FULL_ID)) => {
                let mut filter = model.filter().clone();
                filter.hide_full = *on;
                model.set_filter(filter);
                None
            }
            (UiAction::Activated, Some(JOIN_ID)) => model.join_selected(),
            (UiAction::Activated, Some(CREATE_ID)) => Some(BrowserCommand::Create),
            (UiAction::Activated, Some(REFRESH_ID)) => Some(BrowserCommand::Refresh),
            (UiAction::Activated, Some(READY_ID)) => model.toggle_ready(),
            (UiAction::Activated, Some(LEAVE_ID)) => {
                (!model.party().is_empty()).then_some(BrowserCommand::LeaveParty)
            }
            (UiAction::Activated, Some(BACK_ID)) => Some(BrowserCommand::Back),
            (UiAction::Activated, Some(id)) if id.starts_with(ROW_ID) => {
                let key = self
                    .rows
                    .iter()
                    .find(|(n, _)| *n == command.node)
                    .map(|(_, k)| *k)?;
                model.join(key)
            }
            _ => None,
        }
    }

    fn button(
        &self,
        ui: &mut UiTree,
        parent: UiNodeId,
        id: &str,
        text: &str,
        enabled: bool,
    ) -> Result<UiNodeId, UiError> {
        let node = ui.insert(parent, Button::new(TextSource::key(text)))?;
        ui.set_id(node, id);
        add_classes(ui, node, &self.style.button);
        ui.set_disabled(node, !enabled);
        Ok(node)
    }

    fn choice(
        &self,
        ui: &mut UiTree,
        parent: UiNodeId,
        id: &str,
        label: &str,
        options: &[String],
        current: Option<&String>,
    ) -> Result<UiNodeId, UiError> {
        let mut shown = vec![TextSource::key("sessions.filter.any")];
        shown.extend(options.iter().map(|o| TextSource::Raw(o.clone())));
        let index = current
            .and_then(|c| options.iter().position(|o| o == c))
            .map_or(0, |i| i + 1);
        let node = ui.insert(parent, Choice::new(TextSource::key(label), shown, index))?;
        ui.set_id(node, id);
        add_classes(ui, node, &self.style.filter);
        Ok(node)
    }

    fn open(
        &mut self,
        ui: &mut UiTree,
        model: &SessionBrowser,
        focus_session: Option<SessionKey>,
        focus_control: Option<&str>,
    ) -> Result<(), UiError> {
        self.close(ui);
        let (id, root) = ui.push_screen(ScreenLayer::Menu);
        self.screen = Some(id);
        let style = self.style.clone();
        let fill = ui.insert(root, Panel)?;
        add_classes(ui, fill, &style.fill);
        let panel = ui.insert(fill, Panel)?;
        add_classes(ui, panel, &style.panel);
        let title = ui.insert(panel, Text::new(TextSource::key("sessions.title")))?;
        add_classes(ui, title, &style.title);

        // A filter value no session has any more stays among the choices while it is set.
        let with = |mut options: Vec<String>, current: &Option<String>| {
            if let Some(c) = current
                && !options.contains(c)
            {
                options.push(c.clone());
                options.sort();
            }
            options
        };
        self.modes = with(model.modes(), &model.filter().mode);
        self.regions = with(model.regions(), &model.filter().region);
        let filters = ui.insert(panel, Panel)?;
        add_classes(ui, filters, &style.filters);
        let (modes, regions) = (self.modes.clone(), self.regions.clone());
        let filter = model.filter();
        let mode = self.choice(
            ui,
            filters,
            MODE_ID,
            "sessions.filter.mode",
            &modes,
            filter.mode.as_ref(),
        )?;
        self.choice(
            ui,
            filters,
            REGION_ID,
            "sessions.filter.region",
            &regions,
            filter.region.as_ref(),
        )?;
        let hide = ui.insert(
            filters,
            Toggle::new(
                TextSource::key("sessions.filter.hide_full"),
                filter.hide_full,
            ),
        )?;
        ui.set_id(hide, HIDE_FULL_ID);
        add_classes(ui, hide, &style.filter);

        let list = ui.insert(panel, List)?;
        add_classes(ui, list, &style.list);
        let joining = matches!(model.status(), BrowserStatus::Joining(_));
        let mut first = None;
        let wanted = focus_session.or(model.selected().map(|r| r.key));
        for (i, row) in model.visible().into_iter().enumerate() {
            let node = ui.insert(list, Button::new(row_text(row)))?;
            ui.set_id(node, &format!("{ROW_ID}{i}"));
            add_classes(ui, node, &style.row);
            if row.is_full() {
                add_classes(ui, node, &style.row_full);
            }
            if row.party_members > 0 {
                add_classes(ui, node, &style.row_party);
            }
            // A full session keeps focus, so the list can be read, and refuses the join.
            self.rows.push((node, row.key));
            if focus_control.is_none() && wanted == Some(row.key) {
                first = Some(node);
            }
        }

        let status = match model.status() {
            BrowserStatus::Loading => Some(TextSource::key("sessions.loading")),
            BrowserStatus::Joining(_) => Some(TextSource::key("sessions.joining")),
            BrowserStatus::Failed(reason) => {
                Some(TextSource::key(&format!("sessions.error.{reason}")))
            }
            BrowserStatus::Idle if self.rows.is_empty() => Some(TextSource::key("sessions.empty")),
            BrowserStatus::Idle => None,
        };
        if let Some(text) = status {
            let node = ui.insert(panel, Text::new(text))?;
            ui.set_id(node, STATUS_ID);
            add_classes(ui, node, &style.status);
        }

        let party = ui.insert(panel, Panel)?;
        add_classes(ui, party, &style.party);
        let heading = ui.insert(party, Text::new(TextSource::key("sessions.party")))?;
        add_classes(ui, heading, &style.party_title);
        if model.party().is_empty() {
            let none = ui.insert(party, Text::new(TextSource::key("sessions.party.none")))?;
            add_classes(ui, none, &style.member);
        }
        for (i, member) in model.party().iter().enumerate() {
            let state = match (member.presence, member.ready) {
                (MemberPresence::Offline, _) => "sessions.member.offline",
                (MemberPresence::InMatch, _) => "sessions.member.in_match",
                (_, true) => "sessions.member.ready",
                (_, false) => "sessions.member.not_ready",
            };
            let state = ui.strings().get(crate::LocKey::from_id(state));
            let line = if member.leader {
                "sessions.member.leading"
            } else {
                "sessions.member"
            };
            let text = TextSource::Loc(
                crate::LocKey::from_id(line),
                vec![
                    ("name".to_string(), LocArg::Str(member.name.clone())),
                    ("state".to_string(), LocArg::Str(state)),
                ],
            );
            let node = ui.insert(party, Text::new(text))?;
            ui.set_id(node, &format!("{MEMBER_ID}{i}"));
            add_classes(ui, node, &style.member);
            if member.ready {
                add_classes(ui, node, &style.member_ready);
            }
        }

        let buttons = ui.insert(panel, Panel)?;
        add_classes(ui, buttons, &style.buttons);
        let can_join = model.selected().is_some_and(|r| model.can_join(r.key));
        let in_party = !model.party().is_empty();
        self.button(ui, buttons, JOIN_ID, "sessions.join", can_join)?;
        self.button(ui, buttons, CREATE_ID, "sessions.create", !joining)?;
        self.button(ui, buttons, REFRESH_ID, "sessions.refresh", true)?;
        self.button(ui, buttons, READY_ID, "sessions.ready", in_party)?;
        self.button(ui, buttons, LEAVE_ID, "sessions.leave", in_party)?;
        self.button(ui, buttons, BACK_ID, "sessions.back", true)?;

        let control = focus_control.and_then(|id| ui.find(&format!("#{id}")).first().copied());
        let focus = control
            .filter(|n| !ui.is_disabled(*n))
            .or(first)
            .or(self.rows.first().map(|(n, _)| *n))
            .unwrap_or(mode);
        ui.focus(focus);
        self.built = Some(model.clone());
        Ok(())
    }
}

/// The size the session browser's golden is captured at.
pub const SAMPLE_BROWSER_WIDTH: u32 = 640;
pub const SAMPLE_BROWSER_HEIGHT: u32 = 400;

/// The sample session browser the golden capture and the tests share: generated sessions and a
/// party of three, with no game content.
pub fn sample_session_browser() -> SessionBrowser {
    let row = |key: u128, name: &str, mode: &str, region: &str, players, ping, party| SessionRow {
        key: SessionKey(key),
        name: name.into(),
        mode: mode.into(),
        region: region.into(),
        players,
        player_cap: 8,
        ping_ms: ping,
        party_members: party,
    };
    let member = |key: u128, name: &str, leader, local, ready, presence| LobbyMember {
        key,
        name: name.into(),
        leader,
        local,
        ready,
        presence,
    };
    let mut browser = SessionBrowser::new();
    browser.set_sessions(vec![
        row(1, "Session A", "Co-op", "eu-west", 3, Some(48), 0),
        row(2, "Session B", "Co-op", "us-east", 8, Some(121), 0),
        row(3, "Session C", "Versus", "eu-west", 5, Some(31), 1),
        row(4, "Session D", "Versus", "ap-south", 2, None, 0),
    ]);
    browser.set_party(vec![
        member(11, "Player two", false, true, false, MemberPresence::Online),
        member(10, "Player one", true, false, true, MemberPresence::Online),
        member(
            12,
            "Player three",
            false,
            false,
            false,
            MemberPresence::InMatch,
        ),
    ]);
    browser
}
