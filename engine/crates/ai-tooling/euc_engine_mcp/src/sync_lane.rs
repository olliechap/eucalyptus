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
//! waiting (timed out or dropped its [`SyncTicket`]) before the drain claimed it is skipped,
//! never run late; a call the drain claimed first runs, and its caller waits for that outcome
//! (MCP-28) up to a second, longer timeout, `mcp.sync_claimed_timeout_ms`: past it the caller
//! gets "claimed, outcome unknown" ([`ToolError::OutcomeUnknown`], code `outcome_unknown`, not the
//! retryable `failed`), which says not to retry, so a world hung inside a call does not hang its
//! caller. The lane never runs a call twice; a caller that retries anyway may apply it twice
//! (MCP-33). One state word per call
//! decides which side won, by compare-exchange.
//!
//! In-process headless sessions do not use the lane: they are paused between steps, and a
//! paused session may be touched from the server's thread (invariant 1).
//!
//! The queue is a mutex around a `VecDeque`, not a lock-free structure, so it has no loom
//! model; the server thread holds the lock only to push, and the frame only to pop.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use euc_agent_surface::{ToolError, ToolOutput};
use euc_kernel::{FrameLoop, FramePhase};

use crate::studio::LinkSettings;

/// What a call returns.
pub type CallResult = Result<ToolOutput, ToolError>;

type Call<W> = Box<dyn FnOnce(&mut W) -> CallResult + Send>;

/// A call's state word: queued, then either claimed by a drain or withdrawn by its caller,
/// whichever compare-exchange wins (MCP-28).
const QUEUED: u8 = 0;
const CLAIMED: u8 = 1;
const WITHDRAWN: u8 = 2;

struct Pending<W> {
    call: Call<W>,
    reply: Sender<CallResult>,
    state: Arc<AtomicU8>,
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
    claimed_timeout: Duration,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// `mcp.sync_claimed_timeout_ms`'s default: how long a caller waits for a call a frame started.
pub const SYNC_CLAIMED_TIMEOUT: Duration = Duration::from_secs(300);

impl<W: Send + 'static> SyncLane<W> {
    /// A lane that gives queued calls `budget_us` microseconds a frame, timed by the system's
    /// monotonic clock.
    pub fn new(budget_us: u64) -> Self {
        let start = Instant::now();
        Self {
            queue: Arc::default(),
            budget_us,
            claimed_timeout: SYNC_CLAIMED_TIMEOUT,
            clock: Arc::new(move || start.elapsed().as_micros() as u64),
        }
    }

    /// A lane with the project's `mcp.sync_budget_us` and `mcp.sync_claimed_timeout_ms`.
    pub fn for_project(root: &Path) -> Self {
        let settings = LinkSettings::load(root);
        Self::new(settings.sync_budget_us)
            .with_claimed_timeout(Duration::from_millis(settings.sync_claimed_timeout_ms))
    }

