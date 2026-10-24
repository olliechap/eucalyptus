//! GPU timestamps around passes, where the adapter has timestamp queries: the skinning pass
//! here, and character rendering's draws.

use std::sync::{Arc, Mutex};

use euc_rhi::{CommandEncoder, Device, PassTimestamps, TimestampPool};

/// GPU milliseconds of named passes from the last frame that ran them. Measured with timestamp
/// queries; empty when the adapter has none. Reading blocks until the GPU is done, so it is for
/// tests and tools.
#[derive(Clone, Default)]
pub struct PassTimings(Arc<Mutex<TimingState>>);

/// One two-slot pool per pass: resolves must start at an aligned offset, so each pass resolves
/// its own pool from slot 0.
#[derive(Default)]
struct TimingState {
    pools: Vec<(&'static str, TimestampPool, bool)>,
}

impl PassTimings {
    /// Slots for `names` on `device`, or none when it has no timestamps.
    pub fn create(&self, device: &Device, names: &[&'static str]) {
        let Ok(mut state) = self.0.lock() else { return };
        if !state.pools.is_empty() || !device.caps().timestamps {
            return;
        }
        for name in names {
            if let Ok(pool) = device.create_timestamp_pool(2) {
                state.pools.push((name, pool, false));
            }
        }
    }

    fn slot(&self, name: &str) -> Option<(TimestampPool, u32)> {
        let state = self.0.lock().ok()?;
        state
            .pools
            .iter()
            .find(|(n, _, _)| *n == name)
            .map(|(_, pool, _)| (*pool, 0))
    }

    /// Timestamps for a compute or render pass descriptor.
    pub fn pass(&self, name: &str) -> Option<PassTimestamps> {
        let (pool, index) = self.slot(name)?;
        Some(PassTimestamps {
            begin: Some(pool.at(index)),
            end: Some(pool.at(index + 1)),
        })
    }

    /// Writes the start of `name` between passes (needs timestamps inside encoders).
    pub fn begin(&self, encoder: &mut CommandEncoder, name: &str) {
        if let Some((pool, index)) = self.slot(name) {
            encoder.write_timestamp(pool.at(index));
        }
    }

    /// Writes the end of `name` between passes.
    pub fn end(&self, encoder: &mut CommandEncoder, name: &str) {
        if let Some((pool, index)) = self.slot(name) {
            encoder.write_timestamp(pool.at(index + 1));
        }
    }

    /// Resolves `name`'s two timestamps; call after its pass ended.
    pub fn resolve(&self, encoder: &mut CommandEncoder, name: &str) {
        let Some((pool, index)) = self.slot(name) else {
            return;
        };
        encoder.resolve_timestamps(pool, index, 2);
        if let Ok(mut state) = self.0.lock()
            && let Some(entry) = state.pools.iter_mut().find(|(n, _, _)| *n == name)
        {
            entry.2 = true;
        }
    }

    /// `(pass, milliseconds)` for every pass that has run. Blocks until the GPU is done.
    pub fn read(&self, device: &Device) -> Vec<(&'static str, f64)> {
        let Ok(state) = self.0.lock() else {
            return Vec::new();
        };
        state
            .pools
            .iter()
            .filter(|(_, _, written)| *written)
            .filter_map(|(name, pool, _)| {
                let times = device.read_timestamps(*pool, 0, 2).ok()?;
                Some((*name, (times[1] - times[0]).max(0.0) / 1.0e6))
            })
            .collect()
    }
}
