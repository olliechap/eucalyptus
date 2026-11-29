//! Metric values: named counters and gauges, and keyed samples recorded on per-thread shards.
//!
//! [`Metrics::record`] takes a [`MetricKey`] interned by [`MetricRegistry::key`] and adds the
//! sample to the calling thread's own shard, so many jobs can record at once without a lock:
//! a shard is written by one thread only, with relaxed atomics. [`Metrics::merge`] sums every
//! shard into the totals that [`Metrics::recorded`] reads; the frame loop calls it at frame
//! end. Shards are cumulative and never reset, so merging at any time gives the totals so far.
//!
//! A hot path takes a [`MetricRecorder`] from [`Metrics::recorder`] once, for a job, a batch or
//! a frame's update, and records through it (DIAG-10): it holds this thread's shard, so a record
//! is the slot's index arithmetic, one `OnceLock::get` and plain stores, with no thread-local
//! lookup. The keyed [`Metrics::record`] stays for tools and one-off samples. Both write the
//! same shard, the one this thread has for that `Metrics`.
//!
//! **Single writer.** A slot is written by one thread only, so its writes are a relaxed load
//! and a store, not read-modify-writes. The types keep it so: a thread reaches only its own
//! shard through [`Metrics::record`], and a [`MetricRecorder`] is neither `Send` nor `Sync`, so
//! it never leaves the thread that made it and is never shared with another. Every field is an
//! `AtomicU64`, so a reader on another thread ([`Metrics::merge`]) reads whole values, never a
//! torn one; breaking the invariant could only lose updates, never be undefined behaviour.
//! A merge that runs while a thread records may see one field of a sample and not the next
//! (the count after a record and the sum before it), as separate read-modify-writes could;
//! shards are cumulative, so the next merge is exact, and a merge after a join or the frame's
//! end sees everything.
//!
//! [`MetricRegistry::key`]: crate::MetricRegistry::key

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::registry::MAX_METRICS;

/// A registered metric's interned index, from [`MetricRegistry::key`](crate::MetricRegistry::key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MetricKey(pub(crate) u32);

impl MetricKey {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Upper bounds of the first four histogram buckets; the fifth holds the rest.
pub const HISTOGRAM_BOUNDS: [f64; 4] = [1.0, 4.0, 16.0, 64.0];
const BUCKETS: usize = HISTOGRAM_BOUNDS.len() + 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Histogram {
    bounds: [f64; 4],
    counts: [u64; BUCKETS],
}

impl Histogram {
    pub fn new() -> Self {
        Self {
            bounds: HISTOGRAM_BOUNDS,
            counts: [0; BUCKETS],
        }
    }

    /// The bucket `value` falls in.
    pub fn bucket(value: f64) -> usize {
        HISTOGRAM_BOUNDS
            .iter()
            .position(|bound| value < *bound)
            .unwrap_or(BUCKETS - 1)
    }

    pub fn record(&mut self, value: f64) {
        let index = self
            .bounds
            .iter()
            .position(|bound| value < *bound)
            .unwrap_or(self.counts.len() - 1);
        self.counts[index] = self.counts[index].saturating_add(1);
    }

    pub fn count(&self) -> u64 {
        self.counts.iter().copied().sum()
    }

    pub fn counts(&self) -> &[u64; BUCKETS] {
        &self.counts
    }

    pub fn bounds(&self) -> &[f64; 4] {
        &self.bounds
    }
}

impl Default for Histogram {
    fn default() -> Self {
        Self::new()
    }
}

/// Every sample recorded for one key, merged across threads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recorded {
    pub count: u64,
    pub sum: f64,
    pub histogram: Histogram,
}

/// One key's slot in a shard.
///
/// The single-writer invariant: only the thread that owns the shard writes a slot, through
/// [`Metrics::record`] on that thread or a [`MetricRecorder`] made there (which cannot leave
/// it). So [`Slot::add`]'s load-then-store loses nothing: a thread's relaxed load sees its own
/// latest store to the same location. Other threads only read, in [`Metrics::merge`].
struct Slot {
    count: AtomicU64,
    /// The sum's `f64` bits.
    sum: AtomicU64,
    buckets: [AtomicU64; BUCKETS],
}

