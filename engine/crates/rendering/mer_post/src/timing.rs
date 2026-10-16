//! GPU timestamps around post passes, written between passes in the frame's encoder. Adapters
//! without encoder timestamps record nothing.

use std::sync::{Arc, Mutex, MutexGuard};

use mer_rhi::{CommandEncoder, Device, TimestampPool};

/// Timestamp slots per frame: two per timed pass.
const CAPACITY: u32 = 128;

#[derive(Default)]
struct State {
    pool: Option<TimestampPool>,
    next: u32,
    resolved: u32,
    spans: Vec<(String, u32)>,
}

/// Times passes of one frame. Clones share the same slots.
#[derive(Clone, Default)]
pub struct GpuTimer(Arc<Mutex<State>>);

impl GpuTimer {
    /// A timer on `device`, or one that records nothing without encoder timestamps.
    pub fn new(device: &Device) -> Self {
        let pool = if device.caps().timestamps_in_encoders {
            device.create_timestamp_pool(CAPACITY).ok()
        } else {
            None
        };
        Self(Arc::new(Mutex::new(State {
            pool,
            ..State::default()
        })))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        match self.0.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.lock().pool.is_some()
    }

    /// Forgets last frame's spans.
    pub fn begin_frame(&self) {
        let mut s = self.lock();
        s.next = 0;
        s.resolved = 0;
        s.spans.clear();
    }

    /// Writes the start stamp of `name`; returns its slot for [`Self::end`].
    pub fn begin(&self, encoder: &mut CommandEncoder, name: &str) -> Option<u32> {
        let mut s = self.lock();
        let pool = s.pool?;
        if s.next + 2 > CAPACITY {
            return None;
        }
        let slot = s.next;
        s.next += 2;
        s.spans.push((name.to_string(), slot));
        encoder.write_timestamp(pool.at(slot));
        Some(slot)
    }

    pub fn end(&self, encoder: &mut CommandEncoder, slot: Option<u32>) {
        let s = self.lock();
        if let (Some(pool), Some(slot)) = (s.pool, slot) {
            encoder.write_timestamp(pool.at(slot + 1));
        }
    }

    /// Resolves the stamps written since the last resolve.
    pub fn resolve(&self, encoder: &mut CommandEncoder) {
        let mut s = self.lock();
        if let Some(pool) = s.pool {
            if s.next > s.resolved {
                encoder.resolve_timestamps(pool, s.resolved, s.next - s.resolved);
                s.resolved = s.next;
            }
        }
    }

    /// Milliseconds per timed pass of the last frame. Blocks until the GPU finished it.
    pub fn read(&self, device: &Device) -> Vec<(String, f64)> {
        let s = self.lock();
        let Some(pool) = s.pool else {
            return Vec::new();
        };
        if s.resolved == 0 {
            return Vec::new();
        }
        let Ok(times) = device.read_timestamps(pool, 0, s.resolved) else {
            return Vec::new();
        };
        s.spans
            .iter()
            .filter_map(|(name, slot)| {
                let a = times.get(*slot as usize)?;
                let b = times.get(*slot as usize + 1)?;
                Some((name.clone(), (b - a).max(0.0) / 1.0e6))
            })
            .collect()
    }
}
