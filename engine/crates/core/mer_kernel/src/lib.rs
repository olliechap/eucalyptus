//! Milestone 1 slice of `mer_kernel`: a small job pool, a fixed tick clock, plugins, and frame stepping.
//!
//! Diagnostics hooks are a trait defined here. `mer_diagnostics` implements the dependency the
//! other way, so this crate does not depend on it.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use mer_memory::MemTag;
use thiserror::Error;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum TaskPriority {
    Critical = 0,
    High = 1,
    Normal = 2,
    Background = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct JobDesc {
    pub name: &'static str,
    pub priority: TaskPriority,
    pub tag: MemTag,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobStats {
    pub submitted: u64,
    pub completed: u64,
}

#[derive(Clone, Debug)]
pub struct JobHandle {
    done: Arc<AtomicBool>,
}

impl JobHandle {
    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    pub fn wait(&self) {
        while !self.is_done() {
            std::thread::yield_now();
        }
    }
}

enum Message {
    Job {
        job: Box<dyn FnOnce() + Send>,
        done: Arc<AtomicBool>,
    },
    Shutdown,
}

struct JobQueue {
    jobs: Mutex<VecDeque<Message>>,
    cv: Condvar,
}

impl JobQueue {
    fn push(&self, message: Message) {
        self.jobs.lock().expect("job queue").push_back(message);
        self.cv.notify_one();
    }

    fn pop(&self) -> Message {
        let mut jobs = self.jobs.lock().expect("job queue");
        loop {
            if let Some(message) = jobs.pop_front() {
                return message;
            }
            jobs = self.cv.wait(jobs).expect("job queue");
        }
    }
}

pub struct JobSystem {
    queue: Option<Arc<JobQueue>>,
    workers: Vec<JoinHandle<()>>,
    submitted: AtomicU64,
    completed: Arc<AtomicU64>,
}

impl JobSystem {
    pub fn new(workers: usize) -> Self {
        if workers == 0 {
            return Self {
                queue: None,
                workers: Vec::new(),
                submitted: AtomicU64::new(0),
                completed: Arc::new(AtomicU64::new(0)),
            };
        }
        let queue = Arc::new(JobQueue {
            jobs: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
        });
        let completed = Arc::new(AtomicU64::new(0));
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let queue = Arc::clone(&queue);
            let completed = Arc::clone(&completed);
            handles.push(std::thread::spawn(move || worker_loop(queue, completed)));
        }
        Self {
            queue: Some(queue),
            workers: handles,
            submitted: AtomicU64::new(0),
            completed,
        }
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }

    pub fn spawn(&self, desc: JobDesc, job: impl FnOnce() + Send + 'static) -> JobHandle {
        let _ = desc;
        self.submitted.fetch_add(1, Ordering::Relaxed);
        let done = Arc::new(AtomicBool::new(false));
        if self.queue.is_none() {
            job();
            done.store(true, Ordering::Release);
            self.completed.fetch_add(1, Ordering::Relaxed);
            return JobHandle { done };
        }
        self.queue.as_ref().expect("pool").push(Message::Job {
            job: Box::new(job),
            done: Arc::clone(&done),
        });
        JobHandle { done }
    }

    pub fn stats(&self) -> JobStats {
        JobStats {
            submitted: self.submitted.load(Ordering::Relaxed),
            completed: self.completed.load(Ordering::Relaxed),
        }
    }

    /// Run `f` over owned chunks. `deterministic` keeps chunk order on the caller.
    /// Otherwise each chunk is a job and the results are concatenated in chunk order.
    pub fn for_each_chunk<T, R, F>(
        &self,
        mut items: Vec<T>,
        chunk: usize,
        deterministic: bool,
        f: F,
    ) -> Vec<R>
    where
        T: Send + 'static,
        R: Send + 'static,
        F: Fn(Vec<T>) -> Vec<R> + Send + Sync + 'static,
    {
        let chunk = chunk.max(1);
        let mut parts = Vec::new();
        while !items.is_empty() {
            let take = chunk.min(items.len());
            parts.push(items.drain(..take).collect::<Vec<_>>());
        }
        let f = Arc::new(f);
        if deterministic || self.workers.is_empty() {
            return parts.into_iter().flat_map(|part| f(part)).collect();
        }
        let mut slots_vec = Vec::with_capacity(parts.len());
        slots_vec.resize_with(parts.len(), || None);
        let slots = Arc::new(Mutex::new(slots_vec));
        let mut handles = Vec::new();
        for (index, part) in parts.into_iter().enumerate() {
            let f = Arc::clone(&f);
            let slots = Arc::clone(&slots);
            handles.push(self.spawn(
                JobDesc {
                    name: "for_each_chunk",
                    priority: TaskPriority::Normal,
                    tag: MemTag::Kernel,
                },
                move || {
                    let value = f(part);
                    slots.lock().expect("chunk")[index] = Some(value);
                },
            ));
        }
        for handle in handles {
            handle.wait();
        }
        let mut guard = slots.lock().expect("chunk");
        guard.drain(..).flatten().flatten().collect()
    }
}

fn worker_loop(queue: Arc<JobQueue>, completed: Arc<AtomicU64>) {
    loop {
        match queue.pop() {
            Message::Job { job, done } => {
                job();
                done.store(true, Ordering::Release);
                completed.fetch_add(1, Ordering::Relaxed);
            }
            Message::Shutdown => break,
        }
    }
}

impl Drop for JobSystem {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.take() {
            for _ in &self.workers {
                queue.push(Message::Shutdown);
            }
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Tick(pub u64);

#[derive(Clone, Debug)]
pub struct TickClock {
    rate: u32,
    tick: u64,
    accumulator: f64,
    alpha: f32,
    time_scale: f64,
}

impl TickClock {
    pub fn new(hz: u32) -> Result<Self, KernelError> {
        if !(10..=240).contains(&hz) {
            return Err(KernelError::BadTickRate(hz));
        }
        Ok(Self {
            rate: hz,
            tick: 0,
            accumulator: 0.0,
            alpha: 0.0,
            time_scale: 1.0,
        })
    }

    pub fn tick(&self) -> Tick {
        Tick(self.tick)
    }

    pub fn tick_rate(&self) -> u32 {
        self.rate
    }

    pub fn tick_dt(&self) -> f64 {
        self.time_scale / f64::from(self.rate)
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn time_scale(&self) -> f64 {
        self.time_scale
    }

    pub fn set_tick_rate(&mut self, hz: u32) -> Result<(), KernelError> {
        if !(10..=240).contains(&hz) {
            return Err(KernelError::BadTickRate(hz));
        }
        self.rate = hz;
        Ok(())
    }

    /// Advance simulation time. Returns how many fixed ticks elapsed, capped at 8 per call.
    pub fn advance(&mut self, frame_dt: f64) -> u32 {
        self.accumulator += frame_dt.max(0.0) * self.time_scale;
        let step = 1.0 / f64::from(self.rate);
        let mut produced = 0;
        while self.accumulator >= step && produced < 8 {
            self.accumulator -= step;
            self.tick += 1;
            produced += 1;
        }
        self.alpha = (self.accumulator / step) as f32;
        produced
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PacedFrame {
    pub dt: f64,
    pub sleep_secs: f64,
}

/// Variable render pacing. The caller supplies time so tests do not sleep.
pub struct FramePacer {
    target_dt: f64,
    last: Option<f64>,
}

impl FramePacer {
    pub fn new(hz: f64) -> Self {
        let hz = if hz < 1.0 { 1.0 } else { hz };
        Self {
            target_dt: 1.0 / hz,
            last: None,
        }
    }

    pub fn target_dt(&self) -> f64 {
        self.target_dt
    }

    pub fn pace(&mut self, now_secs: f64) -> PacedFrame {
        let dt = match self.last {
            Some(last) => (now_secs - last).max(0.0),
            None => self.target_dt,
        };
        self.last = Some(now_secs);
        PacedFrame {
            dt,
            sleep_secs: (self.target_dt - dt).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameTime {
    pub frame: u64,
    pub dt: f64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FramePhase {
    PumpOs,
    InputSample,
    Tick,
    Extract,
    Present,
}

pub struct PhaseContext<'a> {
    pub frame: &'a FrameTime,
    pub clock: &'a TickClock,
    pub ticks_this_frame: u32,
}

pub struct FrameLoop {
    callbacks: Vec<(FramePhase, i32, &'static str)>,
    frame: u64,
}

impl FrameLoop {
    pub fn new() -> Self {
        Self {
            callbacks: Vec::new(),
            frame: 0,
        }
    }

    pub fn add_phase_callback(&mut self, phase: FramePhase, order: i32, name: &'static str) {
        self.callbacks.push((phase, order, name));
        self.callbacks
            .sort_by_key(|item| (phase_ord(item.0), item.1));
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn callback_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.callbacks.iter().map(|item| item.2)
    }
}

impl Default for FrameLoop {
    fn default() -> Self {
        Self::new()
    }
}

fn phase_ord(phase: FramePhase) -> u8 {
    match phase {
        FramePhase::PumpOs => 0,
        FramePhase::InputSample => 1,
        FramePhase::Tick => 2,
        FramePhase::Extract => 3,
        FramePhase::Present => 4,
    }
}

pub trait EnginePlugin: Send + Sync {
    fn name(&self) -> &'static str;
    fn dependencies(&self) -> &'static [&'static str] {
        &[]
    }
    fn build(&self, app: &mut App);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Editor,
    Headless,
}

pub struct AppDesc {
    pub mode: AppMode,
    pub workers: Option<usize>,
    pub tick_rate: u32,
}

impl Default for AppDesc {
    fn default() -> Self {
        Self {
            mode: AppMode::Headless,
            workers: Some(0),
            tick_rate: 120,
        }
    }
}

pub struct App {
    mode: AppMode,
    jobs: JobSystem,
    clock: TickClock,
    frames: FrameLoop,
    plugins: Vec<&'static str>,
    phase_log: Vec<&'static str>,
}

impl App {
    pub fn new(desc: AppDesc) -> Result<Self, KernelError> {
        let workers = desc.workers.unwrap_or(0);
        let _peers = (
            mer_platform::platform_tag(),
            mer_reflect::json_schema("Tick", &[]),
        );
        Ok(Self {
            mode: desc.mode,
            jobs: JobSystem::new(workers),
            clock: TickClock::new(desc.tick_rate)?,
            frames: FrameLoop::new(),
            plugins: Vec::new(),
            phase_log: Vec::new(),
        })
    }

    pub fn add_plugin(&mut self, plugin: &dyn EnginePlugin) -> Result<(), KernelError> {
        for dep in plugin.dependencies() {
            if !self.plugins.contains(dep) {
                return Err(KernelError::MissingPlugin {
                    missing: dep,
                    by: plugin.name(),
                });
            }
        }
        if self.plugins.contains(&plugin.name()) {
            return Err(KernelError::PluginCycle(vec![plugin.name()]));
        }
        plugin.build(self);
        self.plugins.push(plugin.name());
        Ok(())
    }

    pub fn jobs(&self) -> &JobSystem {
        &self.jobs
    }

    pub fn clock(&self) -> &TickClock {
        &self.clock
    }

    pub fn mode(&self) -> AppMode {
        self.mode
    }

    pub fn plugins(&self) -> &[&'static str] {
        &self.plugins
    }

    pub fn frame_loop_mut(&mut self) -> &mut FrameLoop {
        &mut self.frames
    }

    pub fn step_frames(&mut self, n: u32, frame_dt: f64) {
        for _ in 0..n {
            self.frames.frame += 1;
            let ticks = self.clock.advance(frame_dt);
            let frame = FrameTime {
                frame: self.frames.frame,
                dt: frame_dt,
            };
            let names: Vec<&'static str> = self.frames.callback_names().collect();
            self.phase_log.extend(names.iter().copied());
            let _ctx = PhaseContext {
                frame: &frame,
                clock: &self.clock,
                ticks_this_frame: ticks,
            };
            let _ = _ctx;
        }
    }

    pub fn step_ticks(&mut self, n: u32) {
        let step = 1.0 / f64::from(self.clock.tick_rate());
        for _ in 0..n {
            let produced = self.clock.advance(step);
            debug_assert_eq!(produced, 1);
        }
    }

    pub fn phase_log(&self) -> &[&'static str] {
        &self.phase_log
    }
}

#[derive(Debug, Error)]
pub enum KernelError {
    #[error("tick rate {0} Hz unsupported (allowed 10..=240)")]
    BadTickRate(u32),
    #[error("plugin dependency cycle: {0:?}")]
    PluginCycle(Vec<&'static str>),
    #[error("missing plugin dependency {missing} required by {by}")]
    MissingPlugin {
        missing: &'static str,
        by: &'static str,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn jobs_run_on_a_pool() {
        let jobs = JobSystem::new(2);
        let counter = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let counter = Arc::clone(&counter);
            handles.push(jobs.spawn(
                JobDesc {
                    name: "mer.kernel.test",
                    priority: TaskPriority::Normal,
                    tag: MemTag::Kernel,
                },
                move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                },
            ));
        }
        for handle in &handles {
            handle.wait();
        }
        assert_eq!(counter.load(Ordering::SeqCst), 8);
        assert_eq!(jobs.stats().completed, 8);
    }

    #[test]
    fn tick_clock_is_fixed_at_120_hz() {
        let mut clock = TickClock::new(120).unwrap();
        assert_eq!(clock.advance(1.0 / 240.0), 0);
        assert!((0.0..1.0).contains(&clock.alpha()));
        assert_eq!(clock.advance(1.0 / 240.0), 1);
        assert_eq!(clock.tick(), Tick(1));
        assert_eq!(clock.advance(1.0 / 60.0), 2);
        assert_eq!(clock.tick(), Tick(3));
        assert!(TickClock::new(1).is_err());
    }

    struct NamedPlugin(&'static str, &'static [&'static str]);
    impl EnginePlugin for NamedPlugin {
        fn name(&self) -> &'static str {
            self.0
        }
        fn dependencies(&self) -> &'static [&'static str] {
            self.1
        }
        fn build(&self, app: &mut App) {
            app.frame_loop_mut()
                .add_phase_callback(FramePhase::Tick, 0, self.0);
        }
    }

    #[test]
    fn plugins_respect_dependencies_and_frames_step() {
        let mut app = App::new(AppDesc::default()).unwrap();
        assert!(app.add_plugin(&NamedPlugin("render", &["kernel"])).is_err());
        app.add_plugin(&NamedPlugin("kernel", &[])).unwrap();
        app.add_plugin(&NamedPlugin("render", &["kernel"])).unwrap();
        app.step_frames(1, 1.0 / 120.0);
        assert_eq!(app.clock().tick(), Tick(1));
        assert_eq!(app.phase_log(), &["kernel", "render"]);
        app.step_ticks(3);
        assert_eq!(app.clock().tick(), Tick(4));
    }

    #[test]
    fn frame_pacer_reports_dt_and_slack() {
        let mut pacer = FramePacer::new(120.0);
        let first = pacer.pace(1.0);
        assert!((first.dt - (1.0 / 120.0)).abs() < 1e-9);
        assert_eq!(first.sleep_secs, 0.0);
        let early = pacer.pace(1.0 + (1.0 / 240.0));
        assert!(early.sleep_secs > 0.0);
        let late = pacer.pace(1.0 + (1.0 / 240.0) + (1.0 / 60.0));
        assert_eq!(late.sleep_secs, 0.0);
        assert!(late.dt > pacer.target_dt());
    }

    #[test]
    fn chunked_jobs_keep_order() {
        let jobs = JobSystem::new(2);
        let inline = jobs.for_each_chunk(vec![1, 2, 3, 4], 2, true, |chunk| {
            chunk.into_iter().map(|n| n + 1).collect()
        });
        let parallel = jobs.for_each_chunk(vec![1, 2, 3, 4], 2, false, |chunk| {
            chunk.into_iter().map(|n| n + 1).collect()
        });
        assert_eq!(inline, vec![2, 3, 4, 5]);
        assert_eq!(parallel, inline);
    }
}
