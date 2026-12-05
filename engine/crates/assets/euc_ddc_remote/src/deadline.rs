//! A whole-request deadline (APIPE-44). A socket timeout bounds each read, so a server that
//! sends a byte just inside it would hold a request forever; a [`Deadline`] instead has one
//! watchdog thread shut the request's sockets down when `ddc.shared_timeout_ms` has passed since
//! the request began, which ends a blocked read or write, a TLS handshake included. Name lookup
//! runs on a thread of its own that the request stops waiting for.

use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

struct Armed {
    id: u64,
    at: Instant,
    tcp: TcpStream,
}

struct State {
    next_id: u64,
    armed: Vec<Armed>,
    /// Watches that fired and are not yet collected by their [`Deadline`].
    fired: Vec<u64>,
}

static STATE: Mutex<State> = Mutex::new(State {
    next_id: 0,
    armed: Vec::new(),
    fired: Vec::new(),
});
static WAKE: Condvar = Condvar::new();
static START: Once = Once::new();
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Starts the watchdog thread once. If the thread cannot start, requests keep only their socket
/// timeouts.
fn start() -> bool {
    START.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("euc-ddc-deadline".into())
            .spawn(watchdog);
        RUNNING.store(spawned.is_ok(), std::sync::atomic::Ordering::Release);
    });
    RUNNING.load(std::sync::atomic::Ordering::Acquire)
}

#[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
fn watchdog() {
    let mut state = state();
    loop {
        let now = Instant::now();
        let mut i = 0;
        while i < state.armed.len() {
            if state.armed[i].at <= now {
                let armed = state.armed.swap_remove(i);
                let _ = armed.tcp.shutdown(Shutdown::Both);
                state.fired.push(armed.id);
            } else {
                i += 1;
            }
        }
        state = match state.armed.iter().map(|a| a.at).min() {
            Some(at) => {
                WAKE.wait_timeout(state, at.saturating_duration_since(now))
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            }
            None => WAKE.wait(state).unwrap_or_else(|e| e.into_inner()),
        };
    }
}

/// One request's time: the sockets it uses are shut down when it runs out. Dropping it disarms
/// what is still armed.
pub(crate) struct Deadline {
    at: Instant,
    watches: Vec<u64>,
}

impl Deadline {
    #[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
    pub(crate) fn new(within: Duration) -> Self {
        Self {
            at: Instant::now() + within,
            watches: Vec::new(),
        }
    }

    /// The time left, or `None` once it has run out.
    #[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
    pub(crate) fn remaining(&self) -> Option<Duration> {
        let left = self.at.saturating_duration_since(Instant::now());
        (!left.is_zero()).then_some(left)
    }

    /// Has `tcp` shut down when the deadline passes. A socket that cannot be cloned keeps only
    /// its timeouts.
    pub(crate) fn watch(&mut self, tcp: &TcpStream) {
        if !start() {
            return;
        }
        let Ok(tcp) = tcp.try_clone() else {
            return;
        };
        let mut state = state();
        let id = state.next_id;
        state.next_id += 1;
        state.armed.push(Armed {
            id,
            at: self.at,
            tcp,
        });
        drop(state);
        self.watches.push(id);
        WAKE.notify_one();
    }

    /// Disarms every watch and says whether any fired: then the sockets it watched are shut
    /// down, and a failure is the deadline's.
    pub(crate) fn finish(&mut self) -> bool {
        if self.watches.is_empty() {
            return false;
        }
        let mut state = state();
        let mut fired = false;
        for id in self.watches.drain(..) {
            if let Some(i) = state.armed.iter().position(|a| a.id == id) {
                state.armed.swap_remove(i);
            } else if let Some(i) = state.fired.iter().position(|f| *f == id) {
                state.fired.swap_remove(i);
                fired = true;
            }
        }
        fired
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        self.finish();
    }
}

/// The error a request that ran out of time ends with.
pub(crate) fn timed_out() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "the request ran past ddc.shared_timeout_ms",
    )
}

/// The most name lookups a request stopped waiting for that may still be running. A resolver
/// that hangs leaves one thread behind per timed-out request; once this many are left behind, a
/// request fails at once instead of starting another (the #920 review, B3). A lookup that
/// answers within its request's deadline never counts, so a healthy resolver never makes a
/// request fail however many connections open at once (APIPE-46). The threads left behind are
/// at most this many plus the requests that were already waiting when the cap was reached.
pub(crate) const MAX_LOOKUPS: usize = 16;

