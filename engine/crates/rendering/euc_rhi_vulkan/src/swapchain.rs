//! Swapchains (RHI-12f): `euc_rhi::Swapchain`'s calls over a `VkSwapchainKHR`, and the binary
//! semaphores that order the presentation engine's work with the device timeline's.
//!
//! - **An image's round.** [`Swapchain::acquire`] gives a semaphore the presentation engine signals once
//!   it is done with the image. The first submit that uses the image waits for it ([`Presentable`]),
//!   whichever queue and thread it is on. [`Swapchain::present`] makes the last one: it moves the image
//!   to `PRESENT_SRC_KHR` and signals the image's own semaphore. It ends the image's handle first, all
//!   under the submit lock, so no later submit can use an image that is the presentation engine's. The
//!   present waits for that semaphore.
//! - **Reuse.** An acquire's semaphore is free once the submit that waited for it has completed. An
//!   image's own is signalled again behind the wait for the image's next acquire, whose signal the
//!   presentation engine gives only once it is done with the present that waited for it.
//! - **Replacing one.** A resize, a new mode or an outdated surface makes a new `VkSwapchainKHR` from
//!   the old one. The old one is destroyed when the submits that used it have completed, no unsubmitted list
//!   names its images, and its presents are done with their semaphores: a fence on each present says so
//!   where the driver has `VK_EXT_swapchain_maintenance1`, and elsewhere the queue is waited for.
//! - **Pacing.** An acquire waits until few enough frames are ahead of it. With `VK_KHR_present_wait`
//!   a frame counts until it is shown, and otherwise until the GPU has drawn it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ash::{khr, vk};
use euc_rhi::swapchain_core::{
    clamp_surface_extent, frame_latency, pick_format, BackendPresentMode,
};
use euc_rhi::{
    Format, PresentMode, QueueKind, RawHandle, RhiError, RhiValidationError, SwapchainDesc,
    Texture, TextureDesc, TextureState, TextureUsage, ValidationKind,
};

use crate::barriers::ImageStates;
use crate::caps::Supported;
use crate::device::{Device, Shared};
use crate::queue::PresentSubmit;
use crate::resources::vk_format;
use crate::surface::{Offers, Surface, SurfaceShared};

/// How long an acquire waits for an image or the GPU before the frame is skipped, as `wgpu` has it.
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(1);
/// How long an acquire waits for a frame to be shown: longer than any display's refresh, so only a
/// window that is not shown at all runs into it, and then the GPU's progress decides.
const SHOWN_TIMEOUT: Duration = Duration::from_millis(100);

