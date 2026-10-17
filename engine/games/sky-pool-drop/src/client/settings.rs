//! Sky Pool Drop's player settings: the engine's Settings screen (`mer_settings`) with the rows
//! this game honours and its theme's class names. The screen shows from the title and pause
//! menus, saves in the player's save folder, and the client applies it to the window, the
//! renderer, the mixer, input and the HUD.

use std::path::Path;

use mer_platform::{MONITOR_KEY, REFRESH_KEY, RESOLUTION_KEY, WINDOW_MODE_KEY};
use mer_settings::{
    LoadReport, PlayerSettings, PlayerSettingsDesc, ScreenStyle, QUALITY_PRESET_KEY,
};
use mer_ui::SubtitleSettings;

/// The rows Sky Pool Drop honours, in the order its pages show them. A row the engine does not
/// read yet (not `live`) stays hidden even when it is here.
///
/// Left out because nothing here would change: music (nothing plays on the music bus), the
/// output device and speaker layout (the mixer opens them once, at start), the trigger
/// threshold (no action is on a trigger), binding presets (the game's own bindings), the
/// language (English only), speaker colours (one speaker) and every row a later phase adds.
pub const ROWS: [&str; 28] = [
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

/// The Settings screen with [`ROWS`], for the client (`mer_client`), which opens it from the
/// player's save folder and applies it to the window, the renderer, the mixer and input.
pub fn desc() -> PlayerSettingsDesc {
    PlayerSettingsDesc::rows(&ROWS)
}

/// Opens the player's settings in `dir` (the save folder), or in memory with `None` (the
/// screenshot run, which uses the defaults and saves nothing), as the client does.
pub fn open(dir: Option<&Path>) -> (PlayerSettings, LoadReport) {
    PlayerSettings::open(desc(), dir)
}

/// The Settings screen in `content/ui/theme.uss`'s classes: the menus' fill and panel, their
/// big title, hints and buttons, and the settings rules.
pub fn screen_style() -> ScreenStyle {
    ScreenStyle {
        fill: "fill".into(),
        panel: "menu settings".into(),
        title: "big".into(),
        tabs: "tabs".into(),
        tab: "tab".into(),
        tab_current: "tab-current".into(),
        confirm: "confirm".into(),
        confirm_buttons: "tabs".into(),
        button: "menu-button".into(),
        list: "setting-list".into(),
        row: "setting".into(),
        note: "hint".into(),
        stick_row: "stick-row".into(),
        stick_label: "small".into(),
        stick: "stick".into(),
    }
}

#[cfg(test)]
mod tests {
    use mer_settings::Page;

    use super::*;

    #[test]
    fn every_row_is_a_live_player_row() {
        let (settings, _) = open(None);
        for key in ROWS {
            let s = settings
                .store
                .catalogue()
                .setting(key)
                .unwrap_or_else(|| panic!("{key}"));
            assert!(s.player.is_some(), "{key} is not a player row");
            assert!(s.live, "{key}: the engine does not read it");
        }
    }

    #[test]
    fn rows_that_would_change_nothing_stay_off() {
        let (settings, _) = open(None);
        let keys = |page| -> Vec<String> {
            settings
                .view(Some(page), &[])
                .rows
                .into_iter()
                .map(|r| r.key)
                .collect()
        };
        let audio = keys(Page::Audio);
        for bus in ["master", "sfx", "ambience", "dialogue", "ui"] {
            assert!(audio.contains(&format!("snd.{bus}_db")), "{bus}");
        }
        assert!(!audio.contains(&"snd.music_db".to_string()), "no music");
        assert!(!audio.contains(&"snd.output".to_string()));
        let controls = keys(Page::Controls);
        assert!(!controls.contains(&"input.pad.trigger_threshold".to_string()));
        assert!(!controls.contains(&"input.bindings.preset".to_string()));
        assert_eq!(keys(Page::Graphics), [QUALITY_PRESET_KEY, "vfx.tier"]);
        assert_eq!(settings.value("snd.music_db"), None);
    }
}