    /// How long a caller waits for a call a frame has started before it is told "claimed,
    /// outcome unknown" (MCP-33). For handles made after this.
    pub fn with_claimed_timeout(mut self, timeout: Duration) -> Self {
        self.claimed_timeout = timeout;
        self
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
            claimed_timeout: self.claimed_timeout,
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
            if pending
                .state
                .compare_exchange(QUEUED, CLAIMED, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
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
    claimed_timeout: Duration,
}

impl<W> Clone for SyncHandle<W> {
    fn clone(&self) -> Self {
        Self {
            queue: Arc::clone(&self.queue),
            claimed_timeout: self.claimed_timeout,
        }
    }
}

impl<W> SyncHandle<W> {
    /// Queues `call` for the next `AgentSync` phase. Calls their callers withdrew are pruned
    /// first, so with no frame running the queue holds only calls someone still waits for
    /// (MCP-28).
    pub fn submit(&self, call: impl FnOnce(&mut W) -> CallResult + Send + 'static) -> SyncTicket {
        let (reply, result) = channel();
        let state = Arc::new(AtomicU8::new(QUEUED));
        let mut queue = lock(&self.queue);
        queue.retain(|pending| pending.state.load(Ordering::Acquire) != WITHDRAWN);
        queue.push_back(Pending {
            call: Box::new(call),
            reply,
            state: Arc::clone(&state),
        });
        SyncTicket {
            result,
            state,
            claimed_timeout: self.claimed_timeout,
        }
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
    state: Arc<AtomicU8>,
    claimed_timeout: Duration,
}

impl SyncTicket {
    /// The result if a frame has run the call.
    pub fn try_take(&self) -> Option<CallResult> {
        self.result.try_recv().ok()
    }

    /// Withdraws the call if no drain has claimed it. False once a drain has: the call runs,
    /// or has run, and its result is on the way.
    fn withdraw(&self) -> bool {
        match self
            .state
            .compare_exchange(QUEUED, WITHDRAWN, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => true,
            Err(state) => state == WITHDRAWN,
        }
    }

    /// Waits up to `timeout` for a frame to start the call. On a timeout a call no drain has
    /// claimed is withdrawn and never runs. A call a drain claimed before the timeout runs, and
    /// this waits for its real outcome (MCP-28) up to the lane's claimed timeout
    /// (`mcp.sync_claimed_timeout_ms`). Past that the error says the call was claimed and its
    /// outcome is unknown, and not to retry it, so a world hung in a call does not hang its
    /// caller. The error is [`ToolError::OutcomeUnknown`], not `Failed`: the lane never runs a call
    /// twice, and a caller must not retry one (MCP-33).
    pub fn wait(self, timeout: Duration) -> CallResult {
        match self.result.recv_timeout(timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) if self.withdraw() => Err(ToolError::failed(format!(
                "the world did not reach its AgentSync phase within {} ms; is it running?",
                timeout.as_millis()
            ))),
            // Claimed: the call is running now. A drain that panics in it drops the reply.
            Err(RecvTimeoutError::Timeout) => {
                match self.result.recv_timeout(self.claimed_timeout) {
                    Ok(result) => result,
                    Err(RecvTimeoutError::Timeout) => Err(ToolError::OutcomeUnknown(format!(
                        "claimed, outcome unknown: the world started the call but it has not \
                     finished within {} ms (mcp.sync_claimed_timeout_ms). Do not retry it: it may \
                     still apply. Read the world's state to see whether it did.",
                        self.claimed_timeout.as_millis()
                    ))),
                    Err(RecvTimeoutError::Disconnected) => Err(ToolError::failed(
                        "the world stopped while running the call",
                    )),
                }
            }
            Err(RecvTimeoutError::Disconnected) => Err(ToolError::failed(
                "the world stopped before running the call",
            )),
        }
    }
}

impl Drop for SyncTicket {
    fn drop(&mut self) {
        self.withdraw();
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
        // The second submit pruned the first, dropped, call; the drain skips the timed-out one.
        assert_eq!((report.ran, report.abandoned, world), (0, 1, 0));
    }

    #[test]
    fn a_call_running_across_its_timeout_reports_its_outcome_and_runs_once() {
        let lane = Arc::new(SyncLane::<u32>::new(1_000));
        let handle = lane.handle();
        let (started_tx, started) = channel();
        let (release, release_rx) = channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let ticket = handle.submit(move |world: &mut u32| {
            started_tx.send(()).unwrap();
            // Block until the caller's timeout has passed.
            lock(&release_rx).recv().unwrap();
            *world += 1;
            Ok(json!(*world).into())
        });
        let drainer = {
            let lane = Arc::clone(&lane);
            std::thread::spawn(move || {
                let mut world = 0;
                let report = lane.drain(&mut world);
                (report, world)
            })
        };
        started.recv().unwrap();
        let waiter = std::thread::spawn(move || ticket.wait(Duration::from_millis(20)));
        std::thread::sleep(Duration::from_millis(60));
        release.send(()).unwrap();
        let outcome = waiter
            .join()
            .unwrap()
            .expect("the real outcome, not a timeout");
        assert_eq!(outcome.value, 1);
        let (report, world) = drainer.join().unwrap();
        assert_eq!((report.ran, report.abandoned, world), (1, 0, 1));
        assert!(lane.is_empty());
    }

    /// MCP-33: a world hung inside a call does not hang its caller. Past the claimed timeout the
    /// caller is told the call was claimed and its outcome is unknown; the call still runs once.
    #[test]
    fn a_hung_call_reports_claimed_outcome_unknown_after_the_second_timeout() {
        let lane =
            Arc::new(SyncLane::<u32>::new(1_000).with_claimed_timeout(Duration::from_millis(40)));
        let handle = lane.handle();
        let (started_tx, started) = channel();
        let (release, release_rx) = channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let ticket = handle.submit(move |world: &mut u32| {
            started_tx.send(()).unwrap();
            // Hung until the caller has given up.
            lock(&release_rx).recv().unwrap();
            *world += 1;
            Ok(json!(*world).into())
        });
        let drainer = {
            let lane = Arc::clone(&lane);
            std::thread::spawn(move || {
                let mut world = 0;
                let report = lane.drain(&mut world);
                (report, world)
            })
        };
        started.recv().unwrap();
        let begun = Instant::now();
        let err = ticket.wait(Duration::from_millis(10)).unwrap_err();
        assert!(begun.elapsed() >= Duration::from_millis(40));
        assert!(
            err.to_string().contains("claimed, outcome unknown"),
            "{err}"
        );
        assert!(err.to_string().contains("Do not retry"), "{err}");
        // Its own code: a client cannot take it for the retryable `failed` (MCP-33).
        assert_eq!(err.code(), "outcome_unknown");
        // The call finishes later and its result has nowhere to go; it ran once.
        release.send(()).unwrap();
        let (report, world) = drainer.join().unwrap();
        assert_eq!((report.ran, report.abandoned, world), (1, 0, 1));
    }

    #[test]
    fn timed_out_calls_with_no_frame_running_leave_the_queue_bounded() {
        let lane = SyncLane::<u32>::new(1_000);
        let handle = lane.handle();
        for _ in 0..100 {
            let err = handle
                .call(
                    |world: &mut u32| {
                        *world += 1;
                        Ok(json!(null).into())
                    },
                    Duration::from_millis(0),
                )
                .unwrap_err();
            assert!(err.to_string().contains("AgentSync"), "{err}");
        }
        assert!(lane.len() <= 1, "{} calls queued", lane.len());
        let live = handle.submit(|world: &mut u32| Ok(json!(*world).into()));
        assert_eq!(lane.len(), 1, "only the live call is left");
        let mut world = 0;
        let report = lane.drain(&mut world);
        assert_eq!((report.ran, world), (1, 0));
        assert!(live.try_take().is_some());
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
