//! The installed game's PSO warm-up on the game's device, in one call, on every launch.
//!
//! A package carries the PSO payload its materials need, in `pso/` beside `content/`
//! (`euc-materials pso-payload` writes it with no GPU, and `euc-package package --pso` packs
//! it). [`warm_pipelines`] finds the package root from the running executable and checks the
//! payload against the package manifest ([`PsoWarmup::checked_install`]). Then:
//!
//! - **The first launch**, and again after a driver change, a payload change or an interrupted
//!   run, walks the payload and compiles every pipeline on the game's device through
//!   `euc_materials::PsoPrewarmer`, blocking, before the material runtime asks for them. It
//!   writes the RHI's on-disk pipeline cache (`rhi.pso_cache_path`, RHI-05) and only then
//!   records in the player's cache folder that it ran for this driver.
//! - **Every later launch** reads that record and starts a background boot walk instead
//!   ([`BootWarmup`]): each pipeline is requested without waiting, the RHI's compile worker
//!   builds it from the on-disk cache (the driver's blob where the backend has one, Vulkan
//!   today), and a run-time request for the same pipeline shares its handle. A menu shows
//!   [`BootWarmup::progress`]. Nothing blocks the first frame.
//!
//! Run from cargo there is no package, and it does nothing.
//!
//! A game calls it once, after it makes its device:
//!
//! ```ignore
//! euc_package::prewarm::warm_pipelines("lift-shaft", &device);
//! ```
//!
//! The payload holds whatever materials the game's package was cooked with, so a game with
//! materials of its own adds them when the payload is written, not here.

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Instant;

use std::time::Duration;

use euc_materials::PsoPrewarmer;
use euc_platform::{known_dir, KnownDir};
use euc_rhi::{
    Buffer, BufferDesc, BufferUsage, ColorAttachment, Device, Format, PipelineHandle,
    PipelineStatus, RenderPassDesc, RhiError, SpriteDraw, SpriteRenderer, SpriteVertex, Swapchain,
    Texture, TextureDesc, TextureRegion, TextureUsage,
};

use crate::warmup::{
    DriverId, PipelinePrewarm, PsoEntry, PsoWarmup, WarmupOutcome, WarmupProgress, WarmupReport,
    WarmupStatus,
};
use crate::{install_root, PackageError};

/// The warm-up's record, in the player's cache folder.
pub const PSO_WARMUP_RECORD: &str = "pso_warmup.ron";

/// This launch's PSO warm-up of the running game's package on `device`, before the first
/// frame: the blocking walk on a first launch, or the background boot walk on a later one.
/// `game` names the player's cache folder (`euc_platform::known_dir`), such as the game's
/// folder name. `None` when the game is not running from a package (from cargo), or the
/// package has no payload. A problem is printed, never fatal: the material runtime compiles
/// whatever the warm-up did not.
pub fn warm_pipelines(game: &str, device: &Device) -> Option<LaunchWarmup> {
    warm_pipelines_with(game, device, &mut |_| ControlFlow::Continue(()))
}

