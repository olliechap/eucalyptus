//! What each process of the net soak over UDP keeps (MCP-23): the server child and every client
//! child of a `harness:soak` session record their own side while the run is measured, and hand
//! it to the soak's host as one JSON answer at the end. The host pairs the sides and judges
//! them with VER-05's rules.
//!
//! - **One definition.** `eucalyptus-session` fills these records and `net-soak` reads them, so
//!   both build them from this module.
//! - **The window.** A side starts measuring at [`ServerTrack::begin`] or
//!   [`ClientTrack::begin`] and stops at `end`; every count is a difference over that window.
//!   Each side counts its own ticks: a client's ticks and seconds are its own, the server's
//!   byte windows are 60 server ticks (MCP-23, C11).
//! - **Shots and confirms.** A client records each shot its prediction fired and the own tick
//!   its fire event's hit confirm arrived on (NETC-32). The server records each verdict's tick
//!   by shooter, which says it fired the shot. The host gives each client the server's verdicts
//!   for it, and the client pairs them with its shots and confirms ([`ClientTrack::record`]).
//! - **Bounded.** Every list has a cap: a free-running child must not grow without end.

use std::collections::{BTreeMap, BTreeSet};
// std's `Instant::now` panics in a browser build; the soak's browser client (VER-34) keeps its
// record with the page's clock.
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use euc_anticheat::{AntiCheatHandle, Severity, SubjectId};
use euc_ecs::{Entity, With, World};
use euc_gameplay_net::harness::{Client, ServerPart};
use euc_gameplay_net::NetPawn;
use euc_netcode::{HitResolved, HitVerdict, InterpolationClock, ServerInputs, ServerMotion};
use euc_physics::WorldTransform;
use euc_transport::ConnectionId;
use serde_json::{json, Value};

use super::shot_log::{ClientSendLog, ClientSendRecorder, ServerShotLog, ServerShotRecorder};
use crate::wire::{wire_struct, Wire};

/// Ticks in one byte window: one second of server ticks at 60 Hz (C11).
pub const WINDOW_TICKS: u64 = 60;
/// Ticks a shot waits for the server's verdict before it counts as never fired.
pub const VERDICT_GIVE_UP: u64 = 120;
/// A shot the server never fired is explained by a synthesised input this close to it.
pub const UNFIRED_EXPLAINED_TICKS: u64 = 5;
/// Rows of a list a side keeps, at most: an hour at 60 Hz.
pub const MAX_ROWS: usize = 216_000;
/// Ticks of detector rows the server holds for the host to drain; older ones are dropped and
/// counted.
pub const MAX_OBS_TICKS: usize = 3600;
/// Anti-cheat findings at Review or above that the record names, at most.
pub const MAX_FIRST: usize = 64;

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn push_capped<T>(rows: &mut Vec<T>, row: T) {
    if rows.len() < MAX_ROWS {
        rows.push(row);
    }
}

// ---------- the server ----------

wire_struct! {
    /// The server's numbers for one client, over the measured window.
    pub struct ServerClient {
        pub client: usize,
        /// UDP payload sent to the client.
        pub down_bytes: u64,
        /// With IP and UDP headers.
        pub down_wire_bytes: u64,
        pub down_packets: u64,
        pub down_lost: u64,
        /// The most payload sent to the client in one window of [`WINDOW_TICKS`] server ticks.
        pub down_peak_window_bytes: u64,
        /// The most payload sent to the client in one wall second (reported).
        pub down_peak_wall_second_bytes: u64,
        pub inputs_synthesized: u64,
        pub inputs_late: u64,
        /// The server ticks that ran this client on a synthesised input.
        pub synthesized_at: Vec<u64>,
        /// Every verdict on this client's shots: (shot sequence, server tick).
        pub verdicts: Vec<(u32, u64)>,
        /// REPL-47's snapshot digests the server sampled for this client in the window:
        /// `[tick, piece, digest, entities]` (VER-34), at most [`MAX_DIGESTS`].
        pub digests: Vec<[u64; 4]>,
        pub relevant_entities: u32,
        pub snapshot_bytes_per_s: u32,
        pub by_class: Vec<(String, u32)>,
        pub by_component: Vec<(String, u32)>,
        /// The pawn's furthest distance from where it stood at the start, and its widest turn.
        pub travel_m: f64,
        pub turn_rad: f32,
        pub pushed: bool,
        /// Its input arrivals, claims and the server's shots (NETC-25, reported).
        pub path: ServerShotLog,
    }
}

wire_struct! {
    /// One window of [`WINDOW_TICKS`] server ticks: the most and the mean payload sent to a client.
    pub struct ServerWindow {
        pub window: u64,
        pub down_max_bytes: u64,
        pub down_mean_bytes: u64,
    }
}

wire_struct! {
    /// The server's anti-cheat counts: every event since it was built.
    pub struct AntiCheatCounts {
        pub validators: Vec<String>,
        pub info: u64,
        pub review: u64,
        pub restrict: u64,
        pub cases: u64,
        /// Each finding at Review or above, with its tick and the client it is about.
        pub first: Vec<String>,
        /// Every finding at Review or above, counted by its kind (`{:?}` of the kind), never
        /// sampled (#465 F5).
        pub serious_by_kind: Vec<(String, u64)>,
    }
}

wire_struct! {
    /// The server's tick time: wall time, never judged.
    pub struct TickPercentiles {
        pub p50_us: u32,
        pub p95_us: u32,
        pub p99_us: u32,
        pub samples: usize,
    }
}

wire_struct! {
    /// The server's socket: its kernel drops, summed and per IO thread.
    pub struct SocketRecord {
        pub backend: String,
        pub io_threads: usize,
        pub recv_buffer_granted: Option<usize>,
        pub send_buffer_granted: Option<usize>,
        /// Over the window; `None` where the platform does not count them.
        pub os_dropped: Option<u64>,
        pub os_dropped_per_thread: Vec<Option<u64>>,
        /// What the server refused or received over the window (#465 F6): the IO threads' drops
        /// for a full inbox, a source over its budget (TRAN-17), an unconfirmed IP over its
        /// budget and a full unconfirmed share (TRAN-18), and the endpoint's datagrams
        /// received, malformed and foreign. Reported, never judged.
        pub refused: IoRefused,
    }
}

wire_struct! {
    /// The server's IO and endpoint counters over a window (#465 F6).
    pub struct IoRefused {
        pub io_dropped: u64,
        pub io_source_drops: u64,
        pub io_unconfirmed_drops: u64,
        pub io_unconfirmed_cap_drops: u64,
        pub datagrams_received: u64,
        pub malformed_packets: u64,
        pub foreign_datagrams: u64,
    }
}

impl IoRefused {
    fn of(part: &ServerPart) -> Self {
        let endpoint = lock(&part.endpoint);
        let counters = endpoint.counters();
        let info = endpoint.socket_info();
        Self {
            io_dropped: info.as_ref().map_or(0, |i| i.io_dropped),
            io_source_drops: info.as_ref().map_or(0, |i| i.io_source_drops),
            io_unconfirmed_drops: info.as_ref().map_or(0, |i| i.io_unconfirmed_drops),
            io_unconfirmed_cap_drops: info.as_ref().map_or(0, |i| i.io_unconfirmed_cap_drops),
            datagrams_received: counters.datagrams_received,
            malformed_packets: counters.malformed_packets,
            foreign_datagrams: counters.foreign_datagrams,
        }
    }

    fn since(&self, start: &Self) -> Self {
        Self {
            io_dropped: self.io_dropped.saturating_sub(start.io_dropped),
            io_source_drops: self.io_source_drops.saturating_sub(start.io_source_drops),
            io_unconfirmed_drops: self
                .io_unconfirmed_drops
                .saturating_sub(start.io_unconfirmed_drops),
            io_unconfirmed_cap_drops: self
                .io_unconfirmed_cap_drops
                .saturating_sub(start.io_unconfirmed_cap_drops),
            datagrams_received: self
                .datagrams_received
                .saturating_sub(start.datagrams_received),
            malformed_packets: self
                .malformed_packets
                .saturating_sub(start.malformed_packets),
            foreign_datagrams: self
                .foreign_datagrams
                .saturating_sub(start.foreign_datagrams),
        }
    }
}

wire_struct! {
    /// Everything the server child kept, as its answer to `soak_records`.
    pub struct ServerRecord {
        /// Server ticks in the window.
        pub ticks: u64,
        pub clients: Vec<ServerClient>,
        pub windows: Vec<ServerWindow>,
        pub confirmed_hits: u64,
        pub anticheat: AntiCheatCounts,
        pub tick_time: TickPercentiles,
        pub socket: Option<SocketRecord>,
        /// Detector rows dropped because the host did not drain them in time.
        pub obs_dropped_ticks: u64,
        /// The endpoint's relay counters since it bound (TRAN-35, TRAN-41): the frames trusted
        /// gateways relayed, and the faults VER-34's loss row judges at 0.
        pub relay: RelayCounters,
    }
}

wire_struct! {
    /// A server endpoint's relay counters since it bound (VER-34).
    pub struct RelayCounters {
        pub frames: u64,
        pub untrusted: u64,
        pub malformed: u64,
        pub peer_changed: u64,
    }
}

wire_struct! {
    /// One server tick's pawns for the host's detectors: each player's feet in millimetres.
    pub struct ObsRow {
        pub tick: u64,
        pub feet_mm: Vec<[i64; 3]>,
    }
}

