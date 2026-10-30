//! Metric values: named counters and gauges, and keyed samples recorded on per-thread shards.
//!
//! [`Metrics::record`] takes a [`MetricKey`] interned by [`MetricRegistry::key`] and adds the
//! sample to the calling thread's own shard, so many jobs can record at once without a lock:
//! a shard is written by one thread only, with relaxed atomics. [`Metrics::merge`] sums every
//! shard into the totals that [`Metrics::recorded`] reads; the frame loop calls it at frame
//! end. Shards are cumulative and never reset, so merging at any time gives the totals so far.
//!
//! [`MetricRegistry::key`]: crate::MetricRegistry::key

use std::cell::RefCell;
use std::collections::BTreeMap;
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

/// One key's slot in a shard. Only the owning thread writes it.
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

    fn add(&self, value: f64) {
        self.count.fetch_add(1, Ordering::Relaxed);
        // One writer, so this never retries; `try_update` keeps it correct if it did.
        let _ = self
            .sum
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |bits| {
                Some((f64::from_bits(bits) + value).to_bits())
            });
        self.buckets[Histogram::bucket(value)].fetch_add(1, Ordering::Relaxed);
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
    /// record here.
    pub fn record(&self, key: MetricKey, value: f64) {
        let _ = SHARDS.try_with(|shards| {
            let mut shards = shards.borrow_mut();
            let shard = match shards.iter().find(|(id, _)| *id == self.id) {
                Some((_, shard)) => Arc::clone(shard),
                None => {
                    // Forget shards whose `Metrics` has dropped: only this list still holds them.
                    shards.retain(|(_, shard)| Arc::strong_count(shard) > 1);
                    let shard = Arc::new(Shard::new());
                    self.shards
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(Arc::clone(&shard));
                    shards.push((self.id, Arc::clone(&shard)));
                    shard
                }
            };
            drop(shards);
            if let Some(slot) = shard.slot(key) {
                slot.add(value);
            }
        });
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
}
