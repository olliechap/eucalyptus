//! The menu model: pages of rows built from the settings catalogue. [`crate::PlayerSettings`]
//! narrows it to the rows a game honours and [`crate::SettingsScreen`] draws it.

use euc_platform::Side;
use euc_reflect::settings::{
    setting_help_id, setting_name_id, setting_option_id, Catalogue, Cost, Kind, Setting,
    SettingValue,
};
use euc_reflect::LocKey;

use crate::store::SettingsStore;

/// Menu pages, in order. A page with no rows is hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Page {
    Display,
    Graphics,
    Audio,
    Controls,
    Accessibility,
    Interface,
    Gameplay,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::Display,
        Page::Graphics,
        Page::Audio,
        Page::Controls,
        Page::Accessibility,
        Page::Interface,
        Page::Gameplay,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Page::Display => "display",
            Page::Graphics => "graphics",
            Page::Audio => "audio",
            Page::Controls => "controls",
            Page::Accessibility => "accessibility",
            Page::Interface => "interface",
            Page::Gameplay => "gameplay",
        }
    }

    /// The page title's key: `settings.page.<id>`. Written out so the build's key check
    /// (REFL-06) sees each id.
    pub fn title(self) -> LocKey {
        match self {
            Page::Display => LocKey::from_id("settings.page.display"),
            Page::Graphics => LocKey::from_id("settings.page.graphics"),
            Page::Audio => LocKey::from_id("settings.page.audio"),
            Page::Controls => LocKey::from_id("settings.page.controls"),
            Page::Accessibility => LocKey::from_id("settings.page.accessibility"),
            Page::Interface => LocKey::from_id("settings.page.interface"),
            Page::Gameplay => LocKey::from_id("settings.page.gameplay"),
        }
    }

    /// The page a setting belongs on.
    pub fn of(key: &str) -> Page {
        const ACCESS: [&str; 10] = [
            "ui.text_scale",
            "ui.color_vision",
            "ui.high_contrast",
            "ui.reduced_motion",
            "ui.screen_reader",
            "ui.narration",
            "ui.narration_rate",
            "ui.narration_volume",
            "r.post.flash_limiter",
            "r.post.colorblind_filter",
        ];
        if ACCESS.contains(&key)
            || key.starts_with("ui.subtitles.")
            || key.starts_with("input.access.")
        {
            Page::Accessibility
        } else if key.starts_with("plat.")
            || key == crate::BRIGHTNESS_KEY
            || key == crate::PRESENT_MODE_KEY
            || key == crate::PACING_KEY
            || key == crate::PACING_HZ_KEY
        {
            Page::Display
        } else if key == crate::QUALITY_PRESET_KEY
            || key.starts_with("r.")
            || key.starts_with("rhi.")
            || key.starts_with("vfx.")
            || key.starts_with("foliage.")
            || key.starts_with("geo.")
            || key.starts_with("terrain.")
        {
            Page::Graphics
        } else if key.starts_with("snd.") {
            Page::Audio
        } else if key.starts_with("input.") {
            Page::Controls
        } else if key.starts_with("ui.") {
            Page::Interface
        } else {
            Page::Gameplay
        }
    }
}

/// One option of a choice row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowOption {
    pub value: String,
    /// `setting.<key>.<value>`.
    pub name: LocKey,
    /// False when the option's feature is not built yet: shown greyed.
    pub available: bool,
}

/// The widget a row is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub enum RowWidget {
    Toggle,
    Slider { min: f64, max: f64, step: f64 },
    Choice(Vec<RowOption>),
    Text,
}

/// Whether a row can be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Enabled,
    /// The owning module does not read this setting yet. Shown greyed only on request.
    Unbuilt,
    /// Changed; takes effect on restart.
    Restart,
}

/// One row of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuRow {
    pub key: String,
    /// `setting.<key>.name`.
    pub name: LocKey,
    /// `setting.<key>.help`.
    pub help: LocKey,
    pub widget: RowWidget,
    pub value: SettingValue,
    pub state: RowState,
    pub cost: Vec<Cost>,
    /// Dead-zone rows draw this stick while focused.
    pub stick: Option<Side>,
    /// The recommended preset, on the preset row.
    pub recommended: Option<String>,
}

/// A page and its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuPage {
    pub page: Page,
    pub rows: Vec<MenuRow>,
}

/// What the menu shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuOptions {
    /// Also list rows the engine does not read yet, greyed. For developers.
    pub show_unbuilt: bool,
    /// Rows from later phases stay hidden.
    pub max_phase: u8,
}

impl Default for MenuOptions {
    fn default() -> Self {
        Self {
            show_unbuilt: false,
            max_phase: 2,
        }
    }
}

/// The name, help and option keys of a setting.
pub fn row_keys(key: &str) -> (LocKey, LocKey) {
    (
        LocKey::from_id(&setting_name_id(key)),
        LocKey::from_id(&setting_help_id(key)),
    )
}

