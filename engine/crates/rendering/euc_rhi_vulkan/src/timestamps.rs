//! GPU timestamps (RHI-12c), with `euc_rhi`'s calls and rules: pools, timestamps in passes and
//! between them, and reading them.
//!
//! A pool is a `VkQueryPool` and a buffer of two words a slot: the value last resolved, and the one
//! last written. A list resets a slot right before it writes it, and copies every slot it wrote from
//! the queries to the buffer before it ends ([`CommandEncoder::land_timestamps`]), so no command ever
//! reads a query its own list did not write: what Vulkan leaves undefined (a slot nothing wrote, or
//! one another list resets) cannot be reached, and such a slot reads 0. Resolving is then a copy
//! inside the buffer.
//!
//! The buffer is an entry of the buffers' table that owns the queries, under the pool's handle, so
//! the two live and die together by the rules of any buffer (`resources.rs`).

use ash::vk;
use euc_rhi::timer_core::{ticks, ticks_to_ns};
use euc_rhi::{
    Buffer, BufferDesc, BufferUsage, GpuTimestamp, MemoryLocation, PassTimestamps, RhiError,
    RhiValidationError, SharingMode, TimestampPool, ValidationKind,
};

use crate::command::CommandEncoder;
use crate::copy::{read_from, written};
use crate::device::Device;
use crate::readback::Readback;

/// The most slots a pool has (`euc_rhi`'s).
const MAX_SLOTS: u32 = 4096;
const WORD: u64 = 8;

/// What a command needs of a live pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Queries {
    pub raw: vk::QueryPool,
    pub buffer: vk::Buffer,
    pub slots: u32,
}

impl Queries {
    /// Where the value last resolved from `slot` is.
    fn resolved(&self, slot: u32) -> u64 {
        u64::from(slot) * WORD
    }

    /// Where the value last written to `slot` is.
    fn written(&self, slot: u32) -> u64 {
        u64::from(self.slots + slot) * WORD
    }

    fn holds(&self, first: u32, count: u32) -> bool {
        count > 0
            && first
                .checked_add(count)
                .is_some_and(|end| end <= self.slots)
    }
}

/// A slot to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    queries: Queries,
    index: u32,
}

/// The open pass's timestamps.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PassSlots {
    pub begin: Option<Slot>,
    pub end: Option<Slot>,
}

/// The buffer a pool's handle also names.
fn buffer_of(pool: TimestampPool) -> Buffer {
    Buffer::from_raw(pool.raw())
}

/// The runs of neighbours in `slots`, which are sorted and each there once.
fn runs(slots: &[Slot]) -> impl Iterator<Item = &[Slot]> {
    slots.chunk_by(|a, b| a.queries.raw == b.queries.raw && a.index + 1 == b.index)
}

impl Device {
    /// A pool of `count` slots (1 to 4096).
    pub fn create_timestamp_pool(&self, count: u32) -> Result<TimestampPool, RhiError> {
        self.alive()?;
        if !self.caps().timestamps {
            return Err(RhiError::Unsupported("timestamp queries"));
        }
        let slots = count.clamp(1, MAX_SLOTS);
        // Any queue may write it, so no family owns it.
        let mut desc = BufferDesc::new(
            "euc_rhi.timestamps",
            u64::from(slots) * 2 * WORD,
            BufferUsage::COPY_SRC,
        );
        desc.memory = MemoryLocation::Upload;
        desc.sharing = SharingMode::Concurrent;
        let buffer = self.create_buffer(&desc)?;
        let made = match self.shared.resources.host_range(buffer) {
            // SAFETY: the range is the new buffer's `size` bytes, mapped while it lives, which its
            // pin sees to, and coherent (upload memory is). Nothing else has the buffer yet.
            Some((range, _pin)) => unsafe {
                std::ptr::write_bytes(range.base.as_ptr(), 0, desc.size as usize);
                let info = vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(slots);
                // The count is above 0 (VUID-VkQueryPoolCreateInfo-queryCount-02763).
                self.shared.raw.create_query_pool(&info, None)
            }
            .map_err(|err| RhiError::Device(format!("vkCreateQueryPool: {err}"))),
            None => Err(RhiError::Device("a timestamp pool has no mapping".into())),
        };
        match made {
            Ok(raw) => {
                self.shared.names.set(raw, &desc.label);
                self.attach_queries(buffer, raw, slots);
                Ok(TimestampPool::from_raw(buffer.raw()))
            }
            Err(err) => {
                self.destroy_buffer(buffer);
                Err(err)
            }
        }
    }