fn ns(time: Duration) -> u64 {
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

/// The device's side of the swapchain extensions.
pub(crate) struct SwapchainCalls {
    raw: khr::swapchain::Device,
    /// Where the device has `VK_KHR_present_wait` on.
    wait: Option<khr::present_wait::Device>,
    /// The device has `VK_EXT_swapchain_maintenance1` on.
    fences: bool,
}

impl SwapchainCalls {
    /// For a device made with what `on` says it has.
    pub(crate) fn new(instance: &ash::Instance, raw: &ash::Device, on: &Supported) -> Self {
        Self {
            raw: khr::swapchain::Device::new(instance, raw),
            wait: on
                .present_wait
                .then(|| khr::present_wait::Device::new(instance, raw)),
            fences: on.present_fences,
        }
    }
}

// ---------- An image's semaphores ----------

/// What submits must know of a swapchain's image. Changed only under the submit lock.
#[derive(Debug, Default)]
pub(crate) struct Presentable(Mutex<Round>);

#[derive(Debug, Default)]
struct Round {
    /// The semaphore the last acquire signals, until a submit waits for it.
    acquire: Option<vk::Semaphore>,
    /// Acquires' semaphores that the submit at each serial waited for.
    waited: Vec<(vk::Semaphore, u64)>,
    /// The newest submit that used the image.
    last_use: u64,
    /// A queue other than the graphics queue used it since it was acquired.
    elsewhere: bool,
}

impl Presentable {
    fn round(&self) -> MutexGuard<'_, Round> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The image was acquired, to be used once `semaphore` is signalled.
    fn acquired(&self, semaphore: vk::Semaphore) {
        let mut round = self.round();
        round.acquire = Some(semaphore);
        round.elsewhere = false;
    }

    /// The semaphore a submit that uses the image must wait for, if it is the first to.
    pub(crate) fn acquire(&self) -> Option<vk::Semaphore> {
        self.round().acquire
    }

    /// The submit at `serial` used the image, and waited for its acquire if it was the first.
    pub(crate) fn used(&self, serial: u64, elsewhere: bool) {
        let mut round = self.round();
        if let Some(semaphore) = round.acquire.take() {
            round.waited.push((semaphore, serial));
        }
        round.last_use = serial;
        round.elsewhere |= elsewhere;
    }

    /// Whether a present must wait for the other queues.
    pub(crate) fn elsewhere(&self) -> bool {
        self.round().elsewhere
    }

    /// Moves the semaphores whose wait has completed to `free`.
    fn reclaim(&self, completed: u64, free: &mut Vec<vk::Semaphore>) {
        self.round().waited.retain(|&(semaphore, serial)| {
            if serial <= completed {
                free.push(semaphore);
            }
            serial > completed
        });
    }
}

// ---------- One VkSwapchainKHR ----------

struct ChainImage {
    /// Its texture's handle: resolves between its acquire and its present.
    handle: RawHandle,
    states: Arc<ImageStates>,
    sync: Arc<Presentable>,
    /// Signalled by the submit that ends each of its frames, and waited for by the present.
    done: vk::Semaphore,
}

/// A `VkSwapchainKHR` with its images and what its presents use.
pub(crate) struct Chain {
    raw: vk::SwapchainKHR,
    images: Vec<ChainImage>,
    /// Semaphores for acquires, unsignalled and with nothing pending.
    free: Vec<vk::Semaphore>,
    /// One per present the presentation engine may not be done with.
    presents: Vec<vk::Fence>,
    /// Unsignalled fences nothing uses.
    spare: Vec<vk::Fence>,
    /// Outlives the swapchain.
    surface: Arc<SurfaceShared>,
}

impl Chain {
    /// Takes `raw` over.
    fn new(
        shared: &Shared,
        raw: vk::SwapchainKHR,
        surface: &Arc<SurfaceShared>,
        desc: &TextureDesc,
    ) -> Result<Self, vk::Result> {
        let mut chain = Self {
            raw,
            images: Vec::new(),
            free: Vec::new(),
            presents: Vec::new(),
            spare: Vec::new(),
            surface: Arc::clone(surface),
        };
        let filled = chain.fill(shared, desc);
        if let Err(err) = filled {
            // SAFETY: nothing has used it yet.
            unsafe { chain.destroy(shared) };
            return Err(err);
        }
        Ok(chain)
    }

    fn fill(&mut self, shared: &Shared, desc: &TextureDesc) -> Result<(), vk::Result> {
        let Some(calls) = &shared.swapchains else {
            return Err(vk::Result::ERROR_EXTENSION_NOT_PRESENT);
        };
        // SAFETY: a live swapchain of this device.
        for image in unsafe { calls.raw.get_swapchain_images(self.raw) }? {
            let done = semaphore(shared, "euc_rhi.swapchain.done")?;
            shared.names.set(image, &desc.label);
            let sync = Arc::new(Presentable::default());
            let states = ImageStates::presentable(image, desc, Arc::clone(&sync));
            self.images.push(ChainImage {
                handle: shared
                    .resources
                    .add_image(Arc::clone(&states), desc.clone()),
                states,
                sync,
                done,
            });
        }
        Ok(())
    }

    /// Takes back the semaphores and fences whose use has ended.
    fn reclaim(&mut self, shared: &Shared, completed: u64) {
        for image in &self.images {
            image.sync.reclaim(completed, &mut self.free);
        }
        let spare = &mut self.spare;
        self.presents.retain(|&fence| {
            // SAFETY: a live fence of this device, which only this chain has.
            if unsafe { shared.raw.get_fence_status(fence) } != Ok(true) {
                return true;
            }
            // SAFETY: it is signalled, so nothing pending names it
            // (VUID-vkResetFences-pFences-01123).
            if unsafe { shared.raw.reset_fences(&[fence]) }.is_ok() {
                spare.push(fence);
                return false;
            }
            true
        });
    }

    /// Whether nothing uses it any more: no submit, no list or read that could be submitted, no
    /// acquire's signal still to come, and no present. For a retired chain, whose handles resolve no
    /// more; under the submit lock, so that no submit is halfway to using it.
    fn idle(&mut self, shared: &Shared, completed: u64) -> bool {
        self.reclaim(shared, completed);
        self.presents.is_empty()
            && self.images.iter().all(|image| {
                let round = image.sync.round();
                round.acquire.is_none()
                    && round.last_use <= completed
                    && shared.resources.image_free(image.handle)
                    && !shared
                        .readback
                        .is_pending_src(Texture::from_raw(image.handle).into())
            })
    }

    /// # Safety
    /// Nothing uses it any more ([`Self::idle`]), or the device is idle or lost.
    unsafe fn destroy(self, shared: &Shared) {
        let raw = &shared.raw;
        for image in &self.images {
            shared.resources.hide_image(image.handle);
            let mut round = image.sync.round();
            // SAFETY: the caller's contract: every submit that used the views or the semaphores has
            // completed, and so has the present that waited for `done`
            // (VUID-vkDestroySemaphore-semaphore-05149).
            unsafe {
                shared.resources.remove_image(raw, image.handle);
                raw.destroy_semaphore(image.done, None);
                for semaphore in round
                    .acquire
                    .take()
                    .into_iter()
                    .chain(round.waited.drain(..).map(|(semaphore, _)| semaphore))
                {
                    raw.destroy_semaphore(semaphore, None);
                }
            }
        }
        // SAFETY: as above, for the free semaphores, the fences
        // (VUID-vkDestroyFence-fence-01120) and the images
        // (VUID-vkDestroySwapchainKHR-swapchain-01282), which go with the swapchain.
        unsafe {
            for semaphore in self.free {
                raw.destroy_semaphore(semaphore, None);
            }
            for fence in self.presents.into_iter().chain(self.spare) {
                raw.destroy_fence(fence, None);
            }
            if let Some(calls) = &shared.swapchains {
                calls.raw.destroy_swapchain(self.raw, None);
            }
        }
        // The surface, if this was the last to hold it, after its swapchain.
        drop(self.surface);
    }
}

/// A new binary semaphore.
fn semaphore(shared: &Shared, name: &str) -> Result<vk::Semaphore, vk::Result> {
    // SAFETY: a plain create info on a live device.
    let made = unsafe {
        shared
            .raw
            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
    }?;
    shared.names.set(made, name);
    Ok(made)
}

impl Shared {
    fn retired_chains(&self) -> MutexGuard<'_, Vec<Chain>> {
        self.retired_chains
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Destroys the retired swapchains nothing uses any more. Not on a lost device, whose last batch
    /// may still use them.
    pub(crate) fn collect_chains(&self, completed: u64) {
        if self.retired_chains().is_empty() {
            return;
        }
        let idle: Vec<Chain> = {
            let _submitted = self.timeline.lock_submitted();
            // Under the lock, as a submit that loses the device holds it: that batch notes no use.
            if self.timeline.is_lost() {
                return;
            }
            self.retired_chains()
                .extract_if(.., |chain| chain.idle(self, completed))
                .collect()
        };
        // With no lock held: destroying a swapchain may message the window's thread on Windows, and the
        // last one on a surface lets go of the window, whose drop may call the device.
        for chain in idle {
            // SAFETY: it was idle, and stays so: its handles resolve no more, nothing names its images,
            // and only this has it.
            unsafe { chain.destroy(self) };
        }
    }

    /// Destroys every swapchain, at the device's teardown, once it is idle.
    pub(crate) fn destroy_chains(&self) {
        for chain in std::mem::take(&mut *self.retired_chains()) {
            self.wait_presents(&chain.presents);
            // SAFETY: the device is idle or lost, and every `Swapchain` is gone (each holds the
            // device). A present that a second did not end is still pending, and destroying its chain
            // then breaks Vulkan's rules: the last resort, as the device goes either way.
            unsafe { chain.destroy(self) };
        }
    }

    /// Blocks until the presentation engine is done with the presents `fences` are of, for at most
    /// [`ACQUIRE_TIMEOUT`].
    fn wait_presents(&self, fences: &[vk::Fence]) {
        if !fences.is_empty() {
            // SAFETY: live fences of this device, each with a present pending or signalled. Whether
            // the wait ends by them or by the time, the caller looks again.
            let _ = unsafe { self.raw.wait_for_fences(fences, true, ns(ACQUIRE_TIMEOUT)) };
        }
    }
}

// ---------- What a swapchain is made with ----------

/// What the caller asks of a swapchain.
#[derive(Clone, Debug)]
struct Wanted {
    extent: [u32; 2],
    format: Option<Format>,
    plain: bool,
    readable: bool,
    mode: PresentMode,
    latency: u8,
}

/// What a surface gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Plan {
    /// What its images are drawn to as.
    format: Format,
    /// What they are, and the surface shows: `format`, or its linear form.
    image: Format,
    color_space: vk::ColorSpaceKHR,
    extent: [u32; 2],
    images: u32,
    mode: BackendPresentMode,
    readable: bool,
    alpha: vk::CompositeAlphaFlagsKHR,
    transform: vk::SurfaceTransformFlagsKHR,
}

