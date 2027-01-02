//! [`ServerUdpIo`]: a server's UDP sockets on network IO threads (TRAN-02).

use std::hash::BuildHasher;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use euc_platform::{open_udp, reuse_port_balances, DatagramBuf, PlatformUdp, UdpOptions};

use crate::config::{resolve_io_threads, DSCP_EF};
use crate::io::{DatagramIo, SocketInfo};
use crate::wire::MAX_DATAGRAM;
use crate::{IoBackend, NetInstant, TransportConfig, TransportError};

/// Datagrams an IO thread receives per OS call, and datagrams sent per batch.
const IO_BATCH: usize = 64;
/// The fewest preallocated `MAX_DATAGRAM` slots per IO thread: its receive batch and an inbox of
/// 960. 1.5 MB per thread. [`io_slots`] sizes a server's threads from its connections (TRAN-19).
pub const IO_SLOTS: usize = 1024;
/// The most preallocated slots per IO thread (TRAN-19): 12.3 MB per thread, 49 MB at four.
pub const MAX_IO_SLOTS: usize = 8192;
/// The inbox that TRAN-17's per-source burst and TRAN-18's unconfirmed share are fractions of. A
/// larger inbox adds room for connected peers only, so a flood costs the endpoint no more.
const BASE_INBOX: usize = IO_SLOTS - IO_BATCH;
/// How long an IO thread waits for a datagram before it looks at its stop flag. A constant, not
/// a setting: it bounds how long dropping the IO blocks.
const IO_WAIT: Duration = Duration::from_millis(50);
/// How often an IO thread reads its socket's kernel drop count, so the count's 32-bit wrap is
/// never missed (TRAN-27).
const OS_SAMPLE_EVERY: Duration = Duration::from_secs(1);
/// An IO thread logs a socket error at most this often.
const WARN_EVERY: Duration = Duration::from_secs(1);
/// Sources each IO thread's budget table tracks (TRAN-17): fixed at thread start, so it never
/// allocates. A source idle for [`SOURCE_IDLE`] gives up its entry.
const SOURCE_SLOTS: usize = 4096;
/// Entries a source may land in from its hash, in a row.
const SOURCE_PROBES: usize = 8;
/// How long a source's entry is kept without a datagram (NAT rebinding leaves old ones idle).
const SOURCE_IDLE: Duration = Duration::from_secs(2);

/// One source's token bucket on an IO thread.
#[derive(Clone, Copy)]
struct SourceEntry {
    from: SocketAddr,
    tokens: f64,
    last: Instant,
}

/// TRAN-17's amendment to TRAN-02 (reviews/tran17-plan-review.md): a token bucket per exact
/// source address (IP and port) on an IO thread, at twice `net.recv_datagrams_per_s`, with no
/// MNP parsing. It only catches gross floods: an honest client sends at most half of it. Its
/// drops count in `io_source_drops`, which never reaches a connection, a ban or anti-cheat. No
/// source is admitted without an entry: when every slot of its probe window holds an active
/// source, the one seen least recently gives way (batch 14 done sweep, PR #550 A-P2). A
/// flooding source refreshes its entry with every datagram, so it is the freshest in its
/// window and keeps its budget; an evicted source comes back with a full bucket less one.
struct SourceBudget {
    entries: Box<[Option<SourceEntry>]>,
    per_s: f64,
    burst: f64,
}

impl SourceBudget {
    fn new(per_s: u32, burst: u32) -> Self {
        Self {
            entries: vec![None; SOURCE_SLOTS].into_boxed_slice(),
            per_s: f64::from(per_s),
            burst: f64::from(burst.max(1)),
        }
    }

    /// Whether a datagram from `from`, received at `at`, may go to the inbox. `key` is
    /// [`source_key`] of `from` under the IO's hasher, random at bind, so no client can compute
    /// which entries its ports land in and aim them at the fail-open path (batch 14 done sweep,
    /// A5.1). The probe wraps, so a key near `u64::MAX` cannot overflow it.
    fn admit(&mut self, key: u64, from: SocketAddr, at: Instant) -> bool {
        let start = key as usize;
        let mut free = None;
        // The active entry seen least recently, taken over when the window has no free slot.
        let mut oldest: Option<(usize, Instant)> = None;
        for i in 0..SOURCE_PROBES {
            let slot = start.wrapping_add(i) % SOURCE_SLOTS;
            match &mut self.entries[slot] {
                Some(e) if e.from == from => {
                    let elapsed = at.saturating_duration_since(e.last).as_secs_f64();
                    e.tokens = (e.tokens + elapsed * self.per_s).min(self.burst);
                    e.last = e.last.max(at);
                    if e.tokens >= 1.0 {
                        e.tokens -= 1.0;
                        return true;
                    }
                    return false;
                }
                Some(e) if at.saturating_duration_since(e.last) >= SOURCE_IDLE => {
                    free.get_or_insert(slot);
                }
                Some(e) => {
                    if oldest.is_none_or(|(_, last)| e.last < last) {
                        oldest = Some((slot, e.last));
                    }
                }
                None => {
                    free.get_or_insert(slot);
                }
            }
        }
        let slot = free
            .or(oldest.map(|(slot, _)| slot))
            .expect("a window of SOURCE_PROBES slots");
        self.entries[slot] = Some(SourceEntry {
            from,
            tokens: self.burst - 1.0,
            last: at,
        });
        true
    }
}

/// The IO's keyed hash, with a key random at bind so a source cannot aim collisions. It only
/// makes lookup keys and nothing iterates by it, so its randomness changes no result.
#[allow(clippy::disallowed_types)]
type KeyedHash = std::hash::RandomState;

/// A source's key for the confirmed set: its address under the IO's keyed hash (TRAN-18). A
/// collision only grants priority, and the key, random at bind, keeps it from being aimed.
fn source_key(hasher: &KeyedHash, from: SocketAddr) -> u64 {
    hasher.hash_one((from.ip(), from.port()))
}

/// An IP's key for the unconfirmed budget: IPv4 exact, IPv6 by its /64 (TRAN-14's rule), under
/// the IO's keyed hash.
fn ip_key(hasher: &KeyedHash, ip: IpAddr) -> u64 {
    match ip {
        IpAddr::V4(v4) => hasher.hash_one((4u8, v4.octets())),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => hasher.hash_one((4u8, v4.octets())),
            None => {
                let o = v6.octets();
                hasher.hash_one((6u8, [o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]]))
            }
        },
    }
}

/// One IP's token bucket on an IO thread.
#[derive(Clone, Copy)]
struct IpEntry {
    key: u64,
    tokens: f64,
    last: Instant,
}

/// TRAN-18's aggregate budget for sources with no confirmed connection, per IP (IPv6 by /64):
/// `net.io_unconfirmed_ip_per_s` with a burst of `net.io_unconfirmed_ip_burst`, clamped to a
/// quarter of the inbox's unconfirmed share. Keyed like [`source_key`], so an attacker cannot
/// aim collisions at the fail-open path. A table full of active IPs admits the datagram (fail
/// open), as [`SourceBudget`] does; the unconfirmed share still bounds what it queues.
struct IpBudget {
    entries: Box<[Option<IpEntry>]>,
    per_s: f64,
    burst: f64,
}

impl IpBudget {
    fn new(per_s: u32, burst: u32) -> Self {
        Self {
            entries: vec![None; SOURCE_SLOTS].into_boxed_slice(),
            per_s: f64::from(per_s),
            burst: f64::from(burst.max(1)),
        }
    }

    /// Whether a datagram from the IP keyed `key`, received at `at`, may go on.
    fn admit(&mut self, key: u64, at: Instant) -> bool {
        let start = key as usize;
        let mut free = None;
        for i in 0..SOURCE_PROBES {
            let slot = start.wrapping_add(i) % SOURCE_SLOTS;
            match &mut self.entries[slot] {
                Some(e) if e.key == key => {
                    let elapsed = at.saturating_duration_since(e.last).as_secs_f64();
                    e.tokens = (e.tokens + elapsed * self.per_s).min(self.burst);
                    e.last = e.last.max(at);
                    if e.tokens >= 1.0 {
                        e.tokens -= 1.0;
                        return true;
                    }
                    return false;
                }
                Some(e) if at.saturating_duration_since(e.last) >= SOURCE_IDLE => {
                    free.get_or_insert(slot);
                }
                Some(_) => {}
                None => {
                    free.get_or_insert(slot);
                }
            }
        }
        if let Some(slot) = free {
            self.entries[slot] = Some(IpEntry {
                key,
                tokens: self.burst - 1.0,
                last: at,
            });
        }
        true
    }
}

/// The confirmed set as the endpoint publishes it (TRAN-18): the sorted [`source_key`]s of its
/// `Connected` and `Disconnecting` connections. Addresses only, flowing one way. The endpoint
/// swaps a new table in with `try_lock` and never waits; an IO thread copies it under the lock
/// when `generation` moved, before it admits a batch.
struct Confirmed {
    table: Mutex<Vec<u64>>,
    generation: AtomicU64,
}

/// An IO thread's copy of the confirmed set.
struct ConfirmedView {
    shared: Arc<Confirmed>,
    keys: Vec<u64>,
    generation: u64,
}

impl ConfirmedView {
    fn new(shared: Arc<Confirmed>, capacity: usize) -> Self {
        Self {
            shared,
            keys: Vec::with_capacity(capacity),
            generation: 0,
        }
    }

    /// Copies the published set if it changed since the last copy. A sorted array, so a lookup
    /// never misses an inserted key.
    fn refresh(&mut self) {
        if self.shared.generation.load(Ordering::Acquire) == self.generation {
            return;
        }
        let table = self.shared.table.lock().unwrap_or_else(|p| p.into_inner());
        self.keys.clear();
        self.keys.extend_from_slice(&table);
        // Read under the lock: the endpoint bumps it while it holds the lock.
        self.generation = self.shared.generation.load(Ordering::Acquire);
    }

    fn contains(&self, key: u64) -> bool {
        self.keys.binary_search(&key).is_ok()
    }
}

/// What an IO thread decides each datagram by (TRAN-17 and TRAN-18).
struct Admission {
    source: SourceBudget,
    ip: IpBudget,
    confirmed: ConfirmedView,
    hasher: KeyedHash,
    /// The trusted WebTransport gateways, canonical (TRAN-35). A source on one of them is one
    /// browser session, so its unconfirmed budget keys on the exact source, not the IP every
    /// relayed player shares (reviews/tran35-relay-framing-ruling.md C4). Nothing is parsed.
    trusted: Arc<[IpAddr]>,
}

impl Admission {
    /// The unconfirmed budget's key for `from`: its IP ([`ip_key`]), or for a trusted gateway's
    /// session, its exact source under a tag of its own.
    fn unconfirmed_key(&self, from: SocketAddr) -> u64 {
        let ip = crate::relay::canonical_ip(from.ip());
        if !self.trusted.is_empty() && self.trusted.contains(&ip) {
            self.hasher.hash_one((7u8, ip, from.port()))
        } else {
            ip_key(&self.hasher, from.ip())
        }
    }

    /// A datagram from `from` at `at` against its source's budget: whether it goes on, and the
    /// source's keyed [`source_key`], which the confirmed set looks up too.
    fn source(&mut self, from: SocketAddr, at: Instant) -> (bool, u64) {
        let key = source_key(&self.hasher, from);
        (self.source.admit(key, from, at), key)
    }
}

