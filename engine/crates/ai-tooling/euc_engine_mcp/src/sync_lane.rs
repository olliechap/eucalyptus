//! The sync lane (MCP-05): agents' calls that touch a live world wait in a queue and run at the
//! kernel's `AgentSync` phase, within `mcp.sync_budget_us` (EMCP-D2).
//!
//! A surface over a live world (a game, a Play session, the studio's level) holds a
//! [`SyncHandle`] and turns each world-touching call into a closure with
//! [`SyncHandle::call`], which waits for its result. The world's owner gives the
//! [`SyncLane`] its frame loop with [`SyncLane::install`]; the lane's `AgentSync` callback is
//! then the only place those closures run, with the world at a tick boundary. Each drain runs
//! calls in arrival order until the budget is spent, and always at least one, so a slow call
//! cannot starve the queue; the rest wait for the next frame. A call whose caller stopped
//! waiting (timed out or dropped its [`SyncTicket`]) is skipped, never run late.
//!
//! In-process headless sessions do not use the lane: they are paused between steps, and a
//! paused session may be touched from the server's thread (invariant 1).
//!
//! The queue is a mutex around a `VecDeque`, not a lock-free structure, so it has no loom
//! model; the server thread holds the lock only to push, and the frame only to pop.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_agent_surface::{ToolError, ToolOutput};
use euc_kernel::{FrameLoop, FramePhase};

use crate::studio::LinkSettings;

/// What a call returns.
pub type CallResult = Result<ToolOutput, ToolError>;

type Call<W> = Box<dyn FnOnce(&mut W) -> CallResult + Send>;

struct Pending<W> {
    call: Call<W>,
    reply: Sender<CallResult>,
    /// Cleared when the caller stops waiting.
    wanted: Arc<AtomicBool>,
}

type Queue<W> = Arc<Mutex<VecDeque<Pending<W>>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What one drain did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub ran: usize,
    /// Calls left for the next frame because the budget was spent.
    pub deferred: usize,
    /// Calls skipped because their caller stopped waiting.
    pub abandoned: usize,
    pub spent_us: u64,
}

/// The queue of world-touching calls for one world, and its per-frame budget.
pub struct SyncLane<W> {
    queue: Queue<W>,
    budget_us: u64,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl<W: Send + 'static> SyncLane<W> {
    /// A lane that gives queued calls `budget_us` microseconds a frame, timed by the system's
    /// monotonic clock.
    pub fn new(budget_us: u64) -> Self {
        let start = Instant::now();
        Self {
            queue: Arc::default(),
            budget_us,
            clock: Arc::new(move || start.elapsed().as_micros() as u64),
        }
    }

    /// A lane with the project's `mcp.sync_budget_us`.
    pub fn for_project(root: &Path) -> Self {
        Self::new(LinkSettings::load(root).sync_budget_us)
    }

