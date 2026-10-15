//! Colours, type and spacing. Every colour the studio paints comes from [`Palette`].

use std::path::Path;
use std::sync::Arc;

use egui::epaint::text::VariationCoords;
use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak,
    Margin, Shadow, Stroke, TextStyle, Vec2,
};
use mer_agents::TaskState;

/// The studio's colours. Overlays (`hover`, `selected`, borders) are translucent so they read
/// the same on any surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// The sidebar.
    pub sidebar: Color32,
    /// Behind every page.
    pub canvas: Color32,
    /// Cards and the detail panel.
    pub surface: Color32,
    /// Inputs and wells inside cards.
    pub raised: Color32,
    pub hover: Color32,
    pub selected: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    pub accent_soft: Color32,
    pub running: Color32,
    pub review: Color32,
    pub danger: Color32,
    pub added: Color32,
    pub removed: Color32,
    pub shadow: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            sidebar: Color32::from_rgb(18, 20, 19),
            canvas: Color32::from_rgb(24, 26, 25),
            surface: Color32::from_rgb(31, 34, 32),
            raised: Color32::from_rgb(38, 42, 40),
            hover: Color32::from_white_alpha(10),
            selected: Color32::from_white_alpha(18),
            border: Color32::from_white_alpha(20),
            border_strong: Color32::from_white_alpha(34),
            text: Color32::from_rgb(237, 239, 236),
            text2: Color32::from_rgb(167, 174, 169),
            text3: Color32::from_rgb(115, 123, 118),
            accent: Color32::from_rgb(123, 212, 174),
            on_accent: Color32::from_rgb(10, 26, 19),
            accent_soft: Color32::from_rgba_unmultiplied(123, 212, 174, 30),
            running: Color32::from_rgb(122, 184, 255),
            review: Color32::from_rgb(240, 192, 96),
            danger: Color32::from_rgb(255, 123, 123),
            added: Color32::from_rgba_unmultiplied(123, 212, 174, 34),
            removed: Color32::from_rgba_unmultiplied(255, 123, 123, 34),
            shadow: Color32::from_black_alpha(110),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            sidebar: Color32::from_rgb(243, 244, 242),
            canvas: Color32::from_rgb(251, 251, 250),
            surface: Color32::WHITE,
            raised: Color32::from_rgb(240, 242, 239),
            hover: Color32::from_black_alpha(10),
            selected: Color32::from_black_alpha(16),
            border: Color32::from_black_alpha(22),
            border_strong: Color32::from_black_alpha(40),
            text: Color32::from_rgb(23, 26, 24),
            text2: Color32::from_rgb(79, 87, 82),
            text3: Color32::from_rgb(132, 140, 135),
            accent: Color32::from_rgb(36, 148, 106),
            on_accent: Color32::WHITE,
            accent_soft: Color32::from_rgba_unmultiplied(36, 148, 106, 28),
            running: Color32::from_rgb(47, 123, 216),
            review: Color32::from_rgb(183, 128, 26),
            danger: Color32::from_rgb(214, 69, 69),
            added: Color32::from_rgba_unmultiplied(36, 148, 106, 30),
            removed: Color32::from_rgba_unmultiplied(214, 69, 69, 28),
            shadow: Color32::from_black_alpha(36),
        }
    }

    /// The colour for a task state. Shapes and labels carry the state too, so colour is never
    /// the only cue.
    pub fn state(&self, state: TaskState) -> Color32 {
        match state {
            TaskState::Todo => self.text3,
            TaskState::InProgress => self.running,
            TaskState::Review => self.review,
            TaskState::Done => self.accent,
            TaskState::Cancelled => self.text3,
        }
    }

    pub fn stroke(&self) -> Stroke {
        Stroke::new(1.0, self.border)
    }

    /// A soft shadow for floating surfaces.
    pub fn float_shadow(&self) -> Shadow {
        Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: self.shadow,
        }
    }
}

/// Text sizes, in points.
pub mod size {
    pub const DISPLAY: f32 = 30.0;
    pub const TITLE: f32 = 20.0;
    pub const HEADING: f32 = 15.0;
    pub const BODY: f32 = 14.0;
    pub const SMALL: f32 = 12.5;
    pub const TINY: f32 = 11.5;
}

/// Corner radii.
pub mod radius {
    pub const CARD: u8 = 12;
    pub const CONTROL: u8 = 8;
    pub const PILL: u8 = 255;
}