/// The slots an inbox moves between its IO thread and the endpoint.
struct Queues {
    /// Received datagrams, oldest first, waiting for the endpoint.
    filled: Vec<DatagramBuf>,
    /// Empty slots the IO thread swaps in for the ones it fills.
    free: Vec<DatagramBuf>,
    /// When each slot in `filled` was received, in step with it (TRAN-15): the IO thread's
    /// monotonic clock, read once per `poll_datagrams` batch.
    stamps: Vec<Instant>,
    /// Datagrams from unconfirmed sources queued since the endpoint's last take (TRAN-18).
    unconfirmed: usize,
}

/// What an IO thread shares with the endpoint's thread. Every slot is allocated at bind; slots
/// only move between the vectors, so nothing allocates after that.
struct Inbox {
    queues: Mutex<Queues>,
    queued: AtomicUsize,
    dropped: AtomicU64,
    /// Dropped by the per-source budget (TRAN-17).
    source_drops: AtomicU64,
    /// Unconfirmed sources dropped by their IP's budget (TRAN-18).
    unconfirmed_drops: AtomicU64,
    /// Unconfirmed sources dropped because their share of the inbox was full (TRAN-18).
    unconfirmed_cap_drops: AtomicU64,
    /// The most datagrams unconfirmed sources may queue between two takes: a quarter of the
    /// slots, so confirmed peers always have the rest (TRAN-18).
    unconfirmed_cap: usize,
    truncated: AtomicU64,
    errors: AtomicU64,
    /// A test's way to end the thread, as a panic would.
    end: AtomicBool,
}

