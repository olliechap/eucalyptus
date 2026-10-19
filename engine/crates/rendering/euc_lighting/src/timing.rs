//! GPU timestamps around the lighting passes. Adapters without pass timestamps record nothing.

use std::sync::{Arc, Mutex};

use euc_rhi::{CommandEncoder, Device, PassTimestamps, TimestampPool};

/// Timestamp slots per frame: two per timed pass.
const CAPACITY: u32 = 256;

#[derive(Default)]
struct State {
    pool: Option<TimestampPool>,
    next: u32,
    spans: Vec<(String, u32)>,
}

/// Shared by the lighting passes of a frame: each timed pass takes a begin and end slot.
#[derive(Clone, Default)]
pub struct GpuTimer(Arc<Mutex<State>>);

impl GpuTimer {
    /// A timer on `device`; it records nothing when the adapter has no pass timestamps.
    pub fn new(device: &Device) -> Self {
        let pool = if device.caps().timestamps {
            device.create_timestamp_pool(CAPACITY).ok()
        } else {
            None
        };
        Self(Arc::new(Mutex::new(State {
            pool,
            ..State::default()
        })))
    }

    pub fn enabled(&self) -> bool {
        self.0.lock().is_ok_and(|s| s.pool.is_some())
    }

    /// Starts a frame: forgets last frame's spans.
    pub fn begin_frame(&self) {
        if let Ok(mut s) = self.0.lock() {
            s.next = 0;
            s.spans.clear();
        }
    }

    /// Begin and end timestamps for one pass, or `None` when off or full.
    pub fn pass(&self, name: &str) -> Option<PassTimestamps> {
        let mut s = self.0.lock().ok()?;
        let pool = s.pool?;
        if s.next + 2 > CAPACITY {
            return None;
        }
        let begin = s.next;
        s.next += 2;
        s.spans.push((name.to_string(), begin));
        Some(PassTimestamps {
            begin: Some(pool.at(begin)),
            end: Some(pool.at(begin + 1)),
        })
    }

    /// Resolves the timestamps written so far; run after the frame's last timed pass.
    pub fn resolve(&self, encoder: &mut CommandEncoder) {
        if let Ok(s) = self.0.lock() {
            if let (Some(pool), true) = (s.pool, s.next > 0) {
                encoder.resolve_timestamps(pool, 0, s.next);
            }
        }
    }

    /// Milliseconds per timed pass of the last rendered frame, in pass order. Blocks until the
    /// GPU has finished it.
    pub fn read(&self, device: &Device) -> Vec<(String, f64)> {
        let Ok(s) = self.0.lock() else {
            return Vec::new();
        };
        let Some(pool) = s.pool else {
            return Vec::new();
        };
        if s.next == 0 {
            return Vec::new();
        }
        let Ok(times) = device.read_timestamps(pool, 0, s.next) else {
            return Vec::new();
        };
        s.spans
            .iter()
            .filter_map(|(name, begin)| {
                let a = *times.get(*begin as usize)?;
                let b = *times.get(*begin as usize + 1)?;
                Some((name.clone(), ((b - a) / 1.0e6).max(0.0)))
            })
            .collect()
    }
}