#[derive(Clone, Copy, Default)]
struct ConnCounters {
    down: u64,
    down_wire: u64,
    packets: u64,
    lost: u64,
    synthesized: u64,
    late: u64,
}

#[derive(Default)]
struct PawnTrack {
    start: Option<[f64; 3]>,
    start_yaw: Option<f32>,
    travel_m: f64,
    turn_rad: f32,
    pushed: Option<[f64; 3]>,
    pushed_ever: bool,
}

/// The server child's record keeping for `harness:soak`.
pub struct ServerTrack {
    clients: usize,
    anticheat: Option<(AntiCheatHandle, Vec<&'static str>)>,
    counts: AntiCheatCounts,
    measuring: bool,
    ticks: u64,
    t0: Vec<ConnCounters>,
    window_edge: Vec<u64>,
    wall_edge: Vec<u64>,
    wall_at: Option<Instant>,
    peak_window: Vec<u64>,
    peak_wall: Vec<u64>,
    windows: Vec<ServerWindow>,
    synthesized_seen: Vec<u64>,
    synthesized_at: Vec<Vec<u64>>,
    verdicts: Vec<BTreeMap<u32, u64>>,
    confirmed_hits: u64,
    pawns: Vec<PawnTrack>,
    obs: std::collections::VecDeque<ObsRow>,
    obs_dropped: u64,
    tick_us: Vec<u32>,
    os_dropped0: (Option<u64>, Vec<Option<u64>>),
    refused0: IoRefused,
    end: Option<ServerRecord>,
    shots: ServerShotRecorder,
    review: Option<super::review_trace::ReviewTrace>,
    /// Each client's sampled digests in the window, and the newest tick taken.
    digests: Vec<Vec<[u64; 4]>>,
    #[cfg_attr(not(feature = "digests"), allow(dead_code))]
    digest_taken: Vec<BTreeSet<(u64, u64)>>,
}

/// The connection client index `i` holds on the server: client id `i + 1`.
fn conns(part: &ServerPart, clients: usize) -> Vec<Option<ConnectionId>> {
    let endpoint = lock(&part.endpoint);
    let mut out = vec![None; clients];
    for c in endpoint.connections().filter(|c| c.is_connected()) {
        if let Some(i) = (c.client_id().0 as usize)
            .checked_sub(1)
            .filter(|&i| i < clients)
        {
            out[i] = Some(c.id());
        }
    }
    out
}

fn conn_counters(part: &ServerPart, world: &World, conn: Option<ConnectionId>) -> ConnCounters {
    let mut c = ConnCounters::default();
    let Some(conn) = conn else { return c };
    if let Some(stats) = lock(&part.endpoint)
        .connections()
        .find(|x| x.id() == conn)
        .map(|x| x.stats().clone())
    {
        c.down = stats.bytes_sent;
        c.down_wire = stats.wire_bytes_sent;
        c.packets = stats.packets_sent;
        c.lost = stats.packets_lost;
    }
    if let Some(stats) = world
        .resource::<ServerInputs>()
        .and_then(|inputs| inputs.stats.get(&conn).copied())
    {
        c.synthesized = stats.synthesized;
        c.late = stats.late;
    }
    c
}

fn os_dropped(part: &ServerPart) -> (Option<u64>, Vec<Option<u64>>) {
    let endpoint = lock(&part.endpoint);
    let mut per_thread = [None; 64];
    let threads = endpoint.os_dropped_per_thread(&mut per_thread);
    let total = endpoint.socket_info().and_then(|info| info.os_dropped);
    (total, per_thread[..threads].to_vec())
}

fn percentile(sorted: &[u32], p: usize) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[((sorted.len() * p).div_ceil(100)).clamp(1, sorted.len()) - 1]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl ServerTrack {
    /// A track for `clients` clients, with the anti-cheat handle the scene's server plugins
    /// installed on this thread ([`super::take_anticheat`]).
    pub fn new(clients: usize, anticheat: Option<(AntiCheatHandle, Vec<&'static str>)>) -> Self {
        let counts = AntiCheatCounts {
            validators: anticheat
                .as_ref()
                .map(|(_, v)| v.iter().map(|s| (*s).to_string()).collect())
                .unwrap_or_default(),
            ..AntiCheatCounts::default()
        };
        Self {
            clients,
            anticheat,
            counts,
            measuring: false,
            ticks: 0,
            t0: vec![ConnCounters::default(); clients],
            window_edge: vec![0; clients],
            wall_edge: vec![0; clients],
            wall_at: None,
            peak_window: vec![0; clients],
            peak_wall: vec![0; clients],
            windows: Vec::new(),
            synthesized_seen: vec![0; clients],
            synthesized_at: vec![Vec::new(); clients],
            verdicts: vec![BTreeMap::new(); clients],
            confirmed_hits: 0,
            pawns: (0..clients).map(|_| PawnTrack::default()).collect(),
            obs: std::collections::VecDeque::new(),
            obs_dropped: 0,
            tick_us: Vec::new(),
            os_dropped0: (None, Vec::new()),
            refused0: IoRefused::default(),
            end: None,
            shots: ServerShotRecorder::new(clients),
            review: super::review_trace::ReviewTrace::from_env(
                clients,
                euc_gameplay_net::harness::HZ,
            ),
            digests: vec![Vec::new(); clients],
            digest_taken: vec![BTreeSet::new(); clients],
        }
    }

    pub fn measuring(&self) -> bool {
        self.measuring
    }

    /// Starts the window.
    pub fn begin(&mut self, part: &ServerPart) {
        #[cfg(feature = "digests")]
        lock(&part.replication).set_digest_sampler(Some(DIGEST_SAMPLER));
        let conns = conns(part, self.clients);
        let mut world = lock(&part.world);
        self.shots.begin(&mut world);
        for (i, conn) in conns.iter().enumerate() {
            self.t0[i] = conn_counters(part, &world, *conn);
            self.window_edge[i] = self.t0[i].down;
            self.wall_edge[i] = self.t0[i].down;
            self.synthesized_seen[i] = self.t0[i].synthesized;
        }
        drop(world);
        self.os_dropped0 = os_dropped(part);
        self.refused0 = IoRefused::of(part);
        self.wall_at = Some(wall_now());
        self.measuring = true;
    }

    /// After every server tick: `tick` is the server's newest tick, `tick_us` its frame's wall
    /// time.
    pub fn tick(&mut self, part: &ServerPart, tick: u64, tick_us: u32) {
        let conns = conns(part, self.clients);
        #[cfg(feature = "digests")]
        if self.measuring {
            let replication = lock(&part.replication);
            for (i, conn) in conns.iter().enumerate() {
                if let Some(conn) = conn {
                    take_digests(
                        replication.snapshot_digests(*conn),
                        &mut self.digests[i],
                        &mut self.digest_taken[i],
                    );
                }
            }
        }
        let client_of = |conn: ConnectionId| conns.iter().position(|c| *c == Some(conn));
        if let Some((handle, _)) = &self.anticheat {
            for event in handle.take_events() {
                let SubjectId::Connection(conn) = event.subject else {
                    continue;
                };
                match event.severity {
                    Severity::Info => self.counts.info += 1,
                    Severity::Review => self.counts.review += 1,
                    _ => self.counts.restrict += 1,
                }
                if event.severity >= Severity::Review {
                    let kind = format!("{:?}", event.kind);
                    match self
                        .counts
                        .serious_by_kind
                        .iter_mut()
                        .find(|(k, _)| *k == kind)
                    {
                        Some((_, n)) => *n += 1,
                        None => self.counts.serious_by_kind.push((kind, 1)),
                    }
                }
                if event.severity >= Severity::Review
                    && event.kind == euc_anticheat::ViolationKind::Movement
                    && let Some(trace) = &mut self.review
                    && let Some(i) = client_of(ConnectionId(conn))
                {
                    trace.review(
                        i,
                        event.at_tick,
                        &format!("{:?} {:?} {:?}", event.kind, event.subject, event.detail),
                    );
                }
                if event.severity >= Severity::Review && self.counts.first.len() < MAX_FIRST {
                    let client =
                        client_of(ConnectionId(conn)).map_or("?".to_string(), |i| i.to_string());
                    self.counts.first.push(format!(
                        "tick {} client {client} {:?} {:?}",
                        event.at_tick, event.kind, event.detail
                    ));
                }
            }
        }
        let mut world = lock(&part.world);
        if let Some(trace) = &mut self.review {
            trace.tick(&world, &part.pawns, &conns);
        }
        // From `begin` on, and on past `end` for shots fired near it (NETC-25).
        self.shots
            .tick(&mut world, &conns, &part.pawns, Some(endpoint_now_us()));
        for v in world.read_events::<HitResolved>() {
            let Some(i) = client_of(v.shooter) else {
                continue;
            };
            if self.verdicts[i].len() < MAX_ROWS && !self.verdicts[i].contains_key(&v.shot_seq) {
                self.verdicts[i].insert(v.shot_seq, tick);
                if self.measuring && matches!(v.verdict, HitVerdict::Confirmed { .. }) {
                    self.confirmed_hits += 1;
                }
            }
        }
        if !self.measuring {
            return;
        }
        self.ticks += 1;
        push_capped(&mut self.tick_us, tick_us);
        let mut feet = Vec::with_capacity(self.clients);
        for (i, &pawn) in part.pawns.iter().enumerate().take(self.clients) {
            if let Some(stats) = conns[i].and_then(|conn| {
                world
                    .resource::<ServerInputs>()
                    .and_then(|inputs| inputs.stats.get(&conn).copied())
            }) && stats.synthesized > self.synthesized_seen[i]
            {
                self.synthesized_seen[i] = stats.synthesized;
                push_capped(&mut self.synthesized_at[i], tick);
            }
            feet.push(self.track_pawn(&world, i, pawn));
        }
        if self.obs.len() >= MAX_OBS_TICKS {
            self.obs.pop_front();
            self.obs_dropped += 1;
        }
        self.obs.push_back(ObsRow {
            tick,
            feet_mm: feet,
        });
        // A window's edge, in server ticks.
        if self.ticks.is_multiple_of(WINDOW_TICKS) {
            let mut row = ServerWindow {
                window: self.ticks / WINDOW_TICKS - 1,
                ..ServerWindow::default()
            };
            let mut sum = 0;
            for (i, conn) in conns.iter().enumerate() {
                let now = conn_counters(part, &world, *conn).down;
                let sent = now.saturating_sub(self.window_edge[i]);
                self.window_edge[i] = now;
                self.peak_window[i] = self.peak_window[i].max(sent);
                row.down_max_bytes = row.down_max_bytes.max(sent);
                sum += sent;
            }
            row.down_mean_bytes = sum / self.clients.max(1) as u64;
            push_capped(&mut self.windows, row);
        }
        // A wall second's edge (reported only).
        #[allow(clippy::disallowed_methods)]
        let wall_second = self
            .wall_at
            .is_some_and(|at| at.elapsed().as_secs_f64() >= 1.0);
        if wall_second {
            self.wall_at = Some(wall_now());
            for (i, conn) in conns.iter().enumerate() {
                let now = conn_counters(part, &world, *conn).down;
                self.peak_wall[i] = self.peak_wall[i].max(now.saturating_sub(self.wall_edge[i]));
                self.wall_edge[i] = now;
            }
        }
    }

    fn track_pawn(&mut self, world: &World, i: usize, pawn: Entity) -> [i64; 3] {
        let t = &mut self.pawns[i];
        let Some(at) = world.get::<WorldTransform>(pawn).copied() else {
            return [0; 3];
        };
        let p = [at.position.0.x, at.position.0.y, at.position.0.z];
        let start = *t.start.get_or_insert(p);
        t.travel_m = t.travel_m.max(distance(start, p));
        if let Some(net) = world.get::<NetPawn>(pawn) {
            let yaw0 = *t.start_yaw.get_or_insert(net.yaw);
            let mut d = (net.yaw - yaw0).abs();
            if d > std::f32::consts::PI {
                d = std::f32::consts::TAU - d;
            }
            t.turn_rad = t.turn_rad.max(d);
        }
        if let Some(motion) = world.get::<ServerMotion>(pawn) {
            let pushed = [motion.pushed.x, motion.pushed.y, motion.pushed.z];
            if t.pushed.is_some_and(|last| last != pushed) {
                t.pushed_ever = true;
            }
            t.pushed = Some(pushed);
        }
        p.map(|v| (v * 1000.0).round() as i64)
    }

    /// The detector rows kept since the last drain, oldest first.
    pub fn drain_obs(&mut self) -> Vec<ObsRow> {
        self.obs.drain(..).collect()
    }

    /// Ends the window: the totals are taken now, before anyone stands still.
    pub fn end(&mut self, part: &ServerPart) {
        if !self.measuring {
            return;
        }
        self.measuring = false;
        self.shots.end();
        let conns = conns(part, self.clients);
        let world = lock(&part.world);
        let mut clients = Vec::with_capacity(self.clients);
        for (i, conn) in conns.iter().enumerate() {
            let now = conn_counters(part, &world, *conn);
            let t0 = self.t0[i];
            let mut row = ServerClient {
                client: i,
                down_bytes: now.down.saturating_sub(t0.down),
                down_wire_bytes: now.down_wire.saturating_sub(t0.down_wire),
                down_packets: now.packets.saturating_sub(t0.packets),
                down_lost: now.lost.saturating_sub(t0.lost),
                down_peak_window_bytes: self.peak_window[i],
                down_peak_wall_second_bytes: self.peak_wall[i],
                inputs_synthesized: now.synthesized.saturating_sub(t0.synthesized),
                inputs_late: now.late.saturating_sub(t0.late),
                travel_m: self.pawns[i].travel_m,
                turn_rad: self.pawns[i].turn_rad,
                pushed: self.pawns[i].pushed_ever,
                ..ServerClient::default()
            };
            if let Some(stats) = conn.and_then(|conn| lock(&part.replication).client_stats(conn)) {
                let named = |v: &[euc_replication::ByteCount]| {
                    v.iter()
                        .map(|c| (c.name.clone(), c.bytes))
                        .collect::<Vec<_>>()
                };
                row.relevant_entities = stats.relevant_entities;
                row.snapshot_bytes_per_s = stats.bytes_per_s;
                row.by_class = named(&stats.bytes_by_class);
                row.by_component = named(&stats.bytes_by_component);
            }
            clients.push(row);
        }
        drop(world);
        let mut sorted = self.tick_us.clone();
        sorted.sort_unstable();
        let (total0, threads0) = &self.os_dropped0;
        let (total, threads) = os_dropped(part);
        let refused = IoRefused::of(part).since(&self.refused0);
        let socket = lock(&part.endpoint).socket_info().map(|info| SocketRecord {
            backend: format!("{:?}", info.backend).to_lowercase(),
            io_threads: info.threads,
            recv_buffer_granted: Some(info.recv_buffer_granted),
            send_buffer_granted: Some(info.send_buffer_granted),
            os_dropped: total.map(|t| t.saturating_sub(total0.unwrap_or(0))),
            os_dropped_per_thread: threads
                .iter()
                .enumerate()
                .map(|(k, n)| {
                    n.map(|n| n.saturating_sub(threads0.get(k).copied().flatten().unwrap_or(0)))
                })
                .collect(),
            refused,
        });
        self.end = Some(ServerRecord {
            ticks: self.ticks,
            clients,
            windows: self.windows.clone(),
            confirmed_hits: self.confirmed_hits,
            anticheat: AntiCheatCounts::default(),
            tick_time: TickPercentiles {
                p50_us: percentile(&sorted, 50),
                p95_us: percentile(&sorted, 95),
                p99_us: percentile(&sorted, 99),
                samples: sorted.len(),
            },
            socket,
            obs_dropped_ticks: 0,
            relay: {
                let c = lock(&part.endpoint).counters();
                RelayCounters {
                    frames: c.relay_frames,
                    untrusted: c.relay_untrusted,
                    malformed: c.relay_malformed,
                    peer_changed: c.relay_peer_changed,
                }
            },
        });
    }

    /// The record: the window's totals with every verdict and synthesised input so far, and the
    /// anti-cheat counts and cases as they stand.
    pub fn record(&self) -> Option<ServerRecord> {
        let mut record = self.end.clone()?;
        for (i, row) in record.clients.iter_mut().enumerate() {
            row.verdicts = self.verdicts[i].iter().map(|(s, t)| (*s, *t)).collect();
            row.synthesized_at = self.synthesized_at[i].clone();
            row.path = self.shots.log(i);
            row.digests = self.digests[i].clone();
        }
        record.anticheat = self.counts.clone();
        if let Some((handle, _)) = &self.anticheat {
            record.anticheat.cases = handle
                .with_cases(|book| book.cases().count() as u64)
                .unwrap_or(0);
        }
        record.obs_dropped_ticks = self.obs_dropped;
        Some(record)
    }
}

// ---------- a client's prediction (NETC-28) ----------

/// Seconds from a client's first predicted tick in which a snap or a skip is start-up, reported
/// and not judged. In ticks it is this times the client's `tick_hz`.
pub const PREDICTION_WARMUP_SECONDS: u64 = 2;
/// A client that compared more states than this and none inside its history is stuck.
pub const PREDICTION_STUCK_COMPARED: u64 = 100;

wire_struct! {
    /// A client's prediction from its first predicted tick (from connect, not only the measured
    /// window) through the window's end, split at its warm-up (NETC-28). Before NETC-28 one
    /// snap to a too-old state made a client snap on every state for the rest of the session;
    /// this row fails that client.
    ///
    /// The counts of states are per entity: a server state that holds two predicted entities
    /// counts twice.
    pub struct PredictionRow {
        /// Predicted ticks, from the first.
        pub predicted_ticks: u64,
        /// The history ring's length in ticks.
        pub ring_ticks: u64,
        /// The warm-up in predicted ticks: [`PREDICTION_WARMUP_SECONDS`] at the client's tick
        /// rate.
        pub warmup_ticks: u64,
        pub compared: u64,
        /// Entity states compared inside the history: compared less the snapped ones.
        pub in_history: u64,
        pub too_old: u64,
        pub ahead: u64,
        /// Entity states skipped as from before the current history.
        pub before_history: u64,
        pub resyncs: u64,
        /// In the warm-up: snaps (too_old plus ahead) and skips (reported).
        pub start_snaps: u64,
        pub start_before_history: u64,
        /// After the warm-up, outside an excused window: predicted ticks and the entity states
        /// compared inside the history over them (judged: at least one for every two ticks).
        pub late_predicted_ticks: u64,
        pub late_in_history: u64,
        /// After the warm-up (judged).
        pub late_too_old: u64,
        pub late_ahead: u64,
        /// After the warm-up: skips (reported), and the ones taken when the history had already
        /// run a whole ring since it last began (judged: a skip is only for states in flight
        /// when the history began).
        pub late_before_history: u64,
        pub late_stale_skips: u64,
        pub late_resyncs: u64,
        /// After the warm-up, on ticks a scenario disturbed the link on purpose (the loopback
        /// spike): snaps, skips and resyncs there are reported, not judged.
        pub excused_snaps: u64,
        pub excused_before_history: u64,
        pub excused_resyncs: u64,
        /// The newest predicted tick at the excused window's first tick, and the one at which
        /// the client next compared a state inside its history after the window's last snap, or
        /// its last skip of a state older than the ring (NETC-45).
        pub excused_from_tick: Option<u64>,
        pub recovered_tick: Option<u64>,
        /// The predicted tick of the first judged snap or stale skip.
        pub first_bad_tick: Option<u64>,
        /// NETC-45: entity states older than the ring skipped, not snapped to, after a compare
        /// inside the history: in all, after the warm-up outside an excused window (reported)
        /// and inside one.
        pub too_old_skipped: u64,
        pub late_too_old_skipped: u64,
        pub excused_too_old_skipped: u64,
        /// Skip windows opened, the ones a compare inside the history closed, and the longest
        /// of those in predicted ticks.
        pub skip_windows: u64,
        pub skip_windows_recovered: u64,
        pub longest_skip_window_ticks: u64,
        /// Each recovered window's recovery: the newest predicted tick at the compare inside the
        /// history that closed it, the first [`PREDICTION_RECOVERIES_KEPT`] of them.
        pub skip_window_recoveries: Vec<u64>,
        /// After the warm-up: skips taken at or past their window's deadline, `ring_ticks`
        /// after its first skip (judged: the rule cannot take one).
        pub late_skips_past_deadline: u64,
    }
}

/// The skip windows' recoveries a [`PredictionRow`] lists (NETC-45).
pub const PREDICTION_RECOVERIES_KEPT: usize = 64;

impl PredictionRow {
    /// Why the row fails client `client`, or `None`.
    pub fn fault(&self, client: usize) -> Option<String> {
        let at = self.first_bad_tick.map_or(String::new(), |t| {
            format!(", the first at predicted tick {t}")
        });
        if self.predicted_ticks <= self.warmup_ticks {
            Some(format!(
                "client {client} predicted {} ticks, not past its {}-tick warm-up",
                self.predicted_ticks, self.warmup_ticks
            ))
        } else if self.late_too_old + self.late_ahead > 0 {
            Some(format!(
                "client {client} snapped to {} states older than its history and {} ahead of it after the {}-tick warm-up{at}",
                self.late_too_old, self.late_ahead, self.warmup_ticks,
            ))
        } else if self.compared > PREDICTION_STUCK_COMPARED && self.in_history == 0 {
            Some(format!(
                "client {client} compared {} server states and none inside its history",
                self.compared
            ))
        } else if 2 * self.late_in_history < self.late_predicted_ticks {
            Some(format!(
                "client {client} compared {} states inside its history over the {} ticks it predicted after the warm-up, under one for every two ticks",
                self.late_in_history, self.late_predicted_ticks
            ))
        } else if self.late_stale_skips > 0 {
            Some(format!(
                "client {client} skipped {} states as from before its history when the history had run a whole {}-tick ring{at}",
                self.late_stale_skips, self.ring_ticks
            ))
        } else if self.late_skips_past_deadline > 0 {
            Some(format!(
                "client {client} skipped {} states older than its history at or past their skip window's deadline, {} ticks after its first skip{at}",
                self.late_skips_past_deadline, self.ring_ticks
            ))
        } else {
            None
        }
    }
}

/// What a [`PredictionWatch`] reads from a client's prediction after one of its ticks.
#[derive(Clone, Debug)]
pub struct PredictionSample {
    pub stats: euc_netcode::PredictionStats,
    pub newest: Option<u64>,
    pub history_from: Option<u64>,
    pub ring_ticks: usize,
    pub tick_hz: u32,
    /// The open skip window (NETC-45): its first skip's newest tick and its deadline.
    pub skip_window: Option<(u64, u64)>,
}

impl PredictionSample {
    /// The sample from a client's prediction.
    pub fn of(p: &euc_netcode::PredictionClient) -> Self {
        Self {
            stats: p.stats().clone(),
            newest: p.newest_tick(),
            history_from: p.history_from(),
            ring_ticks: p.config().ring_ticks(),
            tick_hz: p.config().tick_hz,
            skip_window: p.skip_window(),
        }
    }
}

/// Builds a [`PredictionRow`] from a client's prediction totals, one observation a tick.
#[derive(Clone, Debug, Default)]
pub struct PredictionWatch {
    last: euc_netcode::PredictionStats,
    row: PredictionRow,
}

impl PredictionWatch {
    /// After one of the client's ticks: what its prediction holds, and whether a scenario
    /// disturbs its link on purpose on this tick.
    pub fn observe(&mut self, sample: &PredictionSample, excused: bool) {
        let PredictionSample {
            stats,
            newest,
            history_from,
            ring_ticks,
            tick_hz,
            skip_window,
        } = sample;
        let d = |now: u64, then: u64| now.saturating_sub(then);
        let too_old = d(stats.too_old, self.last.too_old);
        let ahead = d(stats.ahead, self.last.ahead);
        let skipped = d(stats.before_history, self.last.before_history);
        let resyncs = d(stats.resyncs, self.last.resyncs);
        let ticks = d(stats.predicted_ticks, self.last.predicted_ticks);
        let in_history = d(stats.compared, self.last.compared).saturating_sub(too_old + ahead);
        let skipped_old = d(stats.too_old_skipped, self.last.too_old_skipped);
        let recovered = d(
            stats.skip_windows_recovered,
            self.last.skip_windows_recovered,
        );
        let r = &mut self.row;
        r.predicted_ticks = stats.predicted_ticks;
        r.ring_ticks = *ring_ticks as u64;
        r.warmup_ticks = PREDICTION_WARMUP_SECONDS * u64::from(*tick_hz);
        r.compared = stats.compared;
        r.in_history = stats.compared.saturating_sub(stats.too_old + stats.ahead);
        r.too_old = stats.too_old;
        r.ahead = stats.ahead;
        r.before_history = stats.before_history;
        r.resyncs = stats.resyncs;
        r.too_old_skipped = stats.too_old_skipped;
        r.skip_windows = stats.skip_windows;
        r.skip_windows_recovered = stats.skip_windows_recovered;
        r.longest_skip_window_ticks = stats.longest_skip_window_ticks;
        if recovered > 0 && r.skip_window_recoveries.len() < PREDICTION_RECOVERIES_KEPT {
            r.skip_window_recoveries.extend(*newest);
        }
        if stats.predicted_ticks <= r.warmup_ticks {
            r.start_snaps += too_old + ahead;
            r.start_before_history += skipped;
        } else if excused {
            if r.excused_from_tick.is_none() {
                r.excused_from_tick = *newest;
            }
            r.excused_snaps += too_old + ahead;
            r.excused_before_history += skipped;
            r.excused_resyncs += resyncs;
            r.excused_too_old_skipped += skipped_old;
        } else {
            r.late_predicted_ticks += ticks;
            r.late_in_history += in_history;
            r.late_too_old += too_old;
            r.late_ahead += ahead;
            r.late_before_history += skipped;
            r.late_resyncs += resyncs;
            // A skip is for a state from before the history inside the ring's window, so one
            // taken a whole ring after the history began is wrong. The skips seen now were taken
            // on one of the ticks predicted since the last observation: the oldest of them is
            // the slack.
            let stale = skipped > 0
                && newest
                    .zip(*history_from)
                    .is_some_and(|(n, from)| n.saturating_sub(ticks) >= from + r.ring_ticks);
            if stale {
                r.late_stale_skips += skipped;
            }
            r.late_too_old_skipped += skipped_old;
            // NETC-45: a skip older than the ring is only inside its window, before the deadline
            // `ring_ticks` after the window's first skip. The skips seen now were taken on one
            // of the ticks predicted since the last observation, inside the window still open:
            // the oldest of them is the slack.
            let past_deadline = skipped_old > 0
                && newest
                    .zip(*skip_window)
                    .is_some_and(|(n, (_, until))| n.saturating_sub(ticks) >= until);
            if past_deadline {
                r.late_skips_past_deadline += skipped_old;
            }
            if r.first_bad_tick.is_none() && (too_old + ahead > 0 || stale || past_deadline) {
                r.first_bad_tick = *newest;
            }
        }
        // The recovery from an excused window: the first compare inside the history after its
        // last snap, or after its last skip of a state older than the ring (NETC-45).
        if r.excused_snaps + r.excused_too_old_skipped > 0 {
            if excused && too_old + ahead + skipped_old > 0 {
                r.recovered_tick = None;
            } else if r.recovered_tick.is_none() && in_history > 0 {
                r.recovered_tick = *newest;
            }
        }
        self.last = stats.clone();
    }

    pub fn row(&self) -> &PredictionRow {
        &self.row
    }
}

// ---------- a client ----------

wire_struct! {
    /// One of a client's own seconds (60 of its ticks) in the window.
    pub struct ClientSecond {
        pub up_bytes: u64,
        pub rollbacks: u64,
        pub resimulated_ticks: u64,
        pub corrections: u64,
        pub visible_snaps: u64,
        pub starved_frames: u64,
        pub shots: u64,
        /// Its transport's smoothed round trip at the second's end (VER-34's round-trip row).
        pub rtt_ms: f32,
    }
}

wire_struct! {
    /// One shot the client's prediction fired in the window, as [`ClientTrack::record`] paired it.
    pub struct ShotRow {
        pub seq: u32,
        /// The client's own tick it fired on, from the start of the window.
        pub fired: u64,
        /// The tick its prediction fired it on (the server's tick numbering).
        pub tick: u64,
        /// The server fired it and sent a verdict for it; `false` when the server never fired it.
        pub judged: bool,
        /// With no verdict: whether a synthesised input on the server was beside it.
        pub explained: bool,
        /// Its own ticks from firing until its fire event's hit confirm arrived (NETC-32);
        /// `None` when none did by the end, [`VERDICT_GIVE_UP`] ticks or more after firing.
        pub confirmed: Option<u64>,
    }
}

wire_struct! {
    /// Everything a client child kept, as its answer to `soak_records`.
    pub struct ClientRecord {
        pub client: usize,
        /// Its own ticks in the window.
        pub ticks: u64,
        pub unstable_ticks: u64,
        pub resyncs: u64,
        pub rtt_ms: f32,
        pub up_wire_bytes: u64,
        pub rollbacks: u64,
        pub resimulated_ticks: u64,
        pub corrections: u64,
        pub visible_snaps: u64,
        pub max_correction_m: f32,
        pub max_drawn_snap_m: f32,
        pub corrected_m: Vec<f32>,
        pub interp_frames: u64,
        pub interp_starved_frames: u64,
        /// Shots fired in the window that count: one fired in the last moments that has no
        /// verdict, or no hit confirm, by the window's end is not a shot of the run.
        pub shots: Vec<ShotRow>,
        pub seconds: Vec<ClientSecond>,
        /// Its socket's kernel drops over the window, where the platform counts them.
        pub os_dropped: Option<u64>,
        /// The tick its script started on (the server's tick numbering).
        pub script_start: Option<u64>,
        /// Its prediction from its first predicted tick through the window's end (NETC-28).
        pub prediction: PredictionRow,
        /// The input messages it sent (NETC-25, reported).
        pub sends: ClientSendLog,
        /// REPL-47's digests of the snapshots it decoded at sampled ticks in the window:
        /// `[tick, piece, digest, entities]` (VER-34), at most [`MAX_DIGESTS`].
        pub digests: Vec<[u64; 4]>,
        /// Its transport's packets sent and declared lost over the window (VER-34's loss row).
        pub up_packets: u64,
        pub up_declared_lost: u64,
        /// Its conditioner's datagrams offered and dropped over the window, each way: the
        /// link's own loss, which the loss row takes off the transport's.
        pub link_up_offered: u64,
        pub link_up_dropped: u64,
        pub link_down_offered: u64,
        pub link_down_dropped: u64,
    }
}

#[derive(Clone, Copy, Default)]
struct ClientCounters {
    up_wire: u64,
    up_packets: u64,
    up_lost: u64,
    link_up: (u64, u64),
    link_down: (u64, u64),
    rollbacks: u64,
    resimulated: u64,
    corrected: u64,
    resyncs: u64,
    interp_frames: u64,
    interp_starved: u64,
}

fn client_counters(client: &Client) -> ClientCounters {
    let mut c = ClientCounters::default();
    if let Some(stats) = lock(&client._endpoint)
        .connections()
        .find(|c| c.is_connected())
        .map(|c| c.stats().clone())
    {
        c.up_wire = stats.wire_bytes_sent;
        c.up_packets = stats.packets_sent;
        c.up_lost = stats.packets_lost;
    }
    if let Some((up, down)) = lock(&client._endpoint).link_stats() {
        c.link_up = (up.offered, link_dropped(&up));
        c.link_down = (down.offered, link_dropped(&down));
    }
    if let Some(p) = client.netcode.inspect(|p, _, _| p.stats().clone()) {
        c.rollbacks = p.rollbacks;
        c.resimulated = p.ticks_resimulated;
        c.corrected = p.rollbacks + p.too_old + p.ahead;
        c.resyncs = p.resyncs;
    }
    let world = lock(&client.world);
    if let Some(clock) = world.resource::<InterpolationClock>() {
        let s = clock.stats();
        c.interp_frames = s.frames;
        c.interp_starved = s.starved_frames;
    }
    c
}

/// Datagrams a conditioner dropped itself: its loss model, an outage, a full queue or one too
/// big for the link.
fn link_dropped(stats: &euc_transport::LinkStats) -> u64 {
    stats.lost + stats.outage_drops + stats.queue_drops + stats.too_big
}

/// The client's upstream datagrams its conditioner dropped so far.
fn up_lost(client: &Client) -> Option<u64> {
    lock(&client._endpoint).link_stats().map(|(up, _)| up.lost)
}

/// The client's transport's smoothed round trip now; 0 while it is not connected.
fn srtt_ms(client: &Client) -> f32 {
    lock(&client._endpoint)
        .connections()
        .find(|c| c.is_connected())
        .map_or(0.0, |c| c.stats().srtt_ms)
}

/// The client's upstream conditioner counts now.
fn link_up(client: &Client) -> Option<euc_transport::LinkStats> {
    lock(&client._endpoint).link_stats().map(|(up, _)| up)
}

/// The endpoint's clock in a UDP session, the wall clock (`NetClock::Wall`), in microseconds:
/// the clock its IO stamps each datagram's receive time with (NETC-25).
fn endpoint_now_us() -> u64 {
    euc_transport::NetInstant::now().as_micros()
}

/// The client's own predicted pawn.
fn own_pawn(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, (With<NetPawn>, With<euc_netcode::Predicted>)>()
        .iter(world)
        .next()
}

/// A client child's record keeping for `harness:soak`.
pub struct ClientTrack {
    snap_m: f64,
    measuring: bool,
    frame: u64,
    t0: ClientCounters,
    edge: ClientCounters,
    last_corrected: u64,
    second: ClientSecond,
    record: ClientRecord,
    shot_seq: Option<u32>,
    /// Shots fired: sequence to (own tick fired, predicted tick).
    fired: BTreeMap<u32, (u64, u64)>,
    /// Shots whose fire event's hit confirm arrived: sequence to its own tick then (NETC-32).
    confirmed: BTreeMap<u32, u64>,
    os_dropped0: Option<u64>,
    end_frame: Option<u64>,
    prediction: PredictionWatch,
    sends: ClientSendRecorder,
    up_lost0: Option<u64>,
    digests: Vec<[u64; 4]>,
    #[cfg_attr(not(feature = "digests"), allow(dead_code))]
    digest_taken: BTreeSet<(u64, u64)>,
}

impl ClientTrack {
    /// Client `index`'s track.
    pub fn new(index: usize) -> Self {
        Self {
            snap_m: f64::INFINITY,
            measuring: false,
            frame: 0,
            t0: ClientCounters::default(),
            edge: ClientCounters::default(),
            last_corrected: 0,
            second: ClientSecond::default(),
            record: ClientRecord {
                client: index,
                ..ClientRecord::default()
            },
            shot_seq: None,
            fired: BTreeMap::new(),
            confirmed: BTreeMap::new(),
            os_dropped0: None,
            end_frame: None,
            prediction: PredictionWatch::default(),
            sends: ClientSendRecorder::default(),
            up_lost0: None,
            digests: Vec::new(),
            digest_taken: BTreeSet::new(),
        }
    }

    pub fn measuring(&self) -> bool {
        self.measuring
    }

    /// Starts the window: every player's script restarts from server tick `script_start`, so
    /// partners keep one phase across processes, and an on-screen jump over `snap_m` counts as a
    /// visible snap.
    pub fn begin(&mut self, client: &Client, script_start: u64, snap_m: f64) {
        #[cfg(feature = "digests")]
        lock(&client.replication).set_digest_sampler(Some(DIGEST_SAMPLER));
        *lock(&client.start) = Some(script_start);
        self.snap_m = snap_m;
        self.t0 = client_counters(client);
        self.edge = self.t0;
        self.last_corrected = self.t0.corrected;
        self.os_dropped0 = lock(&client._endpoint)
            .socket_info()
            .and_then(|info| info.os_dropped);
        self.record.script_start = *lock(&client.start);
        self.sends.begin(&client.netcode, link_up(client));
        self.up_lost0 = up_lost(client);
        self.measuring = true;
    }

    /// After every one of its ticks. The weapon record is drained here: the soak reads the
    /// ticks its prediction ran this tick, re-simulated ones included.
    pub fn tick(&mut self, client: &Client) {
        #[cfg(feature = "digests")]
        if self.measuring {
            take_digests(
                lock(&client.replication).snapshot_digests(),
                &mut self.digests,
                &mut self.digest_taken,
            );
        }
        let weapons = std::mem::take(&mut *lock(&client.weapons));
        self.sends
            .tick(&client.netcode, link_up(client), Some(endpoint_now_us()));
        if self.end_frame.is_none() {
            // From the client's first tick, before the window too (NETC-28).
            if let Some(sample) = client.netcode.inspect(|p, _, _| PredictionSample::of(p)) {
                self.prediction.observe(&sample, false);
            }
        }
        if !self.measuring {
            return;
        }
        let frame = self.frame;
        let synced = client.netcode.clock_sync().is_some_and(|s| s.is_synced());
        let connected = lock(&client._endpoint)
            .connections()
            .any(|c| c.is_connected());
        let owns = own_pawn(&mut lock(&client.world)).is_some();
        if !connected || !synced || !owns {
            self.record.unstable_ticks += 1;
        }
        let corrected = client
            .netcode
            .inspect(|p, _, _| {
                let s = p.stats();
                s.rollbacks + s.too_old + s.ahead
            })
            .unwrap_or(self.last_corrected);
        if corrected > self.last_corrected {
            self.record.corrections += 1;
            self.second.corrections += 1;
            let (moved, drawn) = client
                .netcode
                .inspect(|p, _, _| {
                    let r = p.last_report();
                    (r.max_position_error_m, r.max_drawn_snap_m)
                })
                .unwrap_or((0.0, 0.0));
            self.record.max_correction_m = self.record.max_correction_m.max(moved);
            self.record.max_drawn_snap_m = self.record.max_drawn_snap_m.max(drawn);
            push_capped(&mut self.record.corrected_m, moved);
            if f64::from(drawn) > self.snap_m {
                self.record.visible_snaps += 1;
                self.second.visible_snaps += 1;
            }
        }
        self.last_corrected = corrected;
        // Shots: the shot counter each predicted tick left, in tick order.
        let counters: Vec<(u64, u32)> = weapons
            .iter()
            .filter_map(|(tick, (weapons, _))| weapons.first().map(|w| (*tick, w.shot_seq)))
            .collect();
        if let Some(&(_, seq)) = counters.last() {
            if let Some(prev) = self.shot_seq
                && seq > prev
                && seq - prev < 64
            {
                for s in prev..seq {
                    let shot_tick = counters
                        .iter()
                        .find(|&&(_, after)| after > s)
                        .map_or(0, |&(tick, _)| tick);
                    if self.fired.len() < MAX_ROWS {
                        self.fired.insert(s, (frame, shot_tick));
                        self.second.shots += 1;
                    }
                }
            }
            if self.shot_seq.is_none_or(|prev| seq > prev) {
                self.shot_seq = Some(seq);
            }
        }
        self.confirm(client, frame);
        self.frame += 1;
        self.record.ticks = self.frame;
        if self.frame.is_multiple_of(WINDOW_TICKS) {
            let now = client_counters(client);
            self.second.up_bytes = now.up_wire.saturating_sub(self.edge.up_wire);
            self.second.rollbacks = now.rollbacks.saturating_sub(self.edge.rollbacks);
            self.second.resimulated_ticks = now.resimulated.saturating_sub(self.edge.resimulated);
            self.second.starved_frames =
                now.interp_starved.saturating_sub(self.edge.interp_starved);
            self.second.rtt_ms = srtt_ms(client);
            self.edge = now;
            push_capped(&mut self.record.seconds, std::mem::take(&mut self.second));
        }
    }

    /// Notes the hit confirms that reached this client on its tick `frame` (NETC-32). A confirm
    /// names its fire event's first shot (low 8 bits); it settles every shot of that event.
    fn confirm(&mut self, client: &Client, frame: u64) {
        // Drained from the client's inbox, as a hit marker would (review M8): an event would be
        // gone by the end of a frame that ran two ticks.
        let confirms: Vec<euc_netcode::HitConfirmed> = lock(&client.world)
            .resource_mut::<euc_netcode::HitConfirmInbox>()
            .map(|inbox| inbox.drain().collect())
            .unwrap_or_default();
        for c in confirms {
            let first = self
                .fired
                .iter()
                .find(|(s, _)| **s as u8 == c.shot && !self.confirmed.contains_key(s))
                .map(|(_, &(_, tick))| tick);
            let Some(shot_tick) = first else { continue };
            let event: Vec<u32> = self
                .fired
                .iter()
                .filter(|(s, (_, tick))| *tick == shot_tick && !self.confirmed.contains_key(s))
                .map(|(s, _)| *s)
                .collect();
            for s in event {
                self.confirmed.insert(s, frame);
            }
        }
    }

    /// Ends the window: totals now, before anyone stands still.
    pub fn end(&mut self, client: &Client) {
        if !self.measuring {
            return;
        }
        self.measuring = false;
        self.end_frame = Some(self.frame);
        let now = client_counters(client);
        let t0 = self.t0;
        let r = &mut self.record;
        r.rtt_ms = srtt_ms(client);
        r.up_packets = now.up_packets.saturating_sub(t0.up_packets);
        r.up_declared_lost = now.up_lost.saturating_sub(t0.up_lost);
        r.link_up_offered = now.link_up.0.saturating_sub(t0.link_up.0);
        r.link_up_dropped = now.link_up.1.saturating_sub(t0.link_up.1);
        r.link_down_offered = now.link_down.0.saturating_sub(t0.link_down.0);
        r.link_down_dropped = now.link_down.1.saturating_sub(t0.link_down.1);
        r.resyncs = now.resyncs.saturating_sub(t0.resyncs);
        r.up_wire_bytes = now.up_wire.saturating_sub(t0.up_wire);
        r.rollbacks = now.rollbacks.saturating_sub(t0.rollbacks);
        r.resimulated_ticks = now.resimulated.saturating_sub(t0.resimulated);
        r.interp_frames = now.interp_frames.saturating_sub(t0.interp_frames);
        r.interp_starved_frames = now.interp_starved.saturating_sub(t0.interp_starved);
        r.os_dropped = lock(&client._endpoint)
            .socket_info()
            .and_then(|info| info.os_dropped)
            .map(|n| n.saturating_sub(self.os_dropped0.unwrap_or(0)));
        let lost = up_lost(client)
            .zip(self.up_lost0)
            .map(|(now, t0)| now.saturating_sub(t0));
        r.sends = self.sends.log(lost);
    }

    /// The record, with every shot paired with the server's `verdicts` for this client
    /// ((sequence, server tick)) and explained by the server's `synthesized_at` ticks.
    pub fn record(&self, verdicts: &[(u32, u64)], synthesized_at: &[u64]) -> ClientRecord {
        let verdicts: BTreeMap<u32, u64> = verdicts.iter().copied().collect();
        let end = self.end_frame.unwrap_or(self.frame);
        let mut record = self.record.clone();
        record.prediction = self.prediction.row().clone();
        record.digests = self.digests.clone();
        record.shots = pair_shots(
            &self.fired,
            end,
            |seq| verdicts.contains_key(&seq),
            |seq| self.confirmed.get(&seq).copied(),
            synthesized_at,
        );
        record
    }
}

/// Pairs each shot fired before `end` with the server's verdict and its hit confirm, as
/// VER-05's soak does, on one side's ticks:
/// - a verdict and a confirm by `end`: judged, with the ticks the confirm took;
/// - a verdict and no confirm by `end`: judged and unconfirmed when the shot was fired
///   [`VERDICT_GIVE_UP`] ticks or more before `end`, else not a shot of the run, left out
///   (#465 F3);
/// - no verdict for a shot fired within [`VERDICT_GIVE_UP`] ticks of `end`: left out;
/// - no verdict otherwise: never fired by the server, explained when a synthesised input on
///   the server was within [`UNFIRED_EXPLAINED_TICKS`] of the tick it was fired for.
///
/// `confirmed_at` is the own tick a shot's confirm arrived on. NETC-50 took out the heard-tick
/// proxy this pairing used before the confirms.
pub fn pair_shots(
    fired: &BTreeMap<u32, (u64, u64)>,
    end: u64,
    has_verdict: impl Fn(u32) -> bool,
    confirmed_at: impl Fn(u32) -> Option<u64>,
    synthesized_at: &[u64],
) -> Vec<ShotRow> {
    let mut out = Vec::new();
    for (&seq, &(at, shot_tick)) in fired {
        if at > end {
            continue;
        }
        let row = |judged, explained, confirmed| ShotRow {
            seq,
            fired: at,
            tick: shot_tick,
            judged,
            explained,
            confirmed,
        };
        if has_verdict(seq) {
            match confirmed_at(seq) {
                Some(c) if c <= end => out.push(row(true, false, Some(c.saturating_sub(at)))),
                _ if end - at >= VERDICT_GIVE_UP => out.push(row(true, false, None)),
                _ => {}
            }
        } else if end - at >= VERDICT_GIVE_UP {
            let explained = synthesized_at
                .iter()
                .any(|s| s.abs_diff(shot_tick) <= UNFIRED_EXPLAINED_TICKS);
            out.push(row(false, explained, None));
        }
    }
    out
}

/// Every player's feet in `world` (pawns with [`NetPawn`]), for the end-state comparison.
pub fn pawn_feet(world: &mut World) -> Vec<[f64; 3]> {
    world
        .query_filtered::<&WorldTransform, With<NetPawn>>()
        .iter(world)
        .map(|t| [t.position.0.x, t.position.0.y, t.position.0.z])
        .collect()
}

/// The worst distance from a server player to the nearest player a client has; infinity when
/// the client has a different number of players.
pub fn end_distance(server: &[[f64; 3]], client: &[[f64; 3]]) -> f64 {
    if server.len() != client.len() {
        return f64::INFINITY;
    }
    server
        .iter()
        .map(|s| {
            client
                .iter()
                .map(|c| distance(*s, *c))
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0.0, f64::max)
}

// ---------- record lines ----------

/// Items of one list a record line carries, at most.
pub const ITEMS_PER_LINE: usize = 500;
/// The JSON a record line's items may take, about: every line stays well below
/// [`crate::udp::MAX_RECORD_LINE_BYTES`]. An item over it goes alone on its line.
pub const LINE_ITEM_BYTES: usize = 96 * 1024;

/// `items` in parts of at most [`ITEMS_PER_LINE`] items and about [`LINE_ITEM_BYTES`] bytes.
fn parts(items: Vec<Value>) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    let (mut part, mut bytes) = (Vec::new(), 0);
    for item in items {
        let size = item.to_string().len();
        if !part.is_empty() && (part.len() >= ITEMS_PER_LINE || bytes + size > LINE_ITEM_BYTES) {
            out.push(std::mem::take(&mut part));
            bytes = 0;
        }
        bytes += size;
        part.push(item);
    }
    if !part.is_empty() {
        out.push(part);
    }
    out
}

/// A record as the lines a child writes (L6): its head, with the long lists `lists` taken out,
/// then each list in parts ([`ITEMS_PER_LINE`], [`LINE_ITEM_BYTES`]).
pub fn to_lines(record: &impl Wire, lists: &[&str]) -> Vec<Value> {
    let mut head = record.to_json();
    let mut lines = Vec::new();
    for &list in lists {
        let items = head
            .as_object_mut()
            .and_then(|o| o.remove(list))
            .and_then(|v| match v {
                Value::Array(items) => Some(items),
                _ => None,
            })
            .unwrap_or_default();
        for chunk in parts(items) {
            lines.push(json!({ "list": list, "items": chunk }));
        }
    }
    lines.insert(0, json!({ "head": head, "lists": lists }));
    lines
}

/// Detector rows as record lines: `{"obs": [row, ...]}` in parts.
pub fn obs_lines(rows: &[ObsRow]) -> Vec<Value> {
    parts(rows.iter().map(Wire::to_json).collect())
        .into_iter()
        .map(|chunk| json!({ "obs": chunk }))
        .collect()
}

/// The rows [`obs_lines`] wrote; `None` when a line is not one.
pub fn obs_from_lines(lines: &[Value]) -> Option<Vec<ObsRow>> {
    let mut rows = Vec::new();
    for line in lines {
        for row in line.get("obs")?.as_array()? {
            rows.push(ObsRow::from_json(row)?);
        }
    }
    Some(rows)
}

/// The record [`to_lines`] wrote, read back; `None` when the lines are not one.
pub fn from_lines<T: Wire>(lines: &[Value]) -> Option<T> {
    let (first, rest) = lines.split_first()?;
    let mut head = first.get("head")?.clone();
    let object = head.as_object_mut()?;
    for list in first.get("lists")?.as_array()? {
        object.insert(list.as_str()?.to_string(), Value::Array(Vec::new()));
    }
    for part in rest {
        let list = part.get("list")?.as_str()?;
        let Value::Array(items) = object.get_mut(list)? else {
            return None;
        };
        items.extend(part.get("items")?.as_array()?.iter().cloned());
    }
    T::from_json(&head)
}

/// The long lists of a [`ServerRecord`]: one client a line, and the windows.
pub const SERVER_LISTS: [&str; 2] = ["clients", "windows"];
/// The long lists of a [`ClientRecord`].
pub const CLIENT_LISTS: [&str; 4] = ["shots", "corrected_m", "seconds", "digests"];

/// The most digests a side keeps for one client (VER-34): an hour at one sample a second, two
/// messages a sample.
pub const MAX_DIGESTS: usize = 7200;

/// Every side samples REPL-47's snapshot digests once a second in the window (VER-34), in a
/// build with this crate's `digests` feature: the session children and the browser page, never
/// `net-soak`, whose tree keeps replication's `tools` off (L4/L8).
#[cfg(feature = "digests")]
pub const DIGEST_SAMPLER: euc_replication::DigestSampler = euc_replication::DigestSampler {
    every_ticks: DIGEST_EVERY_TICKS,
};

/// The digest sampler's period, in ticks, which the host's floor on sampled ticks reads.
pub const DIGEST_EVERY_TICKS: u64 = 60;

/// Moves the digests in `ring` not taken before into `into`, as `[tick, piece, digest,
/// entities]`, up to [`MAX_DIGESTS`]. They are keyed by (tick, piece): a client decodes a tick's
/// pieces as their datagrams arrive, so a later piece of a tick already seen is still taken
/// (#1044 review C3). `taken` keeps only the keys still in the ring, so it stays as small.
#[cfg(feature = "digests")]
fn take_digests<'a>(
    ring: impl Iterator<Item = &'a euc_replication::SnapshotDigest>,
    into: &mut Vec<[u64; 4]>,
    taken: &mut BTreeSet<(u64, u64)>,
) {
    let mut held = BTreeSet::new();
    for d in ring {
        let key = (d.tick, d.piece);
        held.insert(key);
        if taken.contains(&key) {
            continue;
        }
        if into.len() < MAX_DIGESTS {
            into.push([d.tick, d.piece, d.digest, u64::from(d.entities)]);
        }
        taken.insert(key);
    }
    taken.retain(|key| held.contains(key));
}

/// The wall clock, for a client's per-wall-second rows (C9). Nothing simulated reads it: the
/// rows only say how the session looked from outside, second by second.
#[allow(clippy::disallowed_methods)]
fn wall_now() -> Instant {
    Instant::now()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1044 review C3: a later piece of a tick already taken is still taken, nothing is taken
    /// twice, and keys that left the ring are forgotten.
    #[cfg(feature = "digests")]
    #[test]
    fn digests_are_taken_by_tick_and_piece() {
        use euc_replication::SnapshotDigest;
        use euc_transport::ConnectionId;
        let d = |tick, piece| SnapshotDigest {
            tick,
            piece,
            connection: ConnectionId(1),
            digest: tick * 10 + piece,
            entities: 3,
        };
        let mut into = Vec::new();
        let mut taken = BTreeSet::new();
        take_digests([d(60, 0)].iter(), &mut into, &mut taken);
        // Piece 1 of tick 60 decodes a frame later, beside tick 120's first piece.
        take_digests(
            [d(60, 0), d(60, 1), d(120, 0)].iter(),
            &mut into,
            &mut taken,
        );
        take_digests(
            [d(60, 1), d(120, 0), d(120, 1)].iter(),
            &mut into,
            &mut taken,
        );
        let keys: Vec<(u64, u64)> = into.iter().map(|r| (r[0], r[1])).collect();
        assert_eq!(keys, [(60, 0), (60, 1), (120, 0), (120, 1)]);
        assert_eq!(into[1], [60, 1, 601, 3]);
        assert_eq!(taken.len(), 3, "(60, 0) left the ring and is forgotten");
    }

    /// A client predicting one tick an observation and comparing one state a tick, its
    /// history begun at `from`: `skips` states skipped at predicted tick `newest`.
    struct Feed {
        watch: PredictionWatch,
        stats: euc_netcode::PredictionStats,
        from: u64,
        /// The open skip window (NETC-45).
        window: Option<(u64, u64)>,
    }

    impl Feed {
        fn new() -> Self {
            Self {
                watch: PredictionWatch::default(),
                stats: euc_netcode::PredictionStats::default(),
                from: 1,
                window: None,
            }
        }

        fn tick(&mut self, compared: u64, skips: u64, snaps: u64, excused: bool) {
            let st = &mut self.stats;
            st.predicted_ticks += 1;
            st.compared += compared + snaps;
            st.too_old += snaps;
            st.before_history += skips;
            self.watch.observe(
                &PredictionSample {
                    stats: st.clone(),
                    newest: Some(st.predicted_ticks),
                    history_from: Some(self.from),
                    ring_ticks: 16,
                    tick_hz: 60,
                    skip_window: self.window,
                },
                excused,
            );
        }

        /// NETC-45: one tick that compares `compared` states inside the history and skips `old`
        /// states older than the ring, opening a skip window of 16 ticks at the first skip and
        /// closing it, recovered, at the next compare. As in a client, the reconcile runs at the
        /// newest tick before the tick predicted.
        fn tick_old(&mut self, compared: u64, old: u64, excused: bool) {
            let newest = self.stats.predicted_ticks;
            if old > 0 && self.window.is_none() {
                self.window = Some((newest, newest + 16));
                self.stats.skip_windows += 1;
            }
            self.stats.too_old_skipped += old;
            if compared > 0
                && let Some((from, _)) = self.window.take()
            {
                self.stats.skip_windows_recovered += 1;
                self.stats.longest_skip_window_ticks =
                    self.stats.longest_skip_window_ticks.max(newest - from);
            }
            self.tick(compared, 0, 0, excused);
        }

        fn row(&self) -> &PredictionRow {
            self.watch.row()
        }
    }

    /// NETC-28 P1, P2 and P7: the warm-up is two seconds of the client's tick rate; after it a
    /// skip within a ring of the history's start passes and one past it fails; under one
    /// compare inside the history for two ticks fails; and a client that never got past the
    /// warm-up fails.
    #[test]
    fn the_prediction_row_judges_skips_against_the_history_start_and_a_floor() {
        let mut f = Feed::new();
        for _ in 0..200 {
            f.tick(1, 0, 0, false);
        }
        assert_eq!(f.row().warmup_ticks, 120);
        assert_eq!(f.row().late_predicted_ticks, 80);
        assert_eq!(f.row().fault(0), None, "{:?}", f.row());
        // A restart (a resync) at tick 201: skips in the next ring are states in flight.
        f.from = 201;
        for _ in 0..10 {
            f.tick(0, 1, 0, false);
        }
        assert_eq!(f.row().fault(0), None, "{:?}", f.row());
        for _ in 0..30 {
            f.tick(1, 0, 0, false);
        }
        // A whole ring after the start: a skip is wrong.
        f.tick(1, 1, 0, false);
        let why = f.row().fault(0).unwrap();
        assert!(why.contains("ring") && why.contains("tick 241"), "{why}");
        // The floor: half the late ticks compare nothing.
        let mut f = Feed::new();
        for k in 0..400 {
            f.tick(k % 3 % 2, 0, 0, false);
        }
        assert!(f.row().fault(0).unwrap().contains("one for every two"));
        // Never past the warm-up.
        let mut f = Feed::new();
        for _ in 0..120 {
            f.tick(1, 0, 0, false);
        }
        assert!(f.row().fault(0).unwrap().contains("warm-up"));
    }

    /// NETC-28 P3: an excused window records its first predicted tick and the client's
    /// recovery, the first compare inside the history after the window's last snap.
    #[test]
    fn the_prediction_row_records_the_recovery_from_an_excused_window() {
        let mut f = Feed::new();
        for _ in 0..150 {
            f.tick(1, 0, 0, false);
        }
        f.tick(1, 0, 0, true);
        f.tick(0, 0, 2, true);
        f.tick(1, 0, 0, true);
        f.tick(0, 0, 1, true);
        f.tick(0, 3, 0, true);
        assert_eq!(f.row().recovered_tick, None);
        f.tick(1, 0, 0, true);
        let r = f.row();
        assert_eq!(
            (r.excused_from_tick, r.recovered_tick),
            (Some(151), Some(156))
        );
        assert_eq!((r.excused_snaps, r.excused_before_history), (3, 3));
        assert_eq!(r.fault(0), None, "{r:?}");
        // NETC-45: an excused window with no snap, only states older than the ring skipped:
        // the recovery is the first compare inside the history after its last skip.
        let mut f = Feed::new();
        for _ in 0..150 {
            f.tick(1, 0, 0, false);
        }
        f.tick_old(1, 0, true);
        f.tick_old(0, 2, true);
        f.tick_old(0, 0, true);
        f.tick_old(0, 1, true);
        assert_eq!(f.row().recovered_tick, None);
        f.tick_old(1, 0, true);
        let r = f.row();
        assert_eq!(
            (r.excused_from_tick, r.recovered_tick),
            (Some(151), Some(155))
        );
        assert_eq!(
            (
                r.excused_snaps,
                r.excused_too_old_skipped,
                r.too_old_skipped
            ),
            (0, 3, 3)
        );
        assert_eq!(
            (
                r.skip_windows,
                r.skip_windows_recovered,
                r.longest_skip_window_ticks
            ),
            (1, 1, 3)
        );
        assert_eq!(r.skip_window_recoveries, vec![155]);
        assert_eq!(r.fault(0), None, "{r:?}");
    }

    /// NETC-45: after the warm-up, skips of states older than the ring inside their window are
    /// reported and pass; one taken at or past the window's deadline fails the row.
    #[test]
    fn the_prediction_row_judges_a_skip_past_its_window_s_deadline() {
        let mut f = Feed::new();
        for _ in 0..150 {
            f.tick(1, 0, 0, false);
        }
        // A window opened by a reconcile at newest tick 150 closes 16 ticks later, at 166:
        // skips by the reconciles at 150 to 165 are inside. Each is seen a tick later.
        f.tick_old(0, 1, false);
        for _ in 0..14 {
            f.tick_old(0, 1, false);
        }
        f.tick_old(0, 1, false);
        assert_eq!(f.row().late_too_old_skipped, 16);
        assert_eq!(f.row().fault(0), None, "{:?}", f.row());
        f.tick_old(0, 1, false);
        let r = f.row();
        assert_eq!(r.late_skips_past_deadline, 1, "{r:?}");
        let why = r.fault(0).unwrap();
        assert!(
            why.contains("deadline") && why.contains("tick 167"),
            "{why}"
        );
    }

    fn fired(rows: &[(u32, u64, u64)]) -> BTreeMap<u32, (u64, u64)> {
        rows.iter().map(|&(s, f, t)| (s, (f, t))).collect()
    }

    #[test]
    fn a_confirmed_shot_counts_the_ticks_its_confirm_took() {
        let shots = pair_shots(&fired(&[(0, 10, 100)]), 1000, |_| true, |_| Some(20), &[]);
        assert_eq!(
            shots,
            vec![ShotRow {
                seq: 0,
                fired: 10,
                tick: 100,
                judged: true,
                explained: false,
                confirmed: Some(10),
            }]
        );
    }

    /// #465 F3, NETC-32: a shot the server judged whose confirm had not arrived by the end
    /// counts as judged and unconfirmed when it was fired long enough before the end; it is
    /// never dropped.
    #[test]
    fn a_judged_shot_with_no_confirm_is_unconfirmed() {
        let shots = pair_shots(&fired(&[(0, 800, 0)]), 1000, |_| true, |_| None, &[]);
        assert_eq!(
            shots,
            vec![ShotRow {
                seq: 0,
                fired: 800,
                tick: 0,
                judged: true,
                explained: false,
                confirmed: None,
            }]
        );
        // Confirmed only after the end, still long after firing: unconfirmed too.
        let shots = pair_shots(&fired(&[(0, 800, 0)]), 1000, |_| true, |_| Some(1001), &[]);
        assert_eq!((shots[0].judged, shots[0].confirmed), (true, None));
    }

    #[test]
    fn a_shot_in_the_last_moments_is_not_a_shot_of_the_run() {
        // No verdict yet, fired within the give-up of the end.
        let shots = pair_shots(&fired(&[(0, 950, 0)]), 1000, |_| false, |_| None, &[]);
        assert!(shots.is_empty());
        // A judged shot whose confirm came only after the end.
        let shots = pair_shots(&fired(&[(0, 990, 0)]), 1000, |_| true, |_| Some(1001), &[]);
        assert!(shots.is_empty());
    }

    #[test]
    fn an_unfired_shot_is_explained_only_by_a_synthesised_input_beside_it() {
        let shots = pair_shots(
            &fired(&[(0, 10, 100), (1, 20, 200)]),
            1000,
            |_| false,
            |_| None,
            &[104, 300],
        );
        assert_eq!(shots.len(), 2);
        assert!(shots[0].explained);
        assert!(!shots[1].explained);
        assert!(shots.iter().all(|s| !s.judged && s.confirmed.is_none()));
    }

    #[test]
    fn a_record_crosses_as_lines_and_reads_back() {
        let record = ClientRecord {
            client: 3,
            ticks: 36_000,
            shots: (0..1234)
                .map(|seq| ShotRow {
                    seq,
                    fired: u64::from(seq) * 20,
                    tick: u64::from(seq) * 20 + 5,
                    judged: true,
                    explained: false,
                    confirmed: Some(10),
                })
                .collect(),
            corrected_m: vec![0.25; 777],
            os_dropped: Some(0),
            ..ClientRecord::default()
        };
        let lines = to_lines(&record, &CLIENT_LISTS);
        // The head, three lines of shots and two of corrections.
        assert_eq!(lines.len(), 6);
        assert!(lines.iter().all(|l| l.to_string().len() < 64 * 1024));
        assert_eq!(from_lines::<ClientRecord>(&lines), Some(record));
        assert_eq!(from_lines::<ClientRecord>(&lines[1..]), None);
    }

    #[test]
    fn a_large_server_record_splits_by_size_and_detector_rows_cross() {
        // 16 clients of ten minutes' verdicts: far over one line's bound together.
        let client = ServerClient {
            verdicts: (0..6000).map(|s| (s, u64::from(s) * 6)).collect(),
            synthesized_at: (0..2000).collect(),
            ..ServerClient::default()
        };
        let record = ServerRecord {
            clients: vec![client; 16],
            windows: vec![ServerWindow::default(); 600],
            ..ServerRecord::default()
        };
        let lines = to_lines(&record, &SERVER_LISTS);
        let longest = lines.iter().map(|l| l.to_string().len()).max().unwrap();
        assert!(longest < crate::udp::MAX_RECORD_LINE_BYTES, "{longest}");
        assert_eq!(from_lines::<ServerRecord>(&lines), Some(record));
        let rows: Vec<ObsRow> = (0..1200)
            .map(|tick| ObsRow {
                tick,
                feet_mm: vec![[1, -2, 3]; 16],
            })
            .collect();
        let lines = obs_lines(&rows);
        assert!(lines.len() > 1);
        assert_eq!(obs_from_lines(&lines), Some(rows));
        assert_eq!(obs_from_lines(&[json!({ "head": 1 })]), None);
    }

    #[test]
    fn the_end_distance_is_the_worst_nearest_player() {
        let server = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        assert_eq!(
            end_distance(&server, &[[10.0, 0.0, 0.0], [0.0, 0.0, 0.5]]),
            0.5
        );
        assert!(end_distance(&server, &[[0.0, 0.0, 0.0]]).is_infinite());
    }
}