impl Inbox {
    fn new(slots: usize, unconfirmed_cap: usize) -> Self {
        Self {
            queues: Mutex::new(Queues {
                filled: Vec::with_capacity(slots),
                free: (0..slots).map(|_| DatagramBuf::new(MAX_DATAGRAM)).collect(),
                stamps: Vec::with_capacity(slots),
                unconfirmed: 0,
            }),
            queued: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            source_drops: AtomicU64::new(0),
            unconfirmed_drops: AtomicU64::new(0),
            unconfirmed_cap_drops: AtomicU64::new(0),
            unconfirmed_cap,
            truncated: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            end: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Queues> {
        self.queues.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The IO thread's side. Each received slot in `work` is swapped with a free one, which the
    /// thread receives into next: no copy. A truncated datagram is dropped and counted; with no
    /// free slot, the newest datagram is dropped and counted. Each slot that reaches `filled` is
    /// stamped `read_at`.
    ///
    /// Every source goes through its per-source budget (TRAN-17, `source_drops`). A source the
    /// confirmed set does not hold then goes through the unconfirmed share of the inbox
    /// (`unconfirmed_cap_drops`) and its IP's budget (`unconfirmed_drops`) (TRAN-18). The
    /// confirmed set is refreshed before the batch is admitted.
    fn deliver(&self, work: &mut [DatagramBuf], read_at: Instant, admit: &mut Admission) {
        admit.confirmed.refresh();
        let (mut dropped, mut truncated, mut shed) = (0, 0, 0);
        let (mut ip_shed, mut cap_shed) = (0, 0);
        {
            let mut q = self.lock();
            for slot in work {
                if slot.truncated() {
                    truncated += 1;
                    continue;
                }
                let from = slot.from();
                let (admitted, key) = admit.source(from, read_at);
                if !admitted {
                    shed += 1;
                    continue;
                }
                let confirmed = admit.confirmed.contains(key);
                if !confirmed {
                    if q.unconfirmed >= self.unconfirmed_cap {
                        cap_shed += 1;
                        continue;
                    }
                    let ip = admit.unconfirmed_key(from);
                    if !admit.ip.admit(ip, read_at) {
                        ip_shed += 1;
                        continue;
                    }
                }
                match q.free.pop() {
                    Some(mut empty) => {
                        std::mem::swap(slot, &mut empty);
                        q.filled.push(empty);
                        q.stamps.push(read_at);
                        if !confirmed {
                            q.unconfirmed += 1;
                        }
                    }
                    None => dropped += 1,
                }
            }
            debug_assert_eq!(q.filled.len(), q.stamps.len());
            self.queued.store(q.filled.len(), Ordering::Relaxed);
        }
        for (count, n) in [
            (&self.dropped, dropped),
            (&self.truncated, truncated),
            (&self.source_drops, shed),
            (&self.unconfirmed_drops, ip_shed),
            (&self.unconfirmed_cap_drops, cap_shed),
        ] {
            if n > 0 {
                count.fetch_add(n, Ordering::Relaxed);
            }
        }
    }

    /// The endpoint's side, once per epoch: takes every queued datagram into `taken`, which is
    /// empty, and their stamps into `stamps`. A swap; never a syscall. Both vectors on both sides
    /// hold the inbox's full capacity, so neither side allocates after the swap.
    fn take(&self, taken: &mut Vec<DatagramBuf>, stamps: &mut Vec<Instant>) {
        let mut q = self.lock();
        q.free.append(taken);
        stamps.clear();
        std::mem::swap(&mut q.filled, taken);
        std::mem::swap(&mut q.stamps, stamps);
        q.unconfirmed = 0;
        debug_assert_eq!(taken.len(), stamps.len());
        debug_assert!(q.filled.is_empty() && q.stamps.is_empty());
        self.queued.store(0, Ordering::Relaxed);
    }

    /// The endpoint's side, once its batch is read: the slots go back to the IO thread. A move of
    /// slot handles into preallocated room; never a syscall.
    fn give_back(&self, taken: &mut Vec<DatagramBuf>) {
        self.lock().free.append(taken);
    }
}

/// The per-source budget for `config` on an inbox of `inbox_slots`: twice
/// `net.recv_datagrams_per_s`, holding twice its burst but never more than an eighth of the
/// inbox, so one source cannot fill the inbox it shares with every other peer on its thread
/// (`reviews/tran17-pr384-review.md`). An honest client's peak in one tick stays far below it.
fn source_rate(config: &TransportConfig, inbox_slots: usize) -> (u32, u32) {
    let cap = u32::try_from(inbox_slots / 8).unwrap_or(u32::MAX).max(1);
    (
        config.recv_datagrams_per_s.saturating_mul(2),
        config.recv_burst.saturating_mul(2).min(cap),
    )
}

/// TRAN-19: the preallocated slots per IO thread for `config` on `threads` threads (receive batch
/// and inbox; each slot holds `MAX_DATAGRAM` bytes). The inbox holds one drain's worth (one
/// tick at `server_tick_hz`) of datagrams at `net.recv_datagrams_per_s` from an even share of `net.max_connections`,
/// plus TRAN-18's unconfirmed share of `BASE_INBOX`: 5,340 at the defaults on one thread, 1,940
/// on each of three, and 3,654 there at 30 Hz. An honest client sends at most half that rate at the help's 1,000 fps bound,
/// so a thread holds twice its even share of such clients. Never fewer than [`IO_SLOTS`] nor
/// more than [`MAX_IO_SLOTS`].
pub fn io_slots(config: &TransportConfig, threads: usize) -> usize {
    wanted_inbox(config, threads).clamp(BASE_INBOX, MAX_IO_SLOTS - IO_BATCH) + IO_BATCH
}

/// The datagrams one source sends between two drains at `per_s` a second: the endpoint takes each
/// inbox once a tick.
fn per_drain(config: &TransportConfig, per_s: u32) -> usize {
    (per_s as usize).div_ceil(config.server_tick_hz.max(1) as usize)
}

/// The inbox [`io_slots`] would give a thread before its clamp.
fn wanted_inbox(config: &TransportConfig, threads: usize) -> usize {
    let per_thread = (config.max_connections as usize).div_ceil(threads.max(1));
    per_thread
        .saturating_mul(per_drain(config, config.recv_datagrams_per_s))
        .saturating_add(BASE_INBOX / 4)
}

/// When [`MAX_IO_SLOTS`] cuts a thread's inbox below its connections' drain (TRAN-19 review F2):
/// the connections a thread was asked to hold, how many fit at `net.recv_datagrams_per_s`, and
/// how many fit at the help's 1,000 fps bound (once a frame).
fn capped(config: &TransportConfig, threads: usize) -> Option<(usize, usize, usize)> {
    if wanted_inbox(config, threads) <= MAX_IO_SLOTS - IO_BATCH {
        return None;
    }
    let room = MAX_IO_SLOTS - IO_BATCH - BASE_INBOX / 4;
    Some((
        (config.max_connections as usize).div_ceil(threads.max(1)),
        room / per_drain(config, config.recv_datagrams_per_s).max(1),
        room / per_drain(config, 1000),
    ))
}

/// The IO threads' budgets (TRAN-17 and TRAN-18), fixed at bind.
#[derive(Clone, Copy)]
struct Limits {
    /// Per source: datagrams a second, burst.
    source: (u32, u32),
    /// Per unconfirmed IP: datagrams a second, burst.
    ip: (u32, u32),
    /// The most unconfirmed datagrams an inbox queues between two takes.
    unconfirmed_cap: usize,
    /// The confirmed addresses a table holds without growing.
    confirmed: usize,
}

/// The budgets for `config` on inboxes of `inbox_slots`: TRAN-17's per-source rate, and
/// TRAN-18's unconfirmed share, a quarter of the slots, with each IP's burst clamped to a
/// quarter of that share (`reviews/tran18-plan-review.md`). Both are fractions of the inbox up
/// to [`BASE_INBOX`]: the room [`io_slots`] adds past it is for confirmed peers (TRAN-19).
fn limits(config: &TransportConfig, inbox_slots: usize) -> Limits {
    let base = inbox_slots.min(BASE_INBOX);
    let unconfirmed_cap = (base / 4).max(1);
    let ip_burst_cap = u32::try_from(unconfirmed_cap / 4)
        .unwrap_or(u32::MAX)
        .max(1);
    Limits {
        source: source_rate(config, base),
        ip: (
            config.io_unconfirmed_ip_per_s,
            config.io_unconfirmed_ip_burst.min(ip_burst_cap),
        ),
        unconfirmed_cap,
        confirmed: config.max_connections as usize,
    }
}

/// The bind warning when the OS granted less than `net.socket_buffer_kb` asked for, send or
/// receive (TRAN-27): `granted` is comparable with `asked`
/// ([`PlatformUdp::granted_buffer_sizes`]). `None` when both were granted in full.
fn short_buffers(asked: usize, granted: (usize, usize)) -> Option<String> {
    let (send, recv) = granted;
    if send >= asked && recv >= asked {
        return None;
    }
    Some(format!(
        "net.socket_buffer_kb asked for {} KB a socket; the OS granted {} KB to send and {} KB \
         to receive. These are host settings: raise net.core.wmem_max and net.core.rmem_max to \
         at least {asked} bytes on every host that runs this server. SocketInfo::os_dropped \
         counts the datagrams a short receive buffer costs.",
        asked / 1024,
        send / 1024,
        recv / 1024,
    ))
}

/// The sum of the sockets' kernel drop counts, or `None` if any socket has none: never a sum
/// that leaves sockets out (TRAN-27).
fn sum_counts(counts: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    counts.sum()
}

/// Counts an IO thread out of its loop however it ends.
struct Running(Arc<AtomicUsize>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A server's UDP sockets on network IO threads (`net.io_backend = batched`, TRAN-02).
///
/// It opens one socket per IO thread on one address. With more than one (Linux and Android
/// only), they form a `SO_REUSEPORT` load-balancing group behind an exclusive probe bind.
/// Linux pins each peer to one socket while the group is unchanged. MNP does not depend on
/// that order. The socket count is fixed at bind; no socket is reopened.
///
/// Each IO thread waits until its socket is readable, receives up to 64 datagrams per OS call
/// straight into preallocated slots and hands them to its inbox ([`io_slots`] slots per thread in
/// all). A full inbox drops the newest datagram and counts it (`io_dropped`); a truncated one is
/// dropped and counted (`io_truncated`). The threads never parse or filter a datagram otherwise.
/// Once between two pumps, [`DatagramIo::recv`] takes each inbox's queued datagrams under one
/// lock, returns them one inbox at a time in turn, and returns `None` when they are read, so a
/// poll always ends.
///
/// Sends are batched on the caller's thread: [`DatagramIo::send`] copies into one batch of 64
/// preallocated slots, which goes out on the first live socket with one `submit_datagrams` when it
/// is full, when `recv` returns `None` (so replies made during a poll leave in it) and at every
/// [`DatagramIo::pump`]. A short write drops the rest, as UDP would (`send_dropped`).
///
/// An IO thread never exits on a socket error: it counts it (`io_errors`), logs at most once a
/// second and waits again. If one ends anyway, the next `pump` logs it, lowers `threads_alive`
/// and closes its socket, so the kernel moves its peers to the live sockets. `recv` and `pump`
/// never fail for it. Dropping the IO stops the threads within one 50 ms wait and joins them.
pub struct ServerUdpIo {
    sockets: Vec<Option<Arc<PlatformUdp>>>,
    inboxes: Vec<Arc<Inbox>>,
    /// Per inbox, the datagrams taken this epoch and how many `recv` has returned.
    taken: Vec<Vec<DatagramBuf>>,
    /// Per inbox, when each taken datagram was received, in step with `taken`.
    taken_stamps: Vec<Vec<Instant>>,
    /// The monotonic clock at this epoch's take, to turn stamps into ages.
    taken_at: Instant,
    read: Vec<usize>,
    threads: Vec<Option<JoinHandle<()>>>,
    alive: usize,
    stop: Arc<AtomicBool>,
    running: Arc<AtomicUsize>,
    addr: SocketAddr,
    took: bool,
    next: usize,
    out: Box<[u8]>,
    out_meta: [(SocketAddr, usize); IO_BATCH],
    out_len: usize,
    dscp: bool,
    /// The send and receive buffers the OS kept, and as granted, read once at bind.
    buffers: (usize, usize),
    granted: (usize, usize),
    /// Per thread, its socket's kernel drop count when the thread stopped and its socket
    /// closed, so the count is kept (TRAN-27).
    retired: Vec<Option<u64>>,
    /// Preallocated slots per IO thread: its receive batch and its inbox (TRAN-19).
    slots: usize,
    send_dropped: u64,
    /// The confirmed set the IO threads read (TRAN-18), its next table, whether that table is
    /// still to publish, and the keyed hash both sides use.
    confirmed: Arc<Confirmed>,
    spare: Vec<u64>,
    unpublished: bool,
    hasher: KeyedHash,
}

impl std::fmt::Debug for ServerUdpIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerUdpIo")
            .field("addr", &self.addr)
            .field("threads", &self.threads.len())
            .field("alive", &self.alive)
            .finish_non_exhaustive()
    }
}

impl ServerUdpIo {
    /// Binds the server's sockets to `addr` (port 0 picks one) and starts their IO threads:
    /// [`resolve_io_threads`] of `net.io_threads`, `net.max_connections`, the CPU count and
    /// [`reuse_port_balances`], with `net.socket_buffer_kb` and `net.dscp` on every socket.
    pub fn bind(addr: SocketAddr, config: &TransportConfig) -> Result<Self, TransportError> {
        Self::bind_with_gateways(addr, config, &[])
    }

    /// [`Self::bind`] for a server that trusts the WebTransport gateways `trusted` (loopback
    /// only, [`crate::relay::trusted_gateway_list`]): each of their sources is one browser
    /// session, and takes its own unconfirmed budget (TRAN-35).
    pub fn bind_with_gateways(
        addr: SocketAddr,
        config: &TransportConfig,
        trusted: &[IpAddr],
    ) -> Result<Self, TransportError> {
        let trusted = crate::relay::trusted_gateway_list(trusted)?;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = resolve_io_threads(
            config.io_threads,
            config.max_connections,
            cores,
            reuse_port_balances(),
        );
        if let Some((asked, fit, fit_at_bound)) = capped(config, threads) {
            tracing::warn!(
                target: "euc.transport",
                "net.max_connections asks each of {threads} IO thread(s) to hold {asked} \
                 connections; its inbox is capped at {MAX_IO_SLOTS} slots, which fit {fit} at \
                 net.recv_datagrams_per_s ({}) or {fit_at_bound} sending once a frame at 1,000 \
                 fps. Past that, a full inbox drops datagrams (io_dropped).",
                config.recv_datagrams_per_s
            );
        }
        let inbox = io_slots(config, threads) - IO_BATCH;
        Self::open_with(
            addr,
            threads,
            Some(config.socket_buffer),
            config.dscp,
            inbox,
            limits(config, inbox),
            trusted.into(),
        )
    }

    /// `threads` sockets and IO threads, each inbox holding `inbox_slots` datagrams, each
    /// thread's budgets at `limits`.
    #[cfg(test)]
    fn open(
        addr: SocketAddr,
        threads: usize,
        buffer: Option<usize>,
        dscp: bool,
        inbox_slots: usize,
        limits: Limits,
    ) -> Result<Self, TransportError> {
        Self::open_with(
            addr,
            threads,
            buffer,
            dscp,
            inbox_slots,
            limits,
            Arc::from([]),
        )
    }

    /// [`Self::open`], trusting the gateways `trusted` (canonical).
    fn open_with(
        addr: SocketAddr,
        threads: usize,
        buffer: Option<usize>,
        dscp: bool,
        inbox_slots: usize,
        limits: Limits,
        trusted: Arc<[IpAddr]>,
    ) -> Result<Self, TransportError> {
        let threads = threads.max(1);
        let group = threads > 1;
        if group && addr.port() != 0 {
            // Keeps today's fail-fast bind: a reuse-port group must never silently share a port
            // with another process. A same-uid process that joins after the probe is an
            // accepted risk.
            drop(open_udp(addr, UdpOptions::default())?);
        }
        let base = UdpOptions {
            send_buffer: buffer,
            recv_buffer: buffer,
            reuse_port: group,
            ..UdpOptions::default()
        };
        let (first, dscp) = open_marked(addr, base, dscp)?;
        let addr = first.local_addr()?;
        let buffers = first.buffer_sizes()?;
        let granted = first.granted_buffer_sizes()?;
        if let Some(asked) = buffer
            && let Some(short) = short_buffers(asked, granted)
        {
            tracing::warn!(target: "euc.transport", "{short}");
        }
        let mut sockets = vec![Arc::new(first)];
        for _ in 1..threads {
            let options = UdpOptions {
                dscp: dscp.then_some(DSCP_EF),
                ..base
            };
            sockets.push(Arc::new(open_udp(addr, options)?));
        }
        let mut io = Self {
            sockets: Vec::with_capacity(threads),
            inboxes: Vec::with_capacity(threads),
            taken: (0..threads)
                .map(|_| Vec::with_capacity(inbox_slots))
                .collect(),
            taken_stamps: (0..threads)
                .map(|_| Vec::with_capacity(inbox_slots))
                .collect(),
            taken_at: Instant::now(),
            read: vec![0; threads],
            threads: Vec::with_capacity(threads),
            alive: 0,
            stop: Arc::new(AtomicBool::new(false)),
            running: Arc::new(AtomicUsize::new(0)),
            addr,
            took: false,
            next: 0,
            out: vec![0u8; IO_BATCH * MAX_DATAGRAM].into_boxed_slice(),
            out_meta: [(addr, 0); IO_BATCH],
            out_len: 0,
            dscp,
            buffers,
            granted,
            retired: vec![None; threads],
            slots: inbox_slots + IO_BATCH,
            send_dropped: 0,
            confirmed: Arc::new(Confirmed {
                table: Mutex::new(Vec::with_capacity(limits.confirmed)),
                generation: AtomicU64::new(0),
            }),
            spare: Vec::with_capacity(limits.confirmed),
            unpublished: false,
            hasher: KeyedHash::new(),
        };
        for (i, socket) in sockets.into_iter().enumerate() {
            let inbox = Arc::new(Inbox::new(inbox_slots, limits.unconfirmed_cap));
            let work: Vec<DatagramBuf> = (0..IO_BATCH)
                .map(|_| DatagramBuf::new(MAX_DATAGRAM))
                .collect();
            let (thread_socket, thread_inbox, stop) =
                (socket.clone(), inbox.clone(), io.stop.clone());
            let (confirmed, hasher) = (io.confirmed.clone(), io.hasher.clone());
            let trusted = Arc::clone(&trusted);
            io.running.fetch_add(1, Ordering::AcqRel);
            let running = Running(io.running.clone());
            // README §8.2: the server network IO threads are transport's own. std::thread until
            // platform has spawn_thread (affinity and pinning come with it), through
            // `spawn_guarded` so a stack overflow here writes a crash report (TRAN-39).
            let spawned = euc_platform::spawn_guarded(
                std::thread::Builder::new().name(format!("euc-net-io-{i}")),
                move || {
                    let _running = running;
                    let admit = Admission {
                        source: SourceBudget::new(limits.source.0, limits.source.1),
                        ip: IpBudget::new(limits.ip.0, limits.ip.1),
                        confirmed: ConfirmedView::new(confirmed, limits.confirmed),
                        hasher,
                        trusted,
                    };
                    io_thread(i, &thread_socket, &thread_inbox, &stop, work, admit);
                },
            );
            // On an error, dropping `io` stops and joins the threads already started.
            let handle = spawned.map_err(TransportError::Io)?;
            io.sockets.push(Some(socket));
            io.inboxes.push(inbox);
            io.threads.push(Some(handle));
            io.alive += 1;
        }
        Ok(io)
    }

    /// Swaps the next confirmed table in if no IO thread is copying the current one; otherwise
    /// it stays unpublished until the next pump. Never waits (TRAN-18).
    fn publish(&mut self) {
        if !self.unpublished {
            return;
        }
        let mut table = match self.confirmed.table.try_lock() {
            Ok(t) => t,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        std::mem::swap(&mut *table, &mut self.spare);
        self.confirmed.generation.fetch_add(1, Ordering::AcqRel);
        drop(table);
        self.unpublished = false;
    }

    /// How many IO threads, and sockets, this server started.
    pub fn threads(&self) -> usize {
        self.threads.len()
    }

    /// Notices IO threads that ended: logs once, lowers `threads_alive` and closes the socket.
    /// IO thread `i`'s socket's kernel drop count: live, or as it was when the socket closed.
    fn thread_os_dropped(&self, i: usize) -> Option<u64> {
        match &self.sockets[i] {
            Some(socket) => socket.os_dropped(),
            None => self.retired[i],
        }
    }

    fn reap(&mut self) {
        for i in 0..self.threads.len() {
            if !self.threads[i]
                .as_ref()
                .is_some_and(JoinHandle::is_finished)
            {
                continue;
            }
            if let Some(handle) = self.threads[i].take()
                && handle.join().is_err()
            {
                tracing::error!(target: "euc.transport", "network IO thread {i} panicked");
            }
            tracing::error!(
                target: "euc.transport",
                "network IO thread {i} stopped; its socket is closed and its peers move to the \
                 other sockets"
            );
            self.retired[i] = self.sockets[i].as_ref().and_then(|s| s.os_dropped());
            self.sockets[i] = None;
            self.alive -= 1;
        }
    }

    /// Submits the send batch on the first live socket. A short write drops the rest; an error
    /// drops `out[0]` and the rest is submitted again.
    fn submit(&mut self) {
        let n = std::mem::take(&mut self.out_len);
        if n == 0 {
            return;
        }
        let Some(socket) = self.sockets.iter().flatten().next() else {
            self.send_dropped += n as u64;
            return;
        };
        let mut list: [(SocketAddr, &[u8]); IO_BATCH] = [(self.addr, &[]); IO_BATCH];
        for (i, (entry, &(to, len))) in list.iter_mut().zip(&self.out_meta[..n]).enumerate() {
            *entry = (to, &self.out[i * MAX_DATAGRAM..][..len]);
        }
        let mut dropped = 0;
        let mut start = 0;
        while start < n {
            match socket.submit_datagrams(&list[start..n]) {
                Ok(sent) => {
                    dropped += n - start - sent.min(n - start);
                    break;
                }
                Err(_) => {
                    dropped += 1;
                    start += 1;
                }
            }
        }
        self.send_dropped += dropped as u64;
    }

    /// The next datagram, the inbox it came from, and its age at this epoch's take.
    fn recv_from_inbox(&mut self, buf: &mut [u8]) -> Option<(usize, SocketAddr, usize, Duration)> {
        if !self.took {
            self.took = true;
            for i in 0..self.inboxes.len() {
                if self.read[i] >= self.taken[i].len() {
                    self.inboxes[i].take(&mut self.taken[i], &mut self.taken_stamps[i]);
                    self.read[i] = 0;
                }
            }
            self.taken_at = Instant::now();
        }
        for _ in 0..self.inboxes.len() {
            let i = self.next;
            self.next = (self.next + 1) % self.inboxes.len();
            if let Some(slot) = self.taken[i].get(self.read[i]) {
                let age = self.taken_stamps[i]
                    .get(self.read[i])
                    .map_or(Duration::ZERO, |at| {
                        self.taken_at.saturating_duration_since(*at)
                    });
                self.read[i] += 1;
                let n = slot.data().len().min(buf.len());
                buf[..n].copy_from_slice(&slot.data()[..n]);
                return Some((n, slot.from(), i, age));
            }
        }
        // Every batch is read: give the slots back, so the inboxes have their room again.
        for ((inbox, taken), stamps) in self
            .inboxes
            .iter()
            .zip(&mut self.taken)
            .zip(&mut self.taken_stamps)
        {
            if !taken.is_empty() {
                inbox.give_back(taken);
            }
            stamps.clear();
        }
        self.read.fill(0);
        None
    }
}

/// Opens a socket marked EF when `dscp` is on. A mark the OS refuses is dropped with one
/// warning; the flag says whether the mark is on.
fn open_marked(
    addr: SocketAddr,
    base: UdpOptions,
    dscp: bool,
) -> Result<(PlatformUdp, bool), TransportError> {
    if dscp {
        let marked = UdpOptions {
            dscp: Some(DSCP_EF),
            ..base
        };
        match open_udp(addr, marked) {
            Ok(socket) => return Ok((socket, true)),
            Err(e) => {
                let socket = open_udp(addr, base)?;
                tracing::warn!(
                    target: "euc.transport",
                    "net.dscp is on, but the OS refused the EF mark ({e}); server packets go \
                     unmarked"
                );
                return Ok((socket, false));
            }
        }
    }
    Ok((open_udp(addr, base)?, false))
}

/// One IO thread: wait, receive a batch into its slots, hand it to the inbox, until told to
/// stop. Socket errors are counted and waited out; the loop never exits on one.
fn io_thread(
    index: usize,
    socket: &PlatformUdp,
    inbox: &Inbox,
    stop: &AtomicBool,
    mut work: Vec<DatagramBuf>,
    mut admit: Admission,
) {
    let mut last_warn: Option<Instant> = None;
    let mut error = |e: io::Error| {
        inbox.errors.fetch_add(1, Ordering::Relaxed);
        if last_warn.is_none_or(|at| at.elapsed() >= WARN_EVERY) {
            last_warn = Some(Instant::now());
            tracing::warn!(target: "euc.transport", "network IO thread {index}: {e}");
        }
    };
    let mut sampled = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if inbox.end.load(Ordering::Relaxed) {
            return;
        }
        // The kernel's drop count wraps at 2^32; reading it once a second keeps the widened
        // count exact under any flood (TRAN-27).
        if sampled.elapsed() >= OS_SAMPLE_EVERY {
            sampled = Instant::now();
            let _ = socket.os_dropped();
        }
        match socket.wait_readable(IO_WAIT) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                error(e);
                std::thread::sleep(IO_WAIT);
                continue;
            }
        }
        while !stop.load(Ordering::Acquire) {
            match socket.poll_datagrams(&mut work) {
                Ok(0) => break,
                Ok(n) => {
                    inbox.deliver(&mut work[..n], Instant::now(), &mut admit);
                    if n < IO_BATCH {
                        break;
                    }
                }
                Err(e) => {
                    error(e);
                    break;
                }
            }
        }
    }
}