/// [`warm_pipelines`] with the first launch's progress handed to `progress` after each
/// pipeline, for a loading screen ([`WarmupBar`], PKG-19). A later launch's boot walk reports
/// through [`BootWarmup::progress`] instead.
pub fn warm_pipelines_with(
    game: &str,
    device: &Device,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Option<LaunchWarmup> {
    let exe = std::env::current_exe().ok()?;
    let root = install_root(&exe)?;
    let record = match known_dir(game, KnownDir::Cache) {
        Ok(dir) => dir.join(PSO_WARMUP_RECORD),
        Err(e) => {
            euc_platform::report!("{game}: PSO warm-up skipped, no cache folder: {e}");
            return None;
        }
    };
    let started = Instant::now();
    match launch_install(&root, device, &record, progress) {
        Ok(Some(launch)) => {
            if launch.report.outcome == WarmupOutcome::Finished {
                euc_platform::report!(
                    "{game}: PSO warm-up compiled {} of {} pipelines in {} ms ({} failed)",
                    launch.report.prewarmed,
                    launch.report.total,
                    started.elapsed().as_millis(),
                    launch.report.failed.len()
                );
            }
            Some(launch)
        }
        Ok(None) => None,
        Err(e) => {
            euc_platform::report!("{game}: PSO warm-up: {e}");
            None
        }
    }
}

/// What a launch's warm-up did: the blocking walk's report, and on a later launch the boot
/// walk it started.
pub struct LaunchWarmup {
    /// `AlreadyDone` on a later launch, with nothing prewarmed by the blocking walk.
    pub report: WarmupReport,
    pub boot: Option<BootWarmup>,
}

/// This launch's warm-up of the package at `root` on `device`, recorded at `record`: the
/// blocking walk ([`warm_install_with`], with `progress`) unless the record says this payload
/// is warm for this driver, and then the background boot walk. `None` when the package has no
/// payload.
pub fn launch_install(
    root: &Path,
    device: &Device,
    record: &Path,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<LaunchWarmup>, PackageError> {
    let Some(payload) = PsoWarmup::checked_install(root, record)? else {
        return Ok(None);
    };
    if payload.warmup.status(&driver_id(device)) != WarmupStatus::Done {
        return Ok(
            walk(&payload, device, progress)?.map(|report| LaunchWarmup { report, boot: None })
        );
    }
    let prewarmer = PsoPrewarmer::from_payload(device, &payload.dir)
        .map_err(|e| PackageError::Warmup(e.to_string()))?;
    let boot = BootWarmup::start(device, &prewarmer, payload.warmup.entries());
    let total = boot.total;
    Ok(Some(LaunchWarmup {
        report: WarmupReport {
            outcome: WarmupOutcome::AlreadyDone,
            total,
            done: total,
            prewarmed: 0,
            failed: Vec::new(),
        },
        boot: Some(boot),
    }))
}

/// A later launch's boot walk: every pipeline of the payload requested from the RHI's compile
/// worker without waiting. A pipeline the runtime asks for meanwhile shares its handle.
pub struct BootWarmup {
    device: Device,
    handles: Vec<PipelineHandle>,
    /// Entries that could not even be requested (a record the RHI refused).
    refused: u32,
    total: u32,
}

impl LaunchWarmup {
    /// The bar to draw over frames of `format` while this launch's boot walk runs
    /// ([`Self::overlay`]): `None` when `overlay` is off, for a game that draws
    /// [`Self::progress`] itself (PKG-28), when there is no boot walk (a first launch, whose
    /// loading screen has its own bar), or when the walk has already finished.
    pub fn boot_bar(
        &self,
        device: &Device,
        format: Format,
        overlay: bool,
    ) -> Result<Option<WarmupBar>, RhiError> {
        let booting = self.boot.as_ref().is_some_and(|boot| !boot.is_finished());
        if !(overlay && booting) {
            return Ok(None);
        }
        WarmupBar::new(device, format).map(Some)
    }

    /// Draws the boot walk's progress over a frame's `target` with `bar` while the walk runs
    /// (PKG-19), and lets the bar go once the walk finishes or a draw fails (the error is
    /// returned). With no bar, as [`Self::boot_bar`] gives when the overlay is off (PKG-28), it
    /// draws nothing; [`Self::progress`] reaches the total either way.
    pub fn overlay(
        &self,
        bar: &mut Option<WarmupBar>,
        device: &Device,
        target: Texture,
    ) -> Result<(), RhiError> {
        let Some(shown) = bar.as_mut() else {
            return Ok(());
        };
        let Some(boot) = self.boot.as_ref() else {
            *bar = None;
            return Ok(());
        };
        let progress = boot.progress();
        if progress.done >= progress.total {
            *bar = None;
            return Ok(());
        }
        let drawn = shown.overlay(device, target, &progress);
        if drawn.is_err() {
            *bar = None;
        }
        drawn
    }

    /// The warm-up's progress now: the boot walk's on a later launch, while it runs; the
    /// blocking walk's report otherwise.
    pub fn progress(&self) -> WarmupProgress {
        match &self.boot {
            Some(boot) => boot.progress(),
            None => WarmupProgress {
                done: self.report.done,
                total: self.report.total,
                failed: self.report.failed.len() as u32,
            },
        }
    }
}

impl BootWarmup {
    /// Requests every entry of `entries` through `prewarmer`.
    pub fn start(device: &Device, prewarmer: &PsoPrewarmer, entries: &[PsoEntry]) -> Self {
        let mut handles = Vec::with_capacity(entries.len());
        let mut refused = 0;
        for entry in entries {
            match prewarmer.request_entry(&entry.text) {
                Ok(handle) => handles.push(handle),
                Err(_) => refused += 1,
            }
        }
        Self {
            device: device.clone(),
            handles,
            refused,
            total: entries.len() as u32,
        }
    }

    /// Pipelines no longer compiling, for a menu. `done` never goes down: a pipeline only
    /// leaves pending.
    pub fn progress(&self) -> WarmupProgress {
        let cache = self.device.pipeline_cache();
        let mut progress = WarmupProgress {
            done: self.refused,
            total: self.total,
            failed: self.refused,
        };
        for handle in &self.handles {
            match cache.status(*handle) {
                PipelineStatus::Pending => {}
                PipelineStatus::Ready => progress.done += 1,
                PipelineStatus::Failed => {
                    progress.done += 1;
                    progress.failed += 1;
                }
            }
        }
        progress
    }

    pub fn is_finished(&self) -> bool {
        let progress = self.progress();
        progress.done == progress.total
    }

    /// Waits up to `timeout` for each pipeline still compiling, then reports progress.
    pub fn wait(&self, timeout: Duration) -> WarmupProgress {
        let cache = self.device.pipeline_cache();
        for handle in &self.handles {
            cache.wait(*handle, timeout);
        }
        self.progress()
    }
}

/// The blocking walk of the package at `root` on `device`, recorded at `record`, unless the
/// record says it is done for this driver. It reads only a payload that passes
/// [`PsoWarmup::checked_install`], and writes the device's on-disk pipeline cache before it
/// records the walk finished. `None` when the package has no payload.
pub fn warm_install(
    root: &Path,
    device: &Device,
    record: &Path,
) -> Result<Option<WarmupReport>, PackageError> {
    warm_install_with(root, device, record, &mut |_| ControlFlow::Continue(()))
}

/// [`warm_install`] with a progress callback, as [`PsoWarmup::run`] takes, for a loading
/// screen. Returning `ControlFlow::Break` stops early and keeps the progress for next time.
pub fn warm_install_with(
    root: &Path,
    device: &Device,
    record: &Path,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<WarmupReport>, PackageError> {
    match PsoWarmup::checked_install(root, record)? {
        Some(payload) => walk(&payload, device, progress),
        None => Ok(None),
    }
}

/// The blocking walk of a checked payload.
fn walk(
    payload: &crate::warmup::InstalledPayload,
    device: &Device,
    progress: &mut dyn FnMut(&WarmupProgress) -> ControlFlow<()>,
) -> Result<Option<WarmupReport>, PackageError> {
    let driver = driver_id(device);
    // The blobs load only when there is work to do.
    let prewarmer = match payload.warmup.status(&driver) {
        WarmupStatus::Done => None,
        WarmupStatus::Needed(_) => Some(
            PsoPrewarmer::from_payload(device, &payload.dir)
                .map_err(|e| PackageError::Warmup(e.to_string()))?,
        ),
    };
    let mut prewarm = InstallPrewarm {
        driver,
        device,
        prewarmer,
    };
    payload.warmup.run(&mut prewarm, progress).map(Some)
}

/// The blocking walk's hook: compiles each entry and waits, and when the walk ends writes the
/// RHI's on-disk pipeline cache, so the record says done only once the cache file is written.
struct InstallPrewarm<'a> {
    driver: DriverId,
    device: &'a Device,
    prewarmer: Option<PsoPrewarmer>,
}

impl PipelinePrewarm for InstallPrewarm<'_> {
    fn driver(&self) -> DriverId {
        self.driver.clone()
    }

    fn prewarm(&mut self, entry: &PsoEntry) -> Result<(), String> {
        match &self.prewarmer {
            Some(prewarmer) => prewarmer
                .prewarm_entry(&entry.text)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            None => Err("the payload is not loaded".into()),
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        // A device with no cache path (`rhi.pso_cache_path` empty and no cache folder, or the
        // web) keeps its pipelines in memory only.
        let cache = self.device.pipeline_cache();
        if cache.disk_report().is_none() {
            return Ok(());
        }
        cache
            .save_to_disk()
            .map(|_| ())
            .map_err(|e| format!("pipeline cache: {e}"))
    }
}

/// The loading screen's warm-up progress bar (PKG-19): a dark track across the lower middle of
/// the target and a light fill as long as the share of pipelines done, drawn with the RHI's
/// sprite pipeline. The first launch shows it on the swapchain between pipelines
/// ([`Self::present`], from [`warm_pipelines_with`]'s callback); a later launch draws it over
/// each frame while the boot walk runs ([`LaunchWarmup::overlay`]).
///
/// The bar keeps its one-texel atlas and its vertex buffer for its life, and writes the buffer
/// only when the fill changes, so a boot walk of many frames creates no texture or buffer
/// (PKG-28).
pub struct WarmupBar {
    sprites: SpriteRenderer,
    device: Device,
    atlas: Texture,
    vertices: Buffer,
    /// The vertices the buffer holds, and the fill they were written for.
    written: Option<(u32, f32)>,
    /// Reused for the vertex bytes.
    bytes: Vec<u8>,
    /// When the bar was last presented, so a fast walk is not held to the display's rate.
    shown: Option<Instant>,
}

/// The bar's track and fill colours, linear RGBA.
const BAR_TRACK: [f32; 4] = [0.08, 0.08, 0.09, 1.0];
const BAR_FILL: [f32; 4] = [0.75, 0.78, 0.8, 1.0];
/// The bar in clip space: x from -`BAR_HALF_WIDTH` to +`BAR_HALF_WIDTH`, y about `BAR_Y`.
const BAR_HALF_WIDTH: f32 = 0.6;
const BAR_Y: f32 = -0.6;
const BAR_HALF_HEIGHT: f32 = 0.015;
/// The shortest time between two presented bars on the first launch, except the last.
const BAR_INTERVAL: Duration = Duration::from_millis(33);
/// The most vertices the bar draws: the track's quad and the fill's.
const BAR_VERTICES: usize = 12;

impl WarmupBar {
    /// A bar for targets of `format`, such as the swapchain's.
    pub fn new(device: &Device, format: Format) -> Result<Self, RhiError> {
        let sprites = SpriteRenderer::new(device, format)?;
        let atlas = device.create_texture(&TextureDesc::d2(
            "euc_package.warmup_bar.atlas",
            1,
            1,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))?;
        let vertices = device
            .write_texture(atlas, &TextureRegion::full(1, 1), &[255; 4], None)
            .and_then(|()| {
                device.create_buffer(&BufferDesc::new(
                    "euc_package.warmup_bar.vertices",
                    BAR_VERTICES as u64 * SpriteVertex::STRIDE,
                    BufferUsage::VERTEX | BufferUsage::COPY_DST,
                ))
            });
        let vertices = match vertices {
            Ok(vertices) => vertices,
            Err(e) => {
                device.destroy_texture(atlas);
                return Err(e);
            }
        };
        Ok(Self {
            sprites,
            device: device.clone(),
            atlas,
            vertices,
            written: None,
            bytes: Vec::with_capacity(BAR_VERTICES * SpriteVertex::STRIDE as usize),
            shown: None,
        })
    }

    /// The bar's quads at `progress`: the track, then the fill, sampling a one-texel white atlas.
    pub fn quads(progress: &WarmupProgress) -> SpriteDraw {
        let mut vertices = Vec::with_capacity(BAR_VERTICES);
        bar_vertices(progress, |v| vertices.push(v));
        SpriteDraw {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            vertices,
        }
    }

    /// Clears `target` to black and draws the bar on it.
    pub fn draw(
        &mut self,
        device: &Device,
        target: Texture,
        progress: &WarmupProgress,
    ) -> Result<(), RhiError> {
        self.record(
            device,
            ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0]),
            progress,
        )
    }

    /// Draws the bar over what `target` holds, as a frame's last pass.
    pub fn overlay(
        &mut self,
        device: &Device,
        target: Texture,
        progress: &WarmupProgress,
    ) -> Result<(), RhiError> {
        self.record(device, ColorAttachment::load(target), progress)
    }

    fn record(
        &mut self,
        device: &Device,
        attachment: ColorAttachment,
        progress: &WarmupProgress,
    ) -> Result<(), RhiError> {
        let fill = bar_fraction(progress);
        let count = match self.written {
            Some((count, written)) if written == fill => count,
            _ => {
                self.bytes.clear();
                let bytes = &mut self.bytes;
                let mut count = 0;
                bar_vertices(progress, |v| {
                    v.write_bytes(bytes);
                    count += 1;
                });
                // Forget the old fill first: a failed write leaves the buffer unknown.
                self.written = None;
                device.write_buffer(self.vertices, 0, &self.bytes)?;
                self.written = Some((count, fill));
                count
            }
        };
        let (atlas, vertices) = (self.atlas, self.vertices);
        let sprites = &self.sprites;
        device.submit_with("euc_package.warmup_bar", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "euc_package.warmup_bar".into(),
                color: vec![attachment],
                ..RenderPassDesc::default()
            });
            sprites.record_kept(encoder, atlas, vertices, count);
            encoder.end_render_pass();
        });
        Ok(())
    }

    /// Whether the first launch should present `progress` now: the first report, the last,
    /// and otherwise at most one every 33 ms.
    pub fn due(&self, progress: &WarmupProgress) -> bool {
        bar_due(self.shown, Instant::now(), progress)
    }

    /// Shows the bar at `progress` on the next swapchain image, when it is [`Self::due`].
    pub fn present(
        &mut self,
        device: &Device,
        swapchain: &mut Swapchain,
        progress: &WarmupProgress,
    ) -> Result<(), RhiError> {
        if !self.due(progress) {
            return Ok(());
        }
        if let Some(image) = swapchain.acquire()? {
            let drawn = self.draw(device, image.texture(), progress);
            swapchain.present(image);
            drawn?;
        }
        self.shown = Some(Instant::now());
        Ok(())
    }
}

