//! The cache itself: a local folder of hashed entries with a size cap, and an optional shared
//! cache behind it.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use crate::key::{hex, CacheKey};
use crate::shared::SharedCache;

/// The on-disk layout version (the `v1` folder), local and shared.
pub const DDC_LAYOUT_VERSION: u32 = 1;

/// Where a project keeps its local cache, relative to the project root.
pub const DDC_DIR: &str = ".eucalyptus/ddc/v1";

const ENTRY_MAGIC: &[u8; 4] = b"MDDC";
const HEADER: usize = 4 + 32 + 8;

/// Shared-cache errors in a row after which a cache stops asking it, so an unplugged share
/// costs a few failed reads and not one per step.
const SHARED_ERROR_LIMIT: u32 = 8;

/// The write queue a write-behind shared cache gets from [`DerivedDataCache::with_shared`]:
/// `ddc.shared_write_queue_mb`'s default.
pub const DEFAULT_SHARED_QUEUE_BYTES: u64 = 512 << 20;

/// How long dropping a cache waits for its queued shared writes before it gives up on them.
pub const DROP_FLUSH_TIMEOUT: Duration = Duration::from_secs(30);

/// A cache failure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DdcError {
    #[error("{path}: {reason}")]
    Io { path: String, reason: String },
    /// `ddc.shared_url` names something this build cannot open. Build it with
    /// [`DdcError::shared_url`], which takes any user and password out of the address; the
    /// message takes them out again, for a value built by hand.
    #[error("shared cache address {:?}: {reason}", redact_address(url))]
    SharedUrl { url: String, reason: String },
}

/// `url` with whatever could be a secret taken out, so an error or a log line never prints a
/// password or token someone wrote into `ddc.shared_url` (APIPE-44). An address with either is
/// refused, and the refusal quotes the address.
///
/// - The user and password go by structure, not by which characters they hold: no part of a
///   valid address holds an `@`, so everything after the scheme up to the last `@` goes
///   (`https://u:p@host/x` is `https://<redacted>@host/x`), whatever `/`, `?`, `#`, `&` or
///   space the password has. An address nested in `?endpoint=` is covered by the same cut.
/// - A query keeps only the s3 settings that are never secret, when they are well formed (a
///   `region` of lowercase letters, digits and dashes, a `style` of `path` or `virtual`, and an
///   `endpoint` that starts with `http://` or `https://` and has no query of its own); a
///   malformed value of one of those is `<redacted>`, and any other pair is `<redacted>` whole,
///   its name included, so a `?access_token=…`, a secret pasted as a name, or a secret pasted
///   into the wrong setting never prints (APIPE-46). A fragment is `#<redacted>`.
///
/// Text with no `scheme://`, a folder path, is returned as it is.
pub fn redact_address(url: &str) -> String {
    let Some(i) = url.find("://") else {
        return url.to_string();
    };
    let (head, rest) = url.split_at(i + 3);
    let rest = match rest.rfind('@') {
        Some(at) => format!("<redacted>{}", &rest[at..]),
        None => rest.to_string(),
    };
    let (rest, fragment) = match rest.split_once('#') {
        Some((before, _)) => (before, "#<redacted>"),
        None => (rest.as_str(), ""),
    };
    let rest = match rest.split_once('?') {
        Some((location, query)) => {
            let pairs: Vec<String> = query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some(("style", value @ ("path" | "virtual"))) => format!("style={value}"),
                    Some(("region", value))
                        if value
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') =>
                    {
                        format!("region={value}")
                    }
                    Some(("endpoint", value)) if is_endpoint(value) => {
                        format!("endpoint={value}")
                    }
                    Some((name @ ("style" | "region" | "endpoint"), _)) => {
                        format!("{name}=<redacted>")
                    }
                    // Any other name may itself be a pasted secret: the pair goes whole.
                    Some(_) => "<redacted>".to_string(),
                    None if pair.is_empty() => String::new(),
                    None => "<redacted>".to_string(),
                })
                .collect();
            format!("{location}?{}", pairs.join("&"))
        }
        None => rest.to_string(),
    };
    format!("{head}{rest}{fragment}")
}

/// Whether a `?endpoint=` value is shown: an `http://` or `https://` address with no query of
/// its own. Any other value, a secret pasted into the wrong setting, is not.
fn is_endpoint(value: &str) -> bool {
    let scheme = |s: &str| {
        value
            .get(..s.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(s))
    };
    (scheme("http://") || scheme("https://")) && !value.contains('?')
}

impl DdcError {
    /// A [`DdcError::SharedUrl`] for `url`, its user and password taken out
    /// ([`redact_address`]).
    pub fn shared_url(url: &str, reason: impl Into<String>) -> Self {
        DdcError::SharedUrl {
            url: redact_address(url),
            reason: reason.into(),
        }
    }

    pub(crate) fn io(path: &Path, err: std::io::Error) -> Self {
        DdcError::Io {
            path: path.display().to_string(),
            reason: err.to_string(),
        }
    }
}

/// Counters since the cache was opened. `hits` and `misses` count what [`DerivedDataCache::get`]
/// returned, wherever the bytes came from; the `shared_*` counters say what the shared cache did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdcStats {
    pub hits: u64,
    pub misses: u64,
    pub puts: u64,
    /// Local entries whose bytes did not match their hash; they were deleted.
    pub corrupt: u64,
    pub evictions: u64,
    pub entries: u64,
    pub bytes: u64,
    /// Local misses the shared cache answered (they are in `hits` too).
    pub shared_hits: u64,
    /// Local misses the shared cache did not have.
    pub shared_misses: u64,
    /// Entries written to the shared cache.
    pub shared_puts: u64,
    /// Shared entries whose bytes did not match their hash; they were not used.
    pub shared_corrupt: u64,
    /// Shared reads and writes that failed (the share was unreachable or refused the write).
    pub shared_errors: u64,
    /// Bytes read from the shared cache.
    pub bytes_down: u64,
    /// Bytes written to the shared cache.
    pub bytes_up: u64,
    /// Keys asked about in batches ([`DerivedDataCache::lookup_shared`]).
    pub shared_lookups: u64,
    /// Local misses a batch had already said the shared cache lacks, answered with no request
    /// (they are in `shared_misses` too).
    pub shared_known_misses: u64,
    /// Shared writes dropped: the write queue was full, the shared cache had gone offline, or
    /// the cache closed before they were sent. Each costs a later miss, never a failed cook.
    pub shared_dropped: u64,
}

