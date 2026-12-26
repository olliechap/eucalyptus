//! A native client opening step by step (KERN-59): the window answers while the GPU's programs
//! are built.
//!
//! Making a 3D renderer compiles about a hundred pipelines, which takes seconds on a computer
//! that has not cached them. [`Opening`] starts the slow parts on threads of their own (the
//! package's first warm-up walk, then the renderer's pipelines as one
//! [`euc_rhi::PipelineBatch`]) and the window's event loop calls [`Opening::poll`] every few
//! milliseconds until the client is open. Meanwhile it draws a loading bar and tells the game
//! how far it is ([`crate::ClientDesc::loading`]).

use std::time::Duration;
#[cfg(feature = "world")]
use std::time::Instant;

use euc_platform::window_drawing_size;
use euc_renderer::Renderer;
use euc_rhi::{Device, PipelineBatch, Swapchain};
use euc_settings::PendingFacts;

use crate::adapters::Tries;
use crate::client::{
    adapter_name, renderer_on, window_device, Client, Graphics, OpenWindow, Process,
};
use crate::features::Features;
use crate::loading::{settle, LoadProgress, LoadStage, LoadingHook};

/// How often the event loop polls a client that is opening.
pub(crate) const POLL_EVERY: Duration = Duration::from_millis(5);

/// A start shorter than this shows no loading bar, so a computer that has the pipelines cached
/// does not flash one.
#[cfg(feature = "world")]
const BAR_AFTER: Duration = Duration::from_millis(300);

/// The device the client opens on, and what it has for it so far.
struct OnDevice {
    device: Device,
    swapchain: Swapchain,
    gpu_facts: Option<PendingFacts>,
    #[cfg(feature = "world")]
    warmup: Option<euc_package::prewarm::LaunchWarmup>,
}

enum Step {
    /// The next adapter to try.
    Device,
    #[cfg(feature = "world")]
    WarmUp(Box<OnDevice>, WarmWalk),
    Renderer(Box<OnDevice>, Box<Building>),
}

/// The renderer while its pipelines compile.
struct Building {
    built: Result<(Renderer, Features), String>,
    batch: PipelineBatch,
}

/// What [`Opening::poll`] found.
pub(crate) enum Polled {
    Waiting(Box<Opening>),
    Open(Box<Client>),
}

/// A client that is opening. Dropping it (the player closed the window) stops the walk and the
/// compiles that have not started.
pub(crate) struct Opening {
    step: Step,
    open: OpenWindow,
    process: Process,
    tries: Tries,
    loading: Option<LoadingHook>,
    told: Option<LoadProgress>,
    #[cfg(feature = "world")]
    walked: bool,
    #[cfg(feature = "world")]
    bar: LoadingBar,
}

impl Opening {
    pub(crate) fn new(mut open: OpenWindow, process: Process) -> Self {
        Self {
            step: Step::Device,
            loading: open.desc.loading.take(),
            open,
            process,
            tries: Tries::default(),
            told: None,
            #[cfg(feature = "world")]
            walked: false,
            #[cfg(feature = "world")]
            bar: LoadingBar::default(),
        }
    }

    /// Passes a window event to the screen reader, which learns the window's focus from them.
    pub(crate) fn screen_reader_event(&mut self, event: &winit::event::WindowEvent) {
        let OpenWindow {
            screen_reader,
            window,
            ..
        } = &mut self.open;
        screen_reader.window_event(window, event);
    }

    /// The window changed size.
    pub(crate) fn resize(&mut self) {
        let on = match &mut self.step {
            Step::Device => return,
            #[cfg(feature = "world")]
            Step::WarmUp(on, _) => on,
            Step::Renderer(on, ..) => on,
        };
        let most = on.device.caps().max_texture_dimension_2d;
        let _ = on
            .swapchain
            .resize(window_drawing_size(&self.open.window, 0.0, most));
    }