impl Slot {
    fn new() -> Self {
        Self {
            count: AtomicU64::new(0),
            sum: AtomicU64::new(0f64.to_bits()),
            buckets: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }

    /// Adds one sample. Single writer (see [`Slot`]): plain relaxed stores of the loaded value
    /// moved on, with the count and bucket wrapping as `fetch_add` does and the sum the same
    /// expression as before, so the totals are bit-identical to read-modify-writes.
    #[inline]
    fn add(&self, value: f64) {
        let count = self.count.load(Ordering::Relaxed);
        self.count.store(count.wrapping_add(1), Ordering::Relaxed);
        let sum = self.sum.load(Ordering::Relaxed);
        self.sum
            .store((f64::from_bits(sum) + value).to_bits(), Ordering::Relaxed);
        let bucket = &self.buckets[Histogram::bucket(value)];
        let n = bucket.load(Ordering::Relaxed);
        bucket.store(n.wrapping_add(1), Ordering::Relaxed);
    }
}

const CHUNK: usize = 64;
const CHUNKS: usize = MAX_METRICS.div_ceil(CHUNK);

/// One thread's slots, made a chunk of [`CHUNK`] keys at a time on first use.
struct Shard {
    chunks: [OnceLock<Box<[Slot]>>; CHUNKS],
}

impl Shard {
    fn new() -> Self {
        Self {
            chunks: std::array::from_fn(|_| OnceLock::new()),
        }
    }

    #[inline]
    fn slot(&self, key: MetricKey) -> Option<&Slot> {
        let index = key.index();
        let chunk = self.chunks.get(index / CHUNK)?;
        let slots = chunk.get_or_init(|| (0..CHUNK).map(|_| Slot::new()).collect());
        slots.get(index % CHUNK)
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// This thread's shard for each live [`Metrics`], by id.
    static SHARDS: RefCell<Vec<(u64, Arc<Shard>)>> = const { RefCell::new(Vec::new()) };
}

pub struct Metrics {
    id: u64,
    counters: Mutex<BTreeMap<&'static str, u64>>,
    gauges: Mutex<BTreeMap<&'static str, i64>>,
    /// Every thread's shard, taken when a thread first records here.
    shards: Mutex<Vec<Arc<Shard>>>,
    merged: Mutex<Vec<Recorded>>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            counters: Mutex::default(),
            gauges: Mutex::default(),
            shards: Mutex::default(),
            merged: Mutex::default(),
        }
    }
}

