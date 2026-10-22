//! `kernel_*`: the runtime kernel of each headless session (KERN-09).
//!
//! Every session owns a headless kernel [`App`] beside its world: its tick clock, frame loop,
//! plugins and latency markers, and the job pool the world's systems run on. Agents read them
//! and pause, step and retime the session through these tools. A session starts paused at tick 0
//! (EMCP-D6), so `kernel_resume` only matters to `kernel_step_frames`: a paused session's frames
//! run no ticks, and `kernel_step_ticks` and `session_step` advance it whether paused or not.
//! `kernel.top_jobs` and `kernel.invariants` are not built: the pool keeps no per-job timings.

use std::sync::Arc;

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_kernel::{App, AppDesc, AppMode, JobMode, JobSystem, LatencyPoint, Stopwatch};
use serde_json::{json, Value};

use crate::sessions::{lock, session_arg, state_hash, SharedSessions, TickRate, MAX_STEP};

/// The kernel's longest time scale. Above it a frame's ticks hit the catch-up limit.
const MAX_TIME_SCALE: f64 = 8.0;

/// A session's kernel: its app, and what the agent set on it.
pub(crate) struct SessionKernel {
    pub(crate) app: App,
    /// The pool the world's systems run on: deterministic and on the calling thread, so a
    /// session's state never depends on threads.
    pub(crate) jobs: Arc<JobSystem>,
    paused: bool,
    time_scale: f64,
}

impl SessionKernel {
    pub(crate) fn new(tick_rate: u32) -> Result<Self, ToolError> {
        let mode = JobMode::Deterministic {
            single_thread: true,
        };
        let mut app = App::new(AppDesc {
            mode: AppMode::Headless,
            workers: Some(0),
            tick_rate,
            job_mode: mode,
            ..AppDesc::default()
        })
        .map_err(|err| ToolError::failed(err.to_string()))?;
        // Latency markers are wall time for people to read; nothing in the world sees them.
        let watch = Stopwatch::start();
        app.set_latency_clock(move || watch.elapsed().as_nanos() as u64);
        Ok(Self {
            app,
            jobs: Arc::new(JobSystem::with_mode(0, mode)),
            paused: true,
            time_scale: 1.0,
        })
    }
}

