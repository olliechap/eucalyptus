//! The loading picture while a game is made in steps (KERN-61): the bar of a client that is
//! opening ([`crate::opening`]) with the game's own line of text over it, drawn with the UI's
//! renderer on the window's own image, so the game's scene is not touched.

use std::any::Any;
use std::time::Duration;

use euc_platform::time::Instant;
use euc_rhi::{Device, Format, Swapchain};
use euc_ui::{
    Color, DrawCmd, MeasureCx, PaintCx, PropValue, ReactiveCx, Rect, ScreenLayer, Size, TextAlign,
    TextSource, UiFrameInput, UiNodeId, UiRenderer, UiRootDesc, UiTree, Widget,
};

use crate::client::Client;

/// A start shorter than this shows no picture, as with the bar of a client that is opening.
const AFTER: Duration = Duration::from_millis(300);

/// The shortest time between two pictures, so quick steps are not held to the display's rate.
const EVERY: Duration = Duration::from_millis(33);

/// `euc_package`'s warm-up bar in the UI's sRGB, so the picture goes on where that one ends: its
/// track and fill, and its place as fractions of the window.
const TRACK: Color = Color::rgba(0.313, 0.313, 0.332, 1.0);
const FILL: Color = Color::rgba(0.881, 0.896, 0.906, 1.0);
const BAR_LEFT: f32 = 0.2;
const BAR_TOP: f32 = 0.7925;
const BAR_HEIGHT: f32 = 0.015;
/// The line's size and its distance from the bar, before the interface's scale.
const LINE_PX: f32 = 18.0;
const LINE_GAP_PX: f32 = 12.0;

/// The picture, once it is drawn.
pub(crate) struct LoadingPicture {
    font: Option<&'static [u8]>,
    /// When the start began.
    began: Instant,
    made: Option<Made>,
    shown: Option<Instant>,
    /// It could not be drawn, which was said once.
    failed: bool,
}

struct Made {
    ui: UiTree,
    cx: ReactiveCx,
    node: UiNodeId,
    renderer: UiRenderer,
}

impl LoadingPicture {
    /// `font` draws the line ([`crate::ClientDesc::loading_font`]).
    /// The start began at `began`.
    pub fn new(font: Option<&'static [u8]>, began: Instant) -> Self {
        Self {
            font,
            began,
            made: None,
            shown: None,
            failed: false,
        }
    }

    /// Shows the bar at `fraction` with `line` over it, when the last picture has stood for a
    /// moment.
    pub fn show(&mut self, client: &mut Client, fraction: f32, line: &str) {
        let due = self.shown.is_none_or(|at| at.elapsed() >= EVERY);
        if self.failed || !due || self.began.elapsed() < AFTER {
            return;
        }
        let program = client.program().to_string();
        let Some((device, swapchain, scale)) = client.bare_window() else {
            return;
        };
        if let Err(e) = self.present(&device, swapchain, scale, fraction, line) {
            report!("{program}: loading picture: {e}");
            self.failed = true;
        }
        self.shown = Some(Instant::now());
    }

    fn present(
        &mut self,
        device: &Device,
        swapchain: &mut Swapchain,
        scale: f32,
        fraction: f32,
        line: &str,
    ) -> Result<(), String> {
        let Some(image) = swapchain.acquire().map_err(|e| e.to_string())? else {
            return Ok(());
        };
        let drawn = self.draw(
            device,
            swapchain.format(),
            image.texture(),
            scale,
            fraction,
            line,
        );
        swapchain.present(image);
        drawn
    }

    /// Draws the picture on `target`, over black.
    fn draw(
        &mut self,
        device: &Device,
        format: Format,
        target: euc_rhi::Texture,
        scale: f32,
        fraction: f32,
        line: &str,
    ) -> Result<(), String> {
        let made = match &mut self.made {
            Some(made) => made,
            None => self.made.insert(Made::new(device, format, self.font)?),
        };
        let size = device.texture_desc(target).map_or([1, 1], |desc| {
            let [w, h, ..] = desc.extent;
            [w, h]
        });
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let [w, h] = size.map(|side| side as f32 / scale);
        made.ui.set_viewport(w, h, scale);
        let fraction = PropValue::Float(fraction);
        made.ui.set_prop(made.node, "fraction", fraction);
        made.ui.set_prop(
            made.node,
            "line",
            PropValue::Text(TextSource::Raw(line.into())),
        );
        made.ui.update(&mut made.cx, &UiFrameInput::default());
        made.renderer
            .render(&made.ui, target, Some(Color::BLACK))
            .map_err(|e| e.to_string())
    }
}