const SEMIBOLD: &str = "semibold";

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Stores the palette for widgets to read, and styles egui's own widgets to match.
pub fn apply(ctx: &Context, palette: Palette) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::NULL, palette));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, strong(size::TITLE)),
            (TextStyle::Body, body(size::BODY)),
            (TextStyle::Button, body(size::BODY)),
            (TextStyle::Small, body(size::SMALL)),
            (TextStyle::Monospace, mono(13.0)),
        ]
        .into();
        let spacing = &mut style.spacing;
        spacing.item_spacing = Vec2::new(8.0, 8.0);
        spacing.button_padding = Vec2::new(12.0, 6.0);
        spacing.interact_size = Vec2::new(32.0, 30.0);
        spacing.menu_margin = Margin::same(6);
        spacing.window_margin = Margin::same(16);
        spacing.scroll.bar_width = 6.0;
        spacing.scroll.floating = true;
        // egui fades scroll edges toward the nearest frame fill, which reads as a grey shadow
        // over our cards. Plain edges look cleaner.
        spacing.scroll.fade.strength = 0.0;

        let visuals = &mut style.visuals;
        *visuals = if palette.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = palette.canvas;
        visuals.window_fill = palette.surface;
        visuals.window_stroke = palette.stroke();
        visuals.window_corner_radius = CornerRadius::same(radius::CARD);
        visuals.window_shadow = palette.float_shadow();
        visuals.popup_shadow = palette.float_shadow();
        visuals.menu_corner_radius = CornerRadius::same(radius::CONTROL);
        visuals.extreme_bg_color = palette.raised;
        visuals.text_edit_bg_color = Some(palette.raised);
        visuals.faint_bg_color = palette.hover;
        visuals.code_bg_color = palette.raised;
        visuals.hyperlink_color = palette.accent;
        visuals.warn_fg_color = palette.review;
        visuals.error_fg_color = palette.danger;
        visuals.override_text_color = None;
        visuals.selection.bg_fill = palette.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0, palette.accent);
        visuals.text_cursor.stroke = Stroke::new(1.5, palette.accent);
        visuals.disabled_alpha = 0.45;
        visuals.collapsing_header_frame = false;
        visuals.indent_has_left_vline = false;

        let control = CornerRadius::same(radius::CONTROL);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = palette.surface;
        widgets.noninteractive.weak_bg_fill = palette.surface;
        widgets.noninteractive.bg_stroke = palette.stroke();
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text2);
        widgets.noninteractive.corner_radius = control;
        for (state, fill, text) in [
            (&mut widgets.inactive, palette.raised, palette.text),
            (&mut widgets.hovered, palette.raised, palette.text),
            (&mut widgets.active, palette.raised, palette.text),
            (&mut widgets.open, palette.raised, palette.text),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, palette.border);
            state.fg_stroke = Stroke::new(1.0, text);
            state.corner_radius = control;
            state.expansion = 0.0;
        }
        widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border_strong);
        widgets.active.bg_stroke = Stroke::new(1.0, palette.accent);
    });
}

/// The palette that [`apply`] stored.
pub fn palette(ctx: &Context) -> Palette {
    ctx.data(|data| data.get_temp(egui::Id::NULL))
        .unwrap_or_else(Palette::dark)
}

/// Which fonts the studio found on this machine.
#[derive(Clone, Debug, Default)]
pub struct FontReport {
    pub ui: Option<String>,
    pub mono: Option<String>,
}

/// A UI font: the regular face, and a semibold face or `None` for a variable font.
type UiFont = (&'static str, Option<&'static str>);

/// UI fonts to try, in order. The first one found wins; egui's built-in fonts stay as fallbacks.
const UI_FONTS: &[UiFont] = &[
    ("/System/Library/Fonts/SFNS.ttf", None),
    (
        "C:\\Windows\\Fonts\\segoeui.ttf",
        Some("C:\\Windows\\Fonts\\seguisb.ttf"),
    ),
    (
        "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
        Some("/usr/share/fonts/opentype/inter/Inter-SemiBold.otf"),
    ),
    ("/usr/share/fonts/inter/InterVariable.ttf", None),
    (
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        Some("/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf"),
    ),
    (
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        Some("/usr/share/fonts/noto/NotoSans-SemiBold.ttf"),
    ),
    (
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        Some("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
    ),
];

const MONO_FONTS: &[&str] = &[
    "/System/Library/Fonts/SFNSMono.ttf",
    "C:\\Windows\\Fonts\\CascadiaMono.ttf",
    "C:\\Windows\\Fonts\\consola.ttf",
    "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
];

/// Loads the platform's UI and code fonts. Nothing is bundled, so a machine without them
/// falls back to egui's fonts.
pub fn install_fonts(ctx: &Context) -> FontReport {
    let mut fonts = FontDefinitions::default();
    let mut report = FontReport::default();
    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let mut semibold = fallbacks.clone();

    if let Some((regular_path, semibold_path, regular)) = UI_FONTS
        .iter()
        .find_map(|(regular, bold)| Some((*regular, *bold, std::fs::read(regular).ok()?)))
    {
        let bold = match semibold_path.and_then(|path| std::fs::read(path).ok()) {
            Some(bytes) => FontData::from_owned(bytes),
            None => FontData::from_owned(regular.clone()).tweak(FontTweak {
                coords: VariationCoords::new([(b"wght", 600.0)]),
                ..FontTweak::default()
            }),
        };
        fonts
            .font_data
            .insert("ui".into(), Arc::new(FontData::from_owned(regular)));
        fonts.font_data.insert("ui-semibold".into(), Arc::new(bold));
        insert_first(&mut fonts, FontFamily::Proportional, "ui");
        semibold.insert(0, "ui-semibold".into());
        report.ui = Some(file_name(regular_path));
    }
    fonts
        .families
        .insert(FontFamily::Name(SEMIBOLD.into()), semibold);

    if let Some((path, bytes)) = MONO_FONTS
        .iter()
        .find_map(|path| Some((*path, std::fs::read(path).ok()?)))
    {
        fonts
            .font_data
            .insert("mono".into(), Arc::new(FontData::from_owned(bytes)));
        insert_first(&mut fonts, FontFamily::Monospace, "mono");
        report.mono = Some(file_name(path));
    }
    ctx.set_fonts(fonts);
    report
}

fn insert_first(fonts: &mut FontDefinitions, family: FontFamily, name: &str) {
    fonts
        .families
        .entry(family)
        .or_default()
        .insert(0, name.into());
}

fn file_name(path: &str) -> String {
    Path::new(&path.replace('\\', "/"))
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