impl DdcStats {
    pub fn hit_rate(&self) -> f64 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            self.hits as f64 / total as f64
        }
    }

    /// The counters since `before`, with the current totals (`entries`, `bytes`).
    pub fn since(&self, before: &DdcStats) -> DdcStats {
        DdcStats {
            hits: self.hits - before.hits,
            misses: self.misses - before.misses,
            puts: self.puts - before.puts,
            corrupt: self.corrupt - before.corrupt,
            evictions: self.evictions - before.evictions,
            entries: self.entries,
            bytes: self.bytes,
            shared_hits: self.shared_hits - before.shared_hits,
            shared_misses: self.shared_misses - before.shared_misses,
            shared_puts: self.shared_puts - before.shared_puts,
            shared_corrupt: self.shared_corrupt - before.shared_corrupt,
            shared_errors: self.shared_errors - before.shared_errors,
            bytes_down: self.bytes_down - before.bytes_down,
            bytes_up: self.bytes_up - before.bytes_up,
            shared_lookups: self.shared_lookups - before.shared_lookups,
            shared_known_misses: self.shared_known_misses - before.shared_known_misses,
            shared_dropped: self.shared_dropped - before.shared_dropped,
        }
    }
}

/// One stored entry: magic, the payload's blake3, its length, the payload.
pub(crate) fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut entry = Vec::with_capacity(HEADER + bytes.len());
    entry.extend(ENTRY_MAGIC);
    entry.extend(blake3::hash(bytes).as_bytes());
    entry.extend((bytes.len() as u64).to_le_bytes());
    entry.extend(bytes);
    entry
}

/// Whether `entry` is whole: the magic, the length and the hash all match.
pub(crate) fn entry_ok(entry: &[u8]) -> bool {
    entry.len() >= HEADER
        && &entry[..4] == ENTRY_MAGIC
        && entry[36..44] == ((entry.len() - HEADER) as u64).to_le_bytes()
        && blake3::hash(&entry[HEADER..]).as_bytes()[..] == entry[4..36]
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `entry` to `path` through a temporary file and a rename, so a reader never sees half
/// an entry. The temporary name carries the process id, a counter and the entry's hash: two
/// machines that share a folder and a process id only ever collide on identical bytes.
pub(crate) fn write_entry(path: &Path, entry: &[u8]) -> Result<(), DdcError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| DdcError::io(parent, e))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".tmp{}-{}-{}",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        hex(entry.get(4..12).unwrap_or_default())
    ));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, entry).map_err(|e| DdcError::io(path, e))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            // Another writer may have put the same key there first.
            if path.is_file() {
                Ok(())
            } else {
                Err(DdcError::io(path, e))
            }
        }
    }
}

pub(crate) fn entry_path(entries: &Path, key: &CacheKey) -> PathBuf {
    let hex = key.to_hex();
    entries.join(&hex[..2]).join(hex)
}

struct Inner {
    stats: DdcStats,
    /// Key -> entry size, for the size total.
    sizes: BTreeMap<CacheKey, u64>,
}

fn lock_inner(inner: &Mutex<Inner>) -> std::sync::MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

/// Counts a shared-cache result: a success clears the run of errors, a failure adds to it.
fn record<T>(inner: &Mutex<Inner>, errors: &AtomicU32, result: Result<T, DdcError>) -> Option<T> {
    match result {
        Ok(value) => {
            errors.store(0, Ordering::Relaxed);
            Some(value)
        }
        Err(_) => {
            errors.fetch_add(1, Ordering::Relaxed);
            lock_inner(inner).stats.shared_errors += 1;
            None
        }
    }
}

/// Sends one write to the shared cache and counts it: a put, or a put only if the key is
/// absent (a writer's backfill).
fn send_write(
    inner: &Mutex<Inner>,
    errors: &AtomicU32,
    cache: &dyn SharedCache,
    write: &Write,
) -> bool {
    let stored = if write.if_absent {
        record(inner, errors, cache.put_if_absent(&write.key, &write.entry))
    } else {
        record(inner, errors, cache.put(&write.key, &write.entry)).map(|()| true)
    };
    if stored == Some(true) {
        let mut inner = lock_inner(inner);
        inner.stats.shared_puts += 1;
        inner.stats.bytes_up += write.entry.len() as u64;
    }
    stored.is_some()
}

/// One write for the shared cache.
struct Write {
    key: CacheKey,
    entry: Vec<u8>,
    /// Only if the key is absent: a writer's local hit, not a fresh cook.
    if_absent: bool,
}

#[derive(Default)]
struct QueueState {
    writes: VecDeque<Write>,
    bytes: u64,
    /// The writer thread is sending a write it has taken off the queue.
    busy: bool,
    stop: bool,
}