    /// Goes on as far as it can without waiting. `Err` once no adapter is left to try.
    pub(crate) fn poll(mut self) -> Result<Polled, String> {
        // The start is not a hang, however long the driver takes (PLAT-22).
        if let Some(watchdog) = &self.process.watchdog {
            watchdog.check_in();
        }
        loop {
            match std::mem::replace(&mut self.step, Step::Device) {
                Step::Device => self.step = self.start_on_device()?,
                #[cfg(feature = "world")]
                Step::WarmUp(mut on, mut walk) => {
                    if let Some(at) = walk.progress() {
                        self.walked = true;
                        self.show(&mut on, LoadStage::WarmUp, at);
                    }
                    if !walk.is_finished() {
                        self.step = Step::WarmUp(on, walk);
                        return Ok(Polled::Waiting(Box::new(self)));
                    }
                    on.warmup = walk.take();
                    self.step = self.build_renderer(on);
                }
                Step::Renderer(mut on, building) => {
                    let at = building.batch.progress();
                    self.show(&mut on, LoadStage::Renderer, at);
                    if at.0 < at.1 {
                        self.step = Step::Renderer(on, building);
                        return Ok(Polled::Waiting(Box::new(self)));
                    }
                    let Building { built, batch } = *building;
                    let format = on.swapchain.format();
                    let drawn = settle(&on.device, built, batch, || {
                        renderer_on(&on.device, format, &self.open.desc)
                    });
                    match drawn {
                        Ok(drawn) => {
                            return self.finish(*on, drawn).map(|c| Polled::Open(Box::new(c)))
                        }
                        Err(e) => {
                            let info = on.device.info().clone();
                            report!("{}: {}: {e}", self.open.program, adapter_name(&info));
                            self.tries.fail(&info, &e);
                            // The bar's buffers belong to the device that failed.
                            #[cfg(feature = "world")]
                            {
                                self.bar = LoadingBar::default();
                            }
                        }
                    }
                }
            }
        }
    }

    /// The next adapter's device with its swapchain, and the warm-up walk started on it.
    fn start_on_device(&mut self) -> Result<Step, String> {
        loop {
            let settings = &self.open.settings;
            let (device, surface) = window_device(
                &self.open.program,
                &self.open.window,
                &|k| settings.value(k),
                self.open.desc.backend,
                &mut self.tries,
                1,
            )?;
            let info = device.info().clone();
            match self.open.screen(&device, surface) {
                Ok((swapchain, gpu_facts)) => {
                    let on = Box::new(OnDevice {
                        device,
                        swapchain,
                        gpu_facts,
                        #[cfg(feature = "world")]
                        warmup: None,
                    });
                    #[cfg(feature = "world")]
                    {
                        let walk = WarmWalk::start(&self.open.program, &on.device);
                        return Ok(Step::WarmUp(on, walk));
                    }
                    #[cfg(not(feature = "world"))]
                    return Ok(self.build_renderer(on));
                }
                Err(e) => {
                    report!("{}: {}: {e}", self.open.program, adapter_name(&info));
                    self.tries.fail(&info, &e);
                }
            }
        }
    }

    /// Makes the renderer and its features, with their pipelines left to a batch.
    fn build_renderer(&self, on: Box<OnDevice>) -> Step {
        let format = on.swapchain.format();
        let (built, batch) = on
            .device
            .pipeline_cache()
            .batch(|| renderer_on(&on.device, format, &self.open.desc));
        Step::Renderer(on, Box::new(Building { built, batch }))
    }

    /// Tells the game, and draws the bar.
    fn show(&mut self, on: &mut OnDevice, stage: LoadStage, at: (u32, u32)) {
        #[cfg(feature = "world")]
        let walked = self.walked;
        #[cfg(not(feature = "world"))]
        let walked = false;
        let mut now = LoadProgress::new(stage, at, walked);
        // The next adapter starts again after one failed, and the bar waits for it to catch up.
        if let Some(told) = &self.told {
            now.fraction = now.fraction.max(told.fraction);
        }
        if self.told != Some(now) {
            self.told = Some(now);
            if let Some(loading) = &mut self.loading {
                loading(&now);
            }
        }
        #[cfg(feature = "world")]
        if self.open.desc.loading_bar {
            self.bar.show(&self.open.program, on, now.fraction);
        }
        #[cfg(not(feature = "world"))]
        let _ = on;
    }

    fn finish(self, on: OnDevice, drawn: (Renderer, Features)) -> Result<Client, String> {
        let (renderer, features) = drawn;
        #[cfg(feature = "world")]
        let warmup_bar = boot_bar(
            &self.open.program,
            on.warmup.as_ref(),
            &on.device,
            on.swapchain.format(),
            self.open.desc.warmup_overlay,
        );
        let graphics = Graphics {
            device: on.device,
            swapchain: on.swapchain,
            renderer,
            features,
            gpu_facts: on.gpu_facts,
            #[cfg(feature = "world")]
            warmup: on.warmup,
            #[cfg(feature = "world")]
            warmup_bar,
        };
        self.open.open_with(graphics, self.process, self.tries)
    }
}

