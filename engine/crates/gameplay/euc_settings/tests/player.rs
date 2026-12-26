//! The player settings a game shows: the built-in catalogue, the rows a game honours, edits
//! that apply and persist, the display transaction and the first launch.

use std::path::{Path, PathBuf};

use euc_input::{ActionMap, HapticEffect, InputRuntime, PlayerSlot};
use euc_platform::{
    DeviceDesc, DeviceKind, HapticsCommand, MonitorInfo, RawInput, Side, VideoMode, WindowMode,
    MONITOR_KEY, REFRESH_KEY, RESOLUTION_KEY, WINDOW_MODE_KEY,
};
use euc_reflect::settings::{ModuleSettings, SettingValue, Tier};
use euc_settings::{
    db_to_percent, engine_modules, known_facts, percent_to_db, AdapterCaps, AdapterFacts,
    AdapterKind, Page, PlayerSettings, PlayerSettingsDesc, RowControl, RowInput, ScreenCommand,
    ScreenEffect, SettingsView, ViewRow, ENGINE_SETTINGS, QUALITY_PRESET_KEY,
};
use euc_ui::{SubtitleSettings, TextSource};

/// A game's rows, in its order: the set a 3D game shows.
const ROWS: [&str; 28] = [
    WINDOW_MODE_KEY,
    MONITOR_KEY,
    RESOLUTION_KEY,
    REFRESH_KEY,
    QUALITY_PRESET_KEY,
    "vfx.tier",
    "snd.master_db",
    "snd.sfx_db",
    "snd.ambience_db",
    "snd.dialogue_db",
    "snd.ui_db",
    "snd.mute_unfocused",
    "snd.mono",
    "snd.dynamic_range",
    "input.look.invert_x",
    "input.look.invert_y",
    "input.pad.look_deg_per_s",
    "input.pad.dead_zone_shape",
    "input.pad.left_inner",
    "input.pad.left_outer",
    "input.pad.right_inner",
    "input.pad.right_outer",
    "input.pad.curve",
    "input.haptics.vibration",
    SubtitleSettings::ENABLED,
    SubtitleSettings::SIZE,
    SubtitleSettings::BACKGROUND,
    "ui.scale",
];

fn open(dir: Option<&Path>) -> (PlayerSettings, euc_settings::LoadReport) {
    PlayerSettings::open(PlayerSettingsDesc::rows(&ROWS), dir)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_player_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn mode(width: u32, height: u32, hz: u32) -> VideoMode {
    VideoMode {
        width,
        height,
        refresh_mhz: hz * 1000,
        bit_depth: 32,
    }
}

/// One 1080p monitor at 60 and 144 Hz, with a 720p mode.
fn monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        name: "Fake 24".into(),
        width: 1920,
        height: 1080,
        refresh_mhz: Some(144_000),
        scale_factor: 1.0,
        modes: vec![
            mode(1920, 1080, 60),
            mode(1920, 1080, 144),
            mode(1280, 720, 60),
        ],
    }]
}

fn row<'a>(view: &'a SettingsView, key: &str) -> &'a ViewRow {
    view.rows
        .iter()
        .find(|r| r.key == key)
        .unwrap_or_else(|| panic!("{key} is not on {:?}", view.page))
}

fn keys(view: &SettingsView) -> Vec<&str> {
    view.rows.iter().map(|r| r.key.as_str()).collect()
}

#[test]
fn the_built_in_catalogue_is_every_settings_file_with_a_player_row() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/game-engine/modules");
    let mut with_rows = Vec::new();
    for group in std::fs::read_dir(&root).unwrap() {
        let group = group.unwrap().path();
        if !group.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(group).unwrap() {
            let file = file.unwrap().path();
            if !file.to_string_lossy().ends_with(".settings.ron") {
                continue;
            }
            let module = ModuleSettings::from_ron(&std::fs::read_to_string(&file).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            if module.settings.iter().any(|s| s.player.is_some()) {
                with_rows.push(module.module.clone());
            }
        }
    }
    let mut built_in: Vec<String> = engine_modules().into_iter().map(|m| m.module).collect();
    assert_eq!(
        built_in.len(),
        ENGINE_SETTINGS.len(),
        "a built-in file did not read"
    );
    built_in.sort();
    with_rows.sort();
    assert_eq!(built_in, with_rows);

    let (settings, _) = open(None);
    for key in ROWS {
        let s = settings.store.catalogue().setting(key).unwrap();
        assert!(s.player.is_some() && s.live, "{key}");
    }
}

