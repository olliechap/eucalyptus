//! Breadcrumbs the GPU writes, and what the device says when it is lost (RHI-08, RHI-12c).
//!
//! Every pass has a place in one small buffer the CPU can read: two words, 0 until the GPU writes
//! them. The first is written where the pass begins, without waiting for anything, and the second
//! once everything up to the pass's end has finished. Read when the device is lost, they tell the
//! passes that had finished, those that were running and those the GPU had not come to. A command
//! list takes places a block at a time and its pool gives them back when the list's submit has
//! completed; a pass that finds none free is reported as its submit is.
//!
//! The words are core Vulkan's `vkCmdFillBuffer`, each followed by a barrier that shows it to the
//! CPU at once: a list that hangs never reaches the one at its end. Vulkan promises nothing about
//! memory once a device is lost; drivers keep host memory as it was, which is what every such tool
//! relies on.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use ash::vk;
use euc_rhi::lost_core::{BreadcrumbRing, LostSnapshot};
use euc_rhi::{
    DeviceLostInfo, MemoryLocation, PassMark, PassProgress, PipelineHandle, ValidationKind,
};

use crate::command::CommandEncoder;
use crate::device::{Device, Shared};
use crate::mapped::MappedBuffer;

/// The places a list takes at once.
pub(crate) const BLOCK: u32 = 16;
/// The blocks the buffer has.
pub(crate) const BLOCKS: u32 = 256;
/// The bytes of a place: a word for its begin and one for its end.
const PLACE: u64 = 8;
const WORD: u64 = 4;
/// What the GPU writes.
const MARKED: u32 = 1;

/// Where a pass's words are, if it has any.
pub(crate) type Place = Option<u32>;

pub(crate) struct Breadcrumbs {
    /// `DeviceDesc::breadcrumbs`.
    on: bool,
    /// Made by the first pass; `None` when there is no memory for it.
    words: OnceLock<Option<MappedBuffer>>,
    /// The passes of the last submits. Taken under the submit lock or alone, and for no longer than
    /// a look at it.
    ring: Mutex<BreadcrumbRing<Place>>,
    lost: Mutex<Option<LostSnapshot>>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A word of a place, as the CPU uses it.
fn word_at(words: &MappedBuffer, place: u32, word: u64) -> &AtomicU32 {
    assert!(place < BLOCKS * BLOCK && word < PLACE / WORD);
    let at = (u64::from(place) * PLACE + word * WORD) as usize;
    // SAFETY: the word lies in the buffer (checked above), which is mapped and alive until the device
    // goes, and `words` with it, at a multiple of 4. Every thread of the CPU uses it through this
    // function, so as an atomic; the GPU writes it whole, which an atomic load may see or not.
    unsafe { AtomicU32::from_ptr(words.range.base.as_ptr().add(at).cast()) }
}

impl Breadcrumbs {
    pub(crate) fn new(on: bool) -> Self {
        Self {
            on,
            words: OnceLock::new(),
            ring: Mutex::default(),
            lost: Mutex::default(),
        }
    }

    fn words(&self, shared: &Shared) -> Option<&MappedBuffer> {
        let made = self.words.get_or_init(|| {
            let size = u64::from(BLOCKS * BLOCK) * PLACE;
            let usage = vk::BufferUsageFlags::TRANSFER_DST;
            // Lists of every queue write it.
            let families = shared.timeline.families();
            MappedBuffer::create(shared, size, usage, MemoryLocation::Upload, &families)
                .inspect_err(|err| {
                    shared
                        .errors
                        .report(ValidationKind::Backend, format!("breadcrumbs: {err}"));
                })
                .ok()
        });
        made.as_ref()
    }

    /// Keeps the passes of the submit about to be made at `serial`. Under the submit lock.
    pub(crate) fn submitting<'a>(
        &self,
        serial: u64,
        passes: impl IntoIterator<Item = (&'a PassMark, Place)>,
    ) {
        locked(&self.ring).push(serial, passes);
    }

    /// That submit was refused. Still under the submit lock.
    pub(crate) fn refused(&self) {
        locked(&self.ring).forget_newest();
    }

