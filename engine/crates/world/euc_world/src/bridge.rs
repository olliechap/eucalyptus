//! [`IoBridge`]: the [`CellIo`] over `euc_io`'s IO service. One payload read is one
//! `IoRequest` in the `World` category, polled through its handle and never waited on.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

// The IO scheduler's clock type: std's on native, one that works in a browser on wasm32.
use web_time::Instant;

use euc_io::{Deadline, Io, IoPriority, IoRequest, RequestHandle, RequestStatus, StreamCategory};

use crate::{CellIo, IoPoll, IoTicket, PayloadRequest};

/// Reads cell payloads through an [`Io`].
///
/// The streamer counts in ticks and `euc_io` in wall time, so the bridge is told where the
/// two meet each tick ([`IoBridge::set_time`]); it reads no clock itself. Until it is told,
/// requests carry no deadline.
pub struct IoBridge {
    io: Arc<Io>,
    handles: BTreeMap<IoTicket, RequestHandle>,
    next_ticket: u64,
    /// The current tick, the wall time it began, and a tick's length.
    time: Option<(u64, Instant, Duration)>,
}

impl IoBridge {
    pub fn new(io: Arc<Io>) -> Self {
        Self {
            io,
            handles: BTreeMap::new(),
            next_ticket: 1,
            time: None,
        }
    }

    /// Says that `tick` begins at `now` and that a tick lasts `tick_len`, so a request's due
    /// tick becomes a deadline. Call once a tick, before the streamer's update.
    pub fn set_time(&mut self, tick: u64, now: Instant, tick_len: Duration) {
        self.time = Some((tick, now, tick_len));
    }

    /// Reads asked for and neither finished nor cancelled.
    pub fn outstanding(&self) -> usize {
        self.handles.len()
    }
}

impl CellIo for IoBridge {
    fn request(&mut self, request: &PayloadRequest) -> IoTicket {
        let (priority, deadline) = due_priority(request.due_tick, self.time);
        let handle = self.io.request(
            IoRequest::asset(request.asset, request.level, priority)
                .with_deadline(deadline)
                .with_category(StreamCategory::World)
                .with_tag(format!("cell {}", request.cell)),
        );
        let ticket = IoTicket(self.next_ticket);
        self.next_ticket += 1;
        self.handles.insert(ticket, handle);
        ticket
    }

    fn poll(&mut self, ticket: IoTicket) -> IoPoll {
        let Some(handle) = self.handles.get(&ticket) else {
            return IoPoll::Failed(format!("ticket {} is not outstanding", ticket.0));
        };
        let result = match handle.status() {
            RequestStatus::Queued | RequestStatus::InFlight => return IoPoll::Pending,
            RequestStatus::Done => match handle.take_bytes() {
                Some(bytes) => IoPoll::Ready(bytes),
                None => IoPoll::Failed("the read finished without bytes".to_string()),
            },
            RequestStatus::Failed(err) => IoPoll::Failed(err.to_string()),
            RequestStatus::Cancelled => IoPoll::Failed("the read was cancelled".to_string()),
        };
        self.handles.remove(&ticket);
        result
    }

    fn cancel(&mut self, ticket: IoTicket) {
        // Dropping the handle cancels a queued read and frees the bytes of a finished one.
        self.handles.remove(&ticket);
    }
}

