//! The read backend seam and a simulated storage device (`io.simulate_device`).
//!
//! [`Io`](crate::Io) reads through a [`ReadBackend`]. [`VfsBackend`], the default, reads the
//! mount stack. [`SimulatedBackend`] reads the same bytes and also charges each read to a
//! [`SimulatedDevice`] on a logical clock ([`SimClock`]): a read waits for one of the device's
//! `queue_depth` channels, then takes `latency_us` plus its size at `mb_per_s`. Nothing sleeps,
//! so scheduler and streaming tests that read through it give the same timings on any machine.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::{IoError, IoSource, StoredRead, Vfs};

/// Where the IO threads get bytes from.
pub trait ReadBackend: Send + Sync {
    fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError>;
    /// `source` before decoding, which the IO service's decode stage finishes. The default
    /// calls `read` and returns `Ready`.
    fn read_stored(&self, vfs: &Vfs, source: &IoSource) -> Result<StoredRead, IoError> {
        self.read(vfs, source).map(StoredRead::Ready)
    }
}

impl<T: ReadBackend + ?Sized> ReadBackend for Arc<T> {
    fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
        (**self).read(vfs, source)
    }
    fn read_stored(&self, vfs: &Vfs, source: &IoSource) -> Result<StoredRead, IoError> {
        (**self).read_stored(vfs, source)
    }
}

/// Reads the mount stack directly.
#[derive(Clone, Copy, Debug, Default)]
pub struct VfsBackend;

impl ReadBackend for VfsBackend {
    fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
        match source {
            IoSource::Asset { id, level } => vfs.read_asset(*id, *level),
            IoSource::AssetRange { id, offset, len } => vfs.read_asset_range(*id, *offset, *len),
            IoSource::Path { path, offset, len } => vfs
                .read(path)
                .map(|bytes| crate::cut_path(bytes, *offset, *len)),
        }
    }

    fn read_stored(&self, vfs: &Vfs, source: &IoSource) -> Result<StoredRead, IoError> {
        vfs.read_stored(source)
    }
}

/// A storage device as a latency, throughput and queue-depth model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimulatedDevice {
    /// Time from issue to the first byte, per read.
    pub latency_us: u32,
    /// Transfer rate of one channel, in MiB per second.
    pub mb_per_s: u32,
    /// Reads the device serves at once.
    pub queue_depth: u32,
}

impl SimulatedDevice {
    /// The values `io.simulate_device` takes, other than `off`.
    pub const PRESETS: [&'static str; 5] = [
        "console_baseline",
        "pc_min",
        "sata_ssd",
        "hdd",
        "network_devkit",
    ];

    /// A preset by its `io.simulate_device` value. `off` and unknown names give `None`.
    pub fn preset(name: &str) -> Option<Self> {
        let (latency_us, mb_per_s, queue_depth) = match name {
            // An NVMe drive behind a console's IO path.
            "console_baseline" => (100, 2400, 32),
            // The minimum-spec PC: a budget NVMe drive.
            "pc_min" => (150, 1500, 16),
            "sata_ssd" => (250, 500, 8),
            "hdd" => (10_000, 120, 1),
            // A devkit streaming from a host over the network.
            "network_devkit" => (2_000, 100, 4),
            _ => return None,
        };
        Some(Self {
            latency_us,
            mb_per_s,
            queue_depth,
        })
    }

    /// Microseconds one channel spends on a read of `bytes`.
    pub fn service_us(&self, bytes: u64) -> u64 {
        let rate = u64::from(self.mb_per_s.max(1)) * 1024 * 1024;
        u64::from(self.latency_us) + (bytes * 1_000_000).div_ceil(rate)
    }

    /// The finish time of each read when every read is issued at time 0, in order, onto the
    /// first free channel. This is the model [`SimulatedBackend`] follows.
    pub fn model(&self, reads: &[u64]) -> Vec<u64> {
        let mut channels = vec![0u64; self.queue_depth.max(1) as usize];
        reads
            .iter()
            .map(|bytes| {
                let channel = channels.iter_mut().min().expect("at least one channel");
                *channel += self.service_us(*bytes);
                *channel
            })
            .collect()
    }
}

/// A logical clock in microseconds, which only moves when told to.
#[derive(Debug, Default)]
pub struct SimClock(AtomicU64);

impl SimClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn now_us(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    pub fn advance(&self, us: u64) {
        self.0.fetch_add(us, Ordering::SeqCst);
    }

    /// Moves the clock to `us` if that is later than now.
    pub fn advance_to(&self, us: u64) {
        self.0.fetch_max(us, Ordering::SeqCst);
    }
}

/// What a simulated device has done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimStats {
    pub reads: u64,
    pub bytes: u64,
    /// When the last read finishes, on the logical clock.
    pub busy_until_us: u64,
    /// Microseconds reads spent waiting for a free channel, summed.
    pub queued_us: u64,
}

impl SimStats {
    /// MiB per second over the time from 0 to the last finish.
    pub fn throughput_mb_per_s(&self) -> f64 {
        if self.busy_until_us == 0 {
            return 0.0;
        }
        self.bytes as f64 / (1024.0 * 1024.0) / (self.busy_until_us as f64 / 1e6)
    }
}

struct SimState {
    channels: Vec<u64>,
    stats: SimStats,
}

/// Reads the mount stack and charges each read to a [`SimulatedDevice`] on a [`SimClock`]. A
/// read is issued at the clock's current time.
pub struct SimulatedBackend {
    device: SimulatedDevice,
    clock: Arc<SimClock>,
    state: Mutex<SimState>,
}