/// Reads and drives each session's runtime kernel.
pub struct KernelSurface(pub SharedSessions);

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
                "The session kernel's mode, worker count, tick rate, tick, frame, frames in flight, whether it is paused, whether its jobs are deterministic, and its time scale.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_job_stats",
                "Job pool stats",
                "Jobs the session's pool has taken, finished and seen panic, and its workers. Per-priority wait times are not recorded yet.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_latency",
                "Latency markers",
                "The last finished frame's latency markers, in nanoseconds of wall time, and each span between them in microseconds. A headless session marks only its sim start and end.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_plugins",
                "Kernel plugins",
                "The engine plugins the session's app runs, in the order they were added.",
                Permission::WorldRead,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_pause",
                "Pause the tick loop",
                "Pauses the session's tick loop: kernel_step_frames still runs frames, but they run no ticks. Sessions open paused.",
                Permission::SessionManage,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_resume",
                "Resume the tick loop",
                "Resumes the tick loop, so each frame from kernel_step_frames runs the ticks its time covers.",
                Permission::SessionManage,
            )
            .input(session_only()),
            ToolDesc::new(
                "kernel_step_ticks",
                "Step ticks",
                "Advances the session by a number of fixed ticks, paused or not. Returns the tick and a state hash.",
                Permission::SessionManage,
            )
            .input(session_and("count", count.clone())),
            ToolDesc::new(
                "kernel_step_frames",
                "Step frames",
                "Runs a number of frames of frame_dt seconds (default 1/60) through every phase. A running session ticks as often as the time, times the time scale, covers, up to the catch-up limit; a paused one does not tick.",
                Permission::SessionManage,
            )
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
        let mut sessions = lock(&self.0);
        let id = args.required_str("session")?;
        let session = sessions.session(id)?;
        let kernel = &mut session.kernel;
        let value = match tool {
            "kernel_status" => json!({
                "session": id,
                "mode": "headless",
                "workers": kernel.jobs.worker_count(),
                "tick_rate": kernel.app.clock().tick_rate(),
                "tick": session.tick,
                "frame": kernel.app.frame_loop().frame(),
                "frames_in_flight": 1,
                "paused": kernel.paused,
                "deterministic": true,
                "time_scale": kernel.time_scale,
                "dropped_ticks": kernel.app.clock().dropped_ticks()
            }),
            "kernel_job_stats" => {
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
                let markers = kernel.app.frame_loop().last_markers();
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
            "kernel_plugins" => json!({ "session": id, "plugins": kernel.app.plugins() }),
            "kernel_pause" | "kernel_resume" => {
                kernel.paused = tool == "kernel_pause";
                json!({ "session": id, "tick": session.tick, "paused": kernel.paused })
            }
            "kernel_step_ticks" => {
                let count = args.required_u64("count")?;
                session.step_ticks(count);
                json!({ "session": id, "tick": session.tick, "hash": state_hash(&session.world)? })
            }
            "kernel_step_frames" => {
                let count = args.required_u64("count")?;
                let frame_dt = args.f64("frame_dt").unwrap_or(1.0 / 60.0);
                let mut ticked = 0;
                for _ in 0..count {
                    let kernel = &mut session.kernel;
                    let dt = if kernel.paused {
                        0.0
                    } else {
                        frame_dt * kernel.time_scale
                    };
                    let before = kernel.app.clock().tick().0;
                    kernel.app.step_frames(1, dt);
                    let ticks = kernel.app.clock().tick().0 - before;
                    for _ in 0..ticks {
                        session.world.run_schedule();
                    }
                    ticked += ticks;
                }
                session.tick += ticked;
                json!({
                    "session": id,
                    "frame": session.kernel.app.frame_loop().frame(),
                    "tick": session.tick,
                    "ticks_run": ticked,
                    "hash": state_hash(&session.world)?
                })
            }
            "kernel_set_tick_rate" => {
                let hz = args.required_u64("hz")?;
                let hz = u32::try_from(hz).map_err(|_| ToolError::invalid("/hz", "too large"))?;
                kernel
                    .app
                    .clock_mut()
                    .set_tick_rate(hz)
                    .map_err(|err| ToolError::invalid("/hz", err.to_string()))?;
                session.world.insert_resource(TickRate(hz));
                json!({ "session": id, "ok": true, "tick_rate": hz })
            }
            "kernel_set_time_scale" => {
                let scale = args
                    .f64("scale")
                    .filter(|scale| (0.0..=MAX_TIME_SCALE).contains(scale))
                    .ok_or_else(|| {
                        ToolError::invalid("/scale", format!("expected 0 to {MAX_TIME_SCALE}"))
                    })?;
                kernel.time_scale = scale;
                json!({ "session": id, "ok": true, "time_scale": scale })
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::{SessionSurface, Sessions};
    use crate::{EcsSurface, TICK_HZ};
    use euc_agent_surface::{Grants, Registry};

    fn registry(grants: Grants) -> Registry {
        let sessions = Sessions::sandbox();
        let mut registry = Registry::new(grants);
        registry.register(SessionSurface(sessions.clone())).unwrap();
        registry.register(EcsSurface(sessions.clone())).unwrap();
        registry.register(KernelSurface(sessions)).unwrap();
        registry
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    /// An open session with one entity moving at 6 m/s along x.
    fn moving() -> Registry {
        let mut registry = registry(Grants::all());
        call(&mut registry, "session_open", json!({})).unwrap();
        call(
            &mut registry,
            "ecs_spawn",
            json!({ "session": "s1", "components": { "Transform": {}, "Velocity": { "linear": [6.0, 0.0, 0.0] } } }),
        )
        .unwrap();
        registry
    }

    fn x(registry: &mut Registry) -> f64 {
        let found = call(
            registry,
            "ecs_query",
            json!({ "session": "s1", "with": ["Transform"] }),
        )
        .unwrap();
        found["entities"][0]["components"]["Transform"]["translation"][0]
            .as_f64()
            .unwrap()
    }

    #[test]
    fn status_reports_a_paused_deterministic_headless_kernel() {
        let mut registry = moving();
        let status = call(&mut registry, "kernel_status", json!({ "session": "s1" })).unwrap();
        assert_eq!(status["mode"], "headless");
        assert_eq!(status["tick_rate"], TICK_HZ);
        assert_eq!(status["tick"], 0);
        assert_eq!(status["frame"], 0);
        assert_eq!(status["paused"], true);
        assert_eq!(status["deterministic"], true);
        assert_eq!(status["time_scale"], 1.0);
        let plugins = call(&mut registry, "kernel_plugins", json!({ "session": "s1" })).unwrap();
        assert_eq!(plugins["plugins"], json!([]));
        let jobs = call(
            &mut registry,
            "kernel_job_stats",
            json!({ "session": "s1" }),
        )
        .unwrap();
        assert_eq!(jobs["panicked"], 0);
        assert_eq!(jobs["submitted"], jobs["completed"]);
    }

    #[test]
    fn step_ticks_matches_session_step() {
        let mut stepped = moving();
        let by_kernel = call(
            &mut stepped,
            "kernel_step_ticks",
            json!({ "session": "s1", "count": 30 }),
        )
        .unwrap();
        let mut other = moving();
        let by_session = call(
            &mut other,
            "session_step",
            json!({ "session": "s1", "ticks": 30 }),
        )
        .unwrap();
        assert_eq!(by_kernel["tick"], 30);
        assert_eq!(by_kernel["hash"], by_session["hash"]);
        assert!(
            (x(&mut stepped) - 3.0).abs() < 1e-4,
            "half a second at 6 m/s"
        );
    }

    #[test]
    fn paused_frames_run_no_ticks_and_resumed_frames_do() {
        let mut registry = moving();
        let paused = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 10 }),
        )
        .unwrap();
        assert_eq!(paused["frame"], 10);
        assert_eq!(paused["ticks_run"], 0);
        assert_eq!(x(&mut registry), 0.0);
        let resumed = call(&mut registry, "kernel_resume", json!({ "session": "s1" })).unwrap();
        assert_eq!(resumed["paused"], false);
        let running = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 60, "frame_dt": 1.0 / 30.0 }),
        )
        .unwrap();
        assert_eq!(running["frame"], 70);
        assert_eq!(running["ticks_run"], 120, "two 60 Hz ticks a 30 Hz frame");
        assert_eq!(running["tick"], 120);
        let latency = call(&mut registry, "kernel_latency", json!({ "session": "s1" })).unwrap();
        assert!(latency["frame"].as_u64().unwrap() > 0);
        assert!(latency["points_ns"].get("SimStart").is_some());
        assert!(latency["spans_us"]
            .get("euc.kernel.latency.sim_us")
            .is_some());
        let paused = call(&mut registry, "kernel_pause", json!({ "session": "s1" })).unwrap();
        assert_eq!(paused["tick"], 120);
        assert_eq!(paused["paused"], true);
    }

    #[test]
    fn tick_rate_and_time_scale_change_how_far_frames_go() {
        let mut registry = moving();
        call(&mut registry, "kernel_resume", json!({ "session": "s1" })).unwrap();
        let set = call(
            &mut registry,
            "kernel_set_tick_rate",
            json!({ "session": "s1", "hz": 120 }),
        )
        .unwrap();
        assert_eq!(set["ok"], true);
        call(
            &mut registry,
            "kernel_set_time_scale",
            json!({ "session": "s1", "scale": 0.5 }),
        )
        .unwrap();
        let ran = call(
            &mut registry,
            "kernel_step_frames",
            json!({ "session": "s1", "count": 60 }),
        )
        .unwrap();
        assert_eq!(
            ran["ticks_run"], 60,
            "one second at half speed is 60 ticks of 120 Hz"
        );
        assert!(
            (x(&mut registry) - 3.0).abs() < 1e-3,
            "half a second of game time"
        );
        let status = call(&mut registry, "kernel_status", json!({ "session": "s1" })).unwrap();
        assert_eq!(status["tick_rate"], 120);
        assert_eq!(status["time_scale"], 0.5);
        for (tool, args) in [
            ("kernel_set_tick_rate", json!({ "session": "s1", "hz": 5 })),
            (
                "kernel_set_time_scale",
                json!({ "session": "s1", "scale": 20.0 }),
            ),
        ] {
            assert!(
                call(&mut registry, tool, args).is_err(),
                "{tool} out of range"
            );
        }
    }

    #[test]
    fn mutating_tools_need_session_manage() {
        let surface = KernelSurface(Sessions::sandbox());
        for tool in surface.tools() {
            let reads = matches!(
                tool.name,
                "kernel_status" | "kernel_job_stats" | "kernel_latency" | "kernel_plugins"
            );
            let wanted = if reads {
                Permission::WorldRead
            } else {
                Permission::SessionManage
            };
            assert_eq!(tool.permission, wanted, "{}", tool.name);
        }
        let mut reader = registry(Grants::only([Permission::WorldRead]));
        assert!(call(&mut reader, "kernel_pause", json!({ "session": "s1" })).is_err());
    }

    #[test]
    fn unknown_sessions_are_not_found() {
        let mut registry = registry(Grants::all());
        let err = call(&mut registry, "kernel_status", json!({ "session": "s9" })).unwrap_err();
        assert!(err.to_string().contains("s9"), "{err}");
    }
}

#[cfg(test)]
mod registry_tests {
    use euc_agent_surface::{CallContext, Grants};
    use serde_json::json;

    #[test]
    fn engine_registry_lists_the_kernel_namespace() {
        let root = std::env::temp_dir().join("euc_engine_mcp_kernel_namespaces");
        let mut registry = crate::engine_registry(&root, Grants::all()).unwrap();
        let namespaces = registry
            .call("surface_namespaces", &json!({}), &CallContext::new("test"))
            .unwrap();
        let kernel = namespaces.value["namespaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|namespace| namespace["name"] == "kernel")
            .expect("kernel is listed");
        assert_eq!(kernel["tools"], 10);
    }
}
