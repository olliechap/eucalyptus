//! A native client opening step by step (KERN-59): the window answers while the GPU's programs
//! are built.
//!
//! Making a 3D renderer compiles about a hundred pipelines, which takes seconds on a computer
//! that has not cached them. [`Opening`] starts the slow parts on threads of their own (loading
//! the graphics drivers, making the device and timing it for the first launch's quality pick
//! (KERN-61), the package's first warm-up walk, then the renderer's pipelines as one
//! [`euc_rhi::PipelineBatch`]) and the window's event loop calls [`Opening::poll`] every few
//! milliseconds until the client is open. Meanwhile it draws a loading bar and tells the game
//! how far it is ([`crate::ClientDesc::loading`]).

use std::time::{Duration, Instant};

use euc_platform::window_drawing_size;
use euc_renderer::Renderer;
use euc_rhi::{Device, Instance, PipelineBatch, Surface, Swapchain};
use euc_settings::{device_facts, AdapterFacts, PendingFacts};

use crate::adapters::Tries;
use crate::client::{
    adapter_name, renderer_on, window_instance, Client, DeviceAsk, Graphics, OpenWindow, Process,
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
    Start,
    /// The graphics drivers load.
    Instance(Work<Result<Instance, String>>),
    /// The device is made, and timed at the first launch.
    Device(Work<Picked>),
    #[cfg(feature = "world")]
    WarmUp(Box<OnDevice>, WarmWalk),
    Renderer(Box<OnDevice>, Box<Building>),
}

/// What making a device gave.
struct Picked {
    tries: Tries,
    made: Result<(Device, Surface, Option<AdapterFacts>), String>,
}

/// The renderer while its pipelines compile.
struct Building {
    built: Result<(Renderer, Features), String>,
    batch: PipelineBatch,
}

/// What [`Opening::poll`] found.
pub(crate) enum Polled {
    Waiting(Box<Opening>),
    Open(Box<Client>, Told),
}

/// Whom a client that opens tells how far it is, which goes on while its game is made.
pub(crate) struct Told {
    loading: Option<LoadingHook>,
    last: Option<LoadProgress>,
    /// When the start began.
    pub began: Instant,
}

impl Told {
    /// Tells the game how far the start is, when that changed, and returns it: it never goes
    /// down.
    pub fn tell(&mut self, mut now: LoadProgress) -> LoadProgress {
        // The next adapter starts again after one failed, and the bar waits for it to catch up.
        if let Some(last) = &self.last {
            now.fraction = now.fraction.max(last.fraction);
        }
        if self.last != Some(now) {
            self.last = Some(now);
            if let Some(loading) = &mut self.loading {
                loading(&now);
            }
        }
        now
    }
}

/// A client that is opening. Dropping it (the player closed the window) stops the walk and the
/// compiles that have not started.
pub(crate) struct Opening {
    step: Step,
    open: OpenWindow,
    process: Process,
    tries: Tries,
    told: Told,
    /// How much of the whole start opening the client is; the game's own making is the rest.
    share: f32,
    #[cfg(feature = "world")]
    walked: bool,
    #[cfg(feature = "world")]
    bar: LoadingBar,
}

impl Opening {
    pub(crate) fn new(mut open: OpenWindow, process: Process) -> Self {
        Self {
            step: Step::Start,
            told: Told {
                loading: open.desc.loading.take(),
                last: None,
                began: Instant::now(),
            },
            share: 1.0,
            open,
            process,
            tries: Tries::default(),
            #[cfg(feature = "world")]
            walked: false,
            #[cfg(feature = "world")]
            bar: LoadingBar::default(),
        }
    }