impl DatagramIo for ServerUdpIo {
    fn send(
        &mut self,
        _now: NetInstant,
        to: SocketAddr,
        data: &[u8],
    ) -> Result<(), TransportError> {
        if data.len() > MAX_DATAGRAM {
            self.send_dropped += 1;
            return Ok(());
        }
        let i = self.out_len;
        self.out[i * MAX_DATAGRAM..][..data.len()].copy_from_slice(data);
        self.out_meta[i] = (to, data.len());
        self.out_len += 1;
        if self.out_len == IO_BATCH {
            self.submit();
        }
        Ok(())
    }

    fn recv(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr)>, TransportError> {
        Ok(self.recv_stamped(now, buf)?.map(|(n, from, _)| (n, from)))
    }

    /// Each datagram at `now` minus its age: the time from its batch's read on the IO thread's
    /// monotonic clock to this epoch's take. So the stamp is on the endpoint's clock, whatever
    /// that is, and wall-clock steps between the read and the take cancel out.
    fn recv_stamped(
        &mut self,
        now: NetInstant,
        buf: &mut [u8],
    ) -> Result<Option<(usize, SocketAddr, NetInstant)>, TransportError> {
        match self.recv_from_inbox(buf) {
            Some((n, from, _, age)) => {
                let age_us = u64::try_from(age.as_micros()).unwrap_or(u64::MAX);
                Ok(Some((n, from, NetInstant(now.0.saturating_sub(age_us)))))
            }
            None => {
                // Replies made while receiving, such as handshakes, leave in this poll.
                self.submit();
                Ok(None)
            }
        }
    }

    fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    fn pump(&mut self, _now: NetInstant) -> Result<(), TransportError> {
        self.publish();
        self.reap();
        self.submit();
        self.took = false;
        Ok(())
    }

    fn socket_info(&self) -> Option<SocketInfo> {
        let (send_buffer, recv_buffer) = self.buffers;
        let os_dropped = sum_counts((0..self.sockets.len()).map(|i| self.thread_os_dropped(i)));
        let sum = |f: fn(&Inbox) -> &AtomicU64| -> u64 {
            self.inboxes
                .iter()
                .map(|i| f(i).load(Ordering::Relaxed))
                .sum()
        };
        Some(SocketInfo {
            backend: IoBackend::Batched,
            threads: self.threads.len(),
            threads_alive: self.alive,
            send_buffer,
            recv_buffer,
            send_buffer_granted: self.granted.0,
            recv_buffer_granted: self.granted.1,
            os_dropped,
            dscp: self.dscp,
            io_slots: self.slots,
            io_dropped: sum(|i| &i.dropped),
            io_source_drops: sum(|i| &i.source_drops),
            io_unconfirmed_drops: sum(|i| &i.unconfirmed_drops),
            io_unconfirmed_cap_drops: sum(|i| &i.unconfirmed_cap_drops),
            io_truncated: sum(|i| &i.truncated),
            io_errors: sum(|i| &i.errors),
            send_dropped: self.send_dropped,
        })
    }

    #[cfg(feature = "test-net")]
    fn force_recv_buffer(&mut self, bytes: usize) -> io::Result<usize> {
        for socket in self.sockets.iter().flatten() {
            socket.force_recv_buffer(bytes)?;
        }
        let first = self.sockets.iter().flatten().next();
        let granted = first.map_or(Ok((0, 0)), |s| s.granted_buffer_sizes())?;
        self.buffers = first.map_or(Ok((0, 0)), |s| s.buffer_sizes())?;
        self.granted = granted;
        Ok(granted.1)
    }

    fn os_dropped_per_thread(&self, out: &mut [Option<u64>]) -> usize {
        let n = out.len().min(self.sockets.len());
        for (i, slot) in out[..n].iter_mut().enumerate() {
            *slot = self.thread_os_dropped(i);
        }
        n
    }

    /// Builds the next confirmed table from `addrs` and publishes it now, or at the next pump
    /// if an IO thread is copying (TRAN-18).
    fn set_confirmed(&mut self, addrs: &mut dyn Iterator<Item = SocketAddr>) {
        self.spare.clear();
        let hasher = &self.hasher;
        self.spare.extend(addrs.map(|a| source_key(hasher, a)));
        self.spare.sort_unstable();
        self.spare.dedup();
        self.unpublished = true;
        self.publish();
    }

    fn queued_datagrams(&self) -> usize {
        let unread: usize = (0..self.taken.len())
            .map(|i| self.taken[i].len().saturating_sub(self.read[i]))
            .sum();
        unread
            + self
                .inboxes
                .iter()
                .map(|i| i.queued.load(Ordering::Relaxed))
                .sum::<usize>()
    }
}

impl Drop for ServerUdpIo {
    fn drop(&mut self) {
        self.submit();
        self.stop.store(true, Ordering::Release);
        for (i, handle) in self.threads.iter_mut().enumerate() {
            if let Some(handle) = handle.take()
                && handle.join().is_err()
            {
                tracing::error!(target: "euc.transport", "network IO thread {i} panicked");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 0))
    }

    /// Budgets no test traffic reaches.
    const UNLIMITED: Limits = Limits {
        source: (u32::MAX, u32::MAX),
        ip: (u32::MAX, u32::MAX),
        unconfirmed_cap: usize::MAX,
        confirmed: 16,
    };