#[test]
fn the_pages_show_only_rows_the_game_honours_that_change_something() {
    let (settings, _) = open(None);
    let monitors = monitors();
    let view = settings.view(None, &monitors);
    assert_eq!(
        view.pages,
        [
            Page::Display,
            Page::Graphics,
            Page::Audio,
            Page::Controls,
            Page::Accessibility,
            Page::Interface
        ]
    );
    // Borderless by default: one monitor, no size or refresh to pick.
    assert_eq!(keys(&view), [WINDOW_MODE_KEY]);
    let graphics = settings.view(Some(Page::Graphics), &monitors);
    assert_eq!(keys(&graphics), [QUALITY_PRESET_KEY, "vfx.tier"]);
    let audio = settings.view(Some(Page::Audio), &monitors);
    assert!(!keys(&audio).contains(&"snd.music_db"), "not listed");
    assert!(!keys(&audio).contains(&"snd.output"));
    for bus in ["master", "sfx", "ambience", "dialogue", "ui"] {
        assert!(keys(&audio).contains(&format!("snd.{bus}_db").as_str()));
    }
    // Rows not listed read as unset, so their owners keep their defaults.
    assert_eq!(settings.value("snd.music_db"), None);
    assert!(settings.value("snd.master_db").is_some());
    let controls = settings.view(Some(Page::Controls), &monitors);
    assert!(!keys(&controls).contains(&"input.pad.trigger_threshold"));
    assert_eq!(
        row(&controls, "input.pad.left_inner").stick,
        Some(Side::Left)
    );
    assert_eq!(
        row(&controls, "input.pad.right_outer").stick,
        Some(Side::Right)
    );
    let access = settings.view(Some(Page::Accessibility), &monitors);
    assert_eq!(
        keys(&access),
        [
            SubtitleSettings::ENABLED,
            SubtitleSettings::SIZE,
            SubtitleSettings::BACKGROUND
        ]
    );
    assert_eq!(
        keys(&settings.view(Some(Page::Interface), &monitors)),
        ["ui.scale"]
    );
    // Two monitors bring the monitor row.
    let mut two = monitors.clone();
    two.push(MonitorInfo {
        name: "Fake 27".into(),
        ..monitors[0].clone()
    });
    assert!(keys(&settings.view(None, &two)).contains(&MONITOR_KEY));

    // With no list, every live player row shows, music included.
    let (all, _) = PlayerSettings::open(PlayerSettingsDesc::default(), None);
    let audio = all.view(Some(Page::Audio), &monitors);
    assert!(keys(&audio).contains(&"snd.music_db"));
    assert!(all.value("snd.music_db").is_some());
}

#[test]
fn a_game_adds_rows_of_its_own() {
    let module = ModuleSettings::from_ron(
        r#"(
            module: "spd",
            prefixes: ["spd."],
            settings: [
                (
                    key: "spd.camera_sway",
                    name: "Camera sway",
                    help: "How far the camera sways in the wind on a beam.",
                    section: "Camera",
                    kind: Int(min: 0, max: 100),
                    default: 100,
                    unit: "%",
                    scope: Game,
                    player: Profile,
                    live: true,
                    phase: 2,
                    spec: "06-feel.md",
                ),
            ],
        )"#,
    )
    .unwrap();
    let desc = PlayerSettingsDesc::rows(&["ui.scale", "spd.camera_sway"]).with_module(module);
    let (mut settings, _) = PlayerSettings::open(desc, None);
    let view = settings.view(Some(Page::Gameplay), &[]);
    assert_eq!(view.pages, [Page::Interface, Page::Gameplay]);
    let sway = row(&view, "spd.camera_sway").clone();
    assert!(matches!(sway.control, RowControl::Slider { max, .. } if max == 100.0));
    settings.edit(&sway, RowInput::Float(40.0)).unwrap();
    assert_eq!(
        settings.value("spd.camera_sway"),
        Some(SettingValue::Int(40))
    );
    let strings = settings.strings();
    for id in [
        "setting.spd.camera_sway.name",
        "settings.title",
        "settings.back",
    ] {
        assert!(strings.iter().any(|(k, _)| k == id), "{id}");
    }
}