/// The formats a swapchain may have, and the colour space each is shown in. Sixteen-bit floats are
/// scRGB where the surface takes them (linear, with light past white), as on `wgpu`; the rest are sRGB.
/// A format only offered in another space is left out, since the caller would have to encode for it.
fn offered_formats(offers: &Offers) -> Vec<(Format, vk::ColorSpaceKHR)> {
    const NAMED: [Format; 6] = [
        Format::Bgra8Unorm,
        Format::Bgra8UnormSrgb,
        Format::Rgba8Unorm,
        Format::Rgba8UnormSrgb,
        Format::Rgb10a2Unorm,
        Format::Rgba16Float,
    ];
    let mut out: Vec<(Format, vk::ColorSpaceKHR)> = Vec::new();
    for offer in &offers.formats {
        let named = NAMED
            .into_iter()
            .find(|f| vk_format(*f, vk::Format::UNDEFINED) == offer.format);
        let Some(format) = named else { continue };
        let linear = offer.color_space == vk::ColorSpaceKHR::EXTENDED_SRGB_LINEAR_EXT
            && format == Format::Rgba16Float;
        if !linear && offer.color_space != vk::ColorSpaceKHR::SRGB_NONLINEAR {
            continue;
        }
        match out.iter_mut().find(|(known, _)| *known == format) {
            Some((_, space)) if linear => *space = offer.color_space,
            Some(_) => {}
            None => out.push((format, offer.color_space)),
        }
    }
    out
}

fn vk_mode(mode: BackendPresentMode) -> vk::PresentModeKHR {
    match mode {
        BackendPresentMode::Fifo => vk::PresentModeKHR::FIFO,
        BackendPresentMode::Mailbox => vk::PresentModeKHR::MAILBOX,
        BackendPresentMode::Immediate => vk::PresentModeKHR::IMMEDIATE,
    }
}

