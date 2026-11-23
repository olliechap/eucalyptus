//! The session browser and lobby (UI-09): the model with data passed in as a fake client would,
//! and the screen driven through the input bridge.

use std::path::Path;

use euc_ui::{
    add_browser_strings, sample_session_browser, BrowserCommand, BrowserStatus, BrowserStyle,
    LobbyMember, MemberPresence, ReactiveCx, SessionBrowser, SessionBrowserScreen, SessionFilter,
    SessionKey, SessionRow, SessionSort, UiCommand, UiDriver, UiKey, UiRootDesc, UiTree,
    BROWSER_STYLE, SAMPLE_BROWSER_HEIGHT, SAMPLE_BROWSER_WIDTH,
};

fn row(
    key: u128,
    name: &str,
    mode: &str,
    region: &str,
    players: u16,
    ping: Option<u32>,
) -> SessionRow {
    SessionRow {
        key: SessionKey(key),
        name: name.into(),
        mode: mode.into(),
        region: region.into(),
        players,
        player_cap: 4,
        ping_ms: ping,
        party_members: 0,
    }
}

fn keys(browser: &SessionBrowser) -> Vec<u128> {
    browser.visible().iter().map(|r| r.key.0).collect()
}

/// What a game client's fake service would hand over: four sessions in arrival order.
fn fake_sessions() -> Vec<SessionRow> {
    vec![
        row(7, "delta", "race", "eu", 4, Some(40)),
        row(3, "alpha", "race", "us", 1, Some(90)),
        row(9, "Bravo", "duel", "eu", 2, None),
        row(5, "charlie", "duel", "eu", 3, Some(20)),
    ]
}

#[test]
fn the_list_is_sorted_whatever_order_the_data_came_in() {
    let mut a = SessionBrowser::new();
    a.set_sessions(fake_sessions());
    let mut reversed = fake_sessions();
    reversed.reverse();
    let mut b = SessionBrowser::new();
    b.set_sessions(reversed);
    // Best: lowest ping first, the unmeasured session last.
    assert_eq!(keys(&a), [5, 7, 3, 9]);
    assert_eq!(keys(&a), keys(&b));
    a.set_sort(SessionSort::Players);
    assert_eq!(keys(&a), [7, 5, 9, 3]);
    a.set_sort(SessionSort::Name);
    assert_eq!(
        keys(&a),
        [9, 3, 5, 7],
        "capitals sort first; ties never arise"
    );

    // A session with a party member in it leads the Best order.
    let mut sessions = fake_sessions();
    sessions[1].party_members = 1;
    a.set_sort(SessionSort::Best);
    a.set_sessions(sessions);
    assert_eq!(keys(&a), [3, 5, 7, 9]);
}

#[test]
fn filters_narrow_the_list() {
    let mut b = SessionBrowser::new();
    b.set_sessions(fake_sessions());
    assert_eq!(b.modes(), ["duel", "race"]);
    assert_eq!(b.regions(), ["eu", "us"]);

    let set = |b: &mut SessionBrowser, f: SessionFilter| {
        b.set_filter(f);
        keys(b)
    };
    let mode = SessionFilter {
        mode: Some("race".into()),
        ..SessionFilter::default()
    };
    assert_eq!(set(&mut b, mode.clone()), [7, 3]);
    let open = SessionFilter {
        hide_full: true,
        ..mode
    };
    assert_eq!(set(&mut b, open), [3], "delta is 4 of 4");
    let region = SessionFilter {
        region: Some("eu".into()),
        ..SessionFilter::default()
    };
    assert_eq!(set(&mut b, region), [5, 7, 9]);
    let ping = SessionFilter {
        max_ping_ms: Some(50),
        ..SessionFilter::default()
    };
    assert_eq!(set(&mut b, ping), [5, 7, 9], "an unmeasured session stays");
    let search = SessionFilter {
        search: " BRA ".into(),
        ..SessionFilter::default()
    };
    assert_eq!(set(&mut b, search), [9]);
    let none = SessionFilter {
        mode: Some("race".into()),
        region: Some("ap".into()),
        ..SessionFilter::default()
    };
    assert!(set(&mut b, none).is_empty());
    assert_eq!(b.selected(), None);
}