    /// How far the GPU has got with the pass at `place`.
    fn progress(&self, place: Place) -> PassProgress {
        let (Some(place), Some(Some(words))) = (place, self.words.get()) else {
            return PassProgress::Unknown;
        };
        let read = |word: u64| word_at(words, place, word).load(Ordering::Acquire);
        // The end first: it is written last.
        match (read(1), read(0)) {
            (0, 0) => PassProgress::Queued,
            (0, _) => PassProgress::Started,
            _ => PassProgress::Finished,
        }
    }

    /// # Safety
    /// As [`MappedBuffer::destroy`].
    pub(crate) unsafe fn destroy(&self, shared: &Shared) {
        if let Some(Some(words)) = self.words.get() {
            // SAFETY: the caller's contract.
            unsafe { words.destroy(shared) };
        }
    }
}

impl Shared {
    /// What the device was doing when it was lost: found the first time this is asked after the
    /// loss, which is as it is noticed, and kept.
    pub(crate) fn loss(&self) -> Option<LostSnapshot> {
        let euc_rhi::RhiError::DeviceLost(reason) = self.timeline.lost_error()? else {
            return None;
        };
        let crumbs = &self.breadcrumbs;
        let mut lost = locked(&crumbs.lost);
        let snapshot = lost.get_or_insert_with(|| {
            let ring = locked(&crumbs.ring);
            // The words before the serial: a place is cleared for another list only after its own
            // submit was seen to complete. A load that takes what the clearing stored acquires that
            // too, so the serial read after it says so and the pass is not read as queued.
            let submits = ring.snapshot(|place| crumbs.progress(*place));
            let newest = ring.submits().next_back().map_or(0, |submit| submit.serial);
            LostSnapshot {
                reason,
                completed: self.timeline.completed_cached(),
                submitted: newest,
                submits,
            }
        });
        Some(snapshot.clone())
    }
}

impl Device {
    /// What the device was doing when it was lost; `None` while it is not.
    pub fn lost_info(&self) -> Option<DeviceLostInfo> {
        let shared = &self.shared;
        let frame = shared.last_frame.load(std::sync::atomic::Ordering::Acquire);
        let pipelines = self.pipeline_cache();
        Some(DeviceLostInfo::new(
            shared.loss()?,
            frame,
            shared.errors.recent(),
            |handle| pipelines.label(handle),
        ))
    }

    /// The crash report for a lost device: [`euc_diagnostics::CrashKind::DeviceLost`] with the
    /// `rhi.gpu_crash` attachment. `None` while the device is not lost.
    pub fn lost_report(&self) -> Option<euc_diagnostics::CrashReport> {
        self.lost_info().map(|info| info.report(self.label()))
    }

    /// Writes [`Device::lost_report`] into `dir` (a session's crash folder,
    /// `euc_diagnostics::crash_dir`) and returns its path; `Ok(None)` while the device is not lost.
    pub fn write_lost_report(
        &self,
        dir: &std::path::Path,
    ) -> std::io::Result<Option<std::path::PathBuf>> {
        self.lost_report()
            .map(|report| report.write(dir))
            .transpose()
    }
}

impl CommandEncoder {
    /// Records a breadcrumb named `name`: every pass records one as it begins, and a list that only
    /// copies can name its work with this. It ends where the next one begins, or the list does. On
    /// loss the device reports the passes of the submits the GPU had not finished.
    /// One recorded inside a pass is listed after the pass, and is as far as the pass is.
    pub fn breadcrumb(&mut self, name: &str) {
        if self.in_pass() {
            self.marks.push(name);
            self.places.push(self.open_place);
            return;
        }
        self.end_breadcrumb();
        self.marks.push(name);
        let place = self.mark_begun();
        self.places.push(place);
        self.open_place = place;
    }

    /// Notes a pipeline bound in the newest breadcrumb's pass.
    pub(crate) fn note_pipeline(&mut self, pipeline: PipelineHandle) {
        self.marks.note(pipeline);
    }