/// The bar's fill at `progress`, from 0 to 1.
fn bar_fraction(progress: &WarmupProgress) -> f32 {
    progress.fraction().clamp(0.0, 1.0)
}

/// Hands the bar's vertices at `progress` to `push`: the track's quad, then the fill's when
/// any pipeline is done.
fn bar_vertices(progress: &WarmupProgress, mut push: impl FnMut(SpriteVertex)) {
    let fraction = bar_fraction(progress);
    let mut quad = |x0: f32, x1: f32, color: [f32; 4]| {
        let (y0, y1) = (BAR_Y - BAR_HALF_HEIGHT, BAR_Y + BAR_HALF_HEIGHT);
        for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
            push(SpriteVertex {
                pos: [x, y],
                uv: [0.5, 0.5],
                color,
            });
        }
    };
    quad(-BAR_HALF_WIDTH, BAR_HALF_WIDTH, BAR_TRACK);
    if fraction > 0.0 {
        quad(
            -BAR_HALF_WIDTH,
            -BAR_HALF_WIDTH + 2.0 * BAR_HALF_WIDTH * fraction,
            BAR_FILL,
        );
    }
}

impl Drop for WarmupBar {
    fn drop(&mut self) {
        // Destroyed once the GPU is done with the last frame that drew the bar.
        self.device.destroy_texture(self.atlas);
        self.device.destroy_buffer(self.vertices);
    }
}