#[test]
fn the_selection_follows_its_session_through_a_refresh() {
    let mut b = SessionBrowser::new();
    b.set_sessions(fake_sessions());
    assert_eq!(b.selected().map(|r| r.key.0), Some(5), "the first listed");
    b.move_selection(2);
    assert_eq!(b.selected().map(|r| r.key.0), Some(3));
    b.move_selection(10);
    assert_eq!(b.selected().map(|r| r.key.0), Some(9), "stops at the end");
    b.move_selection(-1);
    assert_eq!(b.selected().map(|r| r.key.0), Some(3));

    // The refresh reorders the list (delta's ping rose past alpha's) and keeps the selection on
    // alpha, which is now second, not first.
    let mut next = fake_sessions();
    next[0].ping_ms = Some(200);
    b.set_sessions(next);
    assert_eq!(keys(&b), [5, 3, 7, 9]);
    assert_eq!(b.selected().map(|r| r.key.0), Some(3));

    // The selected session ended: the selection moves to the first listed.
    let rest: Vec<_> = fake_sessions()
        .into_iter()
        .filter(|r| r.key.0 != 3)
        .collect();
    b.set_sessions(rest);
    assert_eq!(b.selected().map(|r| r.key.0), Some(5));
    assert!(!b.select(SessionKey(3)));
    assert!(b.select(SessionKey(9)));

    // A filter that hides the selection moves it too.
    b.set_filter(SessionFilter {
        mode: Some("race".into()),
        ..SessionFilter::default()
    });
    assert_eq!(b.selected().map(|r| r.key.0), Some(7));

    // A key sent twice is listed once.
    let mut twice = fake_sessions();
    twice.push(row(7, "delta again", "race", "eu", 0, Some(1)));
    b.set_filter(SessionFilter::default());
    b.set_sessions(twice);
    assert_eq!(b.sessions().len(), 4);
}

#[test]
fn a_join_goes_out_once_and_never_for_a_full_session() {
    let mut b = SessionBrowser::new();
    b.set_sessions(fake_sessions());
    assert!(b.select(SessionKey(7)));
    assert!(!b.can_join(SessionKey(7)), "4 of 4");
    assert_eq!(b.join_selected(), None);
    assert_eq!(b.status(), &BrowserStatus::Idle);

    assert!(b.select(SessionKey(3)));
    assert_eq!(b.join_selected(), Some(BrowserCommand::Join(SessionKey(3))));
    assert_eq!(b.status(), &BrowserStatus::Joining(SessionKey(3)));
    // A second press while the join is out sends nothing, for this session or another.
    assert_eq!(b.join_selected(), None);
    assert!(!b.can_join(SessionKey(5)));

    // The game client reports the failure, and the player can try again.
    b.set_status(BrowserStatus::Failed("full".into()));
    assert!(b.can_join(SessionKey(5)));

    // A join out for a session that then ends goes back to idle.
    assert!(b.join_selected().is_some());
    b.set_sessions(vec![row(5, "charlie", "duel", "eu", 3, Some(20))]);
    assert_eq!(b.status(), &BrowserStatus::Idle);

    // A session the filter hides cannot be joined.
    b.set_filter(SessionFilter {
        mode: Some("race".into()),
        ..SessionFilter::default()
    });
    assert!(!b.can_join(SessionKey(5)));
}

fn member(key: u128, leader: bool, local: bool, ready: bool) -> LobbyMember {
    LobbyMember {
        key,
        name: format!("member {key}"),
        leader,
        local,
        ready,
        presence: MemberPresence::Online,
    }
}

