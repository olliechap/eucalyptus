//! The swapchain's backend-neutral half (moved here by RHI-12f): which of a surface's present modes
//! and formats a [`SwapchainDesc`](crate::SwapchainDesc) gets, and how many frames may queue. Not used
//! outside the RHI's backends.

use crate::swapchain::PresentMode;
use crate::types::Format;

/// A present mode as the graphics APIs have it, which a [`PresentMode`] becomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendPresentMode {
    Fifo,
    Mailbox,
    Immediate,
}

impl PresentMode {
    /// The modes it may be shown in, best first.
    pub fn candidates(self) -> &'static [BackendPresentMode] {
        use BackendPresentMode as M;
        match self {
            PresentMode::Fifo => &[M::Fifo],
            PresentMode::Mailbox | PresentMode::Vrr | PresentMode::LowLatency => {
                &[M::Mailbox, M::Fifo]
            }
            PresentMode::Immediate => &[M::Immediate, M::Mailbox, M::Fifo],
        }
    }
}

/// Frames queued for present under `mode`, given the latency asked for.
pub fn frame_latency(mode: PresentMode, requested: u8) -> u32 {
    u32::from(match mode {
        PresentMode::LowLatency => 1,
        _ => requested.clamp(1, 3),
    })
}

/// Fit a swapchain size to the device limit. Each side is at least 1 and at
/// most `max_texture_dimension_2d`.
pub fn clamp_surface_extent(size: (u32, u32), max_texture_dimension_2d: u32) -> (u32, u32) {
    let max_dim = max_texture_dimension_2d.max(1);
    (size.0.clamp(1, max_dim), size.1.clamp(1, max_dim))
}

/// The format of a swapchain on a surface that offers `offered`, in the surface's order, for a
/// description that asks for `format` or a `plain` one: what was asked for, else an sRGB one, else any.
/// `None` when it offers none.
pub fn pick_format(format: Option<Format>, plain: bool, offered: &[Format]) -> Option<Format> {
    asked_format(format, plain, offered)
        .filter(|format| offered.contains(format))
        .or_else(|| offered.iter().copied().find(|format| format.is_srgb()))
        .or_else(|| offered.first().copied())
}

/// The format a description names: its own, or the first 8-bit one of `offered` that stores what is
/// written as it is when `plain`.
pub(crate) fn asked_format(
    format: Option<Format>,
    plain: bool,
    offered: &[Format],
) -> Option<Format> {
    let is_plain = |format: &Format| matches!(format, Format::Bgra8Unorm | Format::Rgba8Unorm);
    format.or_else(|| {
        plain
            .then(|| offered.iter().copied().find(is_plain))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format_is_what_was_asked_for_then_srgb_then_any() {
        use Format as F;
        let desktop = [F::Bgra8Unorm, F::Bgra8UnormSrgb, F::Rgba16Float];
        assert_eq!(pick_format(None, false, &desktop), Some(F::Bgra8UnormSrgb));
        assert_eq!(pick_format(None, true, &desktop), Some(F::Bgra8Unorm));
        let hdr = Some(F::Rgba16Float);
        assert_eq!(pick_format(hdr, false, &desktop), hdr);
        // One it lacks, and a plain one it lacks, fall back to sRGB.
        let missing = Some(F::Rgb10a2Unorm);
        assert_eq!(
            pick_format(missing, false, &desktop),
            Some(F::Bgra8UnormSrgb)
        );
        assert_eq!(pick_format(None, true, &desktop[1..]), Some(desktop[1]));
        assert_eq!(pick_format(None, false, &desktop[2..]), hdr);
        assert_eq!(pick_format(hdr, true, &[]), None);
    }
}