    /// The key the IO thread gives a source, under one hasher for the whole test run.
    fn test_key(from: SocketAddr) -> u64 {
        static HASHER: std::sync::LazyLock<KeyedHash> = std::sync::LazyLock::new(KeyedHash::new);
        source_key(&HASHER, from)
    }

    impl SourceBudget {
        fn admit_addr(&mut self, from: SocketAddr, at: Instant) -> bool {
            self.admit(test_key(from), from, at)
        }
    }

    /// Batch 14 done sweep, A5.1: the budget's slots come from the IO's keyed hash, random at
    /// bind, so two binds (two hashers) put one source in different slots, and nothing in the
    /// address alone says where. Every IO thread of one bind shares its hasher.
    #[test]
    fn a_sources_slots_come_from_a_keyed_hash() {
        let t0 = Instant::now();
        let from = SocketAddr::from(([203, 0, 113, 7], 40_000));
        let slot_of = |admit: &mut Admission| {
            assert!(admit.source(from, t0).0);
            admit
                .source
                .entries
                .iter()
                .position(|e| e.is_some_and(|e| e.from == from))
                .unwrap()
        };
        // Two hashers can agree on a slot by chance (1 in 4,096): eight in a row cannot.
        let first = slot_of(&mut admission(UNLIMITED));
        assert!(
            (0..8).any(|_| slot_of(&mut admission(UNLIMITED)) != first),
            "one address always lands in slot {first}: the hash is not keyed"
        );
    }

    /// Batch 14 done sweep, A5.1: a key near `u64::MAX` probes across the wrap, in a debug build
    /// too, and the entries it makes are found again.
    #[test]
    fn a_key_at_the_top_of_the_range_probes_across_the_wrap() {
        let t0 = Instant::now();
        let mut b = SourceBudget::new(4000, 2);
        for (i, key) in (u64::MAX - 3..=u64::MAX).enumerate() {
            let from = SocketAddr::from(([10, 9, 0, i as u8], 1));
            assert!(b.admit(key, from, t0));
            assert!(b.admit(key, from, t0), "its burst of two");
            assert!(!b.admit(key, from, t0), "found again, past its burst");
        }
        // Every probe window of a key at u64::MAX is taken: the fifth source wraps to slot 0
        // onwards and still gets an entry.
        let wrapped = SocketAddr::from(([10, 9, 1, 0], 1));
        assert!(b.admit(u64::MAX, wrapped, t0));
        let slot = b
            .entries
            .iter()
            .position(|e| e.is_some_and(|e| e.from == wrapped))
            .unwrap();
        assert!(slot < SOURCE_PROBES, "slot {slot}");
    }

    fn admission(limits: Limits) -> Admission {
        Admission {
            source: SourceBudget::new(limits.source.0, limits.source.1),
            ip: IpBudget::new(limits.ip.0, limits.ip.1),
            confirmed: ConfirmedView::new(
                Arc::new(Confirmed {
                    table: Mutex::new(Vec::new()),
                    generation: AtomicU64::new(0),
                }),
                limits.confirmed,
            ),
            hasher: KeyedHash::new(),
            trusted: Arc::from([]),
        }
    }

    /// TRAN-17: a source past its budget is dropped, the budget refills by time, sources are
    /// apart, and an idle source's entry is taken by a new one.
    #[test]
    fn a_source_past_its_budget_is_dropped_and_sources_are_apart() {
        let mut b = SourceBudget::new(4000, 1000);
        let t0 = Instant::now();
        let a = SocketAddr::from(([10, 0, 0, 1], 5000));
        let other = SocketAddr::from(([10, 0, 0, 1], 5001));
        let admitted = (0..3000).filter(|_| b.admit_addr(a, t0)).count();
        assert_eq!(admitted, 1000, "the burst");
        assert!(b.admit_addr(other, t0), "another port is another source");
        // 100 ms later: 400 more.
        let t1 = t0 + Duration::from_millis(100);
        assert_eq!((0..3000).filter(|_| b.admit_addr(a, t1)).count(), 400);
        // An earlier stamp refills nothing.
        assert!(!b.admit_addr(a, t0));
        // Fill every probe slot of a fresh source's hash with active sources, then let them
        // idle: the fresh source takes one over.
        let mut tiny = SourceBudget::new(4000, 1000);
        let mut used = 0;
        for port in 0..u16::MAX {
            let s = SocketAddr::from(([10, 0, 0, 2], port));
            tiny.admit_addr(s, t0);
            used += 1;
            if tiny.entries.iter().all(Option::is_some) {
                break;
            }
        }
        // Past the table's slots, a source whose probes are all taken evicts the least recently
        // seen source in its window, and is budgeted like any other: the table never grows.
        assert!(used >= SOURCE_SLOTS);
        assert_eq!(tiny.entries.len(), SOURCE_SLOTS);
        let crowded = SocketAddr::from(([10, 0, 0, 4], 1));
        assert!(tiny.admit_addr(crowded, t0));
        assert!(tiny.entries.iter().flatten().any(|e| e.from == crowded));
        let late = t0 + SOURCE_IDLE;
        let fresh = SocketAddr::from(([10, 0, 0, 3], 1));
        assert!(tiny.admit_addr(fresh, late));
        assert!(tiny.entries.iter().flatten().any(|e| e.from == fresh));
    }

    /// Fills the table with active sources from the ports of one address, as one host can.
    fn full_table(burst: u32, at: Instant) -> SourceBudget {
        let mut b = SourceBudget::new(4000, burst);
        for port in 0..u16::MAX {
            b.admit_addr(SocketAddr::from(([10, 0, 0, 2], port)), at);
            if b.entries.iter().all(Option::is_some) {
                return b;
            }
        }
        panic!("the table never filled");
    }

    /// PR #550 A-P2: in a table full of active sources, a new source is budgeted like any
    /// other: of 3,000 datagrams at one instant it gets exactly its burst.
    #[test]
    fn a_full_table_still_budgets_a_new_source() {
        let t0 = Instant::now();
        let mut b = full_table(1000, t0);
        let late = SocketAddr::from(([10, 0, 0, 9], 7));
        let admitted = (0..3000).filter(|_| b.admit_addr(late, t0)).count();
        assert_eq!(admitted, 1000, "its burst, no more");
    }

    /// PR #550 A-P2: a flooding source keeps its entry, and stays budgeted, while 10,000 fresh
    /// sources churn the table around it.
    #[test]
    fn a_flooding_source_keeps_its_budget_while_the_table_churns() {
        let t0 = Instant::now();
        let mut b = full_table(1000, t0);
        let flood = SocketAddr::from(([10, 0, 0, 8], 8));
        let mut admitted = 0;
        let mut at = t0;
        for k in 0..10_000u32 {
            at += Duration::from_micros(1);
            let [_, _, hi, lo] = k.to_be_bytes();
            let fresh = SocketAddr::from(([10, 1, hi, lo], 1));
            assert!(b.admit_addr(fresh, at), "a fresh source has its burst");
            if b.admit_addr(flood, at) {
                admitted += 1;
            }
        }
        // 10 ms at 4,000 a second refills 40; the burst is 1,000. Evicted even once, it would
        // come back with a fresh burst and pass far more.
        assert!(admitted <= 1000 + 40, "{admitted} admitted");
        assert!(b.entries.iter().flatten().any(|e| e.from == flood));
        assert!(!b.admit_addr(flood, at), "still past its budget");
    }

    #[test]
    fn an_honest_source_at_the_bound_is_never_dropped() {
        // The help's bound at 1,000 fps: 4 datagrams a frame, 4,000 a second, read by the IO
        // thread in batches of up to 64 stamped together.
        let config = TransportConfig::default();
        let (per_s, burst) = source_rate(&config, IO_SLOTS - IO_BATCH);
        assert_eq!(
            (per_s, burst),
            (4000, 120),
            "twice the rate, capped at an eighth"
        );
        let mut b = SourceBudget::new(per_s, burst);
        let t0 = Instant::now();
        let a = SocketAddr::from(([10, 0, 0, 1], 5000));
        // Full batches every 16 ms, then batches of 1 to 64 at the times they fill.
        for k in 0..600u64 {
            let at = t0 + Duration::from_millis(16 * k);
            assert_eq!(
                (0..64).filter(|_| b.admit_addr(a, at)).count(),
                64,
                "batch {k}"
            );
        }
        let t1 = t0 + Duration::from_millis(16 * 600);
        let mut sent = 0u64;
        for k in 0..4000u64 {
            let size = 1 + (k * 37 % 64);
            sent += size;
            // Stamped when the batch's last datagram arrived, at 4 a millisecond.
            let at = t1 + Duration::from_micros(sent * 250);
            assert_eq!(
                (0..size).filter(|_| b.admit_addr(a, at)).count() as u64,
                size,
                "batch {k}"
            );
        }
    }

    fn peer() -> PlatformUdp {
        open_udp(local(), UdpOptions::default()).unwrap()
    }

    /// Runs `step` until it returns true: a bounded loop of yields, not a clock.
    fn until(what: &str, mut step: impl FnMut() -> bool) {
        for _ in 0..5_000_000 {
            if step() {
                return;
            }
            std::thread::yield_now();
        }
        panic!("never happened: {what}");
    }

    fn drain(io: &mut ServerUdpIo) -> Vec<(u32, SocketAddr, usize)> {
        let mut buf = [0u8; MAX_DATAGRAM];
        let mut got = Vec::new();
        io.pump(NetInstant::ZERO).unwrap();
        while let Some((n, from, inbox, _)) = io.recv_from_inbox(&mut buf) {
            assert_eq!(n, 4);
            got.push((
                u32::from_le_bytes(buf[..4].try_into().unwrap()),
                from,
                inbox,
            ));
        }
        got
    }

    #[test]
    fn an_inbox_drops_past_its_slots_and_keeps_the_oldest() {
        let inbox = Inbox::new(4, usize::MAX);
        let from = local();
        let mut work: Vec<DatagramBuf> = (0..6)
            .map(|i| {
                let mut b = DatagramBuf::new(8);
                b.fill(from, &[i as u8; 4]);
                b
            })
            .collect();
        // Slot 2 held a datagram longer than the slot.
        work[2].fill(from, &[9u8; 20]);
        inbox.deliver(&mut work, Instant::now(), &mut admission(UNLIMITED));
        assert_eq!(inbox.queued.load(Ordering::Relaxed), 4);
        assert_eq!(inbox.dropped.load(Ordering::Relaxed), 1);
        assert_eq!(inbox.truncated.load(Ordering::Relaxed), 1);
        let mut taken = Vec::with_capacity(4);
        let mut stamps = Vec::with_capacity(4);
        inbox.take(&mut taken, &mut stamps);
        assert_eq!(stamps.len(), 4, "a stamp per kept slot");
        let kept: Vec<u8> = taken.iter().map(|b| b.data()[0]).collect();
        assert_eq!(kept, [0, 1, 3, 4]);
        // Taking again gives the slots back for the IO thread.
        inbox.take(&mut taken, &mut stamps);
        assert!(taken.is_empty() && stamps.is_empty());
        assert_eq!(inbox.lock().free.len(), 4);
    }