#[test]
fn the_lobby_lists_the_leader_first_and_runs_the_ready_check() {
    let mut b = SessionBrowser::new();
    assert_eq!(b.toggle_ready(), None, "no party, no ready check");
    assert!(!b.all_ready());
    b.set_party(vec![
        member(2, false, true, false),
        member(1, true, false, true),
        member(3, false, false, true),
    ]);
    let order: Vec<u128> = b.party().iter().map(|m| m.key).collect();
    assert_eq!(order, [1, 2, 3]);
    assert!(!b.all_ready());
    assert_eq!(b.toggle_ready(), Some(BrowserCommand::SetReady(true)));
    // The model changes only when the game client passes the new party in.
    assert!(!b.all_ready());
    b.set_party(vec![
        member(2, false, true, true),
        member(1, true, false, true),
        member(3, false, false, true),
    ]);
    assert!(b.all_ready());
    assert_eq!(b.toggle_ready(), Some(BrowserCommand::SetReady(false)));
}

// ---------- the screen ----------

fn tree() -> UiTree {
    let font = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/fonts/Ubuntu-Light.ttf"),
    )
    .expect("engine font");
    let mut ui = UiTree::new(UiRootDesc {
        width: SAMPLE_BROWSER_WIDTH as f32,
        height: SAMPLE_BROWSER_HEIGHT as f32,
        scale: 1.0,
    });
    ui.text_system().add_font("ui", font).unwrap();
    ui.add_style_sheet(BROWSER_STYLE).unwrap();
    add_browser_strings(&mut ui, "en").unwrap();
    ui
}

struct Rig {
    driver: UiDriver,
    screen: SessionBrowserScreen,
    model: SessionBrowser,
}

impl Rig {
    fn new(model: SessionBrowser) -> Self {
        let mut rig = Rig {
            driver: UiDriver::new(tree(), ReactiveCx::new()),
            screen: SessionBrowserScreen::new(BrowserStyle::default()),
            model,
        };
        rig.show();
        rig
    }

    fn show(&mut self) {
        self.screen
            .show(&mut self.driver.tree, &self.model)
            .unwrap();
        self.driver.step(&[]);
    }

    /// One key press, as a game's frame does it: the screen reads the commands, then shows
    /// the model again.
    fn press(&mut self, key: UiKey) -> Vec<BrowserCommand> {
        let sent: Vec<UiCommand> = self.driver.press(key);
        let out = sent
            .iter()
            .filter_map(|c| self.screen.command(&self.driver.tree, &mut self.model, c))
            .collect();
        if self.screen.is_open() {
            self.show();
        }
        out
    }

    fn focused(&self) -> Option<String> {
        self.driver
            .dump()
            .into_iter()
            .find(|n| n.focused)
            .and_then(|n| n.id)
    }

    fn rows(&self) -> Vec<String> {
        self.driver
            .text(".sessions-row")
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    }
}

#[test]
fn the_screen_lists_sessions_and_the_party() {
    let rig = Rig::new(sample_session_browser());
    assert_eq!(
        rig.rows(),
        [
            "Session C  Versus  eu-west  5/8  31 ms  Your party",
            "Session A  Co-op  eu-west  3/8  48 ms",
            "Session B  Co-op  us-east  8/8  121 ms",
            "Session D  Versus  ap-south  2/8",
        ]
    );
    assert_eq!(rig.focused().as_deref(), Some("sessions-row-0"));
    let members: Vec<String> = rig
        .driver
        .text(".sessions-member")
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    assert_eq!(
        members,
        [
            "Player one  Leader  Ready",
            "Player two  Not ready",
            "Player three  In a match",
        ]
    );
    assert!(rig.driver.text("#sessions-status").is_empty());
    assert_eq!(rig.driver.tree.strings().take_missing(), []);
}

