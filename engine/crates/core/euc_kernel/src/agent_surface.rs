//! `kernel_*`: the runtime kernel of each headless session (KERN-09), behind the `tools` feature
//! (MCP-15). A host that runs sessions hands the surface its [`SessionAccess`].
//!
//! Every session owns a headless kernel [`App`] beside its world, as a [`SessionKernel`] part: its
//! tick clock, frame loop, plugins and latency markers, and the job pool the world's systems run
//! on. Agents read them and pause, step and retime the session through these tools. A session
//! starts paused at tick 0 (EMCP-D6), so `kernel_resume` only matters to `kernel_step_frames`: a
//! paused session's frames run no ticks, and `kernel_step_ticks` and `session_step` advance it
//! whether paused or not. `kernel.top_jobs` and `kernel.invariants` are not built: the pool keeps
//! no per-job timings.

use std::sync::Arc;

use euc_agent_surface::session::{session_arg, SessionAccess, SessionMut, MAX_STEP};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

use crate::{App, AppDesc, AppMode, JobMode, JobSystem, KernelError, LatencyPoint, Stopwatch};

/// The kernel's longest time scale. Above it a frame's ticks hit the catch-up limit.
const MAX_TIME_SCALE: f64 = 8.0;

/// A session's kernel, which its host keeps as a session part.
pub struct SessionKernel {
    pub app: App,
    /// The pool the world's systems run on: deterministic, so a session's state never depends
    /// on threads.
    pub jobs: Arc<JobSystem>,
}

impl SessionKernel {
    /// A headless app at `tick_rate` Hz with a deterministic, single-threaded pool.
    pub fn headless(tick_rate: u32) -> Result<Self, KernelError> {
        Self::headless_with_workers(tick_rate, 0)
    }

    /// A headless app whose world's pool has a fixed number of deterministic workers
    /// (`mcp.deterministic_workers` for a process session); 0 runs jobs on the calling thread.
    /// The deterministic mode orders job results the same way at any worker count.
    pub fn headless_with_workers(tick_rate: u32, workers: usize) -> Result<Self, KernelError> {
        Self::from_desc(
            AppDesc {
                tick_rate,
                ..AppDesc::default()
            },
            workers,
        )
    }

    /// A session's kernel from its resolved settings (KERN-23): the host passes
    /// [`AppDesc::from_settings`] of the game's values with the session's layered last. The app
    /// takes its tick rate, catch-up, frame step and nudge limits from `desc`. The world's pool
    /// has `workers` workers and is always deterministic, since a session's state must not
    /// depend on threads: `kernel.shuffle_seed` above 0 (`JobMode::Shuffle`) shuffles its jobs,
    /// and any other mode, `kernel.deterministic` on or off, runs them in spawn order.
    pub fn from_desc(desc: AppDesc, workers: usize) -> Result<Self, KernelError> {
        let mode = match desc.job_mode {
            JobMode::Shuffle { seed } => JobMode::Shuffle { seed },
            JobMode::Normal | JobMode::Deterministic { .. } => JobMode::Deterministic {
                single_thread: workers == 0,
            },
        };
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            workers: Some(0),
            // The app's own pool runs nothing of the world's; it stays on the calling thread.
            job_mode: JobMode::Deterministic {
                single_thread: true,
            },
            ..desc
        })?;
        // Latency markers are wall time for people to read; nothing in the world sees them.
        let watch = Stopwatch::start();
        app.set_latency_clock(move || watch.elapsed().as_nanos() as u64);
        Ok(Self {
            app,
            jobs: Arc::new(JobSystem::with_mode(workers, mode)),
        })
    }
}

/// What an agent set on a session's kernel: the surface's own part of each session.
struct KernelControl {
    paused: bool,
    time_scale: f64,
}

impl Default for KernelControl {
    fn default() -> Self {
        Self {
            paused: true,
            time_scale: 1.0,
        }
    }
}

/// Reads and drives each session's runtime kernel.
pub struct KernelSurface {
    sessions: Arc<dyn SessionAccess>,
}

impl KernelSurface {
    pub fn new(sessions: Arc<dyn SessionAccess>) -> Self {
        Self { sessions }
    }
}

fn kernel(session: &mut dyn SessionMut) -> Result<&mut SessionKernel, ToolError> {
    session.require_mut::<SessionKernel>("the kernel", "The host gives every session a kernel.")
}

fn session_only() -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg() },
        "required": ["session"],
        "additionalProperties": false
    })
}

fn session_and(key: &str, schema: Value) -> Value {
    json!({
        "type": "object",
        "properties": { "session": session_arg(), key: schema },
        "required": ["session", key],
        "additionalProperties": false
    })
}