    /// Destroys the pool once the GPU has finished the work submitted so far. A stale or already
    /// destroyed handle logs one `InvalidHandle`.
    pub fn destroy_timestamp_pool(&self, pool: TimestampPool) {
        if self.queries(pool).is_none() || !self.retire_buffer(buffer_of(pool)) {
            self.shared.errors.report(
                ValidationKind::InvalidHandle,
                format!("destroy_timestamp_pool on stale handle {pool:?}"),
            );
        }
    }

    /// Reads resolved timestamps as nanoseconds on the GPU clock. Blocks.
    pub fn read_timestamps(
        &self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<Vec<f64>, RhiError> {
        self.read_timestamps_async(pool, first, count)?.wait(self)
    }

    /// [`Device::read_timestamps`] without blocking: starts copying `count` resolved slots from
    /// `first` to the CPU, after all work submitted before this call. Resolve the slots with
    /// [`CommandEncoder::resolve_timestamps`] and submit first; take the nanoseconds with
    /// [`TimestampReadback::try_take`], calling [`Device::poll`] between tries. The pool can be
    /// written and resolved again at once.
    pub fn read_timestamps_async(
        &self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<TimestampReadback, RhiError> {
        self.alive()?;
        let queries = self
            .queries(pool)
            .ok_or(RhiError::InvalidHandle(pool.raw()))?;
        if !queries.holds(first, count) {
            return Err(RhiError::Validation(RhiValidationError::new(
                ValidationKind::EncoderState,
                "timestamp range out of the pool",
            )));
        }
        let readback = self.read_buffer_async(
            buffer_of(pool),
            queries.resolved(first),
            u64::from(count) * WORD,
        )?;
        Ok(self.timestamp_readback(readback))
    }

    fn timestamp_readback(&self, readback: Readback) -> TimestampReadback {
        TimestampReadback {
            readback,
            period_ns: f64::from(self.caps().timestamp_period_ns),
        }
    }
}

impl CommandEncoder {
    /// The slot a command names, if its pool is alive and has it; the list then keeps the pool.
    fn slot(&mut self, at: GpuTimestamp) -> Option<Slot> {
        let queries = self.device.queries(at.pool)?;
        if at.index >= queries.slots || !self.use_buffer(buffer_of(at.pool)) {
            return None;
        }
        self.timed = true;
        Some(Slot {
            queries,
            index: at.index,
        })
    }

    /// Whether this queue can reset and copy queries: one that only copies cannot.
    fn may_time(&mut self, what: &str) -> bool {
        let family = vk::PipelineStageFlags2::DRAW_INDIRECT;
        if self.stages().contains(family) {
            return true;
        }
        let queue = self.queue();
        self.report(
            ValidationKind::EncoderState,
            format!("{what} on the {queue:?} queue, whose family only copies"),
        );
        false
    }

    /// The slots a pass writes: none, with an error, when they are not two of one live pool.
    pub(crate) fn pass_slots(&mut self, timestamps: Option<PassTimestamps>) -> PassSlots {
        let none = PassSlots::default();
        let Some(PassTimestamps { begin, end }) = timestamps else {
            return none;
        };
        if !self.device.caps().timestamps {
            return none;
        }
        let Some(pool) = begin.or(end).map(|at| at.pool) else {
            return none;
        };
        let problem = if [begin, end].iter().flatten().any(|at| at.pool != pool) {
            Some((
                ValidationKind::EncoderState,
                "pass timestamps must come from one pool",
            ))
        } else if self.device.queries(pool).is_none() {
            Some((
                ValidationKind::InvalidHandle,
                "timestamp pool was destroyed",
            ))
        } else {
            let slots = [begin, end].map(|at| at.map(|at| self.slot(at)));
            if let [begin, end] = slots
                && begin != Some(None)
                && end != Some(None)
            {
                return PassSlots {
                    begin: begin.flatten(),
                    end: end.flatten(),
                };
            }
            Some((
                ValidationKind::InvalidHandle,
                "timestamp index out of range",
            ))
        };
        if let Some((kind, message)) = problem {
            self.report(kind, message.into());
        }
        none
    }

    /// Writes the time at which everything recorded before this has finished.
    pub(crate) fn stamp(&mut self, slot: Option<Slot>) {
        let (Some(slot), Some(cmd)) = (slot, self.cmd()) else {
            return;
        };
        let raw = &self.device.shared.raw;
        let (pool, index) = (slot.queries.raw, slot.index);
        // SAFETY: the buffer is recording on a graphics or compute queue (`may_time`, or a pass is
        // open on it) and only this encoder has it; rendering is not under way: a render pass is
        // recorded whole, and this comes before or after it (VUID-vkCmdResetQueryPool-renderpass).
        // The pool is one of timestamps, pinned by this list, and has the slot (`slot`;
        // -firstQuery-09436, -09437, VUID-vkCmdWriteTimestamp2-queryPool-03861, -query-04903). The
        // query is unavailable when written, as it was just reset, which waits for every earlier
        // command on this queue that used it (-None-03864, and "Reset Queries"), and the list's
        // submit waits for any other queue that did (`timed`); nothing makes it active.
        // `ALL_COMMANDS` is one stage every queue has (-stage-03859, -03860), and graphics and
        // compute families have valid bits where the caps say `timestamps`
        // (-timestampValidBits-03863).
        unsafe {
            raw.cmd_reset_query_pool(cmd, pool, index, 1);
            raw.cmd_write_timestamp2(cmd, vk::PipelineStageFlags2::ALL_COMMANDS, pool, index);
        }
        self.stamps.push(slot);
    }

    /// Writes a GPU timestamp between passes: the time when everything recorded before it has
    /// finished. Needs `DeviceCaps::timestamps_in_encoders`; without it the call does nothing.
    pub fn write_timestamp(&mut self, timestamp: GpuTimestamp) {
        if !self.device.caps().timestamps_in_encoders
            || !self.require_no_pass("write_timestamp")
            || !self.may_time("write_timestamp")
        {
            return;
        }
        match self.slot(timestamp) {
            Some(slot) => self.stamp(Some(slot)),
            None => self.report(
                ValidationKind::InvalidHandle,
                "timestamp pool or index is invalid".into(),
            ),
        }
    }

    /// Copies the slots this list wrote since the last call from their queries to their buffers.
    pub(crate) fn land_timestamps(&mut self) {
        if self.stamps.is_empty() {
            return;
        }
        let mut stamps = std::mem::take(&mut self.stamps);
        stamps.sort_unstable_by_key(|slot| (slot.queries.raw, slot.index));
        stamps.dedup_by_key(|slot| (slot.queries.raw, slot.index));
        if let Some(cmd) = self.cmd() {
            for run in runs(&stamps) {
                let (Slot { queries, index }, count) = (run[0], run.len() as u32);
                let (at, size) = (queries.written(index), u64::from(count) * WORD);
                self.before_uses(&[written(queries.buffer, at, size)]);
                let flags = vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT;
                // SAFETY: as in `stamp`, outside any pass (`finish`, or `require_no_pass`). Every
                // query of the run was written earlier in this buffer and not reset since, so it
                // is, or becomes, available and the wait ends
                // (VUID-vkCmdCopyQueryPoolResults-None-09402); a timestamp is never active
                // (-None-08752). The buffer is the pool's own, alive
                // with it, with `TRANSFER_DST` (every buffer has it; -dstBuffer-00825) and 16 bytes
                // a slot, so the run's words lie inside it (-dstBuffer-00824, -firstQuery-09436,
                // -09437) at a multiple of 8 (-flags-00823).
                unsafe {
                    self.device.shared.raw.cmd_copy_query_pool_results(
                        cmd,
                        queries.raw,
                        index,
                        count,
                        queries.buffer,
                        at,
                        WORD,
                        flags,
                    );
                }
            }
        }
        stamps.clear();
        self.stamps = stamps;
    }

    /// Resolves `count` timestamps from `first`: what was last written to them, by this list or an
    /// earlier submit, is what [`Device::read_timestamps`] then reads. A slot nothing wrote reads 0.
    pub fn resolve_timestamps(&mut self, pool: TimestampPool, first: u32, count: u32) {
        if !self.require_no_pass("resolve_timestamps")
            || count == 0
            || !self.may_time("resolve_timestamps")
        {
            return;
        }
        let queries = match self.device.queries(pool) {
            Some(queries) if queries.holds(first, count) && self.use_buffer(buffer_of(pool)) => {
                queries
            }
            _ => {
                self.report(
                    ValidationKind::InvalidHandle,
                    "resolve_timestamps range is invalid".into(),
                );
                return;
            }
        };
        self.timed = true;
        self.land_timestamps();
        let region = vk::BufferCopy {
            src_offset: queries.written(first),
            dst_offset: queries.resolved(first),
            size: u64::from(count) * WORD,
        };
        let Some(cmd) = self.cmd() else { return };
        self.before_uses(&[
            read_from(queries.buffer, region.src_offset, region.size),
            written(queries.buffer, region.dst_offset, region.size),
        ]);
        // SAFETY: the buffer is recording and only this encoder has it; the pool's buffer is pinned
        // by this list and has both transfer usages; both ranges lie in it, and the values last
        // written are after all the resolved ones, so they never overlap
        // (VUID-vkCmdCopyBuffer-srcOffset-00113, -dstOffset-00114, -size-00115, -00116,
        // -pRegions-00117).
        unsafe {
            self.device
                .shared
                .raw
                .cmd_copy_buffer(cmd, queries.buffer, queries.buffer, &[region])
        };
    }

    /// Reads the values last written to the pool's first `count` slots, resolved or not.
    pub(crate) fn read_written(
        &mut self,
        pool: TimestampPool,
        count: u32,
    ) -> Result<Readback, RhiError> {
        let queries = self
            .device
            .queries(pool)
            .filter(|queries| queries.holds(0, count))
            .ok_or(RhiError::InvalidHandle(pool.raw()))?;
        self.timed = true;
        self.land_timestamps();
        let size = u64::from(count) * WORD;
        self.read_buffer(buffer_of(pool), queries.written(0), size)
    }

    /// The same as [`Self::read_buffer`] for `count` resolved timestamp slots from `first`, as
    /// nanoseconds on the GPU clock. Resolve them first, earlier in this encoder
    /// ([`Self::resolve_timestamps`]) or in an earlier submit.
    pub fn read_timestamps(
        &mut self,
        pool: TimestampPool,
        first: u32,
        count: u32,
    ) -> Result<TimestampReadback, RhiError> {
        self.device.alive()?;
        if self.in_pass() {
            return Err(
                self.refuse_read("read_timestamps inside a pass; end the pass first".into())
            );
        }
        let Some(queries) = self.device.queries(pool) else {
            self.report(
                ValidationKind::InvalidHandle,
                format!("read_timestamps on destroyed pool {pool:?}"),
            );
            return Err(RhiError::InvalidHandle(pool.raw()));
        };
        if !queries.holds(first, count) {
            return Err(self.refuse_read(format!(
                "read_timestamps of {count} slots from {first} in a {}-slot pool",
                queries.slots
            )));
        }
        self.timed = true;
        let read = self.read_buffer(
            buffer_of(pool),
            queries.resolved(first),
            u64::from(count) * WORD,
        )?;
        Ok(self.device.timestamp_readback(read))
    }
}

/// Resolved timestamps on their way to the CPU ([`Device::read_timestamps_async`]). Like
/// [`Readback`], it is a future.
pub struct TimestampReadback {
    readback: Readback,
    period_ns: f64,
}

impl TimestampReadback {
    /// The raw `u64` ticks, one per slot read, once the GPU has finished; `None` while it has not,
    /// and after the first `Some`. Subtract two before converting the difference to nanoseconds
    /// with [`Self::period_ns`]: a tick count past 2^53 is not exact as an `f64`.
    pub fn try_take_ticks(&mut self) -> Option<Result<Vec<u64>, RhiError>> {
        Some(self.readback.try_take()?.map(|bytes| ticks(&bytes)))
    }

    /// Blocks until the raw ticks are ready ([`Self::try_take_ticks`]).
    pub fn wait_ticks(self, device: &Device) -> Result<Vec<u64>, RhiError> {
        self.readback.wait(device).map(|bytes| ticks(&bytes))
    }

    /// Nanoseconds per tick on this device's GPU clock.
    pub fn period_ns(&self) -> f64 {
        self.period_ns
    }

    /// Nanoseconds on the GPU clock, one per slot read, once the GPU has finished; `None` while it
    /// has not, and after the first `Some`.
    pub fn try_take(&mut self) -> Option<Result<Vec<f64>, RhiError>> {
        let period_ns = self.period_ns;
        let read = self.readback.try_take()?;
        Some(read.map(|bytes| ticks_to_ns(&bytes, period_ns)))
    }

    /// The timeline serial the copy was submitted with.
    pub fn serial(&self) -> u64 {
        self.readback.serial()
    }

    /// Blocks until the nanoseconds are ready.
    pub fn wait(self, device: &Device) -> Result<Vec<f64>, RhiError> {
        let period_ns = self.period_ns;
        let read = self.readback.wait(device);
        read.map(|bytes| ticks_to_ns(&bytes, period_ns))
    }
}

impl std::future::Future for TimestampReadback {
    type Output = Result<Vec<f64>, RhiError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let this = self.get_mut();
        let period_ns = this.period_ns;
        std::pin::Pin::new(&mut this.readback)
            .poll(cx)
            .map(|result| result.map(|bytes| ticks_to_ns(&bytes, period_ns)))
    }
}

#[cfg(test)]
mod tests {
    use euc_rhi::{ComputePassDesc, DeviceDesc, InstanceDesc, QueueKind};