impl Made {
    fn new(device: &Device, format: Format, font: Option<&'static [u8]>) -> Result<Self, String> {
        let mut ui = UiTree::new(UiRootDesc {
            width: 1.0,
            height: 1.0,
            scale: 1.0,
        });
        let text = ui.text_system();
        let added = match font {
            Some(font) => text.add_font("loading", font.to_vec()).map(|_| true),
            #[cfg(feature = "mono-font")]
            None => euc_ui::add_mono_font(text).map(|_| true),
            #[cfg(not(feature = "mono-font"))]
            None => Ok(false),
        };
        // A font that does not read costs the line, not the bar.
        let has_font = added.unwrap_or_else(|e| {
            report!("the loading picture's font: {e}");
            false
        });
        let (_, root) = ui.push_screen(ScreenLayer::Hud);
        let node = ui
            .insert(root, Picture::new(has_font))
            .map_err(|e| e.to_string())?;
        for (property, value) in [
            ("position", "absolute"),
            ("left", "0"),
            ("top", "0"),
            ("width", "100%"),
            ("height", "100%"),
        ] {
            ui.set_style(node, property, value);
        }
        let renderer = UiRenderer::new(device, format).map_err(|e| e.to_string())?;
        Ok(Self {
            ui,
            cx: ReactiveCx::new(),
            node,
            renderer,
        })
    }
}

/// The whole picture as one widget.
struct Picture {
    has_font: bool,
    fraction: f32,
    line: String,
}

impl Picture {
    fn new(has_font: bool) -> Self {
        Self {
            has_font,
            fraction: 0.0,
            line: String::new(),
        }
    }
}

impl Widget for Picture {
    fn type_name(&self) -> &'static str {
        "LoadingPicture"
    }

    fn measure(&self, _: &mut MeasureCx, _: Option<f32>) -> Size {
        Size::default()
    }

    fn paint(&self, cx: &mut PaintCx) {
        let all = cx.rect;
        let left = all.x + BAR_LEFT * all.w;
        let track = Rect::new(
            left,
            all.y + BAR_TOP * all.h,
            all.w * (1.0 - 2.0 * BAR_LEFT),
            BAR_HEIGHT * all.h,
        );
        let fill = Rect::new(track.x, track.y, track.w * self.fraction, track.h);
        cx.list.push(DrawCmd::Rect {
            rect: track,
            color: TRACK,
        });
        cx.list.push(DrawCmd::Rect {
            rect: fill,
            color: FILL,
        });
        if self.has_font && !self.line.is_empty() {
            let size = LINE_PX * cx.scale;
            let height = cx.line_height(size).ceil();
            let y = track.y - LINE_GAP_PX * cx.scale - height;
            // As wide as the window, for a line longer than the bar.
            let area = Rect::new(all.x, y, all.w, height);
            cx.text_px(&self.line, area, TextAlign::Center, false, FILL, size);
        }
    }

    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        match (name, value) {
            ("fraction", PropValue::Float(fraction)) => {
                let fraction = fraction.clamp(0.0, 1.0);
                std::mem::replace(&mut self.fraction, fraction) != fraction
            }
            ("line", PropValue::Text(TextSource::Raw(line))) => {
                let changed = self.line != line;
                self.line = line;
                changed
            }
            _ => false,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use euc_rhi::{TextureDesc, TextureUsage};

    use super::*;

    /// KERN-61: the bar fills to the fraction, at the place the opening client's bar has, and
    /// the line is over it when there is a font.
    #[test]
    fn the_picture_is_a_bar_with_the_line_over_it() {
        let Some(device) = Device::headless_for_test() else {
            return;
        };
        let (w, h) = (400_u32, 240_u32);
        let format = Format::Rgba8UnormSrgb;
        let usage = TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC;
        let desc = TextureDesc::d2("client.test.loading", w, h, format, usage);
        let target = device.create_texture(&desc).unwrap();
        let font: &'static [u8] =
            include_bytes!("../../../../content/fonts/Ubuntu-Light.ttf").as_slice();
        let shoot = |font, line: &str| {
            let mut picture = LoadingPicture::new(font, Instant::now());
            picture
                .draw(&device, format, target, 1.0, 0.5, line)
                .unwrap();
            device.read_texture_rgba8(target).unwrap()
        };
        let with = shoot(Some(font), "Growing the forest");
        let at = |pixels: &[u8], x: u32, y: u32| pixels[((y * w + x) * 4) as usize];
        let y = (BAR_TOP * h as f32) as u32 + 2;
        assert_eq!(at(&with, 90, y), 225, "the fill");
        assert_eq!(at(&with, 190, y), 225, "to the middle");
        assert_eq!(at(&with, 210, y), 80, "the track");
        assert_eq!(at(&with, 70, y), 0, "black beside it");
        assert_eq!(at(&with, 330, y), 0);
        let lit = |pixels: &[u8]| {
            let rows = y - 40..y - 6;
            rows.flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|&(x, y)| at(pixels, x, y) > 60)
                .count()
        };
        assert!(lit(&with) > 100, "the line is drawn: {}", lit(&with));
        assert_eq!(lit(&shoot(Some(font), "")), 0);
        // A font that does not read costs the line only.
        let bad = shoot(Some(b"not a font"), "Growing the forest");
        assert_eq!((lit(&bad), at(&bad, 90, y)), (0, 225));
    }
}