impl AgentSurface for KernelSurface {
    fn namespace(&self) -> &'static str {
        "kernel"
    }

    fn summary(&self) -> &'static str {
        "Each headless session's runtime kernel: tick rate, frames, job pool, plugins and latency markers, and pausing, stepping and retiming it."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let count = json!({ "type": "integer", "minimum": 1, "maximum": MAX_STEP });
        vec![
            ToolDesc::new(
                "kernel_status",
                "Kernel status",
                "The session kernel's mode, worker count, tick rate, tick, frame, frames in flight, whether it is paused, whether its jobs are deterministic, the seed that shuffles them (0 for none), and its time scale.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"deterministic": {"type": "boolean"}, "dropped_ticks": {"type": "integer"}, "frame": {"type": "integer"}, "frames_in_flight": {"type": "integer"}, "mode": {"type": "string"}, "paused": {"type": "boolean"}, "session": {"type": "string"}, "shuffle_seed": {"type": "integer"}, "tick": {"type": "integer"}, "tick_rate": {"type": "integer"}, "time_scale": {"type": "number"}, "workers": {"type": "integer"}}, "required": ["deterministic", "dropped_ticks", "frame", "frames_in_flight", "mode", "paused", "session", "shuffle_seed", "tick", "tick_rate", "time_scale", "workers"]}))
            .example("The session's clock", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_job_stats",
                "Job pool stats",
                "Jobs the session's pool has taken, finished and seen panic, and its workers. Per-priority wait times are not recorded yet.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"completed": {"type": "integer"}, "panicked": {"type": "integer"}, "session": {"type": "string"}, "submitted": {"type": "integer"}, "workers": {"type": "integer"}}, "required": ["completed", "panicked", "session", "submitted", "workers"]}))
            .example("Job system counters", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_latency",
                "Latency markers",
                "The last finished frame's latency markers, in nanoseconds of wall time, and each span between them in microseconds. A headless session marks only its sim start and end.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"frame": {"type": "integer"}, "points_ns": {"type": "object"}, "session": {"type": "string"}, "spans_us": {"type": "object"}}, "required": ["frame", "points_ns", "session", "spans_us"]}))
            .example("Input to display latency", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_plugins",
                "Kernel plugins",
                "The engine plugins the session's app runs, in the order they were added.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"plugins": {"type": "array"}, "session": {"type": "string"}}, "required": ["plugins", "session"]}))
            .example("Loaded plugins", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_pause",
                "Pause the tick loop",
                "Pauses the session's tick loop: kernel_step_frames still runs frames, but they run no ticks. Sessions open paused.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"paused": {"type": "boolean"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["paused", "session", "tick"]}))
            .example("Pause the session", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_resume",
                "Resume the tick loop",
                "Resumes the tick loop, so each frame from kernel_step_frames runs the ticks its time covers.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"paused": {"type": "boolean"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["paused", "session", "tick"]}))
            .example("Resume the session", serde_json::json!({"session": "s1"}))
            .input(session_only()),
            ToolDesc::new(
                "kernel_step_ticks",
                "Step ticks",
                "Advances the session by a number of fixed ticks, paused or not. Returns the tick and a state hash.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"hash": {"type": "string"}, "session": {"type": "string"}, "tick": {"type": "integer"}}, "required": ["hash", "session", "tick"]}))
            .example("Ten ticks", serde_json::json!({"session": "s1", "count": 10}))
            .input(session_and("count", count.clone())),
            ToolDesc::new(
                "kernel_step_frames",
                "Step frames",
                "Runs a number of frames of frame_dt seconds (default 1/60) through every phase. A running session ticks as often as the time, times the time scale, covers, up to the catch-up limit; a paused one does not tick.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"frame": {"type": "integer"}, "hash": {"type": "string"}, "session": {"type": "string"}, "tick": {"type": "integer"}, "ticks_run": {"type": "integer"}}, "required": ["frame", "hash", "session", "tick", "ticks_run"]}))
            .example("One second of frames", serde_json::json!({"session": "s1", "count": 60}))
            .input(json!({
                "type": "object",
                "properties": {
                    "session": session_arg(),
                    "count": count,
                    "frame_dt": { "type": "number", "exclusiveMinimum": 0, "maximum": 1, "default": 1.0 / 60.0 }
                },
                "required": ["session", "count"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "kernel_set_tick_rate",
                "Set the tick rate",
                "Changes the session's fixed tick rate, 10 to 240 Hz. Systems read it as the TickRate resource, so each tick covers 1/hz seconds.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "session": {"type": "string"}, "tick_rate": {"type": "integer"}}, "required": ["ok", "session", "tick_rate"]}))
            .example("Tick at 30 Hz", serde_json::json!({"session": "s1", "hz": 30}))
            .input(session_and(
                "hz",
                json!({ "type": "integer", "minimum": 10, "maximum": 240 }),
            )),
            ToolDesc::new(
                "kernel_set_time_scale",
                "Set the time scale",
                "Scales the game time each frame from kernel_step_frames covers: 0.5 is half speed, 2 double. Ticks keep their length.",
                Permission::SessionManage,
            )
            .output(serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}, "session": {"type": "string"}, "time_scale": {"type": "number"}}, "required": ["ok", "session", "time_scale"]}))
            .example("Half speed", serde_json::json!({"session": "s1", "scale": 0.5}))
            .input(session_and(
                "scale",
                json!({ "type": "number", "minimum": 0, "maximum": MAX_TIME_SCALE }),
            )),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let id = args.required_str("session")?;
        let value = self.sessions.with_session(id, |session| {
            let control = session.get_or_insert_with(KernelControl::default);
            let (paused, time_scale) = (control.paused, control.time_scale);
            let tick = session.tick();
            Ok(match tool {
                "kernel_status" => {
                    let kernel = kernel(session)?;
                    json!({
                        "session": id,
                        "mode": "headless",
                        "workers": kernel.jobs.worker_count(),
                        "tick_rate": kernel.app.clock().tick_rate(),
                        "tick": tick,
                        "frame": kernel.app.frame_loop().frame(),
                        "frames_in_flight": 1,
                        "paused": paused,
                        "deterministic": true,
                        "shuffle_seed": match kernel.jobs.mode() {
                            JobMode::Shuffle { seed } => seed,
                            _ => 0,
                        },
                        "time_scale": time_scale,
                        "dropped_ticks": kernel.app.clock().dropped_ticks()
                    })
                }
                "kernel_job_stats" => {
                    let kernel = kernel(session)?;
                    let stats = kernel.jobs.stats();
                    json!({
                        "session": id,
                        "workers": kernel.jobs.worker_count(),
                        "submitted": stats.submitted,
                        "completed": stats.completed,
                        "panicked": stats.panicked
                    })
                }
                "kernel_latency" => {
                    let markers = kernel(session)?.app.frame_loop().last_markers();
                    let points: serde_json::Map<String, Value> = LatencyPoint::ALL
                        .iter()
                        .filter_map(|point| {
                            let ns = markers.get(*point)?;
                            Some((format!("{point:?}"), json!(ns)))
                        })
                        .collect();
                    let spans: serde_json::Map<String, Value> = markers
                        .metrics()
                        .into_iter()
                        .filter_map(|(name, us)| Some((name.to_string(), json!(us?))))
                        .collect();
                    json!({ "session": id, "frame": markers.frame, "points_ns": points, "spans_us": spans })
                }
                "kernel_plugins" => {
                    json!({ "session": id, "plugins": kernel(session)?.app.plugins() })
                }
                "kernel_pause" | "kernel_resume" => {
                    let paused = tool == "kernel_pause";
                    session.get_or_insert_with(KernelControl::default).paused = paused;
                    json!({ "session": id, "tick": tick, "paused": paused })
                }
                "kernel_step_ticks" => {
                    let count = args.required_u64("count")?;
                    session.step_ticks(count);
                    json!({ "session": id, "tick": session.tick(), "hash": session.state_hash()? })
                }
                "kernel_step_frames" => {
                    let count = args.required_u64("count")?;
                    let frame_dt = args.f64("frame_dt").unwrap_or(1.0 / 60.0);
                    let dt = if paused { 0.0 } else { frame_dt * time_scale };
                    let mut ticked = 0;
                    for _ in 0..count {
                        ticked += session.step_frame(dt);
                    }
                    json!({
                        "session": id,
                        "frame": kernel(session)?.app.frame_loop().frame(),
                        "tick": session.tick(),
                        "ticks_run": ticked,
                        "hash": session.state_hash()?
                    })
                }
                "kernel_set_tick_rate" => {
                    let hz = args.required_u64("hz")?;
                    let hz = u32::try_from(hz).map_err(|_| ToolError::invalid("/hz", "too large"))?;
                    session.set_tick_rate(hz)?;
                    json!({ "session": id, "ok": true, "tick_rate": hz })
                }
                "kernel_set_time_scale" => {
                    let scale = args
                        .f64("scale")
                        .filter(|scale| (0.0..=MAX_TIME_SCALE).contains(scale))
                        .ok_or_else(|| {
                            ToolError::invalid("/scale", format!("expected 0 to {MAX_TIME_SCALE}"))
                        })?;
                    session.get_or_insert_with(KernelControl::default).time_scale = scale;
                    json!({ "session": id, "ok": true, "time_scale": scale })
                }
                _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
            })
        })?;
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::any::{Any, TypeId};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use euc_agent_surface::{Grants, Registry};

    /// A session with a kernel and no world: a tick is the kernel's alone.
    struct Fake {
        tick: u64,
        parts: BTreeMap<TypeId, Box<dyn Any + Send>>,
    }

    impl Fake {
        fn kernel(&mut self) -> &mut SessionKernel {
            self.parts
                .get_mut(&TypeId::of::<SessionKernel>())
                .and_then(|part| part.downcast_mut())
                .unwrap()
        }
    }

    impl SessionMut for Fake {
        fn id(&self) -> &str {
            "s1"
        }
        fn tick(&self) -> u64 {
            self.tick
        }
        fn tick_rate(&self) -> u32 {
            60
        }
        fn step_ticks(&mut self, ticks: u64) {
            self.kernel()
                .app
                .step_ticks(u32::try_from(ticks).expect("a test steps few ticks"));
            self.tick += ticks;
        }
        fn step_frame(&mut self, frame_dt: f64) -> u64 {
            let app = &mut self.kernel().app;
            let before = app.clock().tick().0;
            app.step_frames(1, frame_dt);
            let ticks = app.clock().tick().0 - before;
            self.tick += ticks;
            ticks
        }
        fn set_tick_rate(&mut self, hz: u32) -> Result<(), ToolError> {
            self.kernel()
                .app
                .clock_mut()
                .set_tick_rate(hz)
                .map_err(|err| ToolError::invalid("/hz", err.to_string()))
        }
        fn state_hash(&self) -> Result<String, ToolError> {
            Ok(format!("{:016x}", self.tick))
        }
        fn part(&self, ty: TypeId) -> Option<&dyn Any> {
            self.parts.get(&ty).map(|part| &**part as &dyn Any)
        }
        fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
            self.parts
                .get_mut(&ty)
                .map(|part| &mut **part as &mut dyn Any)
        }
        fn insert_part(&mut self, part: Box<dyn Any + Send>) {
            self.parts.insert((*part).type_id(), part);
        }
    }

    struct Host(Mutex<Fake>);

    impl SessionAccess for Host {
        fn ids(&self) -> Vec<String> {
            vec!["s1".to_string()]
        }
        fn with_session_dyn(
            &self,
            id: &str,
            f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
        ) -> Result<(), ToolError> {
            if id != "s1" {
                return Err(ToolError::not_found(
                    format!("session `{id}`"),
                    "Open sessions: s1.",
                ));
            }
            f(&mut *self.0.lock().unwrap())
        }
    }

    fn registry() -> Registry {
        let mut parts: BTreeMap<TypeId, Box<dyn Any + Send>> = BTreeMap::new();
        parts.insert(
            TypeId::of::<SessionKernel>(),
            Box::new(SessionKernel::headless(60).unwrap()),
        );
        let host = Arc::new(Host(Mutex::new(Fake { tick: 0, parts })));
        let mut registry = Registry::new(Grants::all());
        registry.register(KernelSurface::new(host)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn a_session_starts_paused_and_frames_tick_once_resumed() {
        let mut registry = registry();
        let status = call(&mut registry, "kernel_status", json!({ "session": "s1" })).unwrap();
        assert_eq!(status["paused"], true);
        assert_eq!(status["tick_rate"], 60);
        let paused = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 5 }),
        )
        .unwrap();
        assert_eq!(paused["ticks_run"], 0);
        call(&mut registry, "kernel_resume", json!({ "session": "s1" })).unwrap();
        let resumed = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 10 }),
        )
        .unwrap();
        assert_eq!(resumed["ticks_run"], 10, "one 60 Hz tick a 1/60 s frame");
        call(
            &mut registry,
            "kernel_set_time_scale",
            json!({ "session": "s1", "scale": 2.0 }),
        )
        .unwrap();
        let doubled = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 10 }),
        )
        .unwrap();
        assert_eq!(doubled["ticks_run"], 20);
        assert_eq!(doubled["frame"], 25);
        let stepped = call(
            &mut registry,
            "kernel_step_ticks",
            json!({ "session": "s1", "count": 3 }),
        )
        .unwrap();
        assert_eq!(stepped["tick"], 33);
    }

    #[test]
    fn bad_rates_scales_and_sessions_are_refused() {
        let mut registry = registry();
        let rate = call(
            &mut registry,
            "kernel_set_tick_rate",
            json!({ "session": "s1", "hz": 0 }),
        );
        assert!(rate.is_err());
        let scale = call(
            &mut registry,
            "kernel_set_time_scale",
            json!({ "session": "s1", "scale": 9.0 }),
        );
        assert!(scale.is_err());
        let err = call(&mut registry, "kernel_status", json!({ "session": "s9" })).unwrap_err();
        assert!(err.to_string().contains("s9"), "{err}");
    }
}