impl Plan {
    /// The swapchain `wanted` gets from a surface that makes `offers`, on a device whose textures are at
    /// most `max_side` a side, and which has sRGB `views` of linear images or not. An extent of 0 when
    /// the window shows nothing (it is minimised).
    fn new(offers: &Offers, wanted: &Wanted, max_side: u32, views: bool) -> Result<Self, RhiError> {
        let formats = offered_formats(offers);
        let names: Vec<Format> = formats.iter().map(|(format, _)| *format).collect();
        let chosen = pick_format(wanted.format, wanted.plain, &names)
            .and_then(|picked| formats.iter().find(|(format, _)| *format == picked));
        let Some(&(image, color_space)) = chosen else {
            return Err(RhiError::Surface(format!(
                "the surface offers no format the RHI can draw to ({:?})",
                offers.formats
            )));
        };
        // A surface with no sRGB format is drawn to through an sRGB view of its linear one when no
        // format was asked for, so it shows what an sRGB surface shows, as on `wgpu`.
        let unasked = wanted.format.is_none() && !wanted.plain;
        let format = match image {
            Format::Bgra8Unorm if unasked && views => Format::Bgra8UnormSrgb,
            Format::Rgba8Unorm if unasked && views => Format::Rgba8UnormSrgb,
            image => image,
        };
        let caps = &offers.caps;
        // `u32::MAX` says that the swapchain decides the window's size (Wayland).
        let extent = if caps.current_extent.width == u32::MAX {
            let (width, height) =
                clamp_surface_extent((wanted.extent[0], wanted.extent[1]), max_side);
            [
                width.clamp(
                    caps.min_image_extent.width,
                    caps.max_image_extent.width.max(caps.min_image_extent.width),
                ),
                height.clamp(
                    caps.min_image_extent.height,
                    caps.max_image_extent
                        .height
                        .max(caps.min_image_extent.height),
                ),
            ]
        } else {
            [caps.current_extent.width, caps.current_extent.height]
        };
        // Vulkan has every surface take FIFO.
        let mode = wanted
            .mode
            .candidates()
            .iter()
            .copied()
            .find(|mode| offers.modes.contains(&vk_mode(*mode)))
            .unwrap_or(BackendPresentMode::Fifo);
        // One is shown while the others queue. Mailbox needs a third to draw into while one waits for
        // the display and one is on it.
        let queued = frame_latency(wanted.mode, wanted.latency) + 1;
        let images = match mode {
            BackendPresentMode::Mailbox => queued.max(3),
            _ => queued,
        };
        let most = match caps.max_image_count {
            0 => u32::MAX,
            most => most,
        };
        let alpha = [
            vk::CompositeAlphaFlagsKHR::OPAQUE,
            vk::CompositeAlphaFlagsKHR::INHERIT,
            vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
        ]
        .into_iter()
        .find(|mode| caps.supported_composite_alpha.contains(*mode))
        .unwrap_or(vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED);
        let upright = vk::SurfaceTransformFlagsKHR::IDENTITY;
        Ok(Self {
            format,
            image,
            color_space,
            extent,
            images: images.max(caps.min_image_count).min(most),
            mode,
            readable: wanted.readable
                && caps
                    .supported_usage_flags
                    .contains(vk::ImageUsageFlags::TRANSFER_SRC),
            alpha,
            transform: if caps.supported_transforms.contains(upright) {
                upright
            } else {
                caps.current_transform
            },
        })
    }

    /// The window shows something.
    fn visible(&self) -> bool {
        self.extent[0] > 0 && self.extent[1] > 0
    }

    /// Its images as textures.
    fn texture(&self) -> TextureDesc {
        let usage = if self.readable {
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC
        } else {
            TextureUsage::COLOR_TARGET
        };
        TextureDesc::d2(
            "swapchain",
            self.extent[0],
            self.extent[1],
            self.format,
            usage,
        )
    }
}

// ---------- The swapchain ----------

/// An acquired swapchain image. Render into [`SwapchainImage::texture`], then present it. One dropped
/// without that costs the swapchain a rebuild.
pub struct SwapchainImage {
    texture: Texture,
    /// Shared with the swapchain that gave it, which knows by this that it is still to come.
    token: Arc<()>,
}

impl SwapchainImage {
    pub fn texture(&self) -> Texture {
        self.texture
    }
}

/// A frame given to the presentation engine: the submit that ended it, and its present id.
#[derive(Clone, Copy, Debug)]
struct Queued {
    serial: u64,
    id: u64,
}

/// Results the driver here does not give, for the tests: each is taken once.
#[cfg(test)]
#[derive(Default)]
struct Forced {
    /// Instead of asking for an image.
    acquire: Option<vk::Result>,
    /// In place of what presenting said.
    present: Option<Result<bool, vk::Result>>,
    /// The surface's extent, until it is taken away.
    extent: Option<[u32; 2]>,
}

/// Images a window shows, acquired and presented in turn.
///
/// On Windows, making a swapchain, acquiring and presenting may send the window a message and wait for
/// its thread. Use it from that thread, or while that thread keeps handling messages and does not wait
/// for the device.
pub struct Swapchain {
    device: Device,
    surface: Arc<SurfaceShared>,
    wanted: Wanted,
    offers: Offers,
    plan: Plan,
    /// None before the window first shows something, and after a surface or a rebuild failed.
    chain: Option<Chain>,
    /// The image acquired and not presented yet: its index and its token.
    out: Option<(usize, Arc<()>)>,
    /// The chain no longer fits the surface or what is wanted: the next acquire makes another.
    stale: bool,
    /// The surface is lost: the next acquire makes another for the same window.
    lost: bool,
    /// The chain was made because the one before it was suboptimal, so the word is not taken again
    /// until a whole frame went by without it.
    tolerate: bool,
    /// This frame's acquire did not say suboptimal.
    clean: bool,
    /// Frames presented on this chain and not known to have finished, oldest first.
    queued: VecDeque<Queued>,
    /// The next present's id.
    next_id: u64,
    #[cfg(test)]
    forced: Forced,
}

impl Swapchain {
    fn new(device: &Device, surface: Surface, desc: &SwapchainDesc) -> Result<Self, RhiError> {
        device.alive()?;
        if !surface.suits_device(&device.shared) {
            return Err(RhiError::Surface(
                "the adapter cannot present to this surface".into(),
            ));
        }
        let wanted = Wanted {
            extent: desc.extent,
            format: desc.format,
            plain: desc.plain,
            readable: desc.readable,
            mode: desc.present_mode,
            latency: desc.max_frame_latency.clamp(1, 3),
        };
        let surface = surface.shared;
        let offers = surface
            .offers(device.shared.physical)
            .map_err(|err| RhiError::Surface(format!("the surface says nothing: {err}")))?;
        let plan = Plan::new(
            &offers,
            &wanted,
            device.caps().max_texture_dimension_2d,
            device.shared.supported.swapchain_views,
        )?;
        let mut swapchain = Self {
            device: device.clone(),
            surface,
            wanted,
            offers,
            plan,
            chain: None,
            out: None,
            stale: true,
            lost: false,
            tolerate: false,
            clean: true,
            queued: VecDeque::new(),
            next_id: 1,
            #[cfg(test)]
            forced: Forced::default(),
        };
        swapchain.rebuild()?;
        Ok(swapchain)
    }