    use super::*;
    use crate::{CommandList, Instance};

    fn device() -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .ok()?;
        let best = instance.best_adapter()?;
        let device = instance.create_device(best, &DeviceDesc::for_test()).ok()?;
        device.caps().timestamps.then_some(device)
    }

    fn record(device: &Device, work: impl FnOnce(&mut CommandEncoder)) -> CommandList {
        let mut encoder = device.encoder(QueueKind::Graphics);
        work(&mut encoder);
        encoder.finish()
    }

    fn submit(device: &Device, lists: Vec<CommandList>) {
        let queue = device.queue(QueueKind::Graphics);
        queue.submit(lists, &[], &[]).unwrap();
    }

    fn read(device: &Device, pool: TimestampPool, count: u32) -> Vec<u64> {
        let read = device.read_timestamps_async(pool, 0, count).unwrap();
        read.wait_ticks(device).unwrap()
    }

    /// Every slot may be resolved and read at any time: one nothing wrote reads 0, and one written
    /// again reads its old value until it is resolved again.
    #[test]
    fn a_slot_reads_what_was_last_resolved_from_it() {
        let Some(device) = device() else { return };
        let pool = device.create_timestamp_pool(4).unwrap();
        assert_eq!(read(&device, pool, 4), [0; 4]);
        let resolve = |encoder: &mut CommandEncoder| encoder.resolve_timestamps(pool, 0, 4);
        submit(&device, vec![record(&device, resolve)]);
        assert_eq!(read(&device, pool, 4), [0; 4]);

        // Out of order, and one slot twice in a list. The next list resolves what this one wrote.
        let write = |slots: &[u32]| {
            record(&device, |encoder| {
                for &slot in slots {
                    encoder.write_timestamp(pool.at(slot));
                }
            })
        };
        let lists = vec![write(&[3, 1, 0, 1]), record(&device, resolve)];
        submit(&device, lists);
        let first = read(&device, pool, 4);
        assert!(first[3] > 0 && first[3] <= first[0], "{first:?}");
        assert!(
            first[0] <= first[1],
            "the second write of slot 1: {first:?}"
        );
        assert_eq!(first[2], 0);

        submit(&device, vec![write(&[0, 2])]);
        assert_eq!(read(&device, pool, 4), first, "not resolved yet");
        submit(&device, vec![record(&device, resolve)]);
        let second = read(&device, pool, 4);
        assert!(second[0] > first[1] && second[2] >= second[0]);
        assert_eq!((second[1], second[3]), (first[1], first[3]));
        assert_eq!(device.take_validation_errors(), []);
    }

