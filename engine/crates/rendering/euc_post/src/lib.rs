//! Post: auto exposure, TAA, bloom, colour grading and tonemapping on the GPU
//! ([`PostFeature`]), with contrast-adaptive sharpening just before the grade, then the
//! colour-vision filters and the flash limiter, with CPU references of each step. Profile rules ([`PostProfileRules`]) refuse the
//! settings a mode forbids, such as the competitive profile's. The CPU `glow`, `tonemap`, `grade` and
//! `taa_blend` below are the original 8-bit references and stay as they were.
//! Post-process materials (MAT-17) run before the grade when the feature is made with
//! [`PostFeature::with_materials`]: [`PostStack::materials`] names them.
//! This crate does not draw coins or a ring.

#![forbid(unsafe_code)]

pub mod access;
#[cfg(feature = "tools")]
mod agent_surface;
pub mod bounds;
pub mod color;
pub mod drs;
pub mod effects;
pub mod exposure;
mod feature;
pub mod fsr;
pub mod output;
pub mod profile;
pub mod shaders;
pub mod stack;
pub mod study;
pub mod timing;
pub mod upscaler;
pub mod volume;

pub use access::{
    cas_sharpen, cas_sharpen_hdr, sharpen_proxy, sharpen_unproxy, AccessSettings, ColorVision,
    FlashLimiter, Mat3, FLASH_MAX_PER_WINDOW, FLASH_MAX_RISE, FLASH_MAX_STEP_S, FLASH_MIN_CHANGE,
    FLASH_RISE_REFERENCE_HZ, FLASH_WINDOW_S,
};
#[cfg(feature = "tools")]
pub use agent_surface::{PostSurface, MAX_POST_FRAMES};
pub use color::{
    aces_fitted, agx, bake_lut, fit_rec709, grade_color, pbr_neutral, ColorGrade, ColorLimit,
    CubeLut, Lut3d, LutSpace, Tonemapper, WorkingSpace,
};
pub use drs::{
    DrsReport, DrsSample, DrsSettings, DynamicResolution, FrameCostHint, GpuFrameSample,
};
pub use effects::{
    apply_grain, default_lens_dirt, grain_noise, DofQuality, DofSettings, LensSettings,
    MotionBlurSettings,
};
pub use exposure::{ExposureMode, ExposureSettings, Metering, PhysicalCamera};
pub use feature::{
    hdr_finite, taa_compact_round, taa_history_alpha, taa_history_bytes, taa_history_decode,
    taa_history_format, taa_history_step, ExposureReadout, GpuPace, PostFeature, PostHandle,
    PostStats, Stage, BLOOM_MAX_LEVELS, EXPOSURE, EXPOSURE_BYTES, GRADE_LUT, HDR_LARGEST,
    HISTOGRAM, LENS_COLOR, POST_COLOR, POST_GRADED, POST_LIGHT, POST_MARKS, REACTIVE_MASK, TAA_AUX,
    TAA_COMPACT_FORMAT, TAA_HISTORY, TAA_LOCK, TAA_MAX_HISTORY,
};
pub use fsr::{fsr_upscale, FsrUpscaler, FSR_CAPS};
pub use output::{pq_decode, pq_encode, HdrOutput, OutputMode};
pub use profile::{
    Forbid, PostProfileRules, ProfileViolation, Range, COMPETITIVE_RULES, REDUCED_MOTION_RULES,
};
pub use stack::{
    halton, jitter, BloomSettings, PostDebug, PostMaterial, PostProfile, PostStack, TaaSettings,
    MAX_OUTPUT_HEIGHT, MAX_POST_MATERIALS, REDUCED_MOTION, TAA_LOCK_NATIVE,
};
pub use upscaler::{
    UpscaleCaps, UpscaleInputs, Upscaler, UpscalerInfo, AUTO, BILINEAR, NEAREST, PLAIN_CAPS, TAAU,
    TAAU_CAPS,
};
pub use volume::{blend_volumes, PostOverrides, PostVolume, VolumeShape};

/// Errors from post.
#[derive(Debug, thiserror::Error)]
pub enum PostError {
    #[error("invalid LUT: {0}")]
    InvalidLut(String),
    #[error("capture: {0}")]
    Capture(String),
    #[error(transparent)]
    ProfileViolation(#[from] ProfileViolation),
    #[error(transparent)]
    Render(#[from] euc_renderer::RenderError),
}

pub fn glow(pixels: &mut [u8], width: u32, height: u32, radius: i32) {
    if radius <= 0 || width == 0 || height == 0 {
        return;
    }
    let w = width as i32;
    let h = height as i32;
    let src = pixels.to_vec();
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 3];
            let mut count = 0u32;
            for oy in -radius..=radius {
                for ox in -radius..=radius {
                    let sx = x + ox;
                    let sy = y + oy;
                    if sx < 0 || sy < 0 || sx >= w || sy >= h {
                        continue;
                    }
                    let i = ((sy as u32 * width + sx as u32) * 4) as usize;
                    sum[0] += src[i] as u32;
                    sum[1] += src[i + 1] as u32;
                    sum[2] += src[i + 2] as u32;
                    count += 1;
                }
            }
            let i = ((y as u32 * width + x as u32) * 4) as usize;
            if count > 0 && i + 3 < pixels.len() {
                pixels[i] = (sum[0] / count) as u8;
                pixels[i + 1] = (sum[1] / count) as u8;
                pixels[i + 2] = (sum[2] / count) as u8;
            }
        }
    }
}

pub fn tonemap(pixels: &mut [u8], exposure: f32) {
    let exposure = exposure.max(0.0);
    for chunk in pixels.as_chunks_mut::<4>().0 {
        for channel in &mut chunk[..3] {
            let x = (*channel as f32 / 255.0) * exposure;
            let mapped = x / (1.0 + x);
            *channel = (mapped.clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
}

pub fn grade(pixels: &mut [u8], lift: f32, gamma: f32, gain: f32) {
    let gamma = gamma.max(0.01);
    for chunk in pixels.as_chunks_mut::<4>().0 {
        for channel in &mut chunk[..3] {
            let mut x = *channel as f32 / 255.0;
            x = (x + lift).clamp(0.0, 1.0);
            x = x.powf(1.0 / gamma) * gain;
            *channel = (x.clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
}

pub fn taa_blend(current: &[u8], history: &[u8], alpha: f32) -> Vec<u8> {
    let alpha = alpha.clamp(0.0, 1.0);
    let n = current.len().min(history.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let mixed = current[i] as f32 * alpha + history[i] as f32 * (1.0 - alpha);
        out.push(mixed.clamp(0.0, 255.0) as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_spreads_a_pixel_and_tonemap_compresses() {
        let mut pixels = vec![0, 0, 0, 255, 255, 0, 0, 255];
        glow(&mut pixels, 2, 1, 1);
        assert!(pixels[0] > 0);
        let mut bright = vec![255, 255, 255, 255];
        tonemap(&mut bright, 1.0);
        assert!(bright[0] < 255);
        let blended = taa_blend(&[0, 0, 0, 255], &[255, 255, 255, 255], 0.5);
        assert_eq!(blended[0], 127);
    }
}