#[test]
fn accept_on_a_row_joins_it_and_a_full_row_does_not() {
    let mut rig = Rig::new(sample_session_browser());
    rig.press(UiKey::Down);
    rig.press(UiKey::Down);
    assert_eq!(rig.focused().as_deref(), Some("sessions-row-2"));
    assert_eq!(rig.press(UiKey::Accept), [], "Session B is full");
    rig.press(UiKey::Up);
    assert_eq!(
        rig.press(UiKey::Accept),
        [BrowserCommand::Join(SessionKey(1))]
    );
    assert_eq!(rig.driver.text("#sessions-status")[0].1, "Joining");
    // The screen was built again for the new status, and focus stayed on Session A.
    assert_eq!(rig.focused().as_deref(), Some("sessions-row-1"));
    assert_eq!(rig.press(UiKey::Accept), [], "one join at a time");

    rig.model.set_status(BrowserStatus::Failed("gone".into()));
    rig.show();
    assert_eq!(
        rig.driver.text("#sessions-status")[0].1,
        "That session has ended"
    );
}

#[test]
fn the_filter_controls_change_the_model() {
    let mut rig = Rig::new(sample_session_browser());
    assert!(rig.driver.focus("#sessions-mode").is_some());
    assert_eq!(rig.press(UiKey::Right), []);
    assert_eq!(rig.model.filter().mode.as_deref(), Some("Co-op"));
    assert_eq!(rig.rows().len(), 2);
    assert_eq!(
        rig.focused().as_deref(),
        Some("sessions-mode"),
        "focus stays"
    );

    assert!(rig.driver.focus("#sessions-hide-full").is_some());
    rig.press(UiKey::Accept);
    assert!(rig.model.filter().hide_full);
    assert_eq!(rig.rows(), ["Session A  Co-op  eu-west  3/8  48 ms"]);

    assert!(rig.driver.focus("#sessions-region").is_some());
    rig.press(UiKey::Left);
    assert_eq!(rig.model.filter().region.as_deref(), Some("us-east"));
    assert!(rig.rows().is_empty());
    assert_eq!(
        rig.driver.text("#sessions-status")[0].1,
        "No sessions to show"
    );
    // Back to any region.
    rig.press(UiKey::Right);
    assert_eq!(rig.model.filter().region, None);
    assert_eq!(rig.rows().len(), 1);
}

#[test]
fn the_buttons_send_their_commands() {
    let mut rig = Rig::new(sample_session_browser());
    let press = |rig: &mut Rig, id: &str| {
        assert!(rig.driver.focus(&format!("#{id}")).is_some(), "{id}");
        rig.press(UiKey::Accept)
    };
    assert_eq!(
        press(&mut rig, "sessions-refresh"),
        [BrowserCommand::Refresh]
    );
    assert_eq!(press(&mut rig, "sessions-create"), [BrowserCommand::Create]);
    assert_eq!(
        press(&mut rig, "sessions-ready"),
        [BrowserCommand::SetReady(true)]
    );
    assert_eq!(
        press(&mut rig, "sessions-leave"),
        [BrowserCommand::LeaveParty]
    );
    // Join joins the selected session: the one the list had focus on.
    assert_eq!(
        press(&mut rig, "sessions-join"),
        [BrowserCommand::Join(SessionKey(3))]
    );
    assert_eq!(rig.press(UiKey::Back), [BrowserCommand::Back]);
    assert!(!rig.screen.is_open());

    // With no party, the party buttons take no focus.
    let mut alone = sample_session_browser();
    alone.set_party(Vec::new());
    let mut rig = Rig::new(alone);
    assert!(rig.driver.focus("#sessions-ready").is_none());
    assert!(rig.driver.focus("#sessions-leave").is_none());
    assert_eq!(
        rig.driver.text(".sessions-member")[0].1,
        "You are not in a party"
    );
    assert_eq!(press(&mut rig, "sessions-back"), [BrowserCommand::Back]);
}

#[test]
fn a_command_from_another_screen_is_not_the_browsers() {
    let mut rig = Rig::new(sample_session_browser());
    let sent = rig.driver.press(UiKey::Accept);
    let mut other = SessionBrowserScreen::new(BrowserStyle::default());
    let mut model = rig.model.clone();
    assert!(!sent.is_empty());
    for c in &sent {
        assert_eq!(other.command(&rig.driver.tree, &mut model, c), None);
    }
    assert_eq!(model, rig.model);
}