/// The bar a later launch draws over its frames while its boot walk runs (PKG-19), unless
/// `overlay` ([`crate::ClientDesc::warmup_overlay`]) is off (PKG-28).
#[cfg(feature = "world")]
fn boot_bar(
    program: &str,
    warmup: Option<&euc_package::prewarm::LaunchWarmup>,
    device: &Device,
    format: euc_rhi::Format,
    overlay: bool,
) -> Option<euc_package::prewarm::WarmupBar> {
    warmup?
        .boot_bar(device, format, overlay)
        .map_err(|e| report!("{program}: warm-up bar: {e}"))
        .ok()
        .flatten()
}

/// The picture of a client that is opening: a bar on black.
#[cfg(feature = "world")]
struct LoadingBar {
    began: Instant,
    bar: Option<euc_package::prewarm::WarmupBar>,
    /// It could not be drawn, which was said once.
    failed: bool,
}

#[cfg(feature = "world")]
impl Default for LoadingBar {
    fn default() -> Self {
        Self {
            began: Instant::now(),
            bar: None,
            failed: false,
        }
    }
}

#[cfg(feature = "world")]
impl LoadingBar {
    /// Draws the bar at `fraction` on the swapchain, once the start has taken a moment.
    fn show(&mut self, program: &str, on: &mut OnDevice, fraction: f32) {
        use euc_package::prewarm::WarmupBar;
        if self.failed || self.began.elapsed() < BAR_AFTER {
            return;
        }
        let progress = euc_package::warmup::WarmupProgress {
            done: (fraction * 1000.0) as u32,
            total: 1000,
            failed: 0,
        };
        let drawn = match &mut self.bar {
            Some(bar) => Ok(bar),
            None => {
                WarmupBar::new(&on.device, on.swapchain.format()).map(|bar| self.bar.insert(bar))
            }
        }
        .and_then(|bar| bar.present(&on.device, &mut on.swapchain, &progress));
        if let Err(e) = drawn {
            report!("{program}: loading bar: {e}");
            self.failed = true;
        }
    }
}

/// The package's PSO warm-up on a thread of its own: on a first launch it compiles every
/// pipeline of the payload, one after another, and on a later one it asks for them all and
/// comes back (`euc_package::prewarm`).
#[cfg(feature = "world")]
struct WarmWalk {
    thread: Option<std::thread::JoinHandle<Option<euc_package::prewarm::LaunchWarmup>>>,
    shared: std::sync::Arc<WalkShared>,
    /// Where no thread could be started, the walk ran on this one.
    done: Option<euc_package::prewarm::LaunchWarmup>,
}

#[cfg(feature = "world")]
#[derive(Default)]
struct WalkShared {
    /// The last progress: the pipelines done and how many there are.
    at: std::sync::Mutex<Option<(u32, u32)>>,
    stop: std::sync::atomic::AtomicBool,
}

#[cfg(feature = "world")]
impl WarmWalk {
    fn start(program: &str, device: &Device) -> Self {
        let shared = std::sync::Arc::new(WalkShared::default());
        let walk = {
            let (program, device) = (program.to_string(), device.clone());
            let shared = std::sync::Arc::clone(&shared);
            move || {
                euc_package::prewarm::warm_pipelines_with(&program, &device, &mut |progress| {
                    if let Ok(mut at) = shared.at.lock() {
                        *at = Some((progress.done, progress.total));
                    }
                    if shared.stop.load(std::sync::atomic::Ordering::Relaxed) {
                        std::ops::ControlFlow::Break(())
                    } else {
                        std::ops::ControlFlow::Continue(())
                    }
                })
            }
        };
        let spawned = std::thread::Builder::new()
            .name("euc_client.warm".into())
            .spawn(walk.clone());
        let (thread, done) = match spawned {
            Ok(thread) => (Some(thread), None),
            Err(_) => (None, walk()),
        };
        Self {
            thread,
            shared,
            done,
        }
    }

    fn progress(&self) -> Option<(u32, u32)> {
        *self.shared.at.lock().ok()?
    }

    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// What the walk did, once it is finished.
    fn take(&mut self) -> Option<euc_package::prewarm::LaunchWarmup> {
        match self.thread.take() {
            Some(thread) => thread.join().ok().flatten(),
            None => self.done.take(),
        }
    }
}

#[cfg(feature = "world")]
impl Drop for WarmWalk {
    /// Stops after the pipeline being compiled; the walk goes on from there next launch.
    fn drop(&mut self) {
        self.shared
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