    #[test]
    fn full_inbox_drops_and_counts() {
        let mut io = ServerUdpIo::open(local(), 1, None, false, 16, UNLIMITED).unwrap();
        let to = io.local_addr();
        let p = peer();
        // The endpoint stalls: nothing takes from the inbox while 64 datagrams arrive, well
        // inside the OS buffer.
        for n in 0u32..64 {
            assert!(p.send_to(&n.to_le_bytes(), to).unwrap());
        }
        until("received plus dropped is 64", || {
            let info = io.socket_info().unwrap();
            io.queued_datagrams() as u64 + info.io_dropped == 64
        });
        assert_eq!(io.socket_info().unwrap().io_dropped, 48);
        let got: Vec<u32> = drain(&mut io).into_iter().map(|g| g.0).collect();
        assert_eq!(
            got,
            (0..16).collect::<Vec<_>>(),
            "the oldest are kept, in order"
        );
        // Drained, the inbox takes datagrams again.
        assert!(p.send_to(&99u32.to_le_bytes(), to).unwrap());
        until("a datagram after the drain", || io.queued_datagrams() == 1);
        assert_eq!(drain(&mut io)[0].0, 99);
    }

    #[test]
    fn io_threads_stop_on_drop() {
        let io = ServerUdpIo::open(local(), 1, None, false, 16, UNLIMITED).unwrap();
        let running = io.running.clone();
        assert_eq!(running.load(Ordering::Acquire), 1);
        drop(io);
        assert_eq!(
            running.load(Ordering::Acquire),
            0,
            "every thread left its loop"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn reuse_port_group_keeps_each_peer_on_one_thread() {
        let mut io = ServerUdpIo::open(local(), 2, None, false, 960, UNLIMITED).unwrap();
        assert_eq!(io.threads(), 2);
        let to = io.local_addr();
        let peers: Vec<PlatformUdp> = (0..32).map(|_| peer()).collect();
        let mut got = Vec::new();
        for n in 0u32..50 {
            for p in &peers {
                assert!(p.send_to(&n.to_le_bytes(), to).unwrap());
            }
            // Drain every round, so no inbox fills.
            until("a round of 32", || io.queued_datagrams() == 32);
            got.extend(drain(&mut io));
        }
        assert_eq!(io.socket_info().unwrap().io_dropped, 0);
        let mut used = [false; 2];
        for p in &peers {
            let addr = p.local_addr().unwrap();
            let mine: Vec<_> = got.iter().filter(|g| g.1 == addr).collect();
            let inbox = mine[0].2;
            used[inbox] = true;
            assert!(
                mine.iter().all(|g| g.2 == inbox),
                "{addr} moved between inboxes"
            );
            let order: Vec<u32> = mine.iter().map(|g| g.0).collect();
            assert_eq!(order, (0..50).collect::<Vec<_>>(), "{addr} out of order");
        }
        assert_eq!(used, [true, true], "both sockets of the group are used");
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_stopped_io_thread_degrades_not_blackholes() {
        let mut io = ServerUdpIo::open(local(), 2, None, false, 960, UNLIMITED).unwrap();
        let to = io.local_addr();
        let peers: Vec<PlatformUdp> = (0..32).map(|_| peer()).collect();
        for p in &peers {
            assert!(p.send_to(&0u32.to_le_bytes(), to).unwrap());
        }
        until("the first round", || io.queued_datagrams() == 32);
        let first = drain(&mut io);
        let on_one: Vec<SocketAddr> = first.iter().filter(|g| g.2 == 1).map(|g| g.1).collect();
        assert!(!on_one.is_empty(), "thread 1 had peers");
        io.inboxes[1].end.store(true, Ordering::Relaxed);
        until("thread 1 ends", || {
            io.pump(NetInstant::ZERO).unwrap();
            io.socket_info().unwrap().threads_alive == 1
        });
        let info = io.socket_info().unwrap();
        assert_eq!((info.threads, info.threads_alive), (2, 1));
        for p in &peers {
            assert!(p.send_to(&1u32.to_le_bytes(), to).unwrap());
        }
        until("every peer through thread 0", || {
            io.queued_datagrams() == 32
        });
        let second = drain(&mut io);
        assert!(second.iter().all(|g| g.2 == 0));
        for addr in on_one {
            assert!(second.iter().any(|g| g.1 == addr), "{addr} is black-holed");
        }
        // Sends go out through the live socket.
        let now = NetInstant::ZERO;
        io.send(now, peers[0].local_addr().unwrap(), b"live")
            .unwrap();
        io.pump(now).unwrap();
        let mut buf = [0u8; 8];
        until("the reply", || {
            peers[0].recv_from(&mut buf).unwrap().is_some()
        });
        assert_eq!(io.socket_info().unwrap().send_dropped, 0);
    }

    fn slots(n: usize, from: impl Fn(usize) -> SocketAddr) -> Vec<DatagramBuf> {
        (0..n)
            .map(|i| {
                let mut b = DatagramBuf::new(8);
                b.fill(from(i), &[1u8; 4]);
                b
            })
            .collect()
    }

    /// Publishes `addrs` into `admit`'s shared set, as the endpoint would.
    fn confirm(admit: &mut Admission, addrs: &[SocketAddr]) {
        let mut keys: Vec<u64> = addrs
            .iter()
            .map(|a| source_key(&admit.hasher, *a))
            .collect();
        keys.sort_unstable();
        *admit.confirmed.shared.table.lock().unwrap() = keys;
        admit
            .confirmed
            .shared
            .generation
            .fetch_add(1, Ordering::AcqRel);
    }

    /// TRAN-35 (ruling C4): a trusted gateway's sources each key their own unconfirmed budget,
    /// a mapped form of the gateway's address included; every other IP's sources share one.
    #[test]
    fn a_trusted_gateways_sessions_take_their_own_unconfirmed_budgets() {
        let mut admit = admission(UNLIMITED);
        admit.trusted = Arc::from(["127.0.0.13".parse::<IpAddr>().unwrap()]);
        let at = |s: &str| s.parse::<SocketAddr>().unwrap();
        let gw = admit.unconfirmed_key(at("127.0.0.13:5000"));
        assert_ne!(gw, admit.unconfirmed_key(at("127.0.0.13:5001")));
        assert_eq!(gw, admit.unconfirmed_key(at("[::ffff:127.0.0.13]:5000")));
        assert_eq!(
            admit.unconfirmed_key(at("127.0.0.1:5000")),
            admit.unconfirmed_key(at("127.0.0.1:5001"))
        );
        assert_eq!(
            admit.unconfirmed_key(at("127.0.0.1:5000")),
            ip_key(&admit.hasher, at("127.0.0.1:1").ip())
        );
        // With no gateway trusted, the gateway's own sources share one budget too.
        let plain = admission(UNLIMITED);
        assert_eq!(
            plain.unconfirmed_key(at("127.0.0.13:5000")),
            plain.unconfirmed_key(at("127.0.0.13:5001"))
        );
    }

    /// TRAN-18: IPv4 is keyed exactly, IPv6 by its /64 and an IPv4-mapped address as its IPv4.
    #[test]
    fn ip_keys_group_ipv6_by_slash_64() {
        let h = KeyedHash::new();
        let v6 = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(
            ip_key(&h, v6("2001:db8:1:2:aaaa::1")),
            ip_key(&h, v6("2001:db8:1:2:bbbb::9"))
        );
        assert_ne!(
            ip_key(&h, v6("2001:db8:1:2::1")),
            ip_key(&h, v6("2001:db8:1:3::1"))
        );
        assert_eq!(
            ip_key(&h, v6("::ffff:10.0.0.1")),
            ip_key(&h, v6("10.0.0.1"))
        );
        assert_ne!(ip_key(&h, v6("10.0.0.1")), ip_key(&h, v6("10.0.0.2")));
        // Keyed: another bind hashes differently.
        assert_ne!(
            ip_key(&h, v6("10.0.0.1")),
            ip_key(&KeyedHash::new(), v6("10.0.0.1"))
        );
    }

    /// TRAN-18: a confirmed set at a full `net.max_connections` of addresses an attacker could
    /// choose (one IP, consecutive ports, one /64) finds every one: a sorted array never loses an
    /// inserted key to probing.
    #[test]
    fn the_confirmed_set_finds_every_address_at_full_capacity() {
        let mut admit = admission(Limits {
            confirmed: 10_000,
            ..UNLIMITED
        });
        let mut addrs: Vec<SocketAddr> = (0..5_000u16)
            .map(|p| SocketAddr::from(([10, 0, 0, 1], 1000 + p)))
            .collect();
        addrs.extend(
            (0..5_000u16).map(|i| SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, i], 9000))),
        );
        confirm(&mut admit, &addrs);
        admit.confirmed.refresh();
        for a in &addrs {
            assert!(
                admit.confirmed.contains(source_key(&admit.hasher, *a)),
                "{a}"
            );
        }
        assert!(!admit.confirmed.contains(source_key(
            &admit.hasher,
            SocketAddr::from(([10, 0, 0, 1], 999))
        )));
    }

    /// TRAN-18: with the unconfirmed quarter of the inbox full of one IP's rotating ports, a
    /// confirmed source from the same IP still delivers every datagram; the flood is held to its
    /// IP's burst and then the share, and each drop is counted.
    #[test]
    fn a_confirmed_source_delivers_when_the_unconfirmed_share_is_full() {
        let config = TransportConfig::default();
        let inbox_slots = IO_SLOTS - IO_BATCH;
        let l = limits(&config, inbox_slots);
        assert_eq!((l.unconfirmed_cap, l.ip), (240, (1000, 60)));
        let inbox = Inbox::new(inbox_slots, l.unconfirmed_cap);
        let mut admit = admission(l);
        let honest = SocketAddr::from(([127, 0, 0, 1], 40_000));
        confirm(&mut admit, &[honest]);
        let t0 = Instant::now();
        // 1,024 ports of one IP, in batches of 64: its burst of 60 goes in, the rest are shed.
        for b in 0..16 {
            let mut work = slots(64, |i| {
                SocketAddr::from(([127, 0, 0, 1], (b * 64 + i) as u16 + 1))
            });
            inbox.deliver(&mut work, t0, &mut admit);
        }
        assert_eq!(inbox.lock().unconfirmed, 60);
        assert_eq!(inbox.unconfirmed_drops.load(Ordering::Relaxed), 1024 - 60);
        // Many other IPs fill the rest of the share; then it is full.
        for b in 0..8 {
            let mut work = slots(64, |i| {
                SocketAddr::from(([127, 0, 1 + b as u8, i as u8], 5000))
            });
            inbox.deliver(&mut work, t0, &mut admit);
        }
        assert_eq!(inbox.lock().unconfirmed, 240);
        assert_eq!(
            inbox.unconfirmed_cap_drops.load(Ordering::Relaxed),
            8 * 64 - 180
        );
        // The confirmed source: 64 a batch, past its IP's burst and the full share.
        let mut work = slots(64, |_| honest);
        inbox.deliver(&mut work, t0, &mut admit);
        assert_eq!(inbox.queued.load(Ordering::Relaxed), 240 + 64);
        assert_eq!(inbox.source_drops.load(Ordering::Relaxed), 0);
        // A take resets the share.
        let (mut taken, mut stamps) = (Vec::with_capacity(inbox_slots), Vec::new());
        stamps.reserve(inbox_slots);
        inbox.take(&mut taken, &mut stamps);
        assert_eq!(inbox.lock().unconfirmed, 0);
    }