    pub fn format(&self) -> Format {
        self.plan.format
    }

    /// The size of its images: the window's, where the window system decides it.
    pub fn extent(&self) -> [u32; 2] {
        self.plan.extent
    }

    /// Whether its images can be copied from (asked for with [`SwapchainDesc::readable`] and
    /// allowed by the surface).
    pub fn readable(&self) -> bool {
        self.plan.readable
    }

    pub fn present_mode(&self) -> PresentMode {
        self.wanted.mode
    }

    /// The Vulkan mode in use after fallbacks, for reports.
    pub fn backend_present_mode(&self) -> String {
        format!("{:?}", self.plan.mode)
    }

    /// The colour space its images are shown in, for reports: `SRGB_NONLINEAR`, or
    /// `EXTENDED_SRGB_LINEAR_EXT` for an HDR window.
    pub fn backend_color_space(&self) -> String {
        format!("{:?}", self.plan.color_space)
    }

    pub fn max_frame_latency(&self) -> u8 {
        frame_latency(self.wanted.mode, self.wanted.latency) as u8
    }

    /// The next image, or `None` when this frame should be skipped (minimised, hidden, timed out, or
    /// mid-resize). Waits while more than [`Swapchain::max_frame_latency`] frames would queue. One image
    /// at a time: the last must be presented first. A lost surface is made again for the same window.
    pub fn acquire(&mut self) -> Result<Option<SwapchainImage>, RhiError> {
        self.device.alive()?;
        if let Some((_, token)) = &self.out {
            if Arc::strong_count(token) > 1 {
                return Err(RhiError::Validation(RhiValidationError::new(
                    ValidationKind::EncoderState,
                    "acquire before the last image was presented",
                )));
            }
            // Dropped, so it never will be.
            self.stale = true;
        }
        if self.stale || self.lost {
            self.rebuild()?;
        }
        if self.stale || !self.pace()? || self.stale || self.lost {
            return Ok(None);
        }
        let shared = Arc::clone(&self.device.shared);
        let (Some(calls), Some(chain)) = (&shared.swapchains, &mut self.chain) else {
            return Ok(None);
        };
        chain.reclaim(&shared, shared.completed());
        let signal = match chain.free.pop() {
            Some(semaphore) => semaphore,
            None => semaphore(&shared, "euc_rhi.swapchain.acquire")
                .map_err(|err| RhiError::Device(format!("vkCreateSemaphore: {err}")))?,
        };
        // SAFETY: the chain is live and not retired, and only `self` uses it; the semaphore is
        // unsignalled with nothing pending (VUID-vkAcquireNextImageKHR-semaphore-01286, -01779):
        // it is new, or the submit that waited for it has completed, or an acquire failed with it,
        // which leaves it as it was. No image is acquired now, so the wait can end, and it has a
        // time limit (VUID-vkAcquireNextImageKHR-surface-07783).
        let acquired = || unsafe {
            calls
                .raw
                .acquire_next_image(chain.raw, ns(ACQUIRE_TIMEOUT), signal, vk::Fence::null())
        };
        #[cfg(not(test))]
        let acquired = acquired();
        #[cfg(test)]
        let acquired = self.forced.acquire.take().map_or_else(acquired, Err);
        let (index, suboptimal) = match acquired {
            Ok(acquired) => acquired,
            Err(err) => {
                chain.free.push(signal);
                return match err {
                    vk::Result::TIMEOUT | vk::Result::NOT_READY => Ok(None),
                    err if self.outdated(err) => Ok(None),
                    err => Err(self.failed("vkAcquireNextImageKHR", err)),
                };
            }
        };
        let index = index as usize;
        let image = &mut chain.images[index];
        {
            // One step for every submit.
            let _submitted = shared.timeline.lock_submitted();
            image.states.forget_contents();
            image.sync.acquired(signal);
            if let Some(handle) = shared.resources.show_image(image.handle) {
                image.handle = handle;
            }
        }
        let token = Arc::new(());
        let texture = Texture::from_raw(image.handle);
        self.out = Some((index, Arc::clone(&token)));
        self.clean = !suboptimal;
        if suboptimal {
            self.suboptimal();
        }
        Ok(Some(SwapchainImage { texture, token }))
    }