impl Metrics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn inc(&self, name: &'static str, by: u64) {
        let mut counters = self.counters.lock().expect("metrics");
        *counters.entry(name).or_insert(0) += by;
    }

    pub fn get(&self, name: &str) -> u64 {
        self.counters
            .lock()
            .expect("metrics")
            .get(name)
            .copied()
            .unwrap_or(0)
    }

    pub fn set_gauge(&self, name: &'static str, value: i64) {
        self.gauges.lock().expect("metrics").insert(name, value);
    }

    /// Removes a gauge, for a value that is not measured right now.
    pub fn remove_gauge(&self, name: &str) {
        self.gauges.lock().expect("metrics").remove(name);
    }

    /// Whether a gauge has a value.
    pub fn has_gauge(&self, name: &str) -> bool {
        self.gauges.lock().expect("metrics").contains_key(name)
    }

    pub fn gauge(&self, name: &str) -> i64 {
        self.gauges
            .lock()
            .expect("metrics")
            .get(name)
            .copied()
            .unwrap_or(0)
    }

    /// Adds one sample for `key` to this thread's shard. Takes no lock after the thread's first
    /// record here, but finds the shard in a thread-local list each call: a hot path records
    /// through a [`MetricRecorder`] instead. During the thread's teardown, once its
    /// thread-locals are gone, it records nothing.
    pub fn record(&self, key: MetricKey, value: f64) {
        let _ = SHARDS.try_with(|shards| {
            let mut shards = shards.borrow_mut();
            let shard = self.thread_shard(&mut shards);
            if let Some(slot) = shard.slot(key) {
                slot.add(value);
            }
        });
    }

    /// A recorder for this thread: it holds the shard [`record`](Self::record) writes on this
    /// thread (made now if this thread has none yet), so recording through it needs no lookup.
    ///
    /// Make one per job, batch or frame update and drop it after. It is neither `Send` nor
    /// `Sync`, which keeps each shard to one writer, so it cannot be kept in a world system or a
    /// resource. During the thread's teardown, once its thread-locals are gone, the recorder
    /// gets a shard of its own that only it writes and [`merge`](Self::merge) reads.
    pub fn recorder(&self) -> MetricRecorder {
        let shard = SHARDS
            .try_with(|shards| Arc::clone(self.thread_shard(&mut shards.borrow_mut())))
            .unwrap_or_else(|_| self.new_shard());
        MetricRecorder {
            shard,
            _single_thread: PhantomData,
        }
    }

    /// This thread's shard for this `Metrics`, made and registered on first use.
    fn thread_shard<'a>(&self, shards: &'a mut Vec<(u64, Arc<Shard>)>) -> &'a Arc<Shard> {
        let index = match shards.iter().position(|(id, _)| *id == self.id) {
            Some(index) => index,
            None => {
                // Forget shards whose `Metrics` has dropped: only this list still holds them.
                shards.retain(|(_, shard)| Arc::strong_count(shard) > 1);
                shards.push((self.id, self.new_shard()));
                shards.len() - 1
            }
        };
        &shards[index].1
    }

    /// A new shard, registered for [`merge`](Self::merge).
    fn new_shard(&self) -> Arc<Shard> {
        let shard = Arc::new(Shard::new());
        self.shards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(Arc::clone(&shard));
        shard
    }

    /// Sums every thread's shard into the totals [`recorded`](Self::recorded) reads.
    pub fn merge(&self) {
        let shards: Vec<Arc<Shard>> = self
            .shards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut totals: Vec<Recorded> = Vec::new();
        for shard in &shards {
            for (chunk_index, chunk) in shard.chunks.iter().enumerate() {
                let Some(slots) = chunk.get() else {
                    continue;
                };
                for (offset, slot) in slots.iter().enumerate() {
                    let count = slot.count.load(Ordering::Relaxed);
                    if count == 0 {
                        continue;
                    }
                    let index = chunk_index * CHUNK + offset;
                    if totals.len() <= index {
                        totals.resize_with(index + 1, Recorded::default);
                    }
                    let total = &mut totals[index];
                    total.count += count;
                    total.sum += f64::from_bits(slot.sum.load(Ordering::Relaxed));
                    for (bucket, value) in slot.buckets.iter().enumerate() {
                        total.histogram.counts[bucket] += value.load(Ordering::Relaxed);
                    }
                }
            }
        }
        *self.merged.lock().unwrap_or_else(|p| p.into_inner()) = totals;
    }

    /// Every sample for `key` as of the last [`merge`](Self::merge).
    pub fn recorded(&self, key: MetricKey) -> Recorded {
        self.merged
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key.index())
            .cloned()
            .unwrap_or_default()
    }
}

/// Records samples into one thread's shard of a [`Metrics`], from [`Metrics::recorder`]: a
/// record is the slot's index arithmetic, one `OnceLock::get` and plain stores.
///
/// The single-writer invariant (see the module docs) is why it is neither `Send` nor `Sync`:
/// only the thread that made it writes its shard. It cannot be sent to another thread:
///
/// ```compile_fail,E0277
/// fn send<T: Send>(_: T) {}
/// let metrics = euc_diagnostics::Metrics::new();
/// send(metrics.recorder());
/// ```
///
/// nor shared with one, as a scoped thread would by reference:
///
/// ```compile_fail,E0277
/// fn share<T: Sync>(_: &T) {}
/// let metrics = euc_diagnostics::Metrics::new();
/// share(&metrics.recorder());
/// ```
///
/// It is scoped: make one per job, batch or frame update. It holds its shard, so one that
/// outlives its `Metrics` is safe, and what it records then is read by no one.
pub struct MetricRecorder {
    shard: Arc<Shard>,
    /// Neither `Send` nor `Sync`.
    _single_thread: PhantomData<*const ()>,
}