impl SimulatedBackend {
    pub fn new(device: SimulatedDevice, clock: Arc<SimClock>) -> Self {
        Self {
            device,
            clock,
            state: Mutex::new(SimState {
                channels: vec![0; device.queue_depth.max(1) as usize],
                stats: SimStats::default(),
            }),
        }
    }

    pub fn device(&self) -> SimulatedDevice {
        self.device
    }

    pub fn clock(&self) -> &Arc<SimClock> {
        &self.clock
    }

    pub fn stats(&self) -> SimStats {
        self.lock().stats
    }

    /// Charges a read of `bytes` issued now and returns when it finishes.
    pub fn charge(&self, bytes: u64) -> u64 {
        let now = self.clock.now_us();
        let mut state = self.lock();
        let channel = state
            .channels
            .iter_mut()
            .min()
            .expect("at least one channel");
        let start = (*channel).max(now);
        let done = start + self.device.service_us(bytes);
        *channel = done;
        state.stats.reads += 1;
        state.stats.bytes += bytes;
        state.stats.queued_us += start - now;
        state.stats.busy_until_us = state.stats.busy_until_us.max(done);
        done
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SimState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl ReadBackend for SimulatedBackend {
    fn read(&self, vfs: &Vfs, source: &IoSource) -> Result<Vec<u8>, IoError> {
        let bytes = VfsBackend.read(vfs, source)?;
        self.charge(bytes.len() as u64);
        Ok(bytes)
    }

    /// Charges the bytes the device would move: the stored blocks, not what they decode to.
    fn read_stored(&self, vfs: &Vfs, source: &IoSource) -> Result<StoredRead, IoError> {
        let read = VfsBackend.read_stored(vfs, source)?;
        self.charge(match &read {
            StoredRead::Ready(bytes) => bytes.len() as u64,
            StoredRead::Blocks(blocks) => blocks.stored_len(),
        });
        Ok(read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Io, IoConfig, IoPriority, IoRequest, LoadingScope, MemoryMount, ResidencyManager};

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn simulated_device_throughput_matches_model() {
        let device = SimulatedDevice::preset("sata_ssd").unwrap();
        let backend = SimulatedBackend::new(device, Arc::new(SimClock::new()));
        let reads = vec![MIB; 64];
        for bytes in &reads {
            backend.charge(*bytes);
        }
        let stats = backend.stats();
        let model = device.model(&reads);
        assert_eq!(stats.busy_until_us, *model.iter().max().unwrap());
        // 64 reads over 8 channels: 8 rounds of 250 us plus 2 ms of transfer.
        assert_eq!(stats.busy_until_us, 8 * (250 + 2000));
        // Each channel moves 500 MiB/s less its latency, eight at once.
        let expected = 8.0 * 500.0 * 2000.0 / 2250.0;
        assert!(
            (stats.throughput_mb_per_s() - expected).abs() < 1e-6,
            "{} vs {expected}",
            stats.throughput_mb_per_s()
        );
        assert_eq!(
            stats.queued_us,
            (0..8).map(|round| round * 2250 * 8).sum::<u64>()
        );
        // A hard disk serves one read at a time.
        let hdd = SimulatedDevice::preset("hdd").unwrap();
        assert_eq!(
            hdd.model(&[MIB, MIB]),
            [hdd.service_us(MIB), 2 * hdd.service_us(MIB)]
        );
        assert!(SimulatedDevice::preset("off").is_none());
    }

    #[test]
    fn reads_issued_later_start_later_and_idle_channels_do_not_bank_time() {
        let device = SimulatedDevice {
            latency_us: 100,
            mb_per_s: 1,
            queue_depth: 1,
        };
        let clock = Arc::new(SimClock::new());
        let backend = SimulatedBackend::new(device, Arc::clone(&clock));
        assert_eq!(backend.charge(MIB), 1_000_100);
        clock.advance_to(5_000_000);
        assert_eq!(backend.charge(0), 5_000_100);
        assert_eq!(backend.stats().queued_us, 0);
    }

    #[test]
    fn io_reads_through_the_simulated_backend() {
        let vfs = Arc::new(Vfs::new());
        let mount = MemoryMount::new("mem");
        for i in 0..16 {
            mount.insert(format!("blob{i}"), vec![i as u8; MIB as usize]);
        }
        vfs.mount(Box::new(mount), 0);
        let device = SimulatedDevice::preset("pc_min").unwrap();
        let backend = Arc::new(SimulatedBackend::new(device, Arc::new(SimClock::new())));
        let io = Io::new(
            vfs,
            Arc::new(ResidencyManager::new([1 << 40; 7])),
            IoConfig::default(),
        )
        .with_backend(Box::new(Arc::clone(&backend)));
        let scope = LoadingScope::begin("test");
        let handles: Vec<_> = (0..16)
            .map(|i| io.request(IoRequest::path(format!("blob{i}"), IoPriority::Visible)))
            .collect();
        for (i, handle) in handles.iter().enumerate() {
            assert_eq!(handle.wait(&scope).unwrap()[0], i as u8);
        }
        let stats = backend.stats();
        assert_eq!((stats.reads, stats.bytes), (16, 16 * MIB));
        // Every read was issued at time 0, so the order the IO threads took them in does not
        // change when the last one finishes.
        assert_eq!(
            stats.busy_until_us,
            *device.model(&[MIB; 16]).iter().max().unwrap()
        );
    }
}