    /// Shows an acquired image. Submit the work that draws it first. Nothing is shown when the surface
    /// changed meanwhile; the next acquire sees to it.
    pub fn present(&mut self, image: SwapchainImage) {
        let shared = Arc::clone(&self.device.shared);
        let index = match &self.out {
            Some((index, token)) if Arc::ptr_eq(token, &image.token) => *index,
            _ => {
                shared.errors.report(
                    ValidationKind::InvalidHandle,
                    format!("present of {:?}, not this swapchain's image", image.texture),
                );
                return;
            }
        };
        self.out = None;
        let (Some(calls), Some(chain)) = (&shared.swapchains, &mut self.chain) else {
            return;
        };
        let (raw, acquired) = (chain.raw, &chain.images[index]);
        let (handle, done) = (acquired.handle, acquired.done);
        let mut encoder = self
            .device
            .encoder_labeled(QueueKind::Graphics, "euc_rhi.present");
        encoder.note_image(&acquired.states, Some(TextureState::Present));
        let submitted = self.device.queue(QueueKind::Graphics).submit_for(
            vec![encoder.finish()],
            &[],
            &[],
            Some(PresentSubmit {
                image: handle,
                done,
            }),
        );
        let Ok(serial) = submitted else {
            // The log says why. The image stays acquired, so its chain is done for.
            shared.resources.hide_image(handle);
            self.stale = true;
            return;
        };
        let fence = calls.fences.then(|| chain.fence(&shared)).flatten();
        if calls.fences && fence.is_none() {
            // Out of memory: with no fence to say when its semaphore is free, it is not presented.
            self.stale = true;
            return;
        }
        let id = self.next_id;
        let (waits, chains, indices) = ([done], [raw], [index as u32]);
        let (ids, fences) = ([id], [fence.unwrap_or_default()]);
        let mut present_id = vk::PresentIdKHR::default().present_ids(&ids);
        let mut present_fence = vk::SwapchainPresentFenceInfoEXT::default().fences(&fences);
        let mut info = vk::PresentInfoKHR::default()
            .wait_semaphores(&waits)
            .swapchains(&chains)
            .image_indices(&indices);
        if calls.wait.is_some() {
            info = info.push_next(&mut present_id);
        }
        if calls.fences {
            info = info.push_next(&mut present_fence);
        }
        let queue = &shared.timeline.queues[shared.plan.graphics];
        // SAFETY: the queue is held, and its family presents to the surface
        // (VUID-vkQueuePresentKHR-pSwapchains-01292, checked as the swapchain was made). The image is
        // acquired from this live chain and will be in `PRESENT_SRC_KHR` when `done` is signalled
        // (VUID-VkPresentInfoKHR-pImageIndices-01430): the submit just made moves it there, signals
        // `done`, and ended its handle, so no later submit moves it. `done` is binary
        // (VUID-vkQueuePresentKHR-pWaitSemaphores-03267), its signal was just submitted (-03268) and
        // nothing else waits for it (-01294). An
        // id is above every one before it (VUID-VkPresentIdKHR-presentIds-04999) and is chained only
        // with its feature on, as is the fence, which is unsignalled and unused
        // (VUID-VkSwapchainPresentFenceInfoEXT-pFences-07758, -07759).
        let presented = queue.with_raw(|queue| unsafe { calls.raw.queue_present(queue, &info) });
        #[cfg(test)]
        let presented = self.forced.present.take().unwrap_or(presented);
        // With these the present is queued all the same: it waits for `done` and signals the fence.
        let queued = matches!(
            presented,
            Ok(_)
                | Err(vk::Result::ERROR_OUT_OF_DATE_KHR
                    | vk::Result::ERROR_SURFACE_LOST_KHR
                    | vk::Result::ERROR_FULL_SCREEN_EXCLUSIVE_MODE_LOST_EXT
                    | vk::Result::ERROR_DEVICE_LOST)
        );
        match fence {
            Some(fence) if queued => chain.presents.push(fence),
            Some(fence) => chain.spare.push(fence),
            None => {}
        }
        match presented {
            Ok(suboptimal) => {
                self.next_id += 1;
                self.queued.push_back(Queued { serial, id });
                if suboptimal {
                    self.suboptimal();
                } else if self.clean {
                    self.tolerate = false;
                }
            }
            Err(err) if self.outdated(err) => {}
            Err(err) => {
                // The image stays acquired and `done` signalled, so the chain is done for.
                self.stale = true;
                let failed = self.failed("vkQueuePresentKHR", err);
                if !self.device.is_lost() {
                    shared
                        .errors
                        .report(ValidationKind::Backend, failed.to_string());
                }
            }
        }
    }

    pub fn resize(&mut self, extent: [u32; 2]) -> Result<(), RhiError> {
        if extent == self.wanted.extent {
            return Ok(());
        }
        self.wanted.extent = extent;
        // The offers know the window's size as it was.
        self.stale = true;
        self.refit()
    }

    /// Switches mode, falling back to what the surface supports; never fails for a mode the
    /// surface lacks. Low latency also queues one frame, and leaving it restores the latency
    /// asked for.
    pub fn set_present_mode(&mut self, mode: PresentMode) -> Result<(), RhiError> {
        self.wanted.mode = mode;
        self.refit()
    }

    pub fn set_max_frame_latency(&mut self, frames: u8) -> Result<(), RhiError> {
        if !(1..=3).contains(&frames) {
            return Err(RhiError::Validation(RhiValidationError::new(
                ValidationKind::Unsupported,
                format!("frame latency {frames}; allowed 1 to 3"),
            )));
        }
        self.wanted.latency = frames;
        self.refit()
    }

    /// Makes a new chain if what is wanted needs one: now, or at the next acquire while an image is out.
    fn refit(&mut self) -> Result<(), RhiError> {
        if !self.stale && self.make_plan(&self.offers)? != self.plan {
            self.stale = true;
        }
        if self.stale && self.out.is_none() {
            self.rebuild()?;
        }
        Ok(())
    }

    /// What is wanted from `offers`, in the format the swapchain has, which pipelines were made for:
    /// it stays, whatever the surface prefers now.
    fn make_plan(&self, offers: &Offers) -> Result<Plan, RhiError> {
        let plan = |wanted| {
            Plan::new(
                offers,
                wanted,
                self.device.caps().max_texture_dimension_2d,
                self.device.shared.supported.swapchain_views,
            )
        };
        let mut made = plan(&self.wanted)?;
        let format = self.plan.format;
        if made.format != format {
            made = plan(&Wanted {
                format: Some(format),
                ..self.wanted.clone()
            })?;
        }
        if made.format != format {
            return Err(RhiError::Surface(format!(
                "the surface no longer offers {format:?}"
            )));
        }
        Ok(made)
    }

    /// The surface took no image or gave none because it changed: whether `err` says so, noted for the
    /// next acquire.
    fn outdated(&mut self, err: vk::Result) -> bool {
        match err {
            vk::Result::ERROR_OUT_OF_DATE_KHR
            | vk::Result::ERROR_FULL_SCREEN_EXCLUSIVE_MODE_LOST_EXT => self.stale = true,
            vk::Result::ERROR_SURFACE_LOST_KHR => self.lost = true,
            _ => return false,
        }
        true
    }

