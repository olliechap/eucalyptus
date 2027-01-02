//! A page's waits (RHI-34). In a browser build (wasm32) the RHI runs on the page's one thread,
//! where nothing can wait: WebGPU settles its promises only when the page's task queue runs,
//! and WebGL2's waits time out at once. So on a page:
//!
//! - every call that would block returns [`RhiError::WouldBlock`], naming the call to use
//!   instead, and logs one [`ValidationKind::Unsupported`] record per call site;
//! - on WebGPU, a resource's creation pushes no error scope: it returns its handle, and a
//!   failure reaches the device's uncaptured-error handler and so the error log. Pipelines
//!   still pop their scopes, on a later poll (`pipeline.rs`);
//! - the timeline's `completed` serial moves only through the queue's work-done callbacks,
//!   since WebGPU's `poll` returns at once whatever it is asked.
//!
//! Off the web, nothing here changes what the RHI does.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use crate::validation::ErrorLog;
use crate::{RhiError, ValidationKind};

/// What a scope found around a creation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ScopeError {
    OutOfMemory,
    Validation(String),
}

/// Whether `device` is on a page, where nothing may wait.
pub(crate) fn on_page(device: &crate::Device) -> bool {
    device.page().on_page()
}

/// One device's rules for waiting.
pub(crate) struct PageWaits {
    /// Nothing may wait: true for every wasm32 device.
    page: AtomicBool,
    /// Resource creation pushes error scopes: false only for a page on WebGPU.
    scopes: AtomicBool,
    /// The call sites already refused, so each logs once.
    refused: Mutex<BTreeSet<&'static str>>,
    errors: Arc<ErrorLog>,
}

impl PageWaits {
    pub(crate) fn new(errors: Arc<ErrorLog>, backend: wgpu::Backend) -> Self {
        let page = cfg!(target_arch = "wasm32");
        Self {
            page: AtomicBool::new(page),
            scopes: AtomicBool::new(!(page && backend == wgpu::Backend::BrowserWebGpu)),
            refused: Mutex::new(BTreeSet::new()),
            errors,
        }
    }

    /// Whether this device is on a page, where nothing may wait.
    pub(crate) fn on_page(&self) -> bool {
        self.page.load(Ordering::Relaxed)
    }

    /// The refusal of a blocking `call` on a page: [`RhiError::WouldBlock`] naming `instead`,
    /// logged once per call site.
    pub(crate) fn refuse(&self, call: &'static str, instead: &'static str) -> RhiError {
        let first = self
            .refused
            .lock()
            .map(|mut refused| refused.insert(call))
            .unwrap_or(false);
        if first {
            self.errors.report(
                ValidationKind::Unsupported,
                format!("{call} would block the page's thread; use {instead}"),
            );
        }
        RhiError::WouldBlock(instead)
    }

    /// Runs `create` inside a validation and an out-of-memory scope and returns what they
    /// caught. Natively the scopes are popped by blocking, as before. On a page on WebGL2 they
    /// have settled by the time they are popped, so one poll reads them. On a page on WebGPU no
    /// scope is pushed: the error, if any, goes to the uncaptured-error handler.
    pub(crate) fn scoped<T>(
        &self,
        device: &wgpu::Device,
        create: impl FnOnce() -> T,
    ) -> (T, Option<ScopeError>) {
        if !self.scopes.load(Ordering::Relaxed) {
            return (create(), None);
        }
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let value = create();
        let (oom, error) = if self.on_page() {
            let oom = poll_once(std::pin::pin!(oom.pop())).flatten();
            let error = poll_once(std::pin::pin!(validation.pop())).flatten();
            (oom, error)
        } else {
            (
                pollster::block_on(oom.pop()),
                pollster::block_on(validation.pop()),
            )
        };
        let caught = match (oom, error) {
            (Some(_), _) => Some(ScopeError::OutOfMemory),
            (None, Some(error)) => Some(ScopeError::Validation(error.to_string())),
            (None, None) => None,
        };
        (value, caught)
    }

    /// Makes a native device keep a page's rules (`Device::simulate_page`): `webgpu` also drops
    /// the resource scopes, as a page on WebGPU does.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn pretend_page(&self, webgpu: bool) {
        self.page.store(true, Ordering::Relaxed);
        self.scopes.store(!webgpu, Ordering::Relaxed);
    }
}

/// Polls `future` once with a waker that does nothing: its value if it has settled. A wgpu
/// future on the web stores its result when its promise settles, so a later poll sees it; no
/// executor is needed.
pub(crate) fn poll_once<F: Future + ?Sized>(future: Pin<&mut F>) -> Option<F::Output> {
    let mut cx = Context::from_waker(Waker::noop());
    match future.poll(&mut cx) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}