/// Lookups a request stopped waiting for that are still running, for [`resolve`].
pub(crate) struct Lookups(AtomicUsize);

static LOOKUPS: Lookups = Lookups(AtomicUsize::new(0));

/// The lookup thread is still running and its request is still waiting.
const WAITED_FOR: u8 = 0;
/// The request stopped waiting; the thread is still running and counts against the cap.
const LEFT_BEHIND: u8 = 1;
/// The lookup thread has ended.
const LOOKUP_ENDED: u8 = 2;

/// One lookup's place, shared by its request and its thread. It counts against
/// [`MAX_LOOKUPS`] only from when the request abandons it until the thread ends.
struct Place {
    lookups: &'static Lookups,
    state: AtomicU8,
}

impl Place {
    /// A place for a new lookup, or `None` when [`MAX_LOOKUPS`] abandoned lookups still run.
    fn take(lookups: &'static Lookups) -> Option<Arc<Self>> {
        (lookups.0.load(Ordering::Acquire) < MAX_LOOKUPS).then(|| {
            Arc::new(Place {
                lookups,
                state: AtomicU8::new(WAITED_FOR),
            })
        })
    }

    /// The request stopped waiting. Counted before the state changes, so the thread's
    /// [`Place::end`] can never take away a count that was not yet added.
    fn abandon(&self) {
        self.lookups.0.fetch_add(1, Ordering::AcqRel);
        if self
            .state
            .compare_exchange(WAITED_FOR, LEFT_BEHIND, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            // The thread already ended: nothing is left behind.
            self.lookups.0.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// The lookup thread ended; an abandoned place gives its count back.
    fn end(&self) {
        if self.state.swap(LOOKUP_ENDED, Ordering::AcqRel) == LEFT_BEHIND {
            self.lookups.0.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// Ends a [`Place`] when the lookup thread ends, by return or by unwinding, or when a thread
/// that could not be spawned drops its closure.
struct Ending(Arc<Place>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.end();
    }
}

type Found = std::io::Result<Vec<SocketAddr>>;

/// `host`'s addresses, looked up within `within`. An IP address needs no lookup; a name is
/// looked up on a thread of its own, which is left to finish alone if it takes too long, and at
/// most [`MAX_LOOKUPS`] of those left behind may still run when a new lookup starts.
pub(crate) fn resolve(host: &str, port: u16, within: Duration) -> Result<Vec<SocketAddr>, String> {
    resolve_with(host, port, within, &LOOKUPS, |name, port| {
        (name.as_str(), port)
            .to_socket_addrs()
            .map(|addrs| addrs.collect())
    })
}

fn resolve_with(
    host: &str,
    port: u16,
    within: Duration,
    lookups: &'static Lookups,
    lookup: impl FnOnce(String, u16) -> Found + Send + 'static,
) -> Result<Vec<SocketAddr>, String> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let place = Place::take(lookups).ok_or_else(|| {
        format!(
            "{host}: {MAX_LOOKUPS} name lookups are still running past their deadline; the \
             resolver is not answering"
        )
    })?;
    let (send, answer) = mpsc::channel();
    let name = host.to_string();
    let ending = Ending(place.clone());
    std::thread::Builder::new()
        .name("euc-ddc-lookup".into())
        .spawn(move || {
            let _ending = ending;
            let _ = send.send(lookup(name, port));
        })
        .map_err(|e| format!("{host}: {e}"))?;
    match answer.recv_timeout(within) {
        Ok(Ok(addrs)) => Ok(addrs),
        Ok(Err(e)) => Err(format!("{host}: {e}")),
        Err(_) => {
            place.abandon();
            Err(format!(
                "{host}: the name lookup ran past ddc.shared_timeout_ms"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    #[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
    fn a_deadline_shuts_a_blocked_read_down_and_says_so() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _held = listener.accept().unwrap();
        let mut deadline = Deadline::new(Duration::from_millis(100));
        deadline.watch(&tcp);
        let began = Instant::now();
        let mut buf = [0; 8];
        // The server never writes: only the watchdog ends this read.
        assert_eq!(tcp.read(&mut buf).unwrap_or(0), 0);
        assert!(began.elapsed() < Duration::from_secs(5));
        assert!(deadline.finish());
        assert!(deadline.remaining().is_none());
        // A deadline that is finished in time never fired.
        let mut quick = Deadline::new(Duration::from_secs(60));
        let other = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        quick.watch(&other);
        assert!(!quick.finish());
    }

    #[test]
    fn an_ip_address_needs_no_lookup() {
        let addrs = resolve("127.0.0.1", 80, Duration::from_millis(1)).unwrap();
        assert_eq!(addrs, vec!["127.0.0.1:80".parse().unwrap()]);
        let addrs = resolve("::1", 443, Duration::from_millis(1)).unwrap();
        assert_eq!(addrs, vec!["[::1]:443".parse().unwrap()]);
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
    fn hung_lookups_are_capped_and_a_request_past_the_cap_fails_at_once() {
        static OWN: Lookups = Lookups(AtomicUsize::new(0));
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Arc::new(Mutex::new(held));
        let hang = |held: std::sync::Arc<Mutex<mpsc::Receiver<()>>>| {
            move |_: String, _: u16| -> Found {
                let _ = held.lock().unwrap_or_else(|e| e.into_inner()).recv();
                Ok(Vec::new())
            }
        };
        // Every lookup hangs: each request times out and leaves its thread behind.
        for _ in 0..MAX_LOOKUPS {
            let err = resolve_with(
                "hangs.example",
                443,
                Duration::from_millis(5),
                &OWN,
                hang(held.clone()),
            )
            .unwrap_err();
            assert!(err.contains("ran past"), "{err}");
        }
        assert_eq!(OWN.0.load(Ordering::Acquire), MAX_LOOKUPS);
        // Past the cap a request fails at once and starts no thread.
        let began = Instant::now();
        let err = resolve_with(
            "hangs.example",
            443,
            Duration::from_secs(60),
            &OWN,
            hang(held.clone()),
        )
        .unwrap_err();
        assert!(err.contains("still running"), "{err}");
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(OWN.0.load(Ordering::Acquire), MAX_LOOKUPS);
        // When the resolver answers, the places come back.
        drop(release);
        while OWN.0.load(Ordering::Acquire) > 0 {
            assert!(began.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        let found = resolve_with(
            "answers.example",
            443,
            Duration::from_secs(5),
            &OWN,
            |_, port| Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))]),
        )
        .unwrap();
        assert_eq!(found, vec!["127.0.0.1:443".parse().unwrap()]);
    }

    #[test]
    #[allow(clippy::disallowed_methods)] // A request's deadline is wall time by nature; never on the fixed tick.
    fn more_lookups_than_the_cap_that_answer_in_time_all_succeed() {
        static OWN: Lookups = Lookups(AtomicUsize::new(0));
        let many = MAX_LOOKUPS * 2;
        // Each lookup answers only once every one of them has started, so all `many` are in
        // flight at once (or a lookup gives up waiting well inside its request's deadline).
        let started = Arc::new((Mutex::new(0usize), Condvar::new()));
        let requests: Vec<_> = (0..many)
            .map(|_| {
                let started = started.clone();
                std::thread::spawn(move || {
                    resolve_with(
                        "slow.example",
                        443,
                        Duration::from_secs(60),
                        &OWN,
                        move |_, port| {
                            let (count, all) = &*started;
                            let mut n = count.lock().unwrap_or_else(|e| e.into_inner());
                            *n += 1;
                            all.notify_all();
                            let began = Instant::now();
                            while *n < many && began.elapsed() < Duration::from_secs(30) {
                                n = all
                                    .wait_timeout(n, Duration::from_millis(100))
                                    .unwrap_or_else(|e| e.into_inner())
                                    .0;
                            }
                            Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
                        },
                    )
                })
            })
            .collect();
        for request in requests {
            let found = request.join().unwrap();
            assert_eq!(found, Ok(vec!["127.0.0.1:443".parse().unwrap()]));
        }
        assert_eq!(*started.0.lock().unwrap(), many);
        // None of them was abandoned, so none counts against the cap.
        assert_eq!(OWN.0.load(Ordering::Acquire), 0);
    }
}