    /// A place for a pass, whose first word the GPU writes here.
    fn mark_begun(&mut self) -> Place {
        let shared = std::sync::Arc::clone(&self.device.shared);
        if !shared.breadcrumbs.on {
            return None;
        }
        let entry = self.entry.as_mut()?;
        let words = shared.breadcrumbs.words(&shared)?;
        let place = entry.place(&shared.pools, |block| {
            // No list but this one has the block: its last one's submit has completed, and ended with
            // a barrier to the host (`host_read`), or never ran. What the CPU writes here the submit
            // makes visible to the GPU ("Host Write Ordering Guarantees"), as the memory is coherent.
            // A loss may be reading the words of the last list at this moment (`Shared::loss`).
            for place in block * BLOCK..(block + 1) * BLOCK {
                for word in 0..PLACE / WORD {
                    word_at(words, place, word).store(0, Ordering::Release);
                }
            }
        })?;
        self.fill_mark(words.buffer, place, 0);
        Some(place)
    }

    /// Ends the open breadcrumb: the GPU writes its second word once everything before this has
    /// finished.
    pub(crate) fn end_breadcrumb(&mut self) {
        let (Some(place), Some(cmd)) = (self.open_place.take(), self.cmd()) else {
            return;
        };
        let shared = std::sync::Arc::clone(&self.device.shared);
        let Some(words) = shared.breadcrumbs.words(&shared) else {
            return;
        };
        let wait = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)];
        let info = vk::DependencyInfo::default().memory_barriers(&wait);
        // SAFETY: the buffer is recording, outside rendering (a render pass is recorded whole, and
        // this comes after it), and only this encoder has it. Every queue has both stages
        // (`QueueFamily::stages`; VUID-vkCmdPipelineBarrier2-srcStageMask-09673,
        // -dstStageMask-09674), and no access is named.
        unsafe { shared.raw.cmd_pipeline_barrier2(cmd, &info) };
        self.fill_mark(words.buffer, place, 1);
    }

    fn fill_mark(&mut self, buffer: vk::Buffer, place: u32, word: u64) {
        let Some(cmd) = self.cmd() else { return };
        let at = u64::from(place) * PLACE + word * WORD;
        // The barrier at the list's end covers them as well, for the next list to have the place.
        self.host_read = true;
        // Shown to the CPU now: if the GPU hangs, the list's end never comes.
        let show = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_access_mask(vk::AccessFlags2::HOST_READ)];
        let info = vk::DependencyInfo::default().memory_barriers(&show);
        // SAFETY: the buffer is recording, outside rendering, and only this encoder has it; any
        // queue may fill (-apiVersion-07894 is for Vulkan 1.0). The word lies in the breadcrumbs'
        // buffer, which has `TRANSFER_DST` and lives as long as the device, at a multiple of 4
        // (VUID-vkCmdFillBuffer-dstOffset-00024, -00025, -size-00026 to -00028, -dstBuffer-00029).
        // Nothing else writes the word until the place is given out again. The buffer is shared by
        // the families of every queue, so the CPU's zeroes stand whichever family writes here. The
        // barrier names stages and accesses every queue has.
        unsafe {
            let raw = &self.device.shared.raw;
            raw.cmd_fill_buffer(cmd, buffer, at, WORD, MARKED);
            raw.cmd_pipeline_barrier2(cmd, &info);
        };
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use euc_rhi::{
        BufferDesc, BufferUsage, ComputePassDesc, DeviceDesc, InstanceDesc, QueueKind, RhiError,
        GPU_CRASH_ATTACHMENT,
    };

    use super::*;
    use crate::Instance;

    fn device_with(desc: &DeviceDesc) -> Option<Device> {
        let instance = Instance::new(&InstanceDesc {
            api_validation: true,
            ..InstanceDesc::default()
        })
        .ok()?;
        let best = instance.best_adapter()?;
        instance.create_device(best, desc).ok()
    }

    fn device() -> Option<Device> {
        device_with(&DeviceDesc::for_test())
    }

    fn pass(encoder: &mut CommandEncoder, name: &str) {
        encoder.begin_compute_pass(&ComputePassDesc::new(name));
        encoder.end_compute_pass();
    }

    fn submit(device: &Device, encoder: CommandEncoder) -> Result<u64, RhiError> {
        let queue = device.queue(QueueKind::Graphics);
        queue.submit(vec![encoder.finish()], &[], &[])
    }

    fn places(encoder: &CommandEncoder) -> Vec<u32> {
        encoder.places.iter().copied().flatten().collect()
    }

    fn progress(info: &DeviceLostInfo) -> Vec<(&str, PassProgress)> {
        let passes = info.in_flight_passes.iter();
        passes.map(|p| (p.name.as_str(), p.progress)).collect()
    }

    /// Lost while the GPU is held inside a pass: the report names that pass, not the one before
    /// it in the same submit, which the GPU finished, nor the ones after it.
    #[test]
    fn a_loss_names_the_pass_that_was_running() {
        let Some(device) = device() else { return };
        let raw = &device.shared.raw;
        // SAFETY: a live device; `synchronization2` is on, and the event is set from the host.
        let event = unsafe { raw.create_event(&vk::EventCreateInfo::default(), None) }.unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, "shadow");
        encoder.begin_compute_pass(&ComputePassDesc::new("light"));
        let from_host = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::HOST)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)];
        let wait = vk::DependencyInfo::default().memory_barriers(&from_host);
        // SAFETY: the buffer is recording, and only this test has it; the event lives until the
        // device is idle below.
        unsafe { raw.cmd_wait_events2(encoder.cmd().unwrap(), &[event], &[wait]) };
        encoder.end_compute_pass();
        pass(&mut encoder, "bloom");
        let held = places(&encoder);
        let serial = submit(&device, encoder).unwrap();
        let mut next = device.encoder(QueueKind::Graphics);
        pass(&mut next, "hud");
        submit(&device, next).unwrap();

        let crumbs = &device.shared.breadcrumbs;
        let start = Instant::now();
        while crumbs.progress(Some(held[1])) != PassProgress::Started {
            assert!(start.elapsed() < Duration::from_secs(60), "never started");
            std::thread::yield_now();
        }
        device.simulate_loss("hang");
        let info = device.lost_info();
        let report = device.lost_report();
        // SAFETY: a live event of this device, which the batch waits for; then, with the device
        // idle, nothing uses it.
        unsafe {
            raw.set_event(event).unwrap();
            raw.device_wait_idle().unwrap();
            raw.destroy_event(event, None);
        }

        let info = info.expect("lost");
        assert_eq!(
            progress(&info),
            [
                ("shadow", PassProgress::Finished),
                ("light", PassProgress::Started),
                ("bloom", PassProgress::Queued),
                ("hud", PassProgress::Queued),
            ]
        );
        assert_eq!(info.last_started_pass.as_deref(), Some("light"));
        assert_eq!(info.last_finished_pass.as_deref(), Some("shadow"));
        assert_eq!(
            (info.completed_serial, info.submitted_serial),
            (0, serial + 1)
        );
        let report = report.expect("a report");
        let json = report.attachment(GPU_CRASH_ATTACHMENT).expect("attached");
        let json: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(json["granularity"], "pass");
        assert_eq!(json["last_started_pass"], "light");
        // What the GPU did after the loss changes nothing that was reported.
        assert_eq!(device.lost_info().as_ref(), Some(&info));
        let errors = device.take_validation_errors();
        assert!(
            !errors.iter().any(|e| e.message.contains("VUID")),
            "{errors:?}"
        );
    }

    /// The passes are kept without the GPU's marks, as `rhi.breadcrumbs` off asks.
    #[test]
    fn without_breadcrumbs_the_gpu_marks_nothing() {
        let Some(device) = device_with(&DeviceDesc {
            breadcrumbs: false,
            ..DeviceDesc::for_test()
        }) else {
            return;
        };
        let mut encoder = device.encoder(QueueKind::Graphics);
        pass(&mut encoder, "shadow");
        assert!(places(&encoder).is_empty());
        submit(&device, encoder).unwrap();
        assert!(device.shared.breadcrumbs.words.get().is_none());
        device.simulate_loss("hang");
        let info = device.lost_info().unwrap();
        assert_eq!(progress(&info), [("shadow", PassProgress::Unknown)]);
        assert_eq!(info.last_started_pass.as_deref(), Some("shadow"));
    }

    /// A list takes blocks as it needs them and its pool gives them back once it is done with,
    /// whether it ran or not; the next list finds them empty.
    #[test]
    fn places_come_back_empty() {
        let Some(device) = device() else { return };
        let crumbs = &device.shared.breadcrumbs;
        let record = |passes: u32| {
            let mut encoder = device.encoder(QueueKind::Graphics);
            for _ in 0..passes {
                pass(&mut encoder, "p");
            }
            encoder
        };
        let encoder = record(BLOCK + 1);
        let first = places(&encoder);
        assert_eq!(first, (0..=BLOCK).collect::<Vec<_>>());
        submit(&device, encoder).unwrap();
        device.wait_idle().unwrap();
        for &place in &first {
            assert_eq!(crumbs.progress(Some(place)), PassProgress::Finished);
        }
        device.poll();
        let encoder = record(BLOCK * 2);
        let mut again = places(&encoder);
        for &place in &again {
            assert_eq!(crumbs.progress(Some(place)), PassProgress::Queued);
        }
        again.sort_unstable();
        assert_eq!(again, (0..BLOCK * 2).collect::<Vec<_>>());
        // Recorded and dropped.
        drop(encoder.finish());
        assert!(places(&record(1))[0] < BLOCK * 2);

        // More than there are places for: the rest are passes without marks.
        let encoder = record(BLOCK * BLOCKS + 3);
        assert_eq!(places(&encoder).len() as u32, BLOCK * BLOCKS);
        assert_eq!(encoder.places.len() as u32, BLOCK * BLOCKS + 3);
        assert_eq!(encoder.places.last(), Some(&None));
        submit(&device, encoder).unwrap();
        device.wait_idle().unwrap();
        assert_eq!(device.take_validation_errors(), []);
    }

    /// What is named inside a pass is as far as the pass is, so it is not taken for the one running.
    #[test]
    fn a_breadcrumb_inside_a_pass_is_done_with_it() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_compute_pass(&ComputePassDesc::new("light"));
        encoder.breadcrumb("light.part");
        encoder.end_compute_pass();
        pass(&mut encoder, "sky");
        submit(&device, encoder).unwrap();
        // SAFETY: a live device whose queues no other thread uses.
        unsafe { device.shared.raw.device_wait_idle() }.unwrap();
        device.simulate_loss("after");
        let info = device.lost_info().unwrap();
        let done = PassProgress::Finished;
        assert_eq!(
            progress(&info),
            [("light", done), ("light.part", done), ("sky", done)]
        );
        assert_eq!(info.last_started_pass, None);
    }

    /// A list that could not be recorded runs nothing and gives its places up: another list's marks
    /// are not taken for its own.
    #[test]
    fn a_list_that_was_not_recorded_has_no_marks() {
        let Some(device) = device() else { return };
        let mut broken = device.encoder(QueueKind::Graphics);
        pass(&mut broken, "broken");
        let taken = places(&broken);
        let fail = &device.shared.pools.fail_next_end;
        fail.store(true, Ordering::Relaxed);
        let broken = broken.finish();
        let mut whole = device.encoder(QueueKind::Graphics);
        pass(&mut whole, "whole");
        assert_eq!(places(&whole), taken, "the place went to the next list");
        let lists = vec![broken, whole.finish()];
        let queue = device.queue(QueueKind::Graphics);
        queue.submit(lists, &[], &[]).unwrap();
        // SAFETY: as in the test above.
        unsafe { device.shared.raw.device_wait_idle() }.unwrap();
        device.simulate_loss("after");
        let info = device.lost_info().unwrap();
        assert_eq!(
            progress(&info),
            [
                ("broken", PassProgress::Unknown),
                ("whole", PassProgress::Finished)
            ]
        );
    }

    /// The mark of a render pass is over where the pass ends, not where the next one begins.
    #[test]
    fn a_render_pass_ends_its_mark() {
        let Some(device) = device() else { return };
        let target = device
            .create_texture(&euc_rhi::TextureDesc::d2(
                "t",
                4,
                4,
                euc_rhi::Format::Rgba8Unorm,
                euc_rhi::TextureUsage::COLOR_TARGET,
            ))
            .unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        // With nothing to draw into, a pass is reported and skipped, and its mark ends too.
        for color in [
            vec![euc_rhi::ColorAttachment::clear(target, [0.0; 4])],
            Vec::new(),
        ] {
            encoder.begin_render_pass(&euc_rhi::RenderPassDesc {
                label: "draw".into(),
                color,
                ..euc_rhi::RenderPassDesc::default()
            });
            assert!(encoder.open_place.is_some());
            encoder.end_render_pass();
            assert_eq!(encoder.open_place, None);
        }
        submit(&device, encoder).unwrap();
        device.wait_idle().unwrap();
        let errors = device.take_validation_errors();
        assert!(
            !errors.iter().any(|e| e.message.contains("VUID")),
            "{errors:?}"
        );
    }

    /// A breadcrumb of a list that only copies is marked until the next; one named inside a pass
    /// leaves the pass's own mark open.
    #[test]
    fn breadcrumbs_mark_work_outside_passes() {
        let Some(device) = device() else { return };
        let crumbs = &device.shared.breadcrumbs;
        let desc = BufferDesc::new("b", 64, BufferUsage::COPY_DST);
        let buffer = device.create_buffer(&desc).unwrap();
        for kind in [QueueKind::Copy, QueueKind::Graphics] {
            let mut encoder = device.encoder(kind);
            encoder.breadcrumb("clear");
            encoder.clear_buffer(buffer, 0, None);
            encoder.breadcrumb("again");
            encoder.clear_buffer(buffer, 0, None);
            let marks = places(&encoder);
            assert_eq!(marks.len(), 2);
            let list = encoder.finish();
            device.queue(kind).submit(vec![list], &[], &[]).unwrap();
            device.wait_idle().unwrap();
            for place in marks {
                assert_eq!(crumbs.progress(Some(place)), PassProgress::Finished);
            }
        }
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_compute_pass(&ComputePassDesc::new("pass"));
        let open = encoder.open_place;
        encoder.breadcrumb("inside");
        assert!(open.is_some());
        assert_eq!(encoder.open_place, open);
        assert_eq!(encoder.places, [open, open]);
        encoder.end_compute_pass();
        let list = encoder.finish();
        assert_eq!(list.passes().len(), 2);
        drop(list);
        assert_eq!(device.take_validation_errors(), []);
    }

    /// A submit the driver refuses is no part of a later report; the one that loses the device is.
    #[test]
    fn the_submit_that_loses_the_device_is_reported() {
        let Some(device) = device() else { return };
        let timeline = &device.shared.timeline;
        let one = |name: &str| {
            let mut encoder = device.encoder(QueueKind::Graphics);
            pass(&mut encoder, name);
            submit(&device, encoder)
        };
        let order = std::sync::atomic::Ordering::Relaxed;
        one("ran").unwrap();
        device.wait_idle().unwrap();
        timeline.refuse_next_submit.store(true, order);
        assert!(one("refused").is_err());
        timeline.lose_next_submit.store(true, order);
        assert!(matches!(one("fatal"), Err(RhiError::DeviceLost(_))));
        let info = device.lost_info().unwrap();
        // The test's fault lets the GPU have the submit, which may have got anywhere with it.
        let [fatal] = &info.in_flight_passes[..] else {
            panic!("{info:?}")
        };
        assert_eq!(fatal.name, "fatal");
        assert_ne!(fatal.progress, PassProgress::Unknown);
        assert_eq!((info.completed_serial, info.submitted_serial), (1, 2));
        assert!(info.reason.contains("VK_ERROR_DEVICE_LOST"));
    }
}