    /// TRAN-18 with TRAN-14: 64 players behind one carrier-grade NAT address joining together
    /// are held by TRAN-14's handshake limiter (a burst of 40, then 20 a second per address);
    /// the IO layer sheds none of their requests first. With their answers, or past about a
    /// hundred players, it may (TRAN-53), and what it sheds is sent again.
    #[test]
    fn handshakes_behind_one_address_are_never_shed_before_tran14() {
        let config = TransportConfig::default();
        let inbox_slots = IO_SLOTS - IO_BATCH;
        let l = limits(&config, inbox_slots);
        let inbox = Inbox::new(inbox_slots, l.unconfirmed_cap);
        let mut admit = admission(l);
        let player = |i: usize| SocketAddr::from(([100, 64, 0, 1], 20_000 + i as u16));
        let t0 = Instant::now();
        // TRAN-14's burst, all at once from 40 players.
        let mut work = slots(40, player);
        inbox.deliver(&mut work, t0, &mut admit);
        // Then its rate for 10 s, one datagram every 50 ms, from the 64 players in turn, with
        // a take every 16 ms tick.
        let (mut taken, mut stamps) = (Vec::with_capacity(inbox_slots), Vec::new());
        stamps.reserve(inbox_slots);
        for k in 0..200usize {
            let at = t0 + Duration::from_millis(50 * (k as u64 + 1));
            let mut work = slots(1, |_| player(k % 64));
            inbox.deliver(&mut work, at, &mut admit);
            inbox.take(&mut taken, &mut stamps);
            inbox.give_back(&mut taken);
        }
        assert_eq!(inbox.unconfirmed_drops.load(Ordering::Relaxed), 0);
        assert_eq!(inbox.unconfirmed_cap_drops.load(Ordering::Relaxed), 0);
        assert_eq!(inbox.dropped.load(Ordering::Relaxed), 0);
    }

    /// TRAN-18: the endpoint never waits on an IO thread. While the table is locked (an IO
    /// thread copying), a publish returns at once and leaves the set unpublished; the next pump
    /// publishes it.
    #[test]
    fn a_publish_never_blocks_on_a_copying_io_thread() {
        let mut io = ServerUdpIo::open(local(), 1, None, false, 16, UNLIMITED).unwrap();
        let shared = io.confirmed.clone();
        let a = SocketAddr::from(([10, 0, 0, 1], 5000));
        {
            let _copying = shared.table.lock().unwrap();
            io.set_confirmed(&mut [a].into_iter());
            assert!(io.unpublished, "deferred, not waited for");
            assert_eq!(shared.generation.load(Ordering::Acquire), 0);
        }
        io.pump(NetInstant::ZERO).unwrap();
        assert!(!io.unpublished);
        assert_eq!(shared.generation.load(Ordering::Acquire), 1);
        assert_eq!(
            *shared.table.lock().unwrap(),
            vec![source_key(&io.hasher, a)]
        );
    }

    /// TRAN-18 review N4: a conditioned server IO forwards the confirmed set to the IO under it.
    #[test]
    fn the_conditioner_forwards_the_confirmed_set() {
        let io = ServerUdpIo::open(local(), 1, None, false, 16, UNLIMITED).unwrap();
        let shared = io.confirmed.clone();
        let mut conditioned =
            crate::io::ConditionedIo::new(io, &crate::NetConditioner::profile("lan").unwrap());
        conditioned.set_confirmed(&mut [SocketAddr::from(([10, 0, 0, 1], 5000))].into_iter());
        assert_eq!(shared.generation.load(Ordering::Acquire), 1);
    }

    /// TRAN-19: each IO thread's slots come from its even share of the connections, at one 60 Hz
    /// drain of `net.recv_datagrams_per_s` each, plus the unconfirmed share; the memory per
    /// thread is reported.
    #[test]
    fn io_slots_scale_with_the_connections_a_thread_serves() {
        let config = TransportConfig::default();
        let at_config = |max_connections: u32| {
            let mut c = config.clone();
            c.max_connections = max_connections;
            c
        };
        let at =
            |max_connections: u32, threads: usize| io_slots(&at_config(max_connections), threads);
        // 150 connections at 34 datagrams a drain, plus 240 unconfirmed, plus the batch.
        assert_eq!(io_slots(&config, 1), 150 * 34 + 240 + 64);
        assert_eq!(io_slots(&config, 3), 50 * 34 + 240 + 64);
        assert_eq!(at(16, 1), IO_SLOTS, "never fewer than the old inbox");
        assert_eq!(at(10_000, 4), MAX_IO_SLOTS, "bounded");
        assert_eq!(io_slots(&config, 0), io_slots(&config, 1));
        // The cap warns at bind only when it binds: past 232 connections a thread at the default
        // rate (7,888 confirmed slots / 34), 464 at the 1,000 fps bound (/ 17).
        assert_eq!(capped(&config, 1), None);
        assert_eq!(capped(&at_config(232), 1), None);
        assert_eq!(capped(&at_config(233), 1), Some((233, 232, 464)));
        assert_eq!(capped(&at_config(10_000), 4), Some((2500, 232, 464)));
        for threads in 1..=crate::config::MAX_IO_THREADS {
            let slots = io_slots(&config, threads);
            println!(
                "TRAN-19: 150 connections on {threads} IO thread(s): {slots} slots, {:.1} MB a \
                 thread, {:.1} MB in all",
                (slots * MAX_DATAGRAM) as f64 / 1e6,
                (slots * MAX_DATAGRAM * threads) as f64 / 1e6,
            );
        }
        // The added room is for confirmed peers: the flood budgets are the old inbox's.
        let big = limits(&config, io_slots(&config, 1) - IO_BATCH);
        let old = limits(&config, BASE_INBOX);
        assert_eq!(
            (big.source, big.ip, big.unconfirmed_cap),
            (old.source, old.ip, old.unconfirmed_cap)
        );
        assert_eq!(old.unconfirmed_cap, 240);
    }

    /// TRAN-54: a server at 30 Hz takes its inboxes half as often, so they have twice the room, and
    /// the same clients fill none of them. Sized for 60 Hz they do.
    #[test]
    fn a_slower_server_has_room_for_a_longer_tick() {
        let mut config = TransportConfig {
            max_connections: 100,
            server_tick_hz: 30,
            ..TransportConfig::default()
        };
        assert_eq!(io_slots(&config, 1), 100 * 67 + 240 + 64);
        assert_eq!(io_slots(&config, 3), 34 * 67 + 240 + 64);
        assert_eq!(capped(&config, 1), None);
        let full = drain_at(&config, 1, 100, 2000, 0);
        assert_eq!(full.dropped.load(Ordering::Relaxed), 0);
        // Room for 100 connections at 60 Hz, taken 30 times a second.
        let small = io_slots(
            &TransportConfig {
                server_tick_hz: 60,
                ..config.clone()
            },
            1,
        );
        assert!(small - IO_BATCH < 100 * 2000 / 30);
        // At 150 connections on one thread the bound binds: 117 at the full rate, 232 at 1,000 fps.
        config.max_connections = 150;
        assert_eq!(capped(&config, 1), Some((150, 117, 232)));
    }

    /// Delivers `per_s` datagrams a second from each of `sources` for 120 of the server's ticks, in
    /// batches of 64 taken round-robin across the sources, after `flood` unconfirmed datagrams a
    /// drain from 255 other IPs, and takes the inbox once a drain. Returns the inbox.
    fn drain_at(
        config: &TransportConfig,
        threads: usize,
        sources: usize,
        per_s: usize,
        flood: usize,
    ) -> Inbox {
        let hz = config.server_tick_hz as usize;
        let inbox_slots = io_slots(config, threads) - IO_BATCH;
        let l = limits(config, inbox_slots);
        let inbox = Inbox::new(inbox_slots, l.unconfirmed_cap);
        let mut admit = admission(l);
        let honest: Vec<SocketAddr> = (0..sources)
            .map(|i| SocketAddr::from(([10, 1, (i / 200) as u8, (i % 200) as u8 + 1], 7000)))
            .collect();
        confirm(&mut admit, &honest);
        let (mut taken, mut stamps) = (Vec::with_capacity(inbox_slots), Vec::new());
        stamps.reserve(inbox_slots);
        let t0 = Instant::now();
        let mut pending = Vec::with_capacity(sources * per_s.div_ceil(hz) + flood);
        for d in 0..120usize {
            // Each source's datagrams this drain, on an even schedule, and the flood's.
            // The flood comes first, so it has taken its share before the honest peers send.
            pending.clear();
            pending.extend(
                (0..flood).map(|k| SocketAddr::from(([10, 2, 0, (k % 255) as u8 + 1], 9000))),
            );
            let n = (d + 1) * per_s / hz - d * per_s / hz;
            for _ in 0..n {
                pending.extend(honest.iter().copied());
            }
            for (b, chunk) in pending.chunks(IO_BATCH).enumerate() {
                let at = t0
                    + Duration::from_micros((d * 1_000_000 / hz) as u64)
                    + Duration::from_micros(b as u64);
                let mut work = slots(chunk.len(), |i| chunk[i]);
                inbox.deliver(&mut work, at, &mut admit);
            }
            inbox.take(&mut taken, &mut stamps);
            inbox.give_back(&mut taken);
        }
        inbox
    }

    /// TRAN-19: 150 clients sending once a frame at the help's 1,000 fps bound, on the default
    /// configuration, never fill an inbox: on one thread (every platform but Linux and Android)
    /// and on twice an even share of three (Linux's default on four cores). At the full
    /// `net.recv_datagrams_per_s` on an even share, and with a distributed flood filling the
    /// unconfirmed share every drain, still none.
    #[test]
    fn a_hundred_and_fifty_clients_at_the_bound_never_fill_an_inbox() {
        let config = TransportConfig::default();
        let cases = [
            ("one thread, 1,000 fps", 1, 150, 1000, 0),
            ("one of three, twice its share, 1,000 fps", 3, 100, 1000, 0),
            ("one thread, 2,000 a second", 1, 150, 2000, 0),
            ("one of three, 2,000 a second", 3, 50, 2000, 0),
            ("one thread, flooded", 1, 150, 1000, 2000),
        ];
        for (what, threads, sources, per_s, flood) in cases {
            let inbox = drain_at(&config, threads, sources, per_s, flood);
            assert_eq!(
                inbox.dropped.load(Ordering::Relaxed),
                0,
                "{what}: inbox full"
            );
            assert_eq!(
                inbox.source_drops.load(Ordering::Relaxed),
                0,
                "{what}: source"
            );
            if flood > 0 {
                assert!(
                    inbox.unconfirmed_cap_drops.load(Ordering::Relaxed) > 0,
                    "{what}"
                );
            }
        }
        // The old inbox of 960 overflows at the help's bound on one thread.
        let mut old = config.clone();
        old.max_connections = 16;
        let inbox_slots = BASE_INBOX;
        let l = limits(&old, inbox_slots);
        let inbox = Inbox::new(inbox_slots, l.unconfirmed_cap);
        let mut admit = admission(l);
        let honest: Vec<SocketAddr> = (0..150)
            .map(|i| SocketAddr::from(([10, 1, 0, i as u8 + 1], 7000)))
            .collect();
        confirm(&mut admit, &honest);
        let t0 = Instant::now();
        for _ in 0..17 {
            for chunk in honest.chunks(IO_BATCH) {
                let mut work = slots(chunk.len(), |i| chunk[i]);
                inbox.deliver(&mut work, t0, &mut admit);
            }
        }
        assert_eq!(inbox.dropped.load(Ordering::Relaxed), 150 * 17 - 960);
    }

