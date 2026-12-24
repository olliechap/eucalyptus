//! The frame check (VER-40): a game asks for the next frame drawn to the window to be read
//! back, and the colours at points it names are logged. A screenshot of a WebGPU canvas in
//! headless Chromium may be blank (VER-40 saw blank ones; VER-32's 3D fixture's was drawn), so
//! the browser smoke judges these lines, and a screenshot only when it is drawn.
//!
//! Where the swapchain's images can be copied from (a page's WebGPU canvas, which the client
//! configures for it), the image is copied in its own frame, after the frame's draw is
//! submitted and before it is presented, and read on a later frame without waiting
//! ([`euc_rhi::Device::read_texture_async`]). `wgpu`'s WebGL2 surface cannot be copied from, so
//! there the page reads its canvas right after the present, in the same task, through a 2D
//! canvas. A window elsewhere is not checked: its check logs that it failed.
//!
//! Each check logs one line, `euc: frame check <label>` then ` <name>@<x>,<y>=<r>,<g>,<b>` for
//! each point (window pixels from the top left; the colour as the image holds it, red first,
//! or `none` outside it), or `euc: frame check <label> failed: <why>`.

use euc_rhi::{Device, Texture, TextureData, TextureReadback};

/// The prefix of every frame check line.
pub(crate) const FRAME_CHECK_LINE: &str = "euc: frame check ";

/// A check asked for and not yet started.
struct Ask {
    label: String,
    points: Vec<(String, [u32; 2])>,
}

/// The client's frame checks: one asked for, and those whose reads are on their way.
pub(crate) struct FrameChecks {
    /// [`crate::ClientDesc::frame_checks`].
    enabled: bool,
    asked: Option<Ask>,
    reading: Vec<(Ask, TextureReadback)>,
}

impl FrameChecks {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            asked: None,
            reading: Vec::new(),
        }
    }

    /// Whether the game asked for frame checks ([`crate::ClientDesc::frame_checks`]).
    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Asks for the next frame drawn to the window; a second ask before it replaces the first.
    /// Without [`crate::ClientDesc::frame_checks`] the check fails at once.
    pub(crate) fn ask(&mut self, label: &str, points: &[(&str, [u32; 2])]) {
        if !self.enabled {
            log_failed(label, "frame checks are off (ClientDesc::frame_checks)");
            return;
        }
        self.asked = Some(Ask {
            label: label.to_string(),
            points: points
                .iter()
                .map(|(name, at)| ((*name).to_string(), *at))
                .collect(),
        });
    }

    /// The frame drew `image` and has not presented it: copies it for the check asked for, if
    /// any and `readable` (the swapchain's images can be copied). Otherwise the check waits for
    /// [`FrameChecks::after_present`].
    pub(crate) fn start(&mut self, device: &Device, image: Texture, readable: bool) {
        if !readable {
            return;
        }
        let Some(ask) = self.asked.take() else {
            return;
        };
        match device.read_texture_async(image, 0, 0) {
            Ok(read) => self.reading.push((ask, read)),
            Err(e) => log_failed(&ask.label, &e.to_string()),
        }
    }

    /// The frame was presented, and its image could not be copied: a page reads its canvas
    /// instead; elsewhere the check fails.
    pub(crate) fn after_present(&mut self) {
        let Some(ask) = self.asked.take() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        {
            let at: Vec<[u32; 2]> = ask.points.iter().map(|(_, at)| *at).collect();
            match crate::web::canvas_colours(&at) {
                Ok(colours) => {
                    let line = check_line(&ask.label, &ask.points, |i, _| colours[i]);
                    crate::console_line(&line);
                }
                Err(why) => log_failed(&ask.label, &why),
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        log_failed(&ask.label, "the window's images cannot be read back here");
    }

    /// Logs each check whose texels have arrived (after the device was polled).
    pub(crate) fn poll(&mut self) {
        self.reading
            .retain_mut(|(ask, read)| match read.try_take() {
                None => true,
                Some(Ok(data)) => {
                    let line = check_line(&ask.label, &ask.points, |_, at| texel(&data, at));
                    crate::console_line(&line);
                    false
                }
                Some(Err(e)) => {
                    log_failed(&ask.label, &e.to_string());
                    false
                }
            });
    }

    /// Whether a check asked for has not logged its line yet.
    pub(crate) fn pending(&self) -> bool {
        self.asked.is_some() || !self.reading.is_empty()
    }
}

fn log_failed(label: &str, why: &str) {
    crate::console_line(&format!("{FRAME_CHECK_LINE}{label} failed: {why}"));
}

/// The colour of `data` at `at`, red first; `None` outside it.
fn texel(data: &TextureData, [x, y]: [u32; 2]) -> Option<[u8; 3]> {
    let [r, g, b, _] = data
        .texel(x, y)?
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Some([r, g, b])
}

/// The line for a check of `points`, whose colours `colour` gives from each point's index and
/// place. A point without one (outside the image) logs `none`.
fn check_line(
    label: &str,
    points: &[(String, [u32; 2])],
    colour: impl Fn(usize, [u32; 2]) -> Option<[u8; 3]>,
) -> String {
    let mut line = format!("{FRAME_CHECK_LINE}{label}");
    for (i, (name, [x, y])) in points.iter().enumerate() {
        let shown = colour(i, [*x, *y])
            .map_or_else(|| "none".to_string(), |[r, g, b]| format!("{r},{g},{b}"));
        line.push_str(&format!(" {name}@{x},{y}={shown}"));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_rhi::Format;

    #[test]
    fn a_check_line_names_each_point_and_its_colour() {
        // A 2x1 BGRA image: blue-ish then green; the line gives red first.
        let data = TextureData {
            width: 2,
            height: 1,
            format: Format::Bgra8Unorm,
            bytes: vec![160, 64, 32, 255, 0, 255, 0, 255],
        };
        let points = vec![
            ("q0".to_string(), [0, 0]),
            ("marker".to_string(), [1, 0]),
            ("out".to_string(), [2, 0]),
        ];
        assert_eq!(
            check_line("key", &points, |_, at| texel(&data, at)),
            "euc: frame check key q0@0,0=32,64,160 marker@1,0=0,255,0 out@2,0=none"
        );
    }

    /// Off a page a window's frame is not checked: the check says so rather than vanishing.
    #[test]
    fn a_window_that_cannot_be_read_says_so() {
        let mut checks = FrameChecks::new(true);
        checks.ask("key", &[("marker", [0, 0])]);
        assert!(checks.asked.is_some());
        assert!(checks.pending());
        checks.after_present();
        assert!(checks.asked.is_none());
        assert!(!checks.pending());
    }

    /// A game that did not ask for frame checks gets none (C3).
    #[test]
    fn frame_checks_are_off_unless_asked_for() {
        let mut checks = FrameChecks::new(false);
        assert!(!checks.enabled());
        checks.ask("key", &[("marker", [0, 0])]);
        assert!(checks.asked.is_none());
        assert!(!crate::ClientDesc::new("t", "t").frame_checks);
    }
}