impl MetricRecorder {
    /// Adds one sample for `key`, as [`Metrics::record`] does on this thread.
    #[inline]
    pub fn record(&self, key: MetricKey, value: f64) {
        if let Some(slot) = self.shard.slot(key) {
            slot.add(value);
        }
    }
}

impl std::fmt::Debug for MetricRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetricRecorder").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MetricDesc, MetricRegistry};

    /// xorshift64*, seeded per thread, so the test is the same every run.
    fn values(seed: u64, n: usize) -> Vec<(usize, f64)> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..n)
            .map(|_| {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                let r = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
                ((r % 3) as usize, ((r >> 8) % 100) as f64 / 2.0)
            })
            .collect()
    }

    #[test]
    fn sharded_records_merge_to_the_locked_model() {
        let registry = MetricRegistry::new();
        registry
            .register_all(&[
                MetricDesc::histogram("euc.test.frame_us", "us", ""),
                MetricDesc::counter("euc.test.jobs", "count", ""),
                MetricDesc::histogram("euc.test.bytes", "bytes", ""),
            ])
            .unwrap();
        let keys = [
            registry.key("euc.test.frame_us").unwrap(),
            registry.key("euc.test.jobs").unwrap(),
            registry.key("euc.test.bytes").unwrap(),
        ];
        assert_eq!(registry.key("euc.test.missing"), None);
        let metrics = Metrics::new();
        let model: Mutex<Vec<Recorded>> = Mutex::new(vec![Recorded::default(); 3]);
        for round in 0..3u64 {
            std::thread::scope(|scope| {
                for thread in 0..8u64 {
                    let (metrics, model, keys) = (&metrics, &model, &keys);
                    scope.spawn(move || {
                        for (which, value) in values(round * 100 + thread, 500) {
                            metrics.record(keys[which], value);
                            let mut model = model.lock().unwrap();
                            let entry = &mut model[which];
                            entry.count += 1;
                            entry.sum += value;
                            entry.histogram.record(value);
                        }
                    });
                }
            });
            metrics.merge();
            let model = model.lock().unwrap();
            for (which, key) in keys.iter().enumerate() {
                let merged = metrics.recorded(*key);
                assert_eq!(merged.count, model[which].count, "round {round}");
                assert_eq!(merged.histogram, model[which].histogram);
                // Halves sum exactly in f64 at this size, whatever the order.
                assert_eq!(merged.sum, model[which].sum);
            }
        }
        let total: u64 = keys.iter().map(|k| metrics.recorded(*k).count).sum();
        assert_eq!(total, 3 * 8 * 500);
    }

    #[test]
    fn records_before_a_merge_are_not_read() {
        let registry = MetricRegistry::new();
        registry
            .register(MetricDesc::histogram("euc.test.wait_us", "us", ""))
            .unwrap();
        let key = registry.key("euc.test.wait_us").unwrap();
        let metrics = Metrics::new();
        metrics.record(key, 2.0);
        assert_eq!(metrics.recorded(key).count, 0);
        metrics.merge();
        let recorded = metrics.recorded(key);
        assert_eq!((recorded.count, recorded.sum), (1, 2.0));
        assert_eq!(recorded.histogram.counts()[1], 1);
        // Two `Metrics` on one thread keep their own shards.
        let other = Metrics::new();
        other.record(key, 100.0);
        other.merge();
        metrics.merge();
        assert_eq!(metrics.recorded(key).count, 1);
        assert_eq!(other.recorded(key).histogram.counts()[4], 1);
    }

    fn three_keys() -> (MetricRegistry, [MetricKey; 3]) {
        let registry = MetricRegistry::new();
        registry
            .register_all(&[
                MetricDesc::histogram("euc.test.frame_us", "us", ""),
                MetricDesc::counter("euc.test.jobs", "count", ""),
                MetricDesc::histogram("euc.test.bytes", "bytes", ""),
            ])
            .unwrap();
        let keys = [
            registry.key("euc.test.frame_us").unwrap(),
            registry.key("euc.test.jobs").unwrap(),
            registry.key("euc.test.bytes").unwrap(),
        ];
        (registry, keys)
    }

    /// DIAG-10: the same samples recorded through the keyed `record` and through a
    /// `MetricRecorder`, on several threads at once and over several rounds, merge to equal
    /// `Recorded`s, bit for bit. A thread that does both writes one shard.
    #[test]
    fn a_recorder_records_what_the_keyed_record_does() {
        let (_registry, keys) = three_keys();
        let (keyed, recorded, mixed) = (Metrics::new(), Metrics::new(), Metrics::new());
        // Fewer samples under Miri, which runs the threads one step at a time.
        let n = if cfg!(miri) { 40 } else { 400 };
        for round in 0..3u64 {
            std::thread::scope(|scope| {
                for thread in 0..6u64 {
                    let (keyed, recorded, mixed, keys) = (&keyed, &recorded, &mixed, &keys);
                    scope.spawn(move || {
                        let recorder = recorded.recorder();
                        // Half keyed and half through a recorder, into one shard.
                        let half = mixed.recorder();
                        for (i, (which, value)) in
                            values(round * 100 + thread, n).into_iter().enumerate()
                        {
                            keyed.record(keys[which], value);
                            recorder.record(keys[which], value);
                            if i % 2 == 0 {
                                mixed.record(keys[which], value);
                            } else {
                                half.record(keys[which], value);
                            }
                        }
                    });
                }
            });
            for m in [&keyed, &recorded, &mixed] {
                m.merge();
            }
            for key in keys {
                let want = keyed.recorded(key);
                assert!(want.count > 0);
                assert_eq!(recorded.recorded(key), want, "round {round}");
                assert_eq!(recorded.recorded(key).sum.to_bits(), want.sum.to_bits());
                assert_eq!(mixed.recorded(key).count, want.count, "round {round}");
                assert_eq!(mixed.recorded(key).histogram, want.histogram);
            }
            // One shard per thread per `Metrics`: six threads a round.
            for m in [&keyed, &recorded, &mixed] {
                let shards = m.shards.lock().unwrap().len() as u64;
                assert_eq!(shards, 6 * (round + 1), "round {round}");
            }
        }
    }

    /// DIAG-10: a recorder and the keyed `record` on one thread share its shard, and a
    /// recorder that outlives its `Metrics` still records, into a shard no one reads.
    #[test]
    fn a_recorder_shares_the_thread_shard_and_may_outlive_its_metrics() {
        let (_registry, keys) = three_keys();
        let metrics = Metrics::new();
        metrics.record(keys[0], 1.0);
        let recorder = metrics.recorder();
        recorder.record(keys[0], 3.0);
        let again = metrics.recorder();
        again.record(keys[2], 70.0);
        assert_eq!(metrics.shards.lock().unwrap().len(), 1);
        metrics.merge();
        let r = metrics.recorded(keys[0]);
        assert_eq!((r.count, r.sum), (2, 4.0));
        assert_eq!(metrics.recorded(keys[2]).histogram.counts()[4], 1);
        drop(metrics);
        recorder.record(keys[1], 5.0);
        drop(again);
        drop(recorder);
        // A new `Metrics` on this thread starts with its own, empty shard.
        let fresh = Metrics::new();
        fresh.recorder().record(keys[1], 1.0);
        fresh.merge();
        assert_eq!(fresh.recorded(keys[1]).count, 1);
        assert_eq!(fresh.recorded(keys[0]).count, 0);
    }

    /// D3: the count wraps as `fetch_add` did.
    #[test]
    fn a_slot_count_wraps() {
        let slot = Slot::new();
        slot.count.store(u64::MAX, Ordering::Relaxed);
        slot.add(2.0);
        assert_eq!(slot.count.load(Ordering::Relaxed), 0);
        assert_eq!(f64::from_bits(slot.sum.load(Ordering::Relaxed)), 2.0);
        assert_eq!(slot.buckets[1].load(Ordering::Relaxed), 1);
    }
}