    /// Times drains with `clock`, in microseconds, instead: for tests.
    pub fn with_clock(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    pub fn budget_us(&self) -> u64 {
        self.budget_us
    }

    /// The side the server's surfaces queue calls through.
    pub fn handle(&self) -> SyncHandle<W> {
        SyncHandle {
            queue: Arc::clone(&self.queue),
        }
    }

    /// Calls waiting.
    pub fn len(&self) -> usize {
        lock(&self.queue).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Runs queued calls on `world` in arrival order until the budget is spent, and at least
    /// one. Only the `AgentSync` phase calls this once [`SyncLane::install`] has run.
    pub fn drain(&self, world: &mut W) -> DrainReport {
        let start = (self.clock)();
        let mut report = DrainReport::default();
        loop {
            let spent = (self.clock)().saturating_sub(start);
            let mut queue = lock(&self.queue);
            if report.ran > 0 && spent >= self.budget_us {
                report.deferred = queue.len();
                report.spent_us = spent;
                return report;
            }
            let Some(pending) = queue.pop_front() else {
                report.spent_us = spent;
                return report;
            };
            // The world runs the call with the queue unlocked, so callers can keep queueing.
            drop(queue);
            if !pending.wanted.load(Ordering::Acquire) {
                report.abandoned += 1;
                continue;
            }
            let result = (pending.call)(world);
            report.ran += 1;
            let _ = pending.reply.send(result);
        }
    }

    /// Drains the lane on `world` at every `AgentSync` phase of `frames`.
    pub fn install(self, frames: &mut FrameLoop, world: Arc<Mutex<W>>) {
        frames.add_phase_callback(FramePhase::AgentSync, 0, "mcp.sync_lane", move |_| {
            self.drain(&mut lock(&world));
        });
    }
}

/// Queues calls on a [`SyncLane`]. Cheap to clone; safe to use from any thread.
pub struct SyncHandle<W> {
    queue: Queue<W>,
}

impl<W> Clone for SyncHandle<W> {
    fn clone(&self) -> Self {
        Self {
            queue: Arc::clone(&self.queue),
        }
    }
}

impl<W> SyncHandle<W> {
    /// Queues `call` for the next `AgentSync` phase.
    pub fn submit(&self, call: impl FnOnce(&mut W) -> CallResult + Send + 'static) -> SyncTicket {
        let (reply, result) = channel();
        let wanted = Arc::new(AtomicBool::new(true));
        lock(&self.queue).push_back(Pending {
            call: Box::new(call),
            reply,
            wanted: Arc::clone(&wanted),
        });
        SyncTicket { result, wanted }
    }

    /// Queues `call` and waits up to `timeout` for a frame to run it.
    pub fn call(
        &self,
        call: impl FnOnce(&mut W) -> CallResult + Send + 'static,
        timeout: Duration,
    ) -> CallResult {
        self.submit(call).wait(timeout)
    }
}

/// A queued call's result, once a frame ran it. Dropping the ticket withdraws the call.
pub struct SyncTicket {
    result: Receiver<CallResult>,
    wanted: Arc<AtomicBool>,
}

impl SyncTicket {
    /// The result if a frame has run the call.
    pub fn try_take(&self) -> Option<CallResult> {
        self.result.try_recv().ok()
    }

    /// Waits up to `timeout`. On a timeout the call is withdrawn, so it never runs late.
    pub fn wait(self, timeout: Duration) -> CallResult {
        match self.result.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(ToolError::failed(format!(
                "the world did not reach its AgentSync phase within {} ms; is it running?",
                timeout.as_millis()
            ))),
            Err(RecvTimeoutError::Disconnected) => Err(ToolError::failed(
                "the world stopped before running the call",
            )),
        }
    }
}

impl Drop for SyncTicket {
    fn drop(&mut self) {
        self.wanted.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_kernel::{App, AppDesc};
    use serde_json::json;
    use std::sync::atomic::AtomicU64;

    type Log = Arc<Mutex<Vec<String>>>;

    #[test]
    fn call_runs_only_in_agent_sync() {
        let mut app = App::new(AppDesc {
            tick_rate: 60,
            ..AppDesc::default()
        })
        .unwrap();
        let log: Log = Arc::default();
        for phase in FramePhase::ALL {
            let log = Arc::clone(&log);
            // Before the lane's own callback in the same phase.
            app.frame_loop_mut()
                .add_phase_callback(phase, -1, "probe", move |ctx| {
                    lock(&log).push(format!("{:?}", ctx.phase));
                });
        }
        let lane = SyncLane::<Vec<String>>::new(1_000);
        let handle = lane.handle();
        // The world is the log itself, so the call's place in it is when it ran.
        let world = Arc::new(Mutex::new(Vec::new()));
        lane.install(app.frame_loop_mut(), Arc::clone(&world));
        let ticket = handle.submit(|world: &mut Vec<String>| {
            world.push("call".into());
            Ok(json!({ "ok": true }).into())
        });
        assert!(ticket.try_take().is_none(), "nothing runs between frames");
        assert!(lock(&world).is_empty());

        // Mirror the world's entries into the phase log as they appear.
        let probe_world = Arc::clone(&world);
        let probe_log = Arc::clone(&log);
        app.frame_loop_mut()
            .add_phase_callback(FramePhase::AgentSync, 1, "after", move |_| {
                let entries: Vec<String> = lock(&probe_world).drain(..).collect();
                lock(&probe_log).extend(entries);
            });
        app.step_frames(1, 1.0 / 60.0);
        let log = lock(&log).clone();
        let at = log.iter().position(|e| e == "call").expect("the call ran");
        assert_eq!(log[at - 1], "AgentSync", "{log:?}");
        assert_eq!(log[at + 1], "LateLatch", "{log:?}");
        assert_eq!(ticket.try_take().unwrap().unwrap().value["ok"], true);
    }

    #[test]
    fn over_budget_call_deferred() {
        let now = Arc::new(AtomicU64::new(0));
        let clock = Arc::clone(&now);
        let lane = SyncLane::<u32>::new(1_000).with_clock(move || clock.load(Ordering::SeqCst));
        let handle = lane.handle();
        let tickets: Vec<SyncTicket> = (0..3)
            .map(|i| {
                let now = Arc::clone(&now);
                handle.submit(move |world: &mut u32| {
                    *world += 1;
                    now.fetch_add(600, Ordering::SeqCst);
                    Ok(json!(i).into())
                })
            })
            .collect();
        let mut world = 0;
        let report = lane.drain(&mut world);
        assert_eq!(
            report,
            DrainReport {
                ran: 2,
                deferred: 1,
                abandoned: 0,
                spent_us: 1_200
            }
        );
        assert!(tickets[1].try_take().is_some());
        assert!(tickets[2].try_take().is_none(), "the third waits a frame");
        assert_eq!(lane.drain(&mut world).ran, 1);
        assert_eq!(tickets[2].try_take().unwrap().unwrap().value, 2);
        assert_eq!(world, 3);

        // One call longer than the whole budget still runs: the queue never stalls.
        let slow = {
            let now = Arc::clone(&now);
            handle.submit(move |_: &mut u32| {
                now.fetch_add(5_000, Ordering::SeqCst);
                Ok(json!("slow").into())
            })
        };
        assert_eq!(lane.drain(&mut world).ran, 1);
        assert!(slow.try_take().is_some());
    }

    #[test]
    fn abandoned_calls_never_run() {
        let lane = SyncLane::<u32>::new(1_000);
        let handle = lane.handle();
        let dropped = handle.submit(|world: &mut u32| {
            *world += 1;
            Ok(json!(null).into())
        });
        drop(dropped);
        let err = handle
            .call(
                |_: &mut u32| Ok(json!(null).into()),
                Duration::from_millis(1),
            )
            .unwrap_err();
        assert!(err.to_string().contains("AgentSync"), "{err}");
        let mut world = 0;
        let report = lane.drain(&mut world);
        assert_eq!((report.ran, report.abandoned, world), (0, 2, 0));
    }

    #[test]
    fn calls_from_another_thread_wait_for_a_frame() {
        let lane = SyncLane::<u32>::new(1_000);
        let handle = lane.handle();
        let waiter = std::thread::spawn(move || {
            handle.call(
                |world: &mut u32| {
                    *world = 7;
                    Ok(json!(*world).into())
                },
                Duration::from_secs(10),
            )
        });
        let mut world = 0;
        while lane.is_empty() {
            std::thread::yield_now();
        }
        lane.drain(&mut world);
        assert_eq!(waiter.join().unwrap().unwrap().value, 7);
    }
}