/// The catalogue's English names and help as source strings (`setting.<key>.name`, ...),
/// for the game's string table.
pub fn source_strings(catalogue: &Catalogue) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for page in Page::ALL {
        out.push((
            format!("settings.page.{}", page.id()),
            page_name(page).into(),
        ));
    }
    for (_, s) in catalogue.settings().filter(|(_, s)| s.player.is_some()) {
        out.push((setting_name_id(&s.key), s.name.clone()));
        out.push((setting_help_id(&s.key), s.help.clone()));
        if let Kind::Choice(options) = &s.kind {
            for o in options {
                out.push((setting_option_id(&s.key, &o.value), o.name.clone()));
            }
        }
    }
    out
}

fn page_name(page: Page) -> &'static str {
    match page {
        Page::Display => "Display",
        Page::Graphics => "Graphics",
        Page::Audio => "Audio",
        Page::Controls => "Controls",
        Page::Accessibility => "Accessibility",
        Page::Interface => "Interface",
        Page::Gameplay => "Gameplay",
    }
}

/// The row's widget. An option that is not offered (`offered: false`) is listed only while it
/// is `current`, so the player sees it but can never choose it again.
fn widget(s: &Setting, current: &SettingValue) -> RowWidget {
    match &s.kind {
        Kind::Toggle => RowWidget::Toggle,
        Kind::Int { min, max } => RowWidget::Slider {
            min: *min as f64,
            max: *max as f64,
            step: 1.0,
        },
        Kind::Float { min, max } => RowWidget::Slider {
            min: *min,
            max: *max,
            step: (max - min) / 100.0,
        },
        Kind::Choice(options) => RowWidget::Choice(
            options
                .iter()
                .filter(|o| o.offered || current.as_str() == Some(o.value.as_str()))
                .map(|o| RowOption {
                    value: o.value.clone(),
                    name: LocKey::from_id(&setting_option_id(&s.key, &o.value)),
                    available: s.option_live(o),
                })
                .collect(),
        ),
        Kind::Text => RowWidget::Text,
    }
}

fn stick_of(key: &str) -> Option<Side> {
    match key {
        "input.pad.left_inner"
        | "input.pad.left_outer"
        | "input.pad.dead_zone_shape"
        | "input.pad.curve" => Some(Side::Left),
        "input.pad.right_inner" | "input.pad.right_outer" => Some(Side::Right),
        _ => None,
    }
}

/// The pages with their rows. Only player settings are listed; rows the engine does not
/// read yet are hidden unless `show_unbuilt`; pages with no rows are left out.
pub fn build_menu(store: &SettingsStore, opts: &MenuOptions) -> Vec<MenuPage> {
    let resolved = store.resolved();
    let restart = store.pending_restart();
    let recommended = store.recommended().map(|t| t.as_str().to_string());
    let mut pages: Vec<MenuPage> = Page::ALL
        .iter()
        .map(|p| MenuPage {
            page: *p,
            rows: Vec::new(),
        })
        .collect();
    for (_, s) in store.catalogue().settings() {
        if s.player.is_none() || s.phase > opts.max_phase {
            continue;
        }
        if !s.live && !opts.show_unbuilt {
            continue;
        }
        let state = if !s.live {
            RowState::Unbuilt
        } else if restart.contains(&s.key) {
            RowState::Restart
        } else {
            RowState::Enabled
        };
        let (name, help) = row_keys(&s.key);
        let page = Page::of(&s.key);
        let value = resolved.get(&s.key).cloned().unwrap_or(s.default.clone());
        let row = MenuRow {
            key: s.key.clone(),
            name,
            help,
            widget: widget(s, &value),
            value,
            state,
            cost: s.cost.clone(),
            stick: stick_of(&s.key),
            recommended: (s.key == crate::QUALITY_PRESET_KEY)
                .then(|| recommended.clone())
                .flatten(),
        };
        if let Some(p) = pages.iter_mut().find(|p| p.page == page) {
            p.rows.push(row);
        }
    }
    pages.retain(|p| !p.rows.is_empty());
    pages
}

/// Rows whose key, name or help contains `query` (case-insensitive). `text` gives a row's
/// name and help in the current locale.
pub fn search<'a>(
    pages: &'a [MenuPage],
    query: &str,
    text: impl Fn(&MenuRow) -> String,
) -> Vec<&'a MenuRow> {
    let q = query.to_lowercase();
    pages
        .iter()
        .flat_map(|p| p.rows.iter())
        .filter(|r| r.key.contains(&q) || text(r).to_lowercase().contains(&q))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The literal page title ids (REFL-06) are the ones the string table is given.
    #[test]
    fn page_titles_match_source_strings() {
        let strings = source_strings(&Catalogue::default());
        for page in Page::ALL {
            let id = format!("settings.page.{}", page.id());
            assert!(strings.iter().any(|(s, _)| *s == id), "{id}");
            assert_eq!(page.title(), LocKey::from_id(&id), "{id}");
        }
    }
}