#[test]
fn a_changed_setting_applies_and_persists() {
    let dir = temp_dir("persist");
    let monitors = monitors();
    {
        let (mut settings, report) = open(Some(&dir));
        assert!(report.first_launch);
        // Half volume is (1/2)², -12 dB, on the master bus.
        let audio = settings.view(Some(Page::Audio), &monitors);
        let master = row(&audio, "snd.master_db").clone();
        assert_eq!(
            master.control,
            RowControl::Slider {
                value: 100.0,
                min: 0.0,
                max: 100.0,
                step: 5.0
            }
        );
        assert_eq!(settings.edit(&master, RowInput::Float(50.0)).unwrap(), None);
        let db = settings.value("snd.master_db").and_then(|v| v.as_f64());
        assert!((db.unwrap() + 12.04).abs() < 0.01);
        // Low preset: the renderer's tier and the effects row follow.
        let graphics = settings.view(Some(Page::Graphics), &monitors);
        settings
            .edit(row(&graphics, QUALITY_PRESET_KEY), RowInput::Index(1))
            .unwrap();
        assert_eq!(settings.quality(), Tier::Low);
        assert_eq!(
            euc_settings::renderer_tier(settings.quality()),
            euc_renderer::QualityTier::Low
        );
        assert_eq!(
            settings.value("vfx.tier"),
            Some(SettingValue::Text("low".into()))
        );
        // One edit after the preset reads Custom and keeps the tier.
        let graphics = settings.view(Some(Page::Graphics), &monitors);
        settings
            .edit(row(&graphics, "vfx.tier"), RowInput::Index(2))
            .unwrap();
        assert_eq!(settings.quality(), Tier::Low);
        let graphics = settings.view(Some(Page::Graphics), &monitors);
        assert_eq!(
            row(&graphics, QUALITY_PRESET_KEY).note,
            Some(TextSource::key("settings.custom"))
        );
        // Subtitles off, inverted look and half rumble.
        let access = settings.view(Some(Page::Accessibility), &monitors);
        settings
            .edit(
                row(&access, SubtitleSettings::ENABLED),
                RowInput::Bool(false),
            )
            .unwrap();
        assert!(!settings.subtitles().enabled);
        let controls = settings.view(Some(Page::Controls), &monitors);
        settings
            .edit(row(&controls, "input.look.invert_y"), RowInput::Bool(true))
            .unwrap();
        settings
            .edit(
                row(&controls, "input.haptics.vibration"),
                RowInput::Float(50.0),
            )
            .unwrap();
        let mut input = InputRuntime::new(ActionMap::new(&[]));
        settings.apply_input(&mut input).unwrap();
        assert!(input.map.tuning(PlayerSlot(0)).invert_y);
        assert_eq!(input.haptics.vibration(PlayerSlot(0)), 0.5);
        let interface = settings.view(Some(Page::Interface), &monitors);
        settings
            .edit(row(&interface, "ui.scale"), RowInput::Float(1.3))
            .unwrap();
        assert!((settings.ui_scale() - 1.3).abs() < 1e-4);
    }
    // Back after a restart: everything is as it was left.
    let (settings, report) = open(Some(&dir));
    assert!(!report.first_launch);
    assert_eq!(settings.quality(), Tier::Low);
    assert_eq!(
        settings.value("vfx.tier"),
        Some(SettingValue::Text("high".into()))
    );
    assert!(!settings.subtitles().enabled);
    assert!(settings.input_tuning().invert_y);
    assert_eq!(settings.input_tuning().vibration, 0.5);
    assert!((settings.ui_scale() - 1.3).abs() < 1e-4);
    let audio = settings.view(Some(Page::Audio), &monitors);
    assert_eq!(
        row(&audio, "snd.master_db").control,
        RowControl::Slider {
            value: 50.0,
            min: 0.0,
            max: 100.0,
            step: 5.0
        }
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_display_change_reverts_unless_kept() {
    let dir = temp_dir("display");
    let monitors = monitors();
    let (mut settings, _) = open(Some(&dir));
    let kept = settings.display();
    assert_eq!(kept.mode, WindowMode::Borderless);

    // Windowed: staged and shown at once, with the size row it brings.
    let view = settings.view(None, &monitors);
    let staged = settings
        .edit(row(&view, WINDOW_MODE_KEY), RowInput::Index(0))
        .unwrap()
        .expect("a display change to apply");
    assert_eq!(staged.mode, WindowMode::Windowed);
    let view = settings.view(None, &monitors);
    assert!(view.confirming);
    assert_eq!(keys(&view), [WINDOW_MODE_KEY, RESOLUTION_KEY]);
    // The size row restages; the countdown keeps the mode to go back to.
    let staged = settings
        .edit(row(&view, RESOLUTION_KEY), RowInput::Index(1))
        .unwrap()
        .unwrap();
    assert_eq!(staged.resolution, Some((1280, 720)));
    assert_eq!(staged.mode, WindowMode::Windowed);

    // No confirmation: nothing goes back at 14.9 s, the kept mode returns at 15 s.
    assert_eq!(settings.tick(14.9), None);
    assert_eq!(settings.tick(0.2), Some(kept.clone()));
    assert_eq!(settings.display(), kept);
    assert!(!settings.view(None, &monitors).confirming);
    let (reopened, _) = open(Some(&dir));
    assert_eq!(
        reopened.display().mode,
        WindowMode::Borderless,
        "nothing was saved"
    );

    // Revert does the same at once.
    let view = settings.view(None, &monitors);
    settings
        .edit(row(&view, WINDOW_MODE_KEY), RowInput::Index(0))
        .unwrap();
    assert_eq!(settings.revert_display(), Some(kept.clone()));
    assert_eq!(settings.display(), kept);

    // Exclusive at 144 Hz, kept: saved, and the refresh row shows.
    let view = settings.view(None, &monitors);
    settings
        .edit(row(&view, WINDOW_MODE_KEY), RowInput::Index(2))
        .unwrap();
    let view = settings.view(None, &monitors);
    assert_eq!(keys(&view), [WINDOW_MODE_KEY, RESOLUTION_KEY, REFRESH_KEY]);
    let refresh = row(&view, REFRESH_KEY);
    let at_144 = match &refresh.control {
        RowControl::Choice { options, .. } => options
            .iter()
            .position(|o| *o == TextSource::Raw("144 Hz".into()))
            .unwrap(),
        other => panic!("{other:?}"),
    };
    let staged = settings
        .edit(refresh, RowInput::Index(at_144))
        .unwrap()
        .unwrap();
    assert_eq!(staged.refresh_hz, 144.0);
    settings.tick(3.0);
    settings.keep_display().unwrap();
    assert_eq!(settings.tick(30.0), None);
    let (reopened, _) = open(Some(&dir));
    assert_eq!(reopened.display().mode, WindowMode::Exclusive);
    assert_eq!(reopened.display().refresh_hz, 144.0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn screen_commands_run_against_the_open_page() {
    let monitors = monitors();
    let (mut settings, _) = open(None);
    let kept = settings.display();
    let run = |settings: &mut PlayerSettings, command, page| {
        settings.run(command, page, &monitors).unwrap()
    };
    assert_eq!(
        run(
            &mut settings,
            ScreenCommand::Page(Page::Audio),
            Page::Display
        ),
        ScreenEffect::Page(Page::Audio)
    );
    // A row of the open page by its index: saved, and the game applies it again.
    let audio = settings.view(Some(Page::Audio), &monitors);
    let master = audio
        .rows
        .iter()
        .position(|r| r.key == "snd.master_db")
        .unwrap();
    let edit = ScreenCommand::Edit {
        row: master,
        input: RowInput::Float(50.0),
    };
    assert_eq!(run(&mut settings, edit, Page::Audio), ScreenEffect::Changed);
    // A display row hands back the mode to apply; Revert hands back the kept one.
    let windowed = ScreenCommand::Edit {
        row: 0,
        input: RowInput::Index(0),
    };
    let ScreenEffect::Display(staged) = run(&mut settings, windowed, Page::Display) else {
        panic!("a display change to apply");
    };
    assert_eq!(staged.mode, WindowMode::Windowed);
    assert_eq!(
        run(&mut settings, ScreenCommand::RevertDisplay, Page::Display),
        ScreenEffect::Display(kept.clone())
    );
    assert_eq!(
        run(&mut settings, ScreenCommand::RevertDisplay, Page::Display),
        ScreenEffect::None
    );
    // Back with a change waiting puts the kept mode back; after Keep there is nothing to undo.
    run(&mut settings, windowed, Page::Display);
    assert_eq!(
        run(&mut settings, ScreenCommand::Back, Page::Display),
        ScreenEffect::Leave(Some(kept))
    );
    run(&mut settings, windowed, Page::Display);
    assert_eq!(
        run(&mut settings, ScreenCommand::KeepDisplay, Page::Display),
        ScreenEffect::None
    );
    assert_eq!(
        run(&mut settings, ScreenCommand::Back, Page::Display),
        ScreenEffect::Leave(None)
    );
    assert_eq!(settings.display().mode, WindowMode::Windowed);
    // A row index past the page does nothing.
    let stale = ScreenCommand::Edit {
        row: 99,
        input: RowInput::Bool(true),
    };
    assert_eq!(run(&mut settings, stale, Page::Audio), ScreenEffect::None);
}

#[test]
fn volume_percent_is_gain_squared_in_db() {
    assert_eq!(percent_to_db(100.0), 0.0);
    assert!((percent_to_db(50.0) + 12.04).abs() < 0.01);
    assert_eq!(percent_to_db(0.0), -100.0);
    for p in [0.0, 5.0, 25.0, 50.0, 75.0, 100.0] {
        assert_eq!(db_to_percent(percent_to_db(p)), p);
    }
}

#[test]
fn the_probe_starts_a_software_gpu_on_low_and_leaves_an_unknown_one() {
    let gpu = |name: &str, kind, vram_mb, pass_us| AdapterFacts {
        name: name.into(),
        vendor: 0x10de,
        kind,
        vram_mb,
        caps: AdapterCaps::default(),
        handheld: false,
        phone: false,
        pass_us,
    };
    let (mut settings, _) = open(None);
    let software = known_facts(gpu("llvmpipe", AdapterKind::Software, 0, None));
    assert!(software.is_some());
    assert_eq!(
        settings.first_launch(software.as_ref()).unwrap(),
        Some(Tier::Low)
    );
    assert_eq!(settings.quality(), Tier::Low);
    let view = settings.view(Some(Page::Graphics), &[]);
    assert!(
        row(&view, QUALITY_PRESET_KEY).note.is_some(),
        "the probe's pick"
    );
    // A hardware GPU the RHI reports no memory for, with no timed pass, is left at the
    // default.
    assert_eq!(
        known_facts(gpu("GPU", AdapterKind::Discrete, 0, None)),
        None
    );
    let (mut settings, _) = open(None);
    assert_eq!(settings.first_launch(None).unwrap(), None);
    assert_eq!(settings.quality(), Tier::High);
    // The timed pass ranks it: the canned 1080p frame in 12 ms is Medium.
    let timed = known_facts(gpu("GPU", AdapterKind::Discrete, 0, Some(12_000)));
    assert_eq!(
        settings.first_launch(timed.as_ref()).unwrap(),
        Some(Tier::Medium)
    );
    // With its memory known, a 12 GB card is recommended High.
    let (mut settings, _) = open(None);
    let big = known_facts(gpu("Big GPU", AdapterKind::Discrete, 12 << 10, None));
    assert_eq!(
        settings.first_launch(big.as_ref()).unwrap(),
        Some(Tier::High)
    );
}

#[test]
fn rumble_strength_follows_the_vibration_row() {
    let (mut settings, _) = open(None);
    let view = settings.view(Some(Page::Controls), &[]);
    settings
        .edit(row(&view, "input.haptics.vibration"), RowInput::Float(30.0))
        .unwrap();
    let mut raw = RawInput::headless();
    let pad = raw.connect(DeviceDesc {
        name: "Pad".into(),
        kind: DeviceKind::Gamepad,
        serial: "pad".into(),
        virtual_device: false,
        rumble: true,
        motion: false,
        handheld: false,
        make: euc_platform::PadMake::default(),
    });
    let mut input = InputRuntime::new(ActionMap::new(&[]));
    let now = input.now_ns();
    input.sample(&mut raw, now);
    settings.apply_input(&mut input).unwrap();
    input
        .haptics
        .play(PlayerSlot(0), HapticEffect::new(1.0, 1.0, 100), 1.0, 0, now);
    input.sample(&mut raw, now + 1);
    match raw.sent_haptics().first() {
        Some((device, HapticsCommand::Rumble { low, .. })) => {
            assert_eq!(*device, pad);
            assert!((low - 0.3).abs() < 1e-5, "{low}");
        }
        other => panic!("expected a rumble, got {other:?}"),
    }
}
