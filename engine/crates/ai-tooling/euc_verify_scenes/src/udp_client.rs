//! The client half of a UDP session child, shared by `eucalyptus-session`'s client part and the
//! browser client's page of a mixed session (VER-34), so both step, settle and keep their soak
//! record the same way: the 60 Hz pace and its catch-up (NETC-43, I12), the settle before the
//! script starts, the status a host polls and the soak calls a client answers.

use std::time::Duration;

use euc_ecs::{Entity, With, World};
use euc_gameplay_net::harness::{Client, DT};
use euc_gameplay_net::NetPawn;
use euc_netcode::Predicted;
use serde_json::{json, Value};

use crate::soak::records::{self, ClientTrack};

/// One tick at 60 Hz.
pub const PERIOD: Duration = Duration::from_nanos(16_666_667);
/// Ticks a client stands, connected, synced and predicting, before its script starts: as
/// `Scene::try_connect_and_own` lets clock sync settle.
pub const SETTLE_TICKS: u64 = 180;
/// A stall longer than this many ticks is skipped rather than caught up.
pub const MAX_CATCH_UP: u32 = 60;

/// What a child's loop does when it wakes `behind` its schedule (NETC-43, I12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatchUp {
    /// Ticks due now, run as one pass.
    pub due: u32,
    /// Of those, the ticks run more than a tick late.
    pub late: u64,
    /// Ticks skipped by a stall past [`MAX_CATCH_UP`].
    pub skipped: u64,
}

impl CatchUp {
    pub fn of(behind: Duration) -> Self {
        let periods = behind.as_nanos() / PERIOD.as_nanos();
        if behind > PERIOD * MAX_CATCH_UP {
            // A stall (the host was descheduled): skip it rather than run a burst.
            return Self {
                due: 1,
                late: 0,
                skipped: periods as u64,
            };
        }
        let due = periods as u32 + 1;
        Self {
            due,
            late: u64::from(due - 1),
            skipped: 0,
        }
    }
}

/// A client's catch-up: `due` ticks as one frame, as the kernel's own frame loop runs a slow
/// frame's ticks, so it sends one input message for them, not one a tick (NETC-43, I12). A
/// frame runs at most [`euc_kernel::MAX_TICKS_PER_ADVANCE`] ticks, so a longer catch-up is a
/// frame per that many. One tick runs as `frames_per_tick` frames, as before.
pub fn step_client(app: &mut euc_kernel::App, due: u32, frames_per_tick: u32) {
    if due > 1 {
        let mut left = due;
        while left > 0 {
            let k = left.min(euc_kernel::MAX_TICKS_PER_ADVANCE);
            app.step_frames(1, DT * f64::from(k));
            left -= k;
        }
        return;
    }
    let n = frames_per_tick.max(1);
    for _ in 0..n {
        app.step_frames(1, DT / f64::from(n));
    }
}

/// The pawn this world's client predicts: its own.
pub fn predicted_pawn(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, (With<Predicted>, With<NetPawn>)>()
        .iter(world)
        .next()
}

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A client's settle: it is ready once it has stood [`SETTLE_TICKS`] connected, synced and
/// predicting its pawn, and its script then starts five ticks past its newest predicted tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settle {
    pub settled: u64,
    pub ready: bool,
}

impl Settle {
    /// After each step.
    pub fn tick(&mut self, client: &Client) {
        if self.ready {
            return;
        }
        let synced = client.netcode.clock_sync().is_some_and(|s| s.is_synced());
        let owns = predicted_pawn(&mut lock(&client.world)).is_some();
        if synced && owns {
            self.settled += 1;
        }
        if self.settled >= SETTLE_TICKS
            && let Some(newest) = client.netcode.newest_tick()
        {
            *lock(&client.start) = Some(newest + 5);
            self.ready = true;
        }
    }
}