/// Shared writes off the cook worker (APIPE-22): one thread sends them in order, so a network
/// store's latency never holds up a step. The queue is capped in bytes; a write that does not
/// fit is dropped and counted, which costs a later miss and never a wait.
struct WriteQueue {
    state: Arc<(Mutex<QueueState>, Condvar)>,
    cap: u64,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl WriteQueue {
    fn start(
        cache: Arc<dyn SharedCache>,
        inner: Arc<Mutex<Inner>>,
        errors: Arc<AtomicU32>,
        cap: u64,
    ) -> Option<Self> {
        let state = Arc::new((Mutex::new(QueueState::default()), Condvar::new()));
        let shared = Arc::clone(&state);
        let thread = std::thread::Builder::new()
            .name("ddc-shared-writes".into())
            .spawn(move || {
                let (lock, wake) = &*shared;
                loop {
                    let write = {
                        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while state.writes.is_empty() && !state.stop {
                            state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stop {
                            break;
                        }
                        let Some(write) = state.writes.pop_front() else {
                            continue;
                        };
                        state.busy = true;
                        write
                    };
                    if errors.load(Ordering::Relaxed) >= SHARED_ERROR_LIMIT {
                        lock_inner(&inner).stats.shared_dropped += 1;
                    } else {
                        send_write(&inner, &errors, cache.as_ref(), &write);
                    }
                    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                    state.busy = false;
                    state.bytes -= (write.entry.len() as u64).min(state.bytes);
                    wake.notify_all();
                }
                // Stopped with writes still queued: they are dropped.
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                let left = state.writes.len() as u64;
                state.writes.clear();
                state.bytes = 0;
                wake.notify_all();
                drop(state);
                lock_inner(&inner).stats.shared_dropped += left;
            })
            .ok()?;
        Some(Self {
            state,
            cap,
            thread: Some(thread),
        })
    }

    /// Queues a write; false when it does not fit.
    fn push(&self, write: Write) -> bool {
        let (lock, wake) = &*self.state;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let size = write.entry.len() as u64;
        if state.stop || state.bytes.saturating_add(size) > self.cap {
            return false;
        }
        state.bytes += size;
        state.writes.push_back(write);
        wake.notify_all();
        true
    }

    fn pending(&self) -> (u64, u64) {
        let state = self.state.0.lock().unwrap_or_else(|e| e.into_inner());
        (
            state.writes.len() as u64 + u64::from(state.busy),
            state.bytes,
        )
    }

    fn flush(&self, timeout: Duration) -> bool {
        let (lock, wake) = &*self.state;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (state, _) = wake
            .wait_timeout_while(state, timeout, |s| {
                !s.stop && (!s.writes.is_empty() || s.busy)
            })
            .unwrap_or_else(|e| e.into_inner());
        state.writes.is_empty() && !state.busy
    }
}

impl Drop for WriteQueue {
    fn drop(&mut self) {
        self.flush(DROP_FLUSH_TIMEOUT);
        {
            let (lock, wake) = &*self.state;
            lock.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
            wake.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Shared {
    cache: Arc<dyn SharedCache>,
    write: bool,
    /// Errors in a row; at [`SHARED_ERROR_LIMIT`] the shared cache is left alone.
    errors: Arc<AtomicU32>,
    /// What the last batch said about keys not yet read: present (true) or absent (false).
    /// A read or a write takes its key out, so this holds only keys still to be cooked.
    known: Mutex<BTreeMap<CacheKey, bool>>,
    /// Writes off the cook worker, for a writer over a write-behind cache.
    queue: Option<WriteQueue>,
}

/// The cache: local entries on disk, and an optional shared cache read on a local miss.
pub struct DerivedDataCache {
    root: PathBuf,
    max_bytes: u64,
    inner: Arc<Mutex<Inner>>,
    shared: Option<Shared>,
}

impl DerivedDataCache {
    /// Opens (or creates) the cache in `<project_root>/.eucalyptus/ddc/v1`.
    pub fn open_project(project_root: &Path, max_bytes: u64) -> Result<Self, DdcError> {
        Self::open(&project_root.join(DDC_DIR), max_bytes)
    }

    /// Opens (or creates) a cache folder and totals what is in it.
    pub fn open(root: &Path, max_bytes: u64) -> Result<Self, DdcError> {
        let entries = root.join("entries");
        std::fs::create_dir_all(&entries).map_err(|e| DdcError::io(&entries, e))?;
        let mut sizes = BTreeMap::new();
        for shard in std::fs::read_dir(&entries).map_err(|e| DdcError::io(&entries, e))? {
            let Ok(shard) = shard else { continue };
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(key) = name.to_str().and_then(CacheKey::parse) else {
                    continue;
                };
                if let Ok(meta) = file.metadata() {
                    sizes.insert(key, meta.len());
                }
            }
        }
        let stats = DdcStats {
            entries: sizes.len() as u64,
            bytes: sizes.values().sum(),
            ..DdcStats::default()
        };
        Ok(Self {
            root: root.to_path_buf(),
            max_bytes: max_bytes.max(1),
            inner: Arc::new(Mutex::new(Inner { stats, sizes })),
            shared: None,
        })
    }

    /// Puts a shared cache behind this one. A local miss reads through to it and keeps what it
    /// finds; with `write`, everything this cache stores or serves is written to it as well.
    /// Leave `write` off on developer and agent machines, so a broken toolchain cannot poison
    /// the cache everyone reads (`ddc.shared_write`).
    ///
    /// A cache that asks for it ([`SharedCache::write_behind`], a network store) gets a write
    /// queue of [`DEFAULT_SHARED_QUEUE_BYTES`]; see [`with_shared_queue`](Self::with_shared_queue).
    pub fn with_shared(self, cache: Arc<dyn SharedCache>, write: bool) -> Self {
        self.with_shared_queue(cache, write, DEFAULT_SHARED_QUEUE_BYTES)
    }

    /// [`with_shared`](Self::with_shared) with a write queue of `queue_bytes`
    /// (`ddc.shared_write_queue_mb`). A writer over a write-behind cache sends its writes from
    /// one background thread, so no cook worker waits on the network; a write that would take
    /// the queue past `queue_bytes` is dropped and counted (`shared_dropped`). 0, a folder
    /// share and a reader write on the calling thread, as APIPE-09 does.
    pub fn with_shared_queue(
        mut self,
        cache: Arc<dyn SharedCache>,
        write: bool,
        queue_bytes: u64,
    ) -> Self {
        let errors = Arc::new(AtomicU32::new(0));
        let queue = (write && queue_bytes > 0 && cache.write_behind())
            .then(|| {
                WriteQueue::start(
                    Arc::clone(&cache),
                    Arc::clone(&self.inner),
                    Arc::clone(&errors),
                    queue_bytes,
                )
            })
            .flatten();
        self.shared = Some(Shared {
            cache,
            write,
            errors,
            known: Mutex::new(BTreeMap::new()),
            queue,
        });
        self
    }

    /// Waits up to `timeout` for queued shared writes to be sent; true when none are left. A
    /// cook calls it before it reports, so a CI job does not exit with uploads still queued.
    /// Without a queue it returns true at once.
    pub fn flush_shared(&self, timeout: Duration) -> bool {
        self.shared
            .as_ref()
            .and_then(|s| s.queue.as_ref())
            .is_none_or(|q| q.flush(timeout))
    }

    /// Shared writes queued and not yet sent: entries and bytes.
    pub fn shared_pending(&self) -> (u64, u64) {
        self.shared
            .as_ref()
            .and_then(|s| s.queue.as_ref())
            .map_or((0, 0), WriteQueue::pending)
    }

    /// Asks the shared cache about many keys at once, before they are read: every key the
    /// local cache lacks (and, for a writer, the rest too, to know which local entries to
    /// upload) goes in one [`SharedCache::contains_many`]. A later [`get`](Self::get) of a key
    /// the shared cache lacks counts a miss with no request, so a cold cook of many steps costs
    /// a few batched round trips rather than one request a step. Returns how many local
    /// misses the shared cache holds. A failed batch counts one shared error and changes
    /// nothing else.
    pub fn lookup_shared(&self, keys: &[CacheKey]) -> usize {
        let Some(shared) = self.live_shared() else {
            return 0;
        };
        let asked: Vec<CacheKey> = {
            let inner = self.lock();
            let mut asked: Vec<CacheKey> = keys
                .iter()
                .filter(|key| shared.write || !inner.sizes.contains_key(key))
                .copied()
                .collect();
            asked.sort_unstable();
            asked.dedup();
            asked
        };
        if asked.is_empty() {
            return 0;
        }
        self.lock().stats.shared_lookups += asked.len() as u64;
        let Some(answers) = self.shared_result(shared, shared.cache.contains_many(&asked)) else {
            return 0;
        };
        if answers.len() != asked.len() {
            return 0;
        }
        let local: Vec<bool> = {
            let inner = self.lock();
            asked.iter().map(|k| inner.sizes.contains_key(k)).collect()
        };
        let mut known = shared.known.lock().unwrap_or_else(|e| e.into_inner());
        let mut hits = 0;
        for ((key, there), local) in asked.into_iter().zip(answers).zip(local) {
            known.insert(key, there);
            hits += usize::from(there && !local);
        }
        hits
    }

    /// What the last batch said about `key`, taken out.
    fn take_known(shared: &Shared, key: &CacheKey) -> Option<bool> {
        shared
            .known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key)
    }

    /// The shared cache's description and whether this cache writes to it.
    pub fn shared(&self) -> Option<(String, bool)> {
        self.shared.as_ref().map(|s| (s.cache.describe(), s.write))
    }

    /// Whether the shared cache failed `SHARED_ERROR_LIMIT` times in a row and is being left
    /// alone until the cache is reopened.
    pub fn shared_offline(&self) -> bool {
        self.shared
            .as_ref()
            .is_some_and(|s| s.errors.load(Ordering::Relaxed) >= SHARED_ERROR_LIMIT)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    fn path(&self, key: &CacheKey) -> PathBuf {
        entry_path(&self.root.join("entries"), key)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        lock_inner(&self.inner)
    }

    /// Whether the local cache holds `key`.
    pub fn contains(&self, key: &CacheKey) -> bool {
        self.lock().sizes.contains_key(key)
    }

    /// The shared cache, unless there is none or it is offline.
    fn live_shared(&self) -> Option<&Shared> {
        self.shared
            .as_ref()
            .filter(|s| s.errors.load(Ordering::Relaxed) < SHARED_ERROR_LIMIT)
    }

    fn shared_result<T>(&self, shared: &Shared, result: Result<T, DdcError>) -> Option<T> {
        record(&self.inner, &shared.errors, result)
    }

    /// The bytes stored under `key`, checked against their hash. A local miss asks the shared
    /// cache, and a shared hit is kept locally.
    pub fn get(&self, key: &CacheKey) -> Option<Vec<u8>> {
        let path = self.path(key);
        let found = std::fs::read(&path)
            .ok()
            .map(|entry| (entry_ok(&entry), entry));
        let mut inner = self.lock();
        match found {
            Some((true, mut entry)) => {
                inner.stats.hits += 1;
                drop(inner);
                // Recency for eviction; best effort.
                if let Ok(file) = std::fs::File::options().append(true).open(&path) {
                    // Eviction reads file times, which are wall-clock by nature.
                    #[allow(clippy::disallowed_methods)]
                    let _ = file.set_modified(SystemTime::now());
                }
                self.write_back(key, &entry);
                Some(entry.split_off(HEADER))
            }
            Some((false, _)) => {
                inner.stats.corrupt += 1;
                if let Some(size) = inner.sizes.remove(key) {
                    inner.stats.bytes -= size.min(inner.stats.bytes);
                    inner.stats.entries -= 1;
                }
                drop(inner);
                let _ = std::fs::remove_file(&path);
                self.get_shared(key)
            }
            None => {
                drop(inner);
                self.get_shared(key)
            }
        }
    }

    /// A local miss: the shared cache's entry if it has a whole one, kept locally.
    fn get_shared(&self, key: &CacheKey) -> Option<Vec<u8>> {
        // A batch already said the shared cache lacks it: a miss with no request.
        if let Some(shared) = self.live_shared()
            && Self::take_known(shared, key) == Some(false)
        {
            let mut inner = self.lock();
            inner.stats.misses += 1;
            inner.stats.shared_misses += 1;
            inner.stats.shared_known_misses += 1;
            return None;
        }
        // `None`: not asked or the read failed; `Some(None)`: asked, and it has no entry.
        let asked = self
            .live_shared()
            .map(|shared| self.shared_result(shared, shared.cache.get(key)));
        let Some(Some(Some(mut entry))) = asked else {
            let mut inner = self.lock();
            inner.stats.misses += 1;
            if matches!(asked, Some(Some(None))) {
                inner.stats.shared_misses += 1;
            }
            return None;
        };
        if !entry_ok(&entry) {
            // A reader never deletes from the shared cache; a writer's next put replaces it.
            let mut inner = self.lock();
            inner.stats.shared_corrupt += 1;
            inner.stats.misses += 1;
            return None;
        }
        {
            let mut inner = self.lock();
            inner.stats.hits += 1;
            inner.stats.shared_hits += 1;
            inner.stats.bytes_down += entry.len() as u64;
        }
        // Keeping it locally is best effort: the bytes are good either way.
        let _ = self.store_local(key, &entry);
        Some(entry.split_off(HEADER))
    }

    /// A writer's local hit: the shared cache gets the entry if it has none, so turning
    /// `ddc.shared_write` on fills the shared cache from a warm local one.
    fn write_back(&self, key: &CacheKey, entry: &[u8]) {
        let Some(shared) = self.live_shared().filter(|s| s.write) else {
            return;
        };
        match Self::take_known(shared, key) {
            // A batch saw it there: nothing to send.
            Some(true) => {}
            // A batch saw it missing: a plain put, with no check first.
            Some(false) => self.put_shared(shared, key, entry, false),
            None => self.put_shared(shared, key, entry, true),
        }
    }

    /// Sends a write to the shared cache: through the queue when there is one, else here.
    fn put_shared(&self, shared: &Shared, key: &CacheKey, entry: &[u8], if_absent: bool) {
        let write = Write {
            key: *key,
            entry: entry.to_vec(),
            if_absent,
        };
        match &shared.queue {
            Some(queue) => {
                if !queue.push(write) {
                    self.lock().stats.shared_dropped += 1;
                }
            }
            None => {
                send_write(&self.inner, &shared.errors, shared.cache.as_ref(), &write);
            }
        }
    }

    fn store_local(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError> {
        write_entry(&self.path(key), entry)?;
        let over = {
            let mut inner = self.lock();
            let size = entry.len() as u64;
            if let Some(old) = inner.sizes.insert(*key, size) {
                inner.stats.bytes -= old.min(inner.stats.bytes);
            } else {
                inner.stats.entries += 1;
            }
            inner.stats.bytes += size;
            inner.stats.bytes > self.max_bytes
        };
        if over {
            self.trim(self.max_bytes * 9 / 10);
        }
        Ok(())
    }

    /// Stores bytes under `key`, then trims the local cache if it is over its cap. A cache that
    /// writes to the shared cache stores them there too; a failed shared write is counted
    /// (`shared_errors`) and does not fail the put.
    pub fn put(&self, key: &CacheKey, bytes: &[u8]) -> Result<(), DdcError> {
        let entry = frame(bytes);
        self.store_local(key, &entry)?;
        self.lock().stats.puts += 1;
        if let Some(shared) = self.live_shared().filter(|s| s.write) {
            Self::take_known(shared, key);
            self.put_shared(shared, key, &entry, false);
        }
        Ok(())
    }

    /// The cached bytes for `key`, or `cook`'s output, stored. The flag is true for a hit.
    pub fn get_or_cook<E: From<DdcError>>(
        &self,
        key: &CacheKey,
        cook: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<(Vec<u8>, bool), E> {
        if let Some(bytes) = self.get(key) {
            return Ok((bytes, true));
        }
        let bytes = cook()?;
        self.put(key, &bytes)?;
        Ok((bytes, false))
    }

    /// Deletes least recently used local entries until the cache holds at most `target` bytes.
    /// Returns how many were deleted.
    pub fn trim(&self, target: u64) -> usize {
        let keys: Vec<(CacheKey, u64)> = self.lock().sizes.iter().map(|(k, s)| (*k, *s)).collect();
        let mut aged: Vec<(SystemTime, CacheKey, u64)> = keys
            .into_iter()
            .map(|(key, size)| {
                let when = std::fs::metadata(self.path(&key))
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (when, key, size)
            })
            .collect();
        aged.sort();
        let mut removed = 0;
        for (_, key, size) in aged {
            let mut inner = self.lock();
            if inner.stats.bytes <= target {
                break;
            }
            if std::fs::remove_file(self.path(&key)).is_ok() || !self.path(&key).exists() {
                inner.sizes.remove(&key);
                inner.stats.bytes -= size.min(inner.stats.bytes);
                inner.stats.entries -= 1;
                inner.stats.evictions += 1;
                removed += 1;
            }
        }
        removed
    }

    pub fn stats(&self) -> DdcStats {
        self.lock().stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_never_prints_its_password() {
        let cases = [
            ("https://user:pw@host/ddc", "https://<redacted>@host/ddc"),
            ("https://pw@host", "https://<redacted>@host"),
            ("https://user:p/w@host/ddc", "https://<redacted>@host/ddc"),
            ("s3://key:pw@bucket/p", "s3://<redacted>@bucket/p"),
            // A password with any of ? # & or a space is cut by the last @, not at them.
            ("https://u:p?w@host/ddc", "https://<redacted>@host/ddc"),
            ("https://u:p#w@host/ddc", "https://<redacted>@host/ddc"),
            ("https://u:p&w@host/ddc", "https://<redacted>@host/ddc"),
            ("https://u:p w@host/ddc", "https://<redacted>@host/ddc"),
            ("https://u:p@w@host", "https://<redacted>@host"),
            // A nested endpoint's user and password go with everything before them.
            (
                "s3://b?region=x&endpoint=https://u:pw@h:9000&style=path",
                "s3://<redacted>@h:9000&style=path",
            ),
            // A query keeps only what is never secret.
            (
                "s3://b/p?region=eu-west-1&endpoint=https://h:9000&style=path",
                "s3://b/p?region=eu-west-1&endpoint=https://h:9000&style=path",
            ),
            (
                "https://host/ddc?access_token=pw&x",
                "https://host/ddc?<redacted>&<redacted>",
            ),
            // A name that is not one of the three settings goes whole (APIPE-46, N6).
            (
                "https://host/ddc?SECRETNAME=x",
                "https://host/ddc?<redacted>",
            ),
            (
                "s3://b?SECRETNAME=x&region=us-east-1",
                "s3://b?<redacted>&region=us-east-1",
            ),
            ("s3://b?X-Amz-Signature=pw", "s3://b?<redacted>"),
            // An endpoint is kept only when it is an http or https address.
            ("s3://b?endpoint=SECRETVALUE", "s3://b?endpoint=<redacted>"),
            (
                "s3://b?endpoint=ftp://SECRETVALUE",
                "s3://b?endpoint=<redacted>",
            ),
            (
                "s3://b?endpoint=https:SECRETVALUE",
                "s3://b?endpoint=<redacted>",
            ),
            (
                "s3://b?style=virtual&region=ap-south-2&endpoint=http://minio.local:9000",
                "s3://b?style=virtual&region=ap-south-2&endpoint=http://minio.local:9000",
            ),
            (
                "s3://b?endpoint=https://h?token=pw",
                "s3://b?endpoint=<redacted>",
            ),
            ("https://host/ddc#pw", "https://host/ddc#<redacted>"),
            (
                "s3://b?region=PW&style=pw",
                "s3://b?region=<redacted>&style=<redacted>",
            ),
            ("https://host/ddc", "https://host/ddc"),
            ("/mnt/team@home/ddc", "/mnt/team@home/ddc"),
            ("", ""),
        ];
        for (url, shown) in cases {
            assert_eq!(redact_address(url), shown);
            assert!(!redact_address(url).contains("SECRET"), "{url}");
        }
        let by_hand = DdcError::SharedUrl {
            url: "https://user:pw@host".into(),
            reason: "refused".into(),
        };
        assert!(!by_hand.to_string().contains("pw"), "{by_hand}");
        let built = DdcError::shared_url("https://user:pw@host", "refused");
        assert!(!format!("{built:?}").contains("pw"));
        assert_eq!(built.to_string(), by_hand.to_string());
    }
    use crate::shared::FolderShare;

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("euc-ddc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn key(n: u32) -> CacheKey {
        CacheKey::builder("t", 1)
            .input("n", &n.to_le_bytes())
            .finish()
    }

    #[test]
    fn hits_misses_corruption_and_the_size_cap() {
        let dir = scratch("cap");
        let ddc = DerivedDataCache::open(&dir, 10_000).unwrap();
        assert_eq!(ddc.get(&key(0)), None);
        ddc.put(&key(0), b"cooked").unwrap();
        assert_eq!(ddc.get(&key(0)).as_deref(), Some(b"cooked".as_slice()));
        let stats = ddc.stats();
        assert_eq!(
            (stats.hits, stats.misses, stats.puts, stats.entries),
            (1, 1, 1, 1)
        );

        // A reopened cache sees the entry.
        let again = DerivedDataCache::open(&dir, 10_000).unwrap();
        assert_eq!(again.stats().entries, 1);
        assert!(again.get(&key(0)).is_some());

        // A flipped byte is caught, deleted and counted.
        let path = ddc.path(&key(0));
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(ddc.get(&key(0)), None);
        assert_eq!(ddc.stats().corrupt, 1);
        assert!(!path.exists());

        // Over the cap, the oldest entries go first.
        for n in 1..=12 {
            ddc.put(&key(n), &[n as u8; 1000]).unwrap();
            let when =
                SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + u64::from(n));
            let file = std::fs::File::options()
                .append(true)
                .open(ddc.path(&key(n)))
                .unwrap();
            file.set_modified(when).unwrap();
        }
        let stats = ddc.stats();
        assert!(stats.bytes <= 10_000, "{stats:?}");
        assert!(stats.evictions > 0);
        assert!(ddc.get(&key(12)).is_some(), "the newest stays");
        assert!(ddc.get(&key(1)).is_none(), "the oldest went");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pair(name: &str, write: bool) -> (DerivedDataCache, PathBuf, PathBuf) {
        let local = scratch(&format!("{name}-local"));
        let share = scratch(&format!("{name}-share"));
        std::fs::create_dir_all(&share).unwrap();
        let shared = Arc::new(FolderShare::open(&share, write).unwrap());
        let ddc = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(shared, write);
        (ddc, local, share)
    }

    #[test]
    fn a_writer_fills_the_shared_cache_and_a_reader_reads_through() {
        let (writer, writer_dir, share) = pair("fill-w", true);
        writer.put(&key(1), b"one").unwrap();
        let stats = writer.stats();
        assert_eq!((stats.puts, stats.shared_puts), (1, 1));
        assert!(stats.bytes_up > 3);

        // Another machine: an empty local cache, the same share, read only.
        let local = scratch("fill-r-local");
        let reader = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, false).unwrap()), false);
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"one".as_slice()));
        assert_eq!(reader.get(&key(2)), None);
        let stats = reader.stats();
        assert_eq!(
            (
                stats.hits,
                stats.misses,
                stats.shared_hits,
                stats.shared_misses
            ),
            (1, 1, 1, 1)
        );
        // The hit was kept locally: the next read does not touch the share.
        std::fs::remove_dir_all(&share).unwrap();
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"one".as_slice()));
        assert_eq!(reader.stats().shared_hits, 1);
        for dir in [writer_dir, local] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_reader_never_writes_to_the_shared_cache() {
        let (reader, local, share) = pair("policy", false);
        reader.put(&key(1), b"mine").unwrap();
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"mine".as_slice()));
        assert_eq!(reader.stats().shared_puts, 0);
        assert!(
            !share.join("v1").exists(),
            "a read-only machine leaves the share as it found it"
        );
        for dir in [local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_corrupt_shared_entry_is_a_miss_and_is_not_kept() {
        let (writer, writer_dir, share) = pair("corrupt-w", true);
        writer.put(&key(1), b"good bytes").unwrap();
        let path = entry_path(&share.join("v1/entries"), &key(1));
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, bytes).unwrap();

        let local = scratch("corrupt-r-local");
        let reader = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, false).unwrap()), false);
        assert_eq!(reader.get(&key(1)), None);
        let stats = reader.stats();
        assert_eq!(
            (stats.shared_corrupt, stats.misses, stats.entries),
            (1, 1, 0)
        );
        assert!(path.exists(), "a reader does not delete from the share");
        // The writer's next put replaces it.
        writer.put(&key(1), b"good bytes").unwrap();
        assert_eq!(
            reader.get(&key(1)).as_deref(),
            Some(b"good bytes".as_slice())
        );
        for dir in [writer_dir, local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_writers_local_hit_backfills_the_shared_cache() {
        let local = scratch("backfill-local");
        let share = scratch("backfill-share");
        std::fs::create_dir_all(&share).unwrap();
        // Warm the local cache with no shared cache.
        DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .put(&key(1), b"warm")
            .unwrap();
        let writer = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(FolderShare::open(&share, true).unwrap()), true);
        assert_eq!(writer.get(&key(1)).as_deref(), Some(b"warm".as_slice()));
        assert_eq!(writer.stats().shared_puts, 1);
        assert!(share.join("v1/entries").is_dir());
        // A second hit finds it there and does not write again.
        writer.get(&key(1)).unwrap();
        assert_eq!(writer.stats().shared_puts, 1);
        for dir in [local, share] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A share that fails: every call is an error.
    struct Broken;

    impl SharedCache for Broken {
        fn describe(&self) -> String {
            "broken".into()
        }
        fn get(&self, _: &CacheKey) -> Result<Option<Vec<u8>>, DdcError> {
            Err(DdcError::Io {
                path: "broken".into(),
                reason: "unplugged".into(),
            })
        }
        fn contains(&self, _: &CacheKey) -> Result<bool, DdcError> {
            self.get(&CacheKey([0; 32])).map(|_| false)
        }
        fn put(&self, _: &CacheKey, _: &[u8]) -> Result<(), DdcError> {
            self.get(&CacheKey([0; 32])).map(|_| ())
        }
    }

    #[test]
    fn an_unreachable_shared_cache_degrades_to_local() {
        let local = scratch("offline");
        let ddc = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(Arc::new(Broken), true);
        // Puts and gets still work locally, and each failure is counted.
        ddc.put(&key(0), b"local").unwrap();
        assert_eq!(ddc.get(&key(100)), None);
        assert!(!ddc.shared_offline());
        for n in 1..20 {
            ddc.put(&key(n), b"local").unwrap();
        }
        assert!(ddc.shared_offline());
        let errors = ddc.stats().shared_errors;
        assert_eq!(errors, u64::from(SHARED_ERROR_LIMIT));
        // Offline, the share is not asked again.
        assert_eq!(ddc.get(&key(0)).as_deref(), Some(b"local".as_slice()));
        assert_eq!(ddc.get(&key(200)), None);
        assert_eq!(ddc.stats().shared_errors, errors);
        let _ = std::fs::remove_dir_all(local);
    }

    /// An in-memory shared cache that counts its calls, can hold its writes until released and
    /// says whether it wants write-behind.
    #[derive(Default)]
    struct Memory {
        entries: Mutex<BTreeMap<CacheKey, Vec<u8>>>,
        calls: Mutex<Vec<&'static str>>,
        behind: bool,
        /// While true, `put` waits.
        hold: Mutex<bool>,
        released: Condvar,
    }

    impl Memory {
        fn calls(&self, name: &str) -> usize {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| **c == name)
                .count()
        }
        fn release(&self) {
            *self.hold.lock().unwrap() = false;
            self.released.notify_all();
        }
    }

    impl SharedCache for Memory {
        fn describe(&self) -> String {
            "memory".into()
        }
        fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, DdcError> {
            self.calls.lock().unwrap().push("get");
            Ok(self.entries.lock().unwrap().get(key).cloned())
        }
        fn contains(&self, key: &CacheKey) -> Result<bool, DdcError> {
            self.calls.lock().unwrap().push("contains");
            Ok(self.entries.lock().unwrap().contains_key(key))
        }
        fn contains_many(&self, keys: &[CacheKey]) -> Result<Vec<bool>, DdcError> {
            self.calls.lock().unwrap().push("contains_many");
            let entries = self.entries.lock().unwrap();
            Ok(keys.iter().map(|k| entries.contains_key(k)).collect())
        }
        fn put(&self, key: &CacheKey, entry: &[u8]) -> Result<(), DdcError> {
            let mut hold = self.hold.lock().unwrap();
            while *hold {
                hold = self.released.wait(hold).unwrap();
            }
            drop(hold);
            self.calls.lock().unwrap().push("put");
            self.entries.lock().unwrap().insert(*key, entry.to_vec());
            Ok(())
        }
        fn write_behind(&self) -> bool {
            self.behind
        }
    }

    #[test]
    fn lookup_shared_remembers_misses_and_put_forgets() {
        let local = scratch("lookup");
        let memory = Arc::new(Memory::default());
        memory.entries.lock().unwrap().insert(key(1), frame(b"one"));
        let reader = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(memory.clone(), false);
        reader.put(&key(9), b"local").unwrap();
        // Key 9 is local, so a reader does not ask about it; 1 is there, 2 and 3 are not.
        assert_eq!(
            reader.lookup_shared(&[key(1), key(2), key(3), key(9), key(2)]),
            1
        );
        assert_eq!(memory.calls("contains_many"), 1);
        assert_eq!(reader.stats().shared_lookups, 3);
        // A known miss asks nothing; a known hit is read.
        assert_eq!(reader.get(&key(2)), None);
        assert_eq!(memory.calls("get"), 0);
        assert_eq!(reader.get(&key(1)).as_deref(), Some(b"one".as_slice()));
        assert_eq!(memory.calls("get"), 1);
        let stats = reader.stats();
        assert_eq!(
            (
                stats.shared_known_misses,
                stats.shared_misses,
                stats.shared_hits
            ),
            (1, 1, 1)
        );
        // What a batch said is used once: a second read of 2 asks again.
        assert_eq!(reader.get(&key(2)), None);
        assert_eq!(memory.calls("get"), 1 + 1);
        // A put forgets what the batch said about its key.
        reader.lookup_shared(&[key(3)]);
        reader.put(&key(3), b"three").unwrap();
        assert_eq!(reader.get(&key(3)).as_deref(), Some(b"three".as_slice()));
        assert_eq!(reader.stats().shared_known_misses, 1);
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn a_writer_asks_about_local_hits_and_uploads_only_the_missing() {
        let local = scratch("lookup-w");
        DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .put(&key(1), b"one")
            .unwrap();
        DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .put(&key(2), b"two")
            .unwrap();
        let memory = Arc::new(Memory::default());
        memory.entries.lock().unwrap().insert(key(1), frame(b"one"));
        let writer = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(memory.clone(), true);
        // Both keys are local, yet a writer asks: it uploads what the shared cache lacks.
        assert_eq!(writer.lookup_shared(&[key(1), key(2)]), 0);
        assert_eq!(writer.stats().shared_lookups, 2);
        writer.get(&key(1)).unwrap();
        writer.get(&key(2)).unwrap();
        // 1 was there (nothing sent); 2 was not (a plain put, no check first).
        assert_eq!((memory.calls("contains"), memory.calls("put")), (0, 1));
        assert_eq!(writer.stats().shared_puts, 1);
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn write_behind_puts_leave_the_worker_and_flush() {
        let local = scratch("behind");
        let memory = Arc::new(Memory {
            behind: true,
            hold: Mutex::new(true),
            ..Memory::default()
        });
        let writer = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared(memory.clone(), true);
        // The shared cache is holding every put, yet the worker's put returns at once.
        writer.put(&key(1), b"one").unwrap();
        writer.put(&key(2), b"two").unwrap();
        assert_eq!(writer.shared_pending().0, 2);
        assert!(!writer.flush_shared(Duration::from_millis(20)));
        assert_eq!(writer.stats().shared_puts, 0);
        memory.release();
        assert!(writer.flush_shared(Duration::from_secs(10)));
        assert_eq!(writer.shared_pending(), (0, 0));
        let stats = writer.stats();
        assert_eq!(
            (stats.puts, stats.shared_puts, stats.shared_dropped),
            (2, 2, 0)
        );
        assert_eq!(memory.entries.lock().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn a_full_write_queue_drops_and_counts() {
        let local = scratch("full");
        let memory = Arc::new(Memory {
            behind: true,
            hold: Mutex::new(true),
            ..Memory::default()
        });
        // Room for about two framed entries of 100 bytes.
        let writer = DerivedDataCache::open(&local, 1 << 20)
            .unwrap()
            .with_shared_queue(memory.clone(), true, 300);
        for n in 0..5 {
            writer.put(&key(n), &[n as u8; 100]).unwrap();
        }
        // One may be in the writer's hands; the rest wait or were dropped. Nothing failed.
        let dropped = writer.stats().shared_dropped;
        assert!(dropped >= 2, "{dropped}");
        assert_eq!(writer.stats().puts, 5);
        memory.release();
        assert!(writer.flush_shared(Duration::from_secs(10)));
        let stats = writer.stats();
        assert_eq!(stats.shared_puts + stats.shared_dropped, 5);
        // A reader and a zero queue never start a thread: the put is synchronous.
        let sync = DerivedDataCache::open(&scratch("full-sync"), 1 << 20)
            .unwrap()
            .with_shared_queue(
                Arc::new(Memory {
                    behind: true,
                    ..Memory::default()
                }),
                true,
                0,
            );
        sync.put(&key(1), b"x").unwrap();
        assert_eq!(sync.stats().shared_puts, 1);
        let _ = std::fs::remove_dir_all(local);
        let _ = std::fs::remove_dir_all(scratch("full-sync"));
    }

    #[test]
    fn dropping_the_cache_sends_what_is_queued() {
        let local = scratch("drop");
        let memory = Arc::new(Memory {
            behind: true,
            ..Memory::default()
        });
        {
            let writer = DerivedDataCache::open(&local, 1 << 20)
                .unwrap()
                .with_shared(memory.clone(), true);
            for n in 0..20 {
                writer.put(&key(n), b"entry").unwrap();
            }
        }
        assert_eq!(memory.entries.lock().unwrap().len(), 20);
        let _ = std::fs::remove_dir_all(local);
    }

    #[test]
    fn put_if_absent_default_checks_first() {
        let memory = Memory::default();
        assert!(memory.put_if_absent(&key(1), b"a").unwrap());
        assert!(!memory.put_if_absent(&key(1), b"b").unwrap());
        assert_eq!(memory.entries.lock().unwrap()[&key(1)], b"a");
        assert_eq!(
            Memory::default().contains_many(&[key(1)]).unwrap(),
            vec![false]
        );
    }

    #[test]
    fn get_or_cook_cooks_once() {
        let dir = scratch("goc");
        let ddc = DerivedDataCache::open(&dir, 1 << 20).unwrap();
        let mut runs = 0;
        for expect_hit in [false, true] {
            let (bytes, hit) = ddc
                .get_or_cook::<DdcError>(&key(5), || {
                    runs += 1;
                    Ok(b"five".to_vec())
                })
                .unwrap();
            assert_eq!((bytes.as_slice(), hit), (b"five".as_slice(), expect_hit));
        }
        assert_eq!(runs, 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
