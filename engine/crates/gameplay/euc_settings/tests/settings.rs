//! Player settings acceptance tests against the engine's real settings catalogue.

use std::path::{Path, PathBuf};

use euc_input::{ActionMap, HapticEffect, InputRuntime, PlayerSlot};
use euc_math::Vec2;
use euc_platform::{
    pick_mode, DeviceDesc, DeviceKind, DisplaySettings, HapticsCommand, RawInput, Side, VideoMode,
    WindowMode,
};
use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Tier};
use euc_reflect::CVarRegistry;
use euc_settings::{
    build_menu, safe_video_values, source_strings, AdapterCaps, AdapterFacts, AdapterKind,
    MenuOptions, P1Files, Page, QualityPreset, RowState, RowWidget, SettingsError, SettingsStore,
    MACHINE_FILE, PROFILE_FILE,
};

const P0: PlayerSlot = PlayerSlot(0);

/// Every module's settings file under `docs/game-engine/modules/`.
fn catalogue() -> Catalogue {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/game-engine/modules");
    let mut modules = Vec::new();
    let mut groups: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    groups.sort();
    for group in groups.into_iter().filter(|p| p.is_dir()) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(group)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().ends_with(".settings.ron"))
            .collect();
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            modules.push(ModuleSettings::from_ron(&text).unwrap());
        }
    }
    Catalogue::new(modules)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_settings_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn gpu(name: &str, vram_mb: u64) -> AdapterFacts {
    AdapterFacts {
        name: name.into(),
        vendor: 0x1002,
        kind: AdapterKind::Discrete,
        vram_mb,
        caps: AdapterCaps::default(),
        handheld: false,
        phone: false,
        pass_us: None,
    }
}

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