/// The IO priority and deadline of a read due at `due_tick`, given `time`: the current tick,
/// the wall time it began and a tick's length ([`IoBridge::set_time`]). A read due now or
/// already late is critical and wanted as soon as possible; one due later is visible, with
/// a deadline at the start of its due tick; one with no due tick, or before the time is set,
/// or too far ahead to name an `Instant`, is near with no deadline.
fn due_priority(
    due_tick: Option<u64>,
    time: Option<(u64, Instant, Duration)>,
) -> (IoPriority, Deadline) {
    match (due_tick, time) {
        (Some(due), Some((tick, now, tick_len))) => {
            let ticks_left = u32::try_from(due.saturating_sub(tick)).unwrap_or(u32::MAX);
            match now.checked_add(tick_len.saturating_mul(ticks_left)) {
                // Needed now or already late: ahead of everything but other critical reads.
                Some(_) if ticks_left == 0 => (IoPriority::Critical, Deadline::Asap),
                Some(at) => (IoPriority::Visible, Deadline::By(at)),
                None => (IoPriority::Near, Deadline::None),
            }
        }
        _ => (IoPriority::Near, Deadline::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellId, IoPoll};
    use euc_asset_db::AssetId;
    use euc_io::{
        IoConfig, MemoryMount, ResidencyManager, SimClock, SimulatedBackend, SimulatedDevice, Vfs,
    };

    fn bridge() -> (IoBridge, Arc<SimulatedBackend>) {
        let vfs = Arc::new(Vfs::new());
        let mount = MemoryMount::new("mem");
        for i in 1..=8u8 {
            mount.insert_asset(AssetId(u128::from(i)), 0, vec![i; 4_096]);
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
        (IoBridge::new(Arc::new(io)), backend)
    }

    fn request(asset: u8, due_tick: Option<u64>) -> PayloadRequest {
        PayloadRequest {
            cell: CellId::new(0, 1, 2, 0).unwrap(),
            asset: AssetId(u128::from(asset)),
            level: 0,
            stored_bytes: 4_096,
            due_tick,
        }
    }

    /// Polls until the read finishes. The IO threads are real, so this yields between polls,
    /// and gives up (failing the test) after a bound no healthy read comes near.
    fn settle(bridge: &mut IoBridge, ticket: IoTicket) -> IoPoll {
        const MAX_POLLS: u32 = 50_000_000;
        for _ in 0..MAX_POLLS {
            match bridge.poll(ticket) {
                IoPoll::Pending => std::thread::yield_now(),
                done => return done,
            }
        }
        panic!("ticket {} still pending after {MAX_POLLS} polls", ticket.0);
    }

    #[test]
    fn reads_come_back_through_the_simulated_device() {
        let (mut bridge, backend) = bridge();
        let tickets: Vec<IoTicket> = (1..=8).map(|i| bridge.request(&request(i, None))).collect();
        assert_eq!(bridge.outstanding(), 8);
        for (i, ticket) in tickets.iter().enumerate() {
            assert_eq!(
                settle(&mut bridge, *ticket),
                IoPoll::Ready(vec![i as u8 + 1; 4_096])
            );
        }
        assert_eq!(bridge.outstanding(), 0);
        assert_eq!(backend.stats().reads, 8);
        // A finished ticket is gone.
        assert!(matches!(bridge.poll(tickets[0]), IoPoll::Failed(_)));
    }

    #[test]
    fn a_missing_asset_fails_and_a_cancelled_ticket_is_forgotten() {
        let (mut bridge, _) = bridge();
        let missing = bridge.request(&request(99, None));
        assert!(matches!(settle(&mut bridge, missing), IoPoll::Failed(_)));
        let dropped = bridge.request(&request(1, None));
        bridge.cancel(dropped);
        assert_eq!(bridge.outstanding(), 0);
        assert!(matches!(bridge.poll(dropped), IoPoll::Failed(_)));
        bridge.cancel(dropped);
    }

    #[test]
    fn due_ticks_become_deadlines_once_the_time_is_set() {
        let (mut bridge, _) = bridge();
        // No time yet: no deadline, and the read still works.
        let early = bridge.request(&request(1, Some(10)));
        assert!(matches!(settle(&mut bridge, early), IoPoll::Ready(_)));
        // An `Instant` from the test, not from the bridge: it reads no clock.
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        bridge.set_time(100, now, Duration::from_micros(16_667));
        for due in [Some(90), Some(100), Some(160), Some(u64::MAX), None] {
            let ticket = bridge.request(&request(2, due));
            assert_eq!(settle(&mut bridge, ticket), IoPoll::Ready(vec![2; 4_096]));
        }
    }

    #[test]
    fn due_ticks_map_to_a_deadline_and_priority() {
        // An `Instant` from the test, not from the bridge: it reads no clock.
        #[allow(clippy::disallowed_methods)]
        let now = Instant::now();
        let tick_len = Duration::from_micros(16_667);
        let time = Some((100, now, tick_len));
        // Before the time is set, nothing has a deadline.
        for due in [Some(90), Some(100), Some(160), None] {
            assert_eq!(due_priority(due, None), (IoPriority::Near, Deadline::None));
        }
        // Late or due now: critical, as soon as possible.
        assert_eq!(
            due_priority(Some(90), time),
            (IoPriority::Critical, Deadline::Asap)
        );
        assert_eq!(
            due_priority(Some(100), time),
            (IoPriority::Critical, Deadline::Asap)
        );
        // Due later: visible, by the start of the due tick.
        assert_eq!(
            due_priority(Some(101), time),
            (IoPriority::Visible, Deadline::By(now + tick_len))
        );
        assert_eq!(
            due_priority(Some(160), time),
            (IoPriority::Visible, Deadline::By(now + tick_len * 60))
        );
        // No due tick: near, no deadline.
        assert_eq!(due_priority(None, time), (IoPriority::Near, Deadline::None));
        // Too far ahead to name an `Instant`: near, no deadline, and no overflow.
        let forever = Some((0, now, Duration::MAX));
        assert_eq!(
            due_priority(Some(2), forever),
            (IoPriority::Near, Deadline::None)
        );
    }
}