    /// TRAN-19 over real sockets: a server bound with the default configuration queues a drain's
    /// worth from 150 connected clients at the help's bound (17 datagrams each, one 60 Hz tick
    /// at 1,000 fps) with no inbox drop, on however many threads this machine gives it.
    #[test]
    fn a_default_server_queues_a_drain_from_150_clients_at_the_bound() {
        let config = TransportConfig::default();
        let mut io = ServerUdpIo::bind(local(), &config).unwrap();
        let to = io.local_addr();
        let clients: Vec<PlatformUdp> = (0..150).map(|_| peer()).collect();
        io.set_confirmed(&mut clients.iter().map(|c| c.local_addr().unwrap()));
        let seen = |io: &ServerUdpIo| {
            let info = io.socket_info().unwrap();
            io.queued_datagrams() as u64
                + info.io_dropped
                + info.io_source_drops
                + info.io_unconfirmed_drops
                + info.io_unconfirmed_cap_drops
        };
        // A round at a time, so the OS buffer never overflows: the inbox is what is measured.
        let mut sent = 0u64;
        for round in 0..17u32 {
            for c in &clients {
                c.send_to(&round.to_le_bytes(), to).unwrap();
                sent += 1;
            }
            until("every datagram reached an IO thread", || seen(&io) >= sent);
        }
        let info = io.socket_info().unwrap();
        println!(
            "TRAN-19: 150 clients x 17 datagrams on {} IO thread(s) of {} slots ({:.1} MB a \
             thread): {} queued, {} inbox drops",
            info.threads,
            info.io_slots,
            (info.io_slots * MAX_DATAGRAM) as f64 / 1e6,
            io.queued_datagrams(),
            info.io_dropped,
        );
        assert_eq!(info.io_slots, io_slots(&config, info.threads));
        assert_eq!(
            (
                info.io_dropped,
                info.io_source_drops,
                info.io_unconfirmed_drops,
                info.io_unconfirmed_cap_drops
            ),
            (0, 0, 0, 0)
        );
        assert_eq!(io.queued_datagrams(), 150 * 17);
    }

    /// TRAN-27: a sum of per-socket counts is `None` when any socket has none, never partial.
    #[test]
    fn os_drop_counts_sum_only_when_every_socket_has_one() {
        assert_eq!(sum_counts([Some(3), Some(4)].into_iter()), Some(7));
        assert_eq!(sum_counts([Some(3), None].into_iter()), None);
        assert_eq!(sum_counts([None, Some(3)].into_iter()), None);
        assert_eq!(sum_counts([Some(0)].into_iter()), Some(0));
    }

    /// TRAN-27: the bind warning compares what the OS granted, send and receive, with the
    /// request.
    #[test]
    fn the_bind_warning_compares_granted_buffers_with_the_request() {
        let mb = 1 << 20;
        // The plan review's probe: 8 MB asked and forced, 16 MB kept, 8 MB granted.
        assert_eq!(short_buffers(8 * mb, (8 * mb, 8 * mb)), None);
        assert_eq!(short_buffers(2 * mb, (2 * mb, 2 * mb)), None, "exact");
        // rmem_max at 1 MB: Linux keeps (reports) 2 MB, which is 1 MB granted.
        let halved = short_buffers(2 * mb, (2 * mb, mb)).unwrap();
        assert!(halved.contains("granted 2048 KB to send and 1024 KB to receive"));
        assert!(halved.contains("net.core.rmem_max"));
        assert!(halved.contains("at least 2097152 bytes"));
        assert!(
            short_buffers(2 * mb, (mb, 2 * mb)).is_some(),
            "send is compared"
        );
        // A platform that does not double: what it keeps is what it grants.
        assert_eq!(short_buffers(mb, (mb, mb)), None);
    }

    /// TRAN-27: each IO thread's socket reports its own kernel drop count, and `SocketInfo`
    /// sums them. The threads are stopped first, so the flood stays in the kernel.
    #[test]
    fn kernel_drops_are_reported_per_thread_and_summed() {
        let threads = if reuse_port_balances() { 2 } else { 1 };
        let io = ServerUdpIo::open(local(), threads, Some(8 * 1024), false, 16, UNLIMITED).unwrap();
        io.stop.store(true, Ordering::Release);
        until("the IO threads stopped", || {
            io.running.load(Ordering::Acquire) == 0
        });
        let to = io.local_addr();
        let senders: Vec<PlatformUdp> = (0..32).map(|_| peer()).collect();
        for round in 0..64u32 {
            for s in &senders {
                let _ = s.send_to(&round.to_le_bytes(), to);
            }
        }
        let mut per = [None; 4];
        assert_eq!(io.os_dropped_per_thread(&mut per), threads);
        let info = io.socket_info().unwrap();
        if !cfg!(any(target_os = "linux", target_os = "android")) {
            assert_eq!(info.os_dropped, None);
            assert!(per[..threads].iter().all(Option::is_none));
            return;
        }
        let total = info.os_dropped.unwrap();
        assert!(total > 0, "8 KB buffers cannot hold 2,048 datagrams");
        assert_eq!(
            per[..threads].iter().map(|c| c.unwrap()).sum::<u64>(),
            total
        );
        assert_eq!(info.recv_buffer_granted, 8 * 1024);
        assert_eq!(
            io.os_dropped_per_thread(&mut per[..1]),
            1,
            "never past the slice"
        );
    }

    /// TRAN-27: a reaped IO thread's socket is closed, but its kernel drop count is kept, so the
    /// sum never goes backwards.
    #[test]
    fn a_reaped_threads_kernel_drops_are_kept() {
        let mut io = ServerUdpIo::open(local(), 1, Some(8 * 1024), false, 16, UNLIMITED).unwrap();
        io.stop.store(true, Ordering::Release);
        until("the IO thread stopped", || {
            io.running.load(Ordering::Acquire) == 0
        });
        let to = io.local_addr();
        let senders: Vec<PlatformUdp> = (0..32).map(|_| peer()).collect();
        for round in 0..64u32 {
            for s in &senders {
                let _ = s.send_to(&round.to_le_bytes(), to);
            }
        }
        let before = io.socket_info().unwrap().os_dropped;
        until("the thread is reaped", || {
            let _ = io.pump(NetInstant::ZERO);
            io.socket_info().unwrap().threads_alive == 0
        });
        assert!(io.sockets[0].is_none(), "the socket is closed");
        let after = io.socket_info().unwrap().os_dropped;
        assert_eq!(after, before);
        if cfg!(any(target_os = "linux", target_os = "android")) {
            assert!(before.unwrap() > 0, "8 KB cannot hold 2,048 datagrams");
        }
        let mut per = [None; 1];
        io.os_dropped_per_thread(&mut per);
        assert_eq!(per[0], before);
    }

    /// TRAN-27 (C9, D3): where an IO thread's time per datagram goes under a flood. Receive is
    /// `poll_datagrams` on loopback in batches of 64; then each step of `deliver` alone (the
    /// per-source budget, the confirmed lookup, the per-IP budget), and `deliver` whole, over
    /// the bench's port-rotating (256 ports of one IP) and distributed (255 IPs) floods.
    #[test]
    #[ignore = "a benchmark"]
    fn bench_io_thread_drop_path() {
        // Alone in this process for the whole bench (VER-26).
        let _alone = euc_verify_harness::bench::exclusive();
        const N: usize = 1 << 20;
        let ns = |start: Instant, n: usize| start.elapsed().as_nanos() as f64 / n as f64;
        // Receive.
        let rx = peer();
        let to = rx.local_addr().unwrap();
        let tx = peer();
        let mut work: Vec<DatagramBuf> = (0..IO_BATCH)
            .map(|_| DatagramBuf::new(MAX_DATAGRAM))
            .collect();
        let (mut received, mut spent) = (0usize, Duration::ZERO);
        let d = [0u8; 48];
        while received < N / 4 {
            for _ in 0..2048 {
                tx.send_to(&d, to).unwrap();
            }
            let start = Instant::now();
            loop {
                let n = rx.poll_datagrams(&mut work).unwrap();
                received += n;
                if n == 0 {
                    break;
                }
            }
            spent += start.elapsed();
        }
        let recv_ns = spent.as_nanos() as f64 / received as f64;
        let config = TransportConfig::default();
        let l = limits(&config, io_slots(&config, 1) - IO_BATCH);
        for (pattern, from) in [
            (
                "port-rotating",
                (|k: usize| SocketAddr::from(([127, 0, 0, 1], 20_000 + (k % 256) as u16)))
                    as fn(usize) -> SocketAddr,
            ),
            ("distributed", |k: usize| {
                SocketAddr::from(([127, 1, 0, (k % 255) as u8 + 1], 9000))
            }),
        ] {
            let addrs: Vec<SocketAddr> = (0..4096).map(from).collect();
            let t0 = Instant::now();
            let mut admit = admission(l);
            let start = Instant::now();
            let mut kept = 0usize;
            for k in 0..N {
                kept += usize::from(admit.source(addrs[k % 4096], t0).0);
            }
            let source_ns = ns(start, N);
            let start = Instant::now();
            for k in 0..N {
                kept += usize::from(
                    admit
                        .confirmed
                        .contains(source_key(&admit.hasher, addrs[k % 4096])),
                );
            }
            let confirmed_ns = ns(start, N);
            let start = Instant::now();
            for k in 0..N {
                kept += usize::from(
                    admit
                        .ip
                        .admit(ip_key(&admit.hasher, addrs[k % 4096].ip()), t0),
                );
            }
            let ip_ns = ns(start, N);
            let inbox_slots = io_slots(&config, 1) - IO_BATCH;
            let inbox = Inbox::new(inbox_slots, l.unconfirmed_cap);
            let mut admit = admission(l);
            let (mut taken, mut stamps) = (
                Vec::with_capacity(inbox_slots),
                Vec::with_capacity(inbox_slots),
            );
            let mut batch = slots(IO_BATCH, |i| addrs[i]);
            let start = Instant::now();
            for b in 0..N / IO_BATCH {
                for (i, slot) in batch.iter_mut().enumerate() {
                    slot.fill(addrs[(b * IO_BATCH + i) % 4096], &d[..4]);
                }
                inbox.deliver(
                    &mut batch,
                    t0 + Duration::from_micros(b as u64 * 40),
                    &mut admit,
                );
                if b % 16 == 15 {
                    inbox.take(&mut taken, &mut stamps);
                    inbox.give_back(&mut taken);
                }
            }
            let deliver_ns = ns(start, N);
            println!(
                "IO thread drop path, {pattern} flood: receive {recv_ns:.0} ns a datagram \
                 (poll_datagrams, batches of 64), deliver {deliver_ns:.0} ns of which alone: \
                 per-source budget {source_ns:.0} ns, confirmed lookup {confirmed_ns:.0} ns, \
                 per-IP budget {ip_ns:.0} ns ({kept} kept); per datagram in all {:.0} ns",
                recv_ns + deliver_ns
            );
        }
    }
}