    /// Resolving in the list that writes: a write after the resolve is not in it.
    #[test]
    fn a_resolve_sees_the_writes_before_it() {
        let Some(device) = device() else { return };
        let pool = device.create_timestamp_pool(2).unwrap();
        let list = record(&device, |encoder| {
            encoder.write_timestamp(pool.at(0));
            encoder.resolve_timestamps(pool, 0, 1);
            encoder.write_timestamp(pool.at(0));
            encoder.write_timestamp(pool.at(1));
            encoder.resolve_timestamps(pool, 1, 1);
        });
        submit(&device, vec![list]);
        let early = read(&device, pool, 2);
        submit(
            &device,
            vec![record(&device, |encoder| {
                encoder.resolve_timestamps(pool, 0, 2);
            })],
        );
        let late = read(&device, pool, 2);
        assert!(early[0] > 0 && early[0] < late[0] && late[0] <= late[1]);
        assert_eq!(early[1], late[1]);
        assert_eq!(device.take_validation_errors(), []);
    }

    /// A pool's queries stay for the lists that use them, and go with its buffer.
    #[test]
    fn a_pool_lives_as_long_as_its_lists() {
        let Some(device) = device() else { return };
        let pool = device.create_timestamp_pool(0).unwrap();
        assert!(device.caps().timestamps_in_encoders);
        assert_eq!(device.queries(pool).unwrap().slots, 1);
        let list = record(&device, |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: "timed".into(),
                timestamps: Some(PassTimestamps {
                    begin: Some(pool.at(0)),
                    end: None,
                }),
            });
            encoder.end_compute_pass();
        });
        device.destroy_timestamp_pool(pool);
        device.wait_idle().unwrap();
        assert_eq!(device.memory_report().pending_destroy, 1, "pinned");
        submit(&device, vec![list]);
        device.wait_idle().unwrap();
        device.poll();
        assert_eq!(device.memory_report().pending_destroy, 0);
        assert!(matches!(
            device.read_timestamps(pool, 0, 1),
            Err(RhiError::InvalidHandle(_))
        ));
        let huge = device.create_timestamp_pool(u32::MAX).unwrap();
        assert_eq!(device.queries(huge).unwrap().slots, MAX_SLOTS);
        // An ordinary buffer is no pool.
        let buffer = BufferDesc::new("b", 64, BufferUsage::COPY_DST);
        let buffer = device.create_buffer(&buffer).unwrap();
        assert!(device
            .queries(TimestampPool::from_raw(buffer.raw()))
            .is_none());
        assert_eq!(device.take_validation_errors(), []);
        // Nothing is left when the device goes, or the layer says so.
        let log = std::sync::Arc::clone(&device.shared.errors);
        drop(device);
        assert_eq!(log.recent(), []);
    }

    /// Timestamps a pass cannot have are reported and the pass goes on without them.
    #[test]
    fn bad_pass_timestamps_are_left_out() {
        let Some(device) = device() else { return };
        let (one, other) = (
            device.create_timestamp_pool(2).unwrap(),
            device.create_timestamp_pool(2).unwrap(),
        );
        let gone = device.create_timestamp_pool(2).unwrap();
        device.destroy_timestamp_pool(gone);
        for (begin, end, kind, message) in [
            (
                one.at(0),
                other.at(1),
                ValidationKind::EncoderState,
                "must come from one pool",
            ),
            (
                gone.at(0),
                gone.at(1),
                ValidationKind::InvalidHandle,
                "timestamp pool was destroyed",
            ),
            (
                one.at(0),
                one.at(2),
                ValidationKind::InvalidHandle,
                "timestamp index out of range",
            ),
        ] {
            let list = record(&device, |encoder| {
                let timestamps = Some(PassTimestamps {
                    begin: Some(begin),
                    end: Some(end),
                });
                encoder.begin_compute_pass(&ComputePassDesc {
                    label: "timed".into(),
                    timestamps,
                });
                assert!(encoder.in_pass());
                encoder.end_compute_pass();
                assert!(encoder.stamps.is_empty());
            });
            submit(&device, vec![list]);
            let errors = device.take_validation_errors();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert_eq!(errors[0].kind, kind);
            assert!(errors[0].message.contains(message), "{errors:?}");
        }
    }
}