/// A client's part of a status answer: connected, synced, owning its pawn, ready and its
/// newest predicted tick.
pub fn client_status(client: &Client, ready: bool, out: &mut Value) {
    let connected = lock(&client._endpoint)
        .connections()
        .any(|c| c.is_connected());
    out["connected"] = connected.into();
    out["synced"] = client
        .netcode
        .clock_sync()
        .is_some_and(|s| s.is_synced())
        .into();
    out["owns_pawn"] = predicted_pawn(&mut lock(&client.world)).is_some().into();
    out["ready"] = ready.into();
    out["predicted_tick"] = json!(client.netcode.newest_tick());
}

/// Why a client's soak call was refused: the argument's pointer, when one was wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct CallError {
    pub pointer: Option<&'static str>,
    pub message: String,
}

impl CallError {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            pointer: None,
            message: message.into(),
        }
    }

    fn invalid(pointer: &'static str, message: impl Into<String>) -> Self {
        Self {
            pointer: Some(pointer),
            message: message.into(),
        }
    }
}

/// A client's `soak_begin`, `soak_end` and `soak_feet` (MCP-23 PR 2b).
pub fn soak_call(
    track: &mut ClientTrack,
    client: &Client,
    tool: &str,
    args: &Value,
) -> Result<Value, CallError> {
    match tool {
        "soak_begin" => {
            let script_start = args["script_start"]
                .as_u64()
                .ok_or_else(|| CallError::invalid("/script_start", "a server tick"))?;
            let snap_m = args["snap_m"].as_f64().unwrap_or(f64::INFINITY);
            track.begin(client, script_start, snap_m);
            Ok(json!({ "script_start": script_start }))
        }
        "soak_end" => {
            track.end(client);
            Ok(json!({}))
        }
        "soak_feet" => Ok(json!({ "feet": records::pawn_feet(&mut lock(&client.world)) })),
        _ => Err(CallError::failed(format!("`{tool}` has no handler"))),
    }
}

/// A client's `soak_records`: its record lines and the answer. It takes the server's
/// `verdicts` and `synthesized_at` for it.
pub fn soak_records(
    track: &mut ClientTrack,
    args: &Value,
) -> Result<(Vec<Value>, Value), CallError> {
    let verdicts: Vec<(u32, u64)> = crate::Wire::from_json(&args["verdicts"])
        .ok_or_else(|| CallError::invalid("/verdicts", "[[seq, tick], ...]"))?;
    let synthesized_at: Vec<u64> = crate::Wire::from_json(&args["synthesized_at"])
        .ok_or_else(|| CallError::invalid("/synthesized_at", "[tick, ...]"))?;
    if track.measuring() {
        return Err(CallError::failed(
            "the soak has not ended on this side (soak_end)",
        ));
    }
    let record = track.record(&verdicts, &synthesized_at);
    Ok((
        records::to_lines(&record, &records::CLIENT_LISTS),
        json!({ "record": "client" }),
    ))
}

/// Ticks of the harness's per-tick records a UDP child keeps (#440 review, F6): a free-running
/// child would otherwise grow by a row a tick for its whole wall time. One minute at 60 Hz.
pub const KEPT_TICKS: usize = 3600;

/// Drops all but the newest [`KEPT_TICKS`] ticks of a per-tick record.
pub fn keep_newest<V>(record: &std::sync::Mutex<std::collections::BTreeMap<u64, V>>) {
    let mut record = lock(record);
    while record.len() > KEPT_TICKS {
        record.pop_first();
    }
}

/// Drops all but the newest [`KEPT_TICKS`] rows of a list a client appends to.
pub fn keep_last<T>(rows: &std::sync::Mutex<Vec<T>>) {
    let mut rows = lock(rows);
    if rows.len() > 2 * KEPT_TICKS {
        let extra = rows.len() - KEPT_TICKS;
        rows.drain(..extra);
    }
}

/// Trims a client's per-tick records to [`KEPT_TICKS`] after each step.
pub fn trim_client(client: &Client) {
    keep_newest(&client.record);
    keep_newest(&client.weapons);
    keep_newest(&client.projectiles);
    keep_last(&client.receipts);
    keep_last(&client.presented);
    keep_last(&client.presented_yaw);
}