    /// The driver can still present, but the chain no longer fits. It is replaced once; if the new one
    /// is no better at the same size, it stays.
    fn suboptimal(&mut self) {
        let resized = || {
            let offers = self.surface.offers(self.device.shared.physical);
            offers.is_ok_and(|offers| {
                let now = offers.caps.current_extent;
                now.width != u32::MAX && [now.width, now.height] != self.plan.extent
            })
        };
        if !self.tolerate || resized() {
            self.tolerate = true;
            self.stale = true;
        }
    }

    /// What a call's failure is to the caller, a lost device noted.
    fn failed(&self, call: &str, err: vk::Result) -> RhiError {
        match err {
            vk::Result::ERROR_DEVICE_LOST => self.device.shared.lose(call),
            err => RhiError::Surface(format!("{call}: {err}")),
        }
    }

    /// Waits until few enough frames are ahead of the next one; false when the GPU took too long. Shown
    /// frames are counted where the driver says when one is, so at most the latency are queued with the
    /// next; else drawn ones, where the next may be recorded while the GPU draws that many, and the
    /// number of images bounds the rest.
    fn pace(&mut self) -> Result<bool, RhiError> {
        let shared = Arc::clone(&self.device.shared);
        let latency = usize::from(self.max_frame_latency());
        let wait = shared.swapchains.as_ref().and_then(|c| c.wait.as_ref());
        let ahead = latency - usize::from(wait.is_some());
        while self.queued.len() > ahead {
            let Some(&frame) = self.queued.front() else {
                break;
            };
            if let (Some(wait), Some(chain)) = (wait, &self.chain) {
                // SAFETY: the chain is live and not retired (VUID-vkWaitForPresentKHR-swapchain-04997),
                // only `self` uses it, and the feature is on (-presentWait-06234). The id was given to
                // a present on this chain (`queued` is emptied with it), and the wait has a time limit.
                let shown =
                    unsafe { wait.wait_for_present(chain.raw, frame.id, ns(SHOWN_TIMEOUT)) };
                match shown {
                    Ok(()) | Err(vk::Result::SUBOPTIMAL_KHR | vk::Result::TIMEOUT) => {}
                    Err(err) if self.outdated(err) => return Ok(true),
                    Err(err) => return Err(self.failed("vkWaitForPresentKHR", err)),
                }
            }
            match shared.wait_serial(frame.serial, Some(ACQUIRE_TIMEOUT)) {
                Ok(()) => self.queued.pop_front(),
                Err(RhiError::Timeout) => return Ok(false),
                Err(err) => return Err(err),
            };
        }
        Ok(true)
    }

    /// Makes a chain that fits the surface and what is wanted, in place of the one there is. `stale`
    /// stays while the window shows nothing, which has none, and after a failure.
    fn rebuild(&mut self) -> Result<(), RhiError> {
        self.device.alive()?;
        self.stale = true;
        if self.lost {
            self.replace_surface()?;
        }
        let shared = Arc::clone(&self.device.shared);
        let Some(calls) = &shared.swapchains else {
            return Ok(());
        };
        let offers = match self.surface.offers(shared.physical) {
            Ok(offers) => offers,
            Err(err) => {
                self.outdated(err);
                return Err(self.failed("the surface's capabilities", err));
            }
        };
        #[cfg(test)]
        let offers = match self.forced.extent {
            Some([width, height]) => Offers {
                caps: vk::SurfaceCapabilitiesKHR {
                    current_extent: vk::Extent2D { width, height },
                    ..offers.caps
                },
                ..offers
            },
            None => offers,
        };
        let plan = self.make_plan(&offers)?;
        self.offers = offers;
        if !plan.visible() {
            // The chain there is stays Vulkan's current one for the window, to be the next one's old.
            return Ok(());
        }
        let desc = plan.texture();
        let mut usage = vk::ImageUsageFlags::COLOR_ATTACHMENT;
        if plan.readable {
            usage |= vk::ImageUsageFlags::TRANSFER_SRC;
        }
        let old = self.chain.as_ref().map(|chain| chain.raw);
        let image_format = vk_format(plan.image, shared.depth24_stencil8);
        let formats = [
            image_format,
            vk_format(plan.format, shared.depth24_stencil8),
        ];
        let mut views = vk::ImageFormatListCreateInfo::default().view_formats(&formats);
        let mut info = vk::SwapchainCreateInfoKHR::default()
            .surface(self.surface.raw)
            .min_image_count(plan.images)
            .image_format(image_format)
            .image_color_space(plan.color_space)
            .image_extent(vk::Extent2D {
                width: plan.extent[0],
                height: plan.extent[1],
            })
            .image_array_layers(1)
            .image_usage(usage)
            .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
            .pre_transform(plan.transform)
            .composite_alpha(plan.alpha)
            .present_mode(vk_mode(plan.mode))
            // What another window hides may be left undrawn, unless it is read back.
            .clipped(!plan.readable)
            .old_swapchain(old.unwrap_or_default());
        if plan.image != plan.format {
            info = info
                .flags(vk::SwapchainCreateFlagsKHR::MUTABLE_FORMAT)
                .push_next(&mut views);
        }
        // SAFETY: the adapter presents to the surface from the graphics queue
        // (VUID-VkSwapchainCreateInfoKHR-surface-01270), and every field is one the surface offered just
        // now (`Plan::new`; -presentMode-02839, -presentMode-01281, -minImageCount-01272,
        // -imageFormat-01273, -pNext-07781, -preTransform-01279, -compositeAlpha-01280,
        // -presentMode-01427, and -imageExtent-01689: it is not 0). A window that changes in between
        // has the driver refuse it, or answer out of date later. Views in another
        // format are asked for only with that extension on, and list the image's own
        // (-flags-03168, -pNext-04099). The old chain is
        // this surface's and not retired (-oldSwapchain-01933): one is retired only here, below, or
        // with its surface. Only `self` uses the surface and the chain.
        let made = unsafe { calls.raw.create_swapchain(&info, None) };
        // Vulkan retired it whether or not there is a new one.
        self.out = None;
        self.queued.clear();
        if let Some(chain) = self.chain.take() {
            self.retire(chain);
        }
        let made = match made {
            Ok(raw) => raw,
            Err(err) => {
                self.outdated(err);
                return Err(self.failed("vkCreateSwapchainKHR", err));
            }
        };
        let chain = Chain::new(&shared, made, &self.surface, &desc)
            .map_err(|err| self.failed("the swapchain's images", err))?;
        self.chain = Some(chain);
        self.plan = plan;
        self.stale = false;
        Ok(())
    }