/// [`WarmupBar::due`] at `now`, with the bar last shown at `shown`.
fn bar_due(shown: Option<Instant>, now: Instant, progress: &WarmupProgress) -> bool {
    progress.done >= progress.total
        || shown.is_none_or(|at| now.saturating_duration_since(at) >= BAR_INTERVAL)
}

/// The adapter and driver the warm-up record is kept for.
pub fn driver_id(device: &Device) -> DriverId {
    let info = device.info();
    DriverId {
        backend: format!("{:?}", info.backend).to_lowercase(),
        vendor: info.vendor_id,
        device: info.device_id,
        driver_version: info.driver_version.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PKG-19 (PR 710 review S4): the first launch presents the first report, then at most one
    /// bar every 33 ms, and always the last.
    #[test]
    fn the_bar_is_presented_first_at_most_every_33_ms_and_last() {
        let at = |done| WarmupProgress {
            done,
            total: 10,
            failed: 0,
        };
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        assert!(bar_due(None, t0, &at(1)), "the first report");
        assert!(!bar_due(Some(t0), ms(10), &at(2)));
        assert!(!bar_due(Some(t0), ms(32), &at(3)));
        assert!(bar_due(Some(t0), ms(33), &at(4)));
        assert!(bar_due(Some(t0), ms(1), &at(10)), "the last, however soon");
        // A clock that went backwards never presents early.
        assert!(!bar_due(Some(ms(50)), ms(40), &at(5)));
    }
}