    /// The game is made in steps after this, which take up the rest of the loading bar.
    pub(crate) fn sharing(mut self, share: f32) -> Self {
        self.share = share;
        self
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
            Step::Start | Step::Instance(_) | Step::Device(_) => return,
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
            match std::mem::replace(&mut self.step, Step::Start) {
                Step::Start => {
                    self.step = Step::Instance(Work::start("euc_client.gpu", window_instance));
                }
                Step::Instance(mut work) => match work.poll()? {
                    None => {
                        self.step = Step::Instance(work);
                        return Ok(Polled::Waiting(Box::new(self)));
                    }
                    Some(instance) => self.step = self.make_device(instance?)?,
                },
                Step::Device(mut work) => match work.poll()? {
                    None => {
                        self.step = Step::Device(work);
                        return Ok(Polled::Waiting(Box::new(self)));
                    }
                    Some(picked) => self.step = self.start_on_device(picked)?,
                },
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
                            return self
                                .finish(*on, drawn)
                                .map(|(client, told)| Polled::Open(Box::new(client), told))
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

    /// Starts the next adapter's device. The surface belongs to the window's thread on some
    /// systems, so it is made here.
    fn make_device(&mut self, instance: Instance) -> Result<Step, String> {
        let surface = instance
            .create_surface(std::sync::Arc::clone(&self.open.window))
            .map_err(|e| e.to_string())?;
        let settings = &self.open.settings;
        let lookup = |k: &str| settings.value(k);
        let ask = DeviceAsk::new(&self.open.program, &lookup, self.open.desc.backend, 1)
            .on_adapter(self.open.desc.adapter.clone());
        let mut tries = std::mem::take(&mut self.tries);
        let timed = self.open.first_launch;
        Ok(Step::Device(Work::start("euc_client.gpu", move || {
            let made = ask.pick(&instance, &surface, &mut tries).map(|device| {
                let facts = timed.then(|| device_facts(&device)).flatten();
                (device, surface, facts)
            });
            Picked { tries, made }
        })))
    }

    /// The window's swapchain on the device that was made, and the warm-up walk started on it.
    fn start_on_device(&mut self, picked: Picked) -> Result<Step, String> {
        self.tries = picked.tries;
        let (device, surface, facts) = picked.made?;
        let info = device.info().clone();
        match self.open.screen(&device, surface, facts) {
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
                    Ok(Step::WarmUp(on, walk))
                }
                #[cfg(not(feature = "world"))]
                Ok(self.build_renderer(on))
            }
            Err(e) => {
                report!("{}: {}: {e}", self.open.program, adapter_name(&info));
                self.tries.fail(&info, &e);
                Ok(Step::Start)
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
        now.fraction *= self.share;
        let now = self.told.tell(now);
        #[cfg(not(feature = "world"))]
        let _ = now;
        #[cfg(feature = "world")]
        if self.open.desc.loading_bar && self.told.began.elapsed() >= BAR_AFTER {
            self.bar.show(&self.open.program, on, now.fraction);
        }
        #[cfg(not(feature = "world"))]
        let _ = on;
    }

    fn finish(self, on: OnDevice, drawn: (Renderer, Features)) -> Result<(Client, Told), String> {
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
        let client = self.open.open_with(graphics, self.process, self.tries)?;
        Ok((client, self.told))
    }
}

/// Something slow on a thread of its own. Dropping it waits for the thread: a graphics driver
/// may not be left running while the program ends.
struct Work<T> {
    thread: Option<std::thread::JoinHandle<T>>,
    /// Where no thread could be started, it ran on this one.
    done: Option<T>,
}

impl<T: Send + 'static> Work<T> {
    fn start(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        use std::sync::{Arc, Mutex, PoisonError};
        // Left where it can be taken back if the thread does not start.
        let slot = Arc::new(Mutex::new(Some(work)));
        let theirs = Arc::clone(&slot);
        let take = |slot: &Mutex<Option<_>>| {
            slot.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .expect("the work is taken once")
        };
        let builder = std::thread::Builder::new().name(name.into());
        match euc_platform::spawn_guarded(builder, move || take(&theirs)()) {
            Ok(thread) => Self {
                thread: Some(thread),
                done: None,
            },
            Err(_) => Self {
                thread: None,
                done: Some(take(&slot)()),
            },
        }
    }

    /// What it gave, once it has. `Err` when it panicked.
    fn poll(&mut self) -> Result<Option<T>, String> {
        match self.thread.take_if(|thread| thread.is_finished()) {
            Some(thread) => match thread.join() {
                Ok(done) => Ok(Some(done)),
                Err(_) => Err("starting the graphics driver panicked".into()),
            },
            None => Ok(self.done.take()),
        }
    }
}

impl<T> Drop for Work<T> {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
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
#[derive(Default)]
struct LoadingBar {
    bar: Option<euc_package::prewarm::WarmupBar>,
    /// It could not be drawn, which was said once.
    failed: bool,
}

#[cfg(feature = "world")]
impl LoadingBar {
    /// Draws the bar at `fraction` on the swapchain.
    fn show(&mut self, program: &str, on: &mut OnDevice, fraction: f32) {
        use euc_package::prewarm::WarmupBar;
        if self.failed {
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