    /// Puts a chain that is not used any more with the retired ones, to be destroyed once nothing is
    /// left of it.
    fn retire(&self, chain: Chain) {
        let shared = &self.device.shared;
        {
            // No submit that starts after this uses an image of it.
            let _submitted = shared.timeline.lock_submitted();
            for image in &chain.images {
                shared.resources.hide_image(image.handle);
            }
        }
        for image in &chain.images {
            if image.sync.acquire().is_some() && !self.device.is_lost() {
                // Acquired and never drawn to: its semaphore cannot go while a signal may be to come,
                // so a submit waits for it.
                let mut encoder = self
                    .device
                    .encoder_labeled(QueueKind::Graphics, "euc_rhi.present");
                encoder.note_image(&image.states, None);
                let _ =
                    self.device
                        .queue(QueueKind::Graphics)
                        .submit(vec![encoder.finish()], &[], &[]);
            }
        }
        if shared.swapchains.as_ref().is_some_and(|c| !c.fences) && !self.device.is_lost() {
            // No fence says when its presents are done with their semaphores. Waiting for the queue
            // they were made on is what there is, as every driver without the extension is used.
            let queue = &shared.timeline.queues[shared.plan.graphics];
            // SAFETY: the queue is held.
            let _ = queue.with_raw(|queue| unsafe { shared.raw.queue_wait_idle(queue) });
        }
        shared.retired_chains().push(chain);
        if !self.device.is_lost() {
            shared.collect_chains(shared.completed());
        }
    }

    /// Retires the chain there is, and waits until it and every older one of the surface are gone; false
    /// when one is not: an unsubmitted list names its images, or its frames or presents take too long.
    fn clear_surface(&mut self) -> bool {
        self.out = None;
        self.queued.clear();
        if let Some(chain) = self.chain.take() {
            self.retire(chain);
        }
        let shared = &self.device.shared;
        if self.device.is_lost() {
            return false;
        }
        // Taken out of the list meanwhile, so nobody else destroys what is waited for here.
        let chains: Vec<Chain> = shared
            .retired_chains()
            .extract_if(.., |chain| Arc::ptr_eq(&chain.surface, &self.surface))
            .collect();
        let images = chains.iter().flat_map(|chain| &chain.images);
        let last_use = images.map(|image| image.sync.round().last_use).max();
        let _ = shared.wait_serial(last_use.unwrap_or(0), Some(ACQUIRE_TIMEOUT));
        for chain in &chains {
            shared.wait_presents(&chain.presents);
        }
        shared.retired_chains().extend(chains);
        if !self.device.is_lost() {
            shared.collect_chains(shared.completed());
        }
        // Only chains hold the surface besides this. One that is not in the list is being destroyed by
        // another thread.
        let ours = |chain: &Chain| Arc::ptr_eq(&chain.surface, &self.surface);
        let pause = Duration::from_millis(1);
        for _ in 0..ACQUIRE_TIMEOUT.as_millis() {
            if Arc::strong_count(&self.surface) == 1 {
                return true;
            }
            if shared.retired_chains().iter().any(ours) {
                return false;
            }
            std::thread::sleep(pause);
        }
        false
    }

    /// Makes a new surface for the window in place of a lost one, which no chain may outlive.
    fn replace_surface(&mut self) -> Result<(), RhiError> {
        if !self.clear_surface() {
            return Err(RhiError::Surface(
                "the surface is lost, and something still uses an image of it: a command list not \
                 submitted, or frames that take too long"
                    .into(),
            ));
        }
        let surface = Surface {
            shared: self.surface.again()?,
        };
        if !surface.suits_device(&self.device.shared) {
            return Err(RhiError::Surface(
                "the adapter cannot present to the window's new surface".into(),
            ));
        }
        self.surface = surface.shared;
        self.lost = false;
        Ok(())
    }
}

impl Chain {
    /// An unsignalled fence nothing uses; `None` when the driver is out of memory.
    fn fence(&mut self, shared: &Shared) -> Option<vk::Fence> {
        self.spare.pop().or_else(|| {
            // SAFETY: a plain create info on a live device.
            unsafe {
                shared
                    .raw
                    .create_fence(&vk::FenceCreateInfo::default(), None)
            }
            .ok()
        })
    }
}

impl Drop for Swapchain {
    /// Waits for its frames in flight, so that the window can go, or have another swapchain.
    fn drop(&mut self) {
        self.clear_surface();
    }
}

impl Device {
    /// A swapchain on `surface`, which it takes over.
    pub fn create_swapchain(
        &self,
        surface: Surface,
        desc: &SwapchainDesc,
    ) -> Result<Swapchain, RhiError> {
        Swapchain::new(self, surface, desc)
    }
}

#[cfg(test)]
mod tests;