/// A future read over several polls whose value is kept once it comes. A page's promise gives its
/// value to one poll only and is `Pending` ever after, so a caller that waits for two of them
/// must not drop the first one's.
///
/// It holds only the RHI's own wgpu futures: any other use needs its row in
/// `ci/code-pins/allow.ron` judged again.
pub(crate) struct Answer<T> {
    future: Pin<Box<dyn Future<Output = T> + Send>>,
    value: Option<T>,
}

impl<T> Answer<T> {
    pub(crate) fn new(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self {
            future: Box::pin(future),
            value: None,
        }
    }

    /// Whether the value has come, polling for it once if not.
    pub(crate) fn arrived(&mut self) -> bool {
        if self.value.is_none() {
            self.value = poll_once(self.future.as_mut());
        }
        self.value.is_some()
    }

    /// The value, if [`Answer::arrived`] has found it.
    pub(crate) fn take(self) -> Option<T> {
        self.value
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::{
        BufferDesc, BufferUsage, ComputePipelineDesc, Device, Format, MemoryLocation, PipelineDesc,
        PipelineStatus, QueueKind, RhiError, ShaderLibrary, TextureAspect, TextureDesc,
        TextureRegion, TextureUsage, ValidationKind,
    };

    /// Two promises that settle a poll apart both keep their answers: a promise gives its value
    /// once, and the first one's was dropped while the second was awaited, so the pipeline was
    /// `Pending` for good.
    #[test]
    fn an_answer_is_kept_while_another_is_awaited() {
        /// Ready on poll `at` only, as a page's promise is ready once.
        fn once(at: u32) -> super::Answer<u32> {
            let mut polls = 0;
            super::Answer::new(std::future::poll_fn(move |_| {
                polls += 1;
                if polls == at {
                    std::task::Poll::Ready(at)
                } else {
                    std::task::Poll::Pending
                }
            }))
        }
        let (mut first, mut second) = (once(1), once(3));
        assert_eq!((first.arrived(), second.arrived()), (true, false));
        assert_eq!((first.arrived(), second.arrived()), (true, false));
        assert_eq!((first.arrived(), second.arrived()), (true, true));
        assert_eq!((first.take(), second.take()), (Some(1), Some(3)));
    }

    /// A software-driver device that keeps a page's rules; `webgpu` as on a WebGPU page.
    fn page_device(webgpu: bool) -> Option<Device> {
        let device = Device::headless_for_test()?;
        device.simulate_page(webgpu);
        Some(device)
    }

    /// A buffer wgpu rejects past the RHI's own checks: mappable for reading and also a
    /// storage buffer, which WebGPU forbids.
    fn bad_buffer(device: &Device) -> Result<wgpu::Buffer, RhiError> {
        device.scoped(|| {
            device.raw().create_buffer(&wgpu::BufferDescriptor {
                label: Some("page.bad"),
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        })
    }

    /// RHI-34 D2: on a WebGPU page a failed creation returns at once, and its error is in the
    /// log; natively, and on a WebGL2 page, it is the call's error, as before.
    #[test]
    fn creation_reports_errors_without_waiting() {
        let Some(native) = Device::headless_for_test() else {
            return;
        };
        assert!(matches!(bad_buffer(&native), Err(RhiError::Validation(_))));
        let Some(device) = page_device(true) else {
            return;
        };
        let _ = device.take_validation_errors();
        assert!(bad_buffer(&device).is_ok());
        device.poll();
        let errors = device.take_validation_errors();
        assert!(
            errors
                .iter()
                .any(|e| e.kind == ValidationKind::Backend && e.message.contains("page.bad")),
            "{errors:?}"
        );
        let Some(gl) = page_device(false) else {
            return;
        };
        assert!(matches!(bad_buffer(&gl), Err(RhiError::Validation(_))));
    }

    /// RHI-34 D3, C3, C4: every blocking call refuses on a page with `WouldBlock`, logs once
    /// per call site, and leaves `completed` alone; the async read still lands.
    #[test]
    fn blocking_waits_refuse_on_a_page() {
        let Some(device) = page_device(true) else {
            return;
        };
        let _ = device.take_validation_errors();
        let mut desc = BufferDesc::new(
            "page.read",
            16,
            BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        );
        desc.memory = MemoryLocation::DeviceLocal;
        let buffer = device.create_buffer(&desc).unwrap();
        device.write_buffer(buffer, 0, &[7u8; 16]).unwrap();
        // An in-stream slice made this frame stays valid across a refused `wait_idle`.
        let slice = device.staging().write(&[7u8; 16], 16).unwrap();
        let frame = device.staging().frame();
        let completed = device.completed_serial();
        assert!(matches!(device.wait_idle(), Err(RhiError::WouldBlock(_))));
        assert_eq!(
            device.completed_serial(),
            completed,
            "a refusal completes no work"
        );
        assert_eq!(device.staging().frame(), frame, "a refusal ends no frame");
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&slice, buffer, 0);
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert!(matches!(
            device.read_buffer(buffer, 0, 16),
            Err(RhiError::WouldBlock(_))
        ));
        assert!(matches!(
            device.read_buffer(buffer, 0, 16),
            Err(RhiError::WouldBlock(_))
        ));
        let fence = device.create_fence(0).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[(fence.clone(), 1)])
            .unwrap();
        // A submit may run finished work's callbacks; a refused wait never does.
        let completed = device.completed_serial();
        assert!(matches!(
            fence.wait(1, Duration::from_secs(1)),
            Err(RhiError::WouldBlock(_))
        ));
        assert_eq!(
            device.completed_serial(),
            completed,
            "a refusal completes no work"
        );
        let errors = device.take_validation_errors();
        assert!(
            errors.iter().all(|e| e.kind == ValidationKind::Unsupported),
            "{errors:?}"
        );
        let refusals = errors;
        // wait_idle, the readback (twice, logged once) and the fence's GPU wait.
        assert_eq!(refusals.len(), 3, "{refusals:?}");
        assert!(refusals.iter().all(|e| e.message.contains("would block")));
        // The async form lands after polls.
        let mut read = device.read_buffer_async(buffer, 0, 16).unwrap();
        let mut bytes = None;
        for _ in 0..10_000 {
            device.poll();
            if let Some(result) = read.try_take() {
                bytes = Some(result.unwrap());
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(bytes, Some(vec![7u8; 16]));
        assert!(!device.waits_block());
        // A lost device answers `DeviceLost`, on a page as anywhere (A3).
        let fence = device.create_fence(0).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[(fence.clone(), 1)])
            .unwrap();
        device.simulate_loss("page test");
        assert!(matches!(
            fence.wait(1, Duration::from_secs(1)),
            Err(RhiError::DeviceLost(_))
        ));
        assert!(matches!(device.wait_idle(), Err(RhiError::DeviceLost(_))));
    }

    /// VER-40: on a page a texture's blocking read refuses, and its async read lands after
    /// polls, which is how a page checks its own frame.
    #[test]
    fn a_page_reads_a_texture_without_waiting() {
        let Some(device) = page_device(true) else {
            return;
        };
        let texture = device
            .create_texture(&TextureDesc::d2(
                "page.texture",
                4,
                2,
                Format::Rgba8Unorm,
                TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
            ))
            .unwrap();
        let texels: Vec<u8> = (0..32).collect();
        device
            .write_texture(
                texture,
                &TextureRegion {
                    mip: 0,
                    origin: [0, 0, 0],
                    extent: [4, 2, 1],
                    aspect: TextureAspect::All,
                },
                &texels,
                None,
            )
            .unwrap();
        // A refused read allocates and submits nothing (C2), and neither does a refused read of
        // a buffer.
        let submitted = device.submitted_serial();
        let stats = device.readback_stats();
        assert!(matches!(
            device.read_texture(texture, 0, 0),
            Err(RhiError::WouldBlock(_))
        ));
        let mut desc = BufferDesc::new("page.texture.buffer", 16, BufferUsage::COPY_SRC);
        desc.memory = MemoryLocation::DeviceLocal;
        let buffer = device.create_buffer(&desc).unwrap();
        assert!(matches!(
            device.read_buffer(buffer, 0, 16),
            Err(RhiError::WouldBlock(_))
        ));
        assert_eq!(
            device.submitted_serial(),
            submitted,
            "a refusal submits nothing"
        );
        assert_eq!(
            device.readback_stats(),
            stats,
            "a refusal allocates nothing"
        );
        // A layer the texture does not have is refused before anything is copied (N2).
        assert!(matches!(
            device.read_texture_async(texture, 0, 1),
            Err(RhiError::Validation(_))
        ));
        let mut read = device.read_texture_async(texture, 0, 0).unwrap();
        let mut data = None;
        for _ in 0..10_000 {
            device.poll();
            if let Some(result) = read.try_take() {
                data = Some(result.unwrap());
                break;
            }
            std::thread::yield_now();
        }
        let data = data.expect("the texture read landed");
        assert_eq!((data.width, data.height), (4, 2));
        assert_eq!(data.bytes, texels);
    }

    /// RHI-46: a page's device says when the frames it was given are still unfinished, and has room
    /// again once the GPU caught up.
    #[test]
    fn a_page_has_no_room_while_its_frames_are_unfinished() {
        let Some(device) = page_device(true) else {
            return;
        };
        assert!(device.frame_room(), "nothing is queued");
        // Frames the GPU cannot have finished: their serial is not reached yet.
        let ahead = device.submitted_serial() + 2;
        let queue = |serial| {
            let mut frames = device.shared.frame_serials.lock().unwrap();
            frames.push_back(serial);
        };
        queue(ahead);
        assert!(device.frame_room(), "one of two");
        queue(ahead);
        assert!(!device.frame_room(), "two of two");
        device.set_max_frames_in_flight(3);
        assert!(device.frame_room(), "two of three");
        device.set_max_frames_in_flight(2);
        for frame in 1..=2 {
            device.submit_with("page.frame", |_| {});
            device.end_frame(frame);
        }
        for _ in 0..200 {
            if device.frame_room() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("no room after the GPU finished");
    }

    /// RHI-34 C2: on a page `end_frame` neither waits nor marks work complete; `completed`
    /// moves only through the queue's work-done callbacks, run by a poll.
    #[test]
    fn end_frame_neither_waits_nor_completes() {
        let Some(device) = page_device(true) else {
            return;
        };
        let before = device.completed_serial();
        let mut frames = 0;
        for frame in 1..=8 {
            device.submit_with("page.frame", |_| {});
            device.end_frame(frame);
            frames += 1;
        }
        assert_eq!(frames, 8, "no frame blocked");
        assert!(device.completed_serial() <= device.submitted_serial());
        assert!(device.completed_serial() >= before);
        // Nothing waited: the frames-in-flight wait logged no refusal.
        assert!(device
            .take_validation_errors()
            .iter()
            .all(|e| e.kind != ValidationKind::Unsupported));
    }

    fn compute(library: &ShaderLibrary, source: &str) -> PipelineDesc {
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "page.compute".into(),
            shader: library.stage(source, "main"),
            layouts: Vec::new(),
            push_constant_bytes: 0,
        })
    }

    /// RHI-34 C5: on a page a pipeline is `Pending` until a poll reads its error scopes, then
    /// `Ready`, or `Failed` with the backend's message; a page's wait refuses and returns the
    /// status.
    #[test]
    fn a_broken_pipeline_fails_after_its_pop() {
        let Some(device) = page_device(true) else {
            return;
        };
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let good = cache.get_or_create_blocking(
            &compute(&library, "@compute @workgroup_size(1) fn main() {}"),
            &library,
        );
        // A workgroup larger than any device allows: a pipeline creation error.
        let bad = cache.get_or_create_blocking(
            &compute(&library, "@compute @workgroup_size(100000) fn main() {}"),
            &library,
        );
        assert_eq!(cache.status(good), PipelineStatus::Pending);
        assert_eq!(cache.status(bad), PipelineStatus::Pending);
        assert_eq!(
            cache.wait(bad, Duration::from_secs(5)),
            PipelineStatus::Pending,
            "a page's wait returns at once"
        );
        device.poll();
        assert_eq!(cache.status(good), PipelineStatus::Ready);
        assert_eq!(cache.status(bad), PipelineStatus::Failed);
        assert!(cache.error(bad).is_some_and(|e| !e.is_empty()));
        let errors = device.take_validation_errors();
        assert!(
            errors
                .iter()
                .any(|e| e.kind == ValidationKind::Backend && e.message.contains("page.compute")),
            "{errors:?}"
        );
        assert!(errors
            .iter()
            .any(|e| e.kind == ValidationKind::Unsupported
                && e.message.contains("PipelineCache::wait")));
    }

    /// RHI-34: asking again for a pipeline on a page, before or after it settles, refuses
    /// nothing; only a wait on a `Pending` pipeline would block.
    #[test]
    fn a_second_request_for_a_pipeline_logs_nothing() {
        let Some(device) = page_device(true) else {
            return;
        };
        let _ = device.take_validation_errors();
        let cache = device.pipeline_cache().clone();
        let library = ShaderLibrary::new();
        let desc = compute(&library, "@compute @workgroup_size(1) fn main() {}");
        let first = cache.get_or_create_blocking(&desc, &library);
        let again = cache.get_or_create_blocking(&desc, &library);
        assert_eq!(first, again);
        device.poll();
        assert_eq!(cache.status(first), PipelineStatus::Ready);
        let settled = cache.get_or_create_blocking(&desc, &library);
        assert_eq!(cache.status(settled), PipelineStatus::Ready);
        assert_eq!(
            cache.wait(settled, Duration::from_secs(5)),
            PipelineStatus::Ready
        );
        let errors = device.take_validation_errors();
        assert!(
            errors.iter().all(|e| e.kind != ValidationKind::Unsupported),
            "{errors:?}"
        );
    }

    /// RHI-34 C5: an out-of-memory error no scope caught is logged as out-of-memory.
    #[test]
    fn an_oom_on_a_page_is_reported_as_oom() {
        let oom = wgpu::Error::OutOfMemory {
            source: Box::new(std::io::Error::other("test")),
        };
        assert_eq!(
            crate::device::uncaptured_kind(&oom),
            ValidationKind::OutOfMemory
        );
        assert_eq!(ValidationKind::OutOfMemory.code(), 9);
    }
}