#[test]
fn documents_round_trip_through_the_file_layer() {
    let dir = temp_dir("roundtrip");
    let (mut store, report) = SettingsStore::open(catalogue(), &dir);
    assert!(report.first_launch);
    assert_eq!(
        store.first_launch(&gpu("Radeon 6600", 8192)).unwrap(),
        Tier::High
    );
    store
        .set("input.pad.left_inner", SettingValue::Float(0.2))
        .unwrap();
    store
        .set("input.look.invert_y", SettingValue::Bool(true))
        .unwrap();
    store.set("ui.scale", SettingValue::Float(1.25)).unwrap();
    // Setting a row back to its default removes it from the document.
    store
        .set("input.look.invert_y", SettingValue::Bool(false))
        .unwrap();
    assert!(store.profile().values.get("input.look.invert_y").is_none());
    assert_eq!(
        store.set("snd.master_db", SettingValue::Float(5.0)),
        Err(SettingsError::Invalid {
            key: "snd.master_db".into(),
            message: store
                .catalogue()
                .setting("snd.master_db")
                .unwrap()
                .kind
                .accept(&SettingValue::Float(5.0))
                .unwrap_err(),
        })
    );
    assert!(matches!(
        store.set("r.quality", text("low")),
        Err(SettingsError::NotPlayer(_))
    ));
    let machine = std::fs::read(dir.join(MACHINE_FILE)).unwrap();
    let profile = std::fs::read(dir.join(PROFILE_FILE)).unwrap();

    let (again, report) = SettingsStore::open(catalogue(), &dir);
    assert!(!report.first_launch && report.dropped.is_empty() && !report.safe_video());
    assert_eq!(again.machine(), store.machine());
    assert_eq!(again.profile(), store.profile());
    assert_eq!(
        again.get("input.pad.left_inner"),
        Some(SettingValue::Float(0.2))
    );
    assert_eq!(again.recommended(), Some(Tier::High));
    again.save().unwrap();
    assert_eq!(std::fs::read(dir.join(MACHINE_FILE)).unwrap(), machine);
    assert_eq!(std::fs::read(dir.join(PROFILE_FILE)).unwrap(), profile);

    // A newer or broken file is set aside and the session boots with safe video.
    std::fs::write(dir.join(PROFILE_FILE), "(schema_version: 99)").unwrap();
    let (safe, report) = SettingsStore::open(catalogue(), &dir);
    assert!(report.safe_video());
    assert!(safe.safe_video());
    assert!(dir.join("profile_settings.ron.bad").exists());
    let display = safe.confirmed_display();
    assert_eq!(display.mode, WindowMode::Windowed);
    assert_eq!(display.resolution, Some((1280, 720)));
    assert_eq!(safe.get("rhi.present_mode"), Some(text("fifo")));
    assert_eq!(safe.get("vfx.tier"), Some(text("low")));
    assert_eq!(safe_video_values().len(), 6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn presets_apply_and_one_edit_makes_custom() {
    let mut store = SettingsStore::new(catalogue());
    assert_eq!(store.preset(), QualityPreset::Tier(Tier::High));
    store.apply_preset(Tier::Low).unwrap();
    assert_eq!(store.preset(), QualityPreset::Tier(Tier::Low));
    assert_eq!(store.get("vfx.tier"), Some(text("low")));
    assert_eq!(store.get("r.gi.method"), Some(text("baked")));
    let before = store.resolved();

    store.set("vfx.tier", text("ultra")).unwrap();
    assert_eq!(store.preset(), QualityPreset::Custom { base: Tier::Low });
    let after = store.resolved();
    let changed: Vec<String> = store
        .catalogue()
        .settings()
        .filter(|(_, s)| before.get(&s.key) != after.get(&s.key))
        .map(|(_, s)| s.key.clone())
        .collect();
    assert_eq!(changed, ["vfx.tier"], "the edited row is the only change");

    // Choosing a preset again drops the custom rows.
    store.set("settings.preset", text("ultra")).unwrap();
    assert_eq!(store.preset(), QualityPreset::Tier(Tier::Ultra));
    assert_eq!(store.get("r.gi.method"), Some(text("hwrt")));
    assert!(store.machine().values.get("vfx.tier").is_none());

    // The bridge writes cvars by key, once per change.
    let mut cvars = CVarRegistry::new();
    let written = store.apply_cvars(&mut cvars).unwrap();
    assert!(written.contains(&"vfx.tier".to_string()));
    assert_eq!(cvars.get::<String>("vfx.tier").unwrap(), "ultra");
    assert!(store.apply_cvars(&mut cvars).unwrap().is_empty());
    store.apply_preset(Tier::Medium).unwrap();
    let written = store.apply_cvars(&mut cvars).unwrap();
    assert!(written.contains(&"vfx.tier".to_string()));
    assert!(!written.contains(&"input.pad.curve".to_string()));
}

#[test]
fn display_confirm_and_revert_with_a_fake_monitor() {
    let dir = temp_dir("display");
    let (mut store, _) = SettingsStore::open(catalogue(), &dir);
    store.save().unwrap();
    let confirmed = std::fs::read(dir.join(MACHINE_FILE)).unwrap();
    let start = store.confirmed_display();
    assert_eq!(start.mode, WindowMode::Borderless);

    // The fake monitor's modes; the player picks 1920x1080 at 144 Hz.
    let modes = [
        VideoMode {
            width: 1280,
            height: 720,
            refresh_mhz: 60_000,
            bit_depth: 32,
        },
        VideoMode {
            width: 1920,
            height: 1080,
            refresh_mhz: 60_000,
            bit_depth: 32,
        },
        VideoMode {
            width: 1920,
            height: 1080,
            refresh_mhz: 143_998,
            bit_depth: 32,
        },
    ];
    let pick = pick_mode(&modes, (1920, 1080), 144.0).unwrap();
    assert_eq!(pick, 2);
    let wanted = DisplaySettings {
        mode: WindowMode::Exclusive,
        monitor: "Fake 27".into(),
        resolution: Some((modes[pick].width, modes[pick].height)),
        refresh_hz: f64::from(modes[pick].refresh_mhz) / 1000.0,
    };
    assert!(matches!(
        store.set("plat.window_mode", text("exclusive")),
        Err(SettingsError::NeedsConfirm(_))
    ));

    // Timeout: 15 s by default. Nothing reverts at 14.9 s; at 15 s the old mode returns.
    let shown = store.stage_display(wanted.clone());
    assert_eq!(shown, wanted);
    assert_eq!(store.get("plat.window_mode"), Some(text("exclusive")));
    assert_eq!(store.tick_display(14.9), None);
    assert_eq!(store.tick_display(0.1), Some(start.clone()));
    assert!(store.display_change().is_none());
    assert_eq!(store.get("plat.window_mode"), Some(text("borderless")));
    assert_eq!(
        std::fs::read(dir.join(MACHINE_FILE)).unwrap(),
        confirmed,
        "byte match"
    );

    // Cancel restores too.
    store.stage_display(wanted.clone());
    assert_eq!(store.cancel_display().unwrap(), start);
    assert_eq!(std::fs::read(dir.join(MACHINE_FILE)).unwrap(), confirmed);
    assert_eq!(store.cancel_display(), Err(SettingsError::NoDisplayChange));

    // Confirm keeps it and saves.
    store.stage_display(wanted.clone());
    store.tick_display(3.0);
    store.confirm_display().unwrap();
    assert_eq!(store.tick_display(30.0), None);
    let (reopened, _) = SettingsStore::open(catalogue(), &dir);
    assert_eq!(reopened.confirmed_display(), wanted);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn probe_is_cached_by_gpu_name() {
    let mut store = SettingsStore::new(catalogue());
    assert_eq!(store.probe(&gpu("Small", 3000)).unwrap(), Tier::Low);
    // Same name: the cache answers even if the facts read differently.
    assert_eq!(store.probe(&gpu("Small", 16000)).unwrap(), Tier::Low);
    assert_eq!(store.probe(&gpu("Big", 16000)).unwrap(), Tier::High);
    assert_eq!(store.recommended(), Some(Tier::High));
    let menu = build_menu(&store, &MenuOptions::default());
    let preset = menu
        .iter()
        .flat_map(|p| &p.rows)
        .find(|r| r.key == "settings.preset")
        .unwrap();
    assert_eq!(preset.recommended.as_deref(), Some("high"));
}

#[test]
fn phase_one_files_import_once() {
    let dir = temp_dir("import");
    let bindings = dir.join("p1_bindings.ron");
    let volumes = dir.join("p1_volumes.ron");
    std::fs::write(
        &bindings,
        r#"(schema_version: 1, preset: "default", keyboard: [(action: "climb.grab", slot: 0, control: Some("Key:E"))], gamepad: [])"#,
    )
    .unwrap();
    std::fs::write(
        &volumes,
        r#"{ "snd.master_db": -6.0, "snd.music_db": -12.5, "snd.sfx_db": 0.0, "snd.voice_db": -3.0 }"#,
    )
    .unwrap();
    let files = P1Files {
        bindings: Some(bindings.clone()),
        volumes: Some(volumes.clone()),
    };
    let (mut store, _) = SettingsStore::open(catalogue(), &dir);
    let report = store.import_p1(&files).unwrap();
    assert!(report.ran && report.bindings);
    assert_eq!(
        report.volumes,
        ["snd.master_db", "snd.music_db", "snd.sfx_db"]
    );
    assert_eq!(report.skipped, ["snd.voice_db"]);
    assert_eq!(store.profile().bindings.keyboard.len(), 1);
    assert_eq!(store.get("snd.music_db"), Some(SettingValue::Float(-12.5)));
    assert!(
        store.profile().values.get("snd.sfx_db").is_none(),
        "0 dB is the default and is not stored"
    );

    // The files change later; the import does not run again, not even after a restart.
    std::fs::write(&volumes, r#"{ "snd.master_db": -40.0 }"#).unwrap();
    assert!(!store.import_p1(&files).unwrap().ran);
    let (mut reopened, _) = SettingsStore::open(catalogue(), &dir);
    assert!(reopened.profile().imported_p1);
    assert!(!reopened.import_p1(&files).unwrap().ran);
    assert_eq!(
        reopened.get("snd.master_db"),
        Some(SettingValue::Float(-6.0))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn haptics_intensity_and_dead_zones_reach_input() {
    let mut store = SettingsStore::new(catalogue());
    store
        .set("input.haptics.vibration", SettingValue::Int(50))
        .unwrap();
    store
        .set("input.pad.left_inner", SettingValue::Float(0.3))
        .unwrap();

    // The dead-zone visualiser's data follows the edit.
    let preview = store.dead_zone_preview(Side::Left, Vec2::new(0.25, 0.0));
    assert_eq!(preview.zone.inner, 0.3);
    assert_eq!(preview.processed, Vec2::ZERO);
    let preview = store.dead_zone_preview(Side::Left, Vec2::new(0.9, 0.0));
    assert!(preview.processed.x > 0.5 && preview.processed.x <= 1.0);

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
    let mut cvars = CVarRegistry::new();
    store.apply_input(&mut cvars, &mut input).unwrap();
    assert_eq!(input.map.tuning(P0).left_inner, 0.3);
    input
        .haptics
        .play(P0, HapticEffect::new(1.0, 0.6, 200), 1.0, 0, now);
    input.sample(&mut raw, now + 1);
    let sent = raw.sent_haptics().to_vec();
    assert_eq!(sent.len(), 1);
    match sent[0] {
        (device, HapticsCommand::Rumble { low, high, .. }) => {
            assert_eq!(device, pad);
            assert!(
                (low - 0.5).abs() < 1e-6 && (high - 0.3).abs() < 1e-6,
                "{low} {high}"
            );
        }
        ref other => panic!("expected rumble, got {other:?}"),
    }
}

#[test]
fn menu_lists_live_player_rows_and_draws_with_ui_widgets() {
    let store = SettingsStore::new(catalogue());
    let pages = build_menu(&store, &MenuOptions::default());
    let ids: Vec<Page> = pages.iter().map(|p| p.page).collect();
    assert_eq!(
        ids,
        [
            Page::Display,
            Page::Graphics,
            Page::Audio,
            Page::Controls,
            Page::Accessibility,
            Page::Interface
        ]
    );
    let all: Vec<&str> = pages
        .iter()
        .flat_map(|p| p.rows.iter().map(|r| r.key.as_str()))
        .collect();
    assert!(all.contains(&"plat.window_mode"));
    assert!(all.contains(&"input.pad.left_inner"));
    assert!(
        all.contains(&"snd.master_db"),
        "the mixer reads the volume rows"
    );
    assert!(
        all.contains(&"vfx.tier"),
        "the VFX feature reads the effects quality row"
    );
    assert!(
        all.contains(&"rhi.present_mode"),
        "the client applies the vsync row"
    );
    assert!(
        all.contains(&"r.post.grain"),
        "post reads the camera effect rows (POST-07)"
    );
    assert!(
        all.contains(&"r.post.upscaler"),
        "post reads the upscaler row (POST-06)"
    );
    assert!(
        !all.contains(&"settings.brightness"),
        "rows the engine does not read stay hidden"
    );
    assert!(!all.contains(&"r.quality"), "not a player setting");
    assert!(!all.contains(&"ui.text_scale"), "a later phase");
    let layout = pages
        .iter()
        .flat_map(|p| &p.rows)
        .find(|r| r.key == "input.bindings.preset")
        .unwrap();
    match &layout.widget {
        RowWidget::Choice(options) => {
            assert!(
                options.iter().all(|o| o.value != "one_handed"),
                "one-handed layouts are `input.access.one_handed` (INPUT-21)"
            );
            assert!(options.iter().filter(|o| o.available).count() == 3);
        }
        other => panic!("expected a choice, got {other:?}"),
    }
    let dead_zone = pages
        .iter()
        .flat_map(|p| &p.rows)
        .find(|r| r.key == "input.pad.left_inner")
        .unwrap();
    assert_eq!(dead_zone.stick, Some(Side::Left));
    let greyed = build_menu(
        &store,
        &MenuOptions {
            show_unbuilt: true,
            max_phase: 2,
        },
    );
    let brightness = greyed
        .iter()
        .flat_map(|p| &p.rows)
        .find(|r| r.key == "settings.brightness")
        .unwrap();
    assert_eq!(brightness.state, RowState::Unbuilt);

    // The game draws a page with UI widgets, names from the string table.
    use euc_ui::{
        Choice, ReactiveCx, ScreenLayer, Slider, StickView, StringTable, TextSource, Toggle,
        UiFrameInput, UiRootDesc, UiTree,
    };
    let mut table = StringTable::new("en");
    for (id, text) in source_strings(store.catalogue()) {
        table.insert(&id, text).unwrap();
    }
    let mut ui = UiTree::new(UiRootDesc {
        width: 800.0,
        height: 1200.0,
        scale: 1.0,
    });
    ui.strings_mut().add(table);
    ui.strings_mut().set_locale("en").unwrap();
    let (_, root) = ui.push_screen(ScreenLayer::Menu);
    let controls = pages.iter().find(|p| p.page == Page::Controls).unwrap();
    let mut stick_row = None;
    for row in &controls.rows {
        let node = match &row.widget {
            RowWidget::Toggle => ui.insert(
                root,
                Toggle::new(row.name, row.value.as_bool().unwrap_or(false)),
            ),
            RowWidget::Slider { min, max, step } => ui.insert(
                root,
                Slider::new(
                    row.name,
                    row.value.as_f64().unwrap_or(*min) as f32,
                    *min as f32,
                    *max as f32,
                    *step as f32,
                ),
            ),
            RowWidget::Choice(options) => {
                let index = options
                    .iter()
                    .position(|o| Some(o.value.as_str()) == row.value.as_str())
                    .unwrap_or(0);
                ui.insert(
                    root,
                    Choice::new(
                        row.name,
                        options.iter().map(|o| TextSource::from(o.name)).collect(),
                        index,
                    ),
                )
            }
            RowWidget::Text => continue,
        }
        .unwrap();
        if row.stick.is_some() && stick_row.is_none() {
            stick_row = Some(node);
        }
    }
    let preview = store.dead_zone_preview(Side::Left, Vec2::new(0.5, 0.5));
    ui.insert(root, StickView::new(preview)).unwrap();
    let mut cx = ReactiveCx::new();
    ui.update(&mut cx, &UiFrameInput::default());
    assert!(ui.strings().take_missing().is_empty());
    assert_eq!(
        ui.label(stick_row.unwrap()).as_deref(),
        Some("Dead zone shape")
    );
    assert!(ui.draw_list().len() > controls.rows.len());
}

#[test]
fn the_gpu_probe_times_a_pass_once_per_gpu_or_skips_with_no_adapter() {
    let mut store = SettingsStore::new(catalogue());
    let quick = euc_settings::TimedPassDesc {
        width: 160,
        height: 90,
        warmup_passes: 1,
        passes: 2,
        budget: std::time::Duration::from_millis(100),
    };
    let device = match euc_rhi::Device::headless_for_test() {
        Some(device) => device,
        None => {
            // No adapter: the probe is skipped and nothing is cached.
            assert_eq!(store.probe_headless().unwrap(), None);
            assert_eq!(store.recommended(), None);
            return;
        }
    };
    let facts = euc_settings::adapter_facts_with(&device, &quick);
    assert_eq!(facts.name, device.info().name);
    if facts.kind == AdapterKind::Software {
        // A CPU rasteriser such as lavapipe skips the pass and gets Low.
        assert_eq!(facts.pass_us, None);
        assert_eq!(euc_settings::recommend(&facts), Tier::Low);
    } else {
        assert!(facts.pass_us.is_some_and(|us| us > 0), "{facts:?}");
    }
    let tier = store.probe_device_with(&device, &quick).unwrap();
    assert_eq!(store.recommended(), Some(tier));
    // The same GPU again: the cache answers and the pass does not run.
    let mut ran = false;
    let again = store
        .probe_with(&device.info().name, || {
            ran = true;
            AdapterFacts::default()
        })
        .unwrap();
    assert_eq!(again, tier);
    assert!(!ran);
}

/// SET-14: on a page a hardware GPU is ranked without a blocking call. The browser reports no
/// memory and no device type, so the canned pass decides; it runs without waiting and its
/// timestamps land a few polls later. lavapipe is a software adapter, which the probe never
/// times, so the test gives it a page's hardware facts.
#[test]
fn a_page_ranks_a_hardware_gpu_without_waiting() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let quick = euc_settings::TimedPassDesc {
        width: 160,
        height: 90,
        warmup_passes: 1,
        passes: 3,
        budget: std::time::Duration::ZERO,
    };
    // As the adapter info gives them, a software adapter answers on the first poll, untimed.
    let mut own = euc_settings::start_device_facts_with(&device, &quick);
    if euc_settings::facts_from_info(device.info()).kind == AdapterKind::Software {
        let facts = own.poll().expect("a software adapter answers at once");
        assert_eq!(facts.and_then(|f| f.pass_us), None);
    }
    let page_gpu = AdapterFacts {
        kind: AdapterKind::Unknown,
        vram_mb: 0,
        pass_us: None,
        ..euc_settings::facts_from_info(device.info())
    };
    assert_eq!(euc_settings::known_facts(page_gpu.clone()), None);
    let mut pending = euc_settings::PendingFacts::start(&device, page_gpu, &quick);
    let mut answer = None;
    for _ in 0..1_000 {
        if let Some(facts) = pending.poll() {
            answer = Some(facts);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let answer = answer.expect("the facts landed");
    if !device.caps().timestamps {
        // Nothing can time the pass without waiting: the page stays unranked, and says so.
        // Under EUC_REQUIRE_GPU=1 that is a failure, not a skip (SET-15 L1).
        assert!(
            !euc_rhi::gpu_required(),
            "{}: no GPU timestamps, so the page probe cannot rank it, and EUC_REQUIRE_GPU=1",
            device.info().name
        );
        assert_eq!(answer, None);
        return;
    }
    let facts = answer.expect("the probe can rank a timed page GPU");
    assert!(facts.pass_us.is_some_and(|us| us > 0), "{facts:?}");
    assert!(pending.poll().is_none(), "the facts land once");
    // The first launch records a preset: the timed pass decides, at most Medium for a GPU of
    // unknown kind and memory.
    let mut store = SettingsStore::new(catalogue());
    let tier = store.first_launch(&facts).unwrap();
    assert_eq!(store.recommended(), Some(tier));
    assert!(tier <= Tier::Medium, "{tier:?}");
    assert_eq!(device.validation_error_count(), 0);
}

/// SET-15 M2: a preset the player sets while the page's GPU is being ranked stays; the late
/// recommendation is still recorded. With nothing set in between, the preset is applied.
#[test]
fn a_preset_set_before_the_ranking_lands_survives_it() {
    let facts = AdapterFacts {
        name: "Page GPU".into(),
        vendor: 0x10de,
        kind: AdapterKind::Discrete,
        vram_mb: 12_288,
        caps: Default::default(),
        handheld: false,
        phone: false,
        pass_us: Some(2_000),
    };
    let mut store = SettingsStore::new(catalogue());
    let since = store.quality_edits();
    store.apply_preset(Tier::Low).unwrap();
    let (tier, applied) = store.first_launch_since(&facts, since).unwrap();
    assert!(!applied);
    assert_ne!(
        tier,
        Tier::Low,
        "the GPU recommends more than the player chose"
    );
    assert_eq!(store.recommended(), Some(tier), "recorded");
    assert_eq!(store.preset(), QualityPreset::Tier(Tier::Low), "kept");
    // Nothing chosen in between: the recommendation is applied.
    let mut fresh = SettingsStore::new(catalogue());
    let since = fresh.quality_edits();
    let (tier, applied) = fresh.first_launch_since(&facts, since).unwrap();
    assert!(applied);
    assert_eq!(fresh.preset(), QualityPreset::Tier(tier));
    // A reset of a tiered row counts as a choice too.
    let tiered = catalogue()
        .settings()
        .find(|(_, s)| s.tiers.is_some() && s.player.is_some() && s.key != "settings.preset")
        .map(|(_, s)| s.key.clone())
        .expect("a tiered row");
    let mut reset = SettingsStore::new(catalogue());
    let since = reset.quality_edits();
    reset.reset(&tiered).unwrap();
    assert!(!reset.first_launch_since(&facts, since).unwrap().1);
}

/// SET-15 L2: a probe whose readback never lands gives up after a bounded number of polls and
/// answers unranked (a page's GPU has no memory figure to fall back on), then stops.
#[test]
fn a_probe_that_never_lands_gives_up_unranked() {
    let Some(device) = euc_rhi::Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let page_gpu = AdapterFacts {
        kind: AdapterKind::Unknown,
        vram_mb: 0,
        pass_us: None,
        ..euc_settings::facts_from_info(device.info())
    };
    let quick = euc_settings::TimedPassDesc {
        width: 16,
        height: 16,
        warmup_passes: 2,
        passes: 4,
        budget: std::time::Duration::ZERO,
    };
    // Three polls cannot finish a probe of two warm-up and two timed submits plus a readback.
    let mut pending = euc_settings::PendingFacts::start(&device, page_gpu, &quick).give_up_after(3);
    assert_eq!(pending.poll(), None);
    assert_eq!(pending.poll(), None);
    assert_eq!(pending.poll(), Some(None), "unranked");
    assert_eq!(pending.poll(), None, "and it stops");
    const { assert!(euc_settings::PROBE_GIVE_UP_POLLS >= 60) };
}

/// Every string the Settings screen shows, its own and the catalogue's names, help and options,
/// is a valid MessageFormat 2 message (UI-11), so a game's table built from them loads.
#[test]
fn catalogue_strings_are_valid_messages() {
    let catalogue = catalogue();
    let lines: Vec<(String, String)> = euc_settings::SCREEN_STRINGS
        .iter()
        .map(|(id, text)| (id.to_string(), text.to_string()))
        .chain(source_strings(&catalogue))
        .collect();
    assert!(lines.len() > euc_settings::SCREEN_STRINGS.len());
    let bad: Vec<String> = lines
        .iter()
        .filter_map(|(id, text)| {
            euc_ui::Message::parse(text)
                .err()
                .map(|err| format!("{id}: {err} in {text:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}
