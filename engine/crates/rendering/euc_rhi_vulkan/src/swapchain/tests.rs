//! Swapchains on surfaces with no window (`VK_EXT_headless_surface`), which never change by themselves:
//! [`Forced`] gives what a real window would say. Each test returns early without an adapter unless
//! `EUC_REQUIRE_GPU=1`, and every one ends with the layer's log empty.

use euc_rhi::{
    Barrier, ColorAttachment, FallbackLatency, InstanceDesc, LatencyProvider, RenderPassDesc,
    SplitPhase, SubresourceRange, SystemClock,
};
use vk::{ColorSpaceKHR as Space, Handle, PresentModeKHR as Mode};

use super::*;
use crate::command::CommandList;
use crate::Instance;

// ---------- The plan ----------

fn offers(modes: &[Mode]) -> Offers {
    let format = |format, color_space| vk::SurfaceFormatKHR {
        format,
        color_space,
    };
    Offers {
        caps: vk::SurfaceCapabilitiesKHR {
            min_image_count: 2,
            max_image_count: 8,
            current_extent: vk::Extent2D {
                width: 640,
                height: 480,
            },
            min_image_extent: vk::Extent2D {
                width: 1,
                height: 1,
            },
            max_image_extent: vk::Extent2D {
                width: 4096,
                height: 4096,
            },
            supported_transforms: vk::SurfaceTransformFlagsKHR::IDENTITY,
            current_transform: vk::SurfaceTransformFlagsKHR::IDENTITY,
            supported_composite_alpha: vk::CompositeAlphaFlagsKHR::OPAQUE,
            supported_usage_flags: vk::ImageUsageFlags::COLOR_ATTACHMENT,
            ..Default::default()
        },
        formats: vec![
            format(vk::Format::B8G8R8A8_UNORM, Space::SRGB_NONLINEAR),
            format(vk::Format::R5G6B5_UNORM_PACK16, Space::SRGB_NONLINEAR),
            format(vk::Format::B8G8R8A8_SRGB, Space::SRGB_NONLINEAR),
            format(vk::Format::R16G16B16A16_SFLOAT, Space::SRGB_NONLINEAR),
            format(
                vk::Format::R16G16B16A16_SFLOAT,
                Space::EXTENDED_SRGB_LINEAR_EXT,
            ),
            format(
                vk::Format::A2B10G10R10_UNORM_PACK32,
                Space::HDR10_ST2084_EXT,
            ),
        ],
        modes: modes.to_vec(),
    }
}

fn wanted(mode: PresentMode) -> Wanted {
    Wanted {
        extent: [800, 600],
        format: None,
        plain: false,
        readable: true,
        mode,
        latency: 2,
    }
}

fn plan(offers: &Offers, wanted: &Wanted) -> Plan {
    Plan::new(offers, wanted, 2048, true).unwrap()
}

#[test]
fn a_plan_takes_the_formats_a_surface_shows_as_written() {
    let fifo = offers(&[Mode::FIFO]);
    let plain = plan(
        &fifo,
        &Wanted {
            plain: true,
            ..wanted(PresentMode::Fifo)
        },
    );
    let asked = |format| {
        plan(
            &fifo,
            &Wanted {
                format: Some(format),
                ..wanted(PresentMode::Fifo)
            },
        )
    };
    let usual = plan(&fifo, &wanted(PresentMode::Fifo));
    assert_eq!(usual.format, Format::Bgra8UnormSrgb);
    assert_eq!(usual.color_space, Space::SRGB_NONLINEAR);
    assert_eq!(plain.format, Format::Bgra8Unorm);
    assert_eq!(usual.image, usual.format);
    // With no sRGB format to have, a view of a linear one, where the device has those.
    let mut linear = fifo.clone();
    linear.formats.truncate(1);
    let viewed = |wanted: &Wanted, views| {
        let plan = Plan::new(&linear, wanted, 2048, views).unwrap();
        (plan.image, plan.format)
    };
    let unasked = wanted(PresentMode::Fifo);
    let (plainly, srgb) = (Format::Bgra8Unorm, Format::Bgra8UnormSrgb);
    assert_eq!(viewed(&unasked, true), (plainly, srgb));
    assert_eq!(viewed(&unasked, false), (plainly, plainly));
    let as_written = Wanted {
        plain: true,
        ..unasked
    };
    assert_eq!(viewed(&as_written, true), (plainly, plainly));
    // HDR: linear light, with no encoding for the caller to do.
    let hdr = asked(Format::Rgba16Float);
    assert_eq!(hdr.format, Format::Rgba16Float);
    assert_eq!(hdr.color_space, Space::EXTENDED_SRGB_LINEAR_EXT);
    // Ten bits only as HDR10 would show wrong.
    assert_eq!(asked(Format::Rgb10a2Unorm).format, Format::Bgra8UnormSrgb);
    // Nothing nameable is refused.
    let mut none = fifo.clone();
    none.formats = vec![fifo.formats[1]];
    let refused = Plan::new(&none, &wanted(PresentMode::Fifo), 2048, true);
    assert!(matches!(refused, Err(RhiError::Surface(_))), "{refused:?}");
}

#[test]
fn a_plan_falls_back_to_the_modes_there_are() {
    let only = |mode| plan(&offers(&[Mode::FIFO]), &wanted(mode)).mode;
    let every = |mode| {
        let all = [Mode::FIFO, Mode::MAILBOX, Mode::IMMEDIATE];
        plan(&offers(&all), &wanted(mode)).mode
    };
    use BackendPresentMode as B;
    for (mode, best) in [
        (PresentMode::Fifo, B::Fifo),
        (PresentMode::Mailbox, B::Mailbox),
        (PresentMode::Vrr, B::Mailbox),
        (PresentMode::LowLatency, B::Mailbox),
        (PresentMode::Immediate, B::Immediate),
    ] {
        assert_eq!((only(mode), every(mode)), (B::Fifo, best), "{mode:?}");
    }
}

#[test]
fn a_plan_has_an_image_for_each_queued_frame_and_the_one_shown() {
    let count = |mode, latency, least, most| {
        let mut offers = offers(&[Mode::FIFO, Mode::MAILBOX]);
        offers.caps.min_image_count = least;
        offers.caps.max_image_count = most;
        plan(
            &offers,
            &Wanted {
                latency,
                ..wanted(mode)
            },
        )
        .images
    };
    assert_eq!(count(PresentMode::Fifo, 1, 1, 0), 2);
    assert_eq!(count(PresentMode::Fifo, 3, 1, 0), 4);
    // Mailbox with two would wait like FIFO.
    assert_eq!(count(PresentMode::LowLatency, 3, 1, 0), 3);
    // Within what the surface allows; 0 is no limit.
    assert_eq!(count(PresentMode::Fifo, 1, 5, 8), 5);
    assert_eq!(count(PresentMode::Fifo, 3, 1, 2), 2);
}

#[test]
fn a_plan_has_the_windows_size() {
    let mut from = offers(&[Mode::FIFO]);
    let fifo = wanted(PresentMode::Fifo);
    // The window system's word is final on Windows and X11.
    assert_eq!(plan(&from, &fifo).extent, [640, 480]);
    from.caps.current_extent = vk::Extent2D::default();
    from.caps.max_image_extent = vk::Extent2D::default();
    assert!(!plan(&from, &fifo).visible(), "minimised");
    // On Wayland the swapchain's is, within the limits.
    from = offers(&[Mode::FIFO]);
    from.caps.current_extent.width = u32::MAX;
    from.caps.current_extent.height = u32::MAX;
    assert_eq!(plan(&from, &fifo).extent, [800, 600]);
    let sized = |extent| {
        plan(
            &from,
            &Wanted {
                extent,
                ..fifo.clone()
            },
        )
        .extent
    };
    assert_eq!(sized([0, 9000]), [1, 2048]);
}

#[test]
fn a_plan_is_readable_only_where_the_surface_allows_copies() {
    let mut from = offers(&[Mode::FIFO]);
    let fifo = wanted(PresentMode::Fifo);
    assert!(!plan(&from, &fifo).readable);
    from.caps.supported_usage_flags |= vk::ImageUsageFlags::TRANSFER_SRC;
    let made = plan(&from, &fifo);
    assert!(made.readable && made.texture().usage.contains(TextureUsage::COPY_SRC));
}

// ---------- On a device ----------

/// A device, with the instance that makes its surfaces.
fn device_with(fences: bool) -> Option<(Instance, Device)> {
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap();
    let device = instance.create_edited(|adapter| adapter.supported.present_fences &= fences);
    assert!(device.is_some() || !euc_rhi::gpu_required());
    Some((instance, device?))
}

fn device() -> Option<(Instance, Device)> {
    device_with(true)
}

fn desc() -> SwapchainDesc {
    SwapchainDesc {
        readable: true,
        ..SwapchainDesc::new([32, 16])
    }
}

fn swapchain(instance: &Instance, device: &Device) -> Swapchain {
    let surface = instance.create_headless_surface().unwrap();
    device.create_swapchain(surface, &desc()).unwrap()
}

/// A list that clears `texture` to a grey, without submitting it.
fn clearing(device: &Device, texture: Texture, grey: f64) -> CommandList {
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_render_pass(&RenderPassDesc {
        label: "frame".into(),
        color: vec![ColorAttachment::clear(texture, [grey, grey, grey, 1.0])],
        ..RenderPassDesc::default()
    });
    encoder.end_render_pass();
    encoder.finish()
}

fn submit(device: &Device, list: CommandList) -> Result<u64, RhiError> {
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
}

/// Draws and presents one frame; its extent.
#[track_caller]
fn frame(device: &Device, swapchain: &mut Swapchain) -> [u32; 2] {
    let image = swapchain.acquire().unwrap().expect("an image");
    let desc = device.texture_desc(image.texture()).unwrap();
    submit(device, clearing(device, image.texture(), 0.5)).unwrap();
    swapchain.present(image);
    [desc.extent[0], desc.extent[1]]
}

#[track_caller]
fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[track_caller]
fn one_error(device: &Device, text: &str) {
    let errors = device.take_validation_errors();
    assert_eq!(errors.len(), 1, "wanted {text:?}: {errors:?}");
    assert!(
        errors[0].message.contains(text),
        "wanted {text:?}: {errors:?}"
    );
}

fn retired(device: &Device) -> usize {
    device.shared.retired_chains().len()
}

fn raw(swapchain: &Swapchain) -> Option<vk::SwapchainKHR> {
    swapchain.chain.as_ref().map(|chain| chain.raw)
}

#[test]
fn frames_are_drawn_read_back_and_presented() {
    for fences in [true, false] {
        let Some((instance, device)) = device_with(fences) else {
            return;
        };
        let mut swapchain = swapchain(&instance, &device);
        assert_eq!(swapchain.extent(), [32, 16]);
        assert!(swapchain.readable());
        // These surfaces have no sRGB format, so it is a view.
        assert!(swapchain.format().is_srgb(), "{:?}", swapchain.plan);
        assert!(!swapchain.plan.image.is_srgb(), "{:?}", swapchain.plan);
        for i in 0..12_u8 {
            let image = swapchain.acquire().unwrap().unwrap();
            let texture = image.texture();
            // A submit that does not use the image does not wait for it, nor take the wait.
            submit(&device, device.encoder(QueueKind::Graphics).finish()).unwrap();
            submit(&device, clearing(&device, texture, 0.0)).unwrap();
            submit(&device, clearing(&device, texture, f64::from(i % 2))).unwrap();
            let read = device.read_texture_async(texture, 0, 0).unwrap();
            swapchain.present(image);
            assert!(device.texture_desc(texture).is_none(), "the handle ended");
            let data = read.wait(&device).unwrap();
            assert_eq!(data.to_rgba8().unwrap()[0], 255 * (i % 2), "frame {i}");
            device.end_frame(u64::from(i));
        }
        let chain = swapchain.chain.as_ref().unwrap();
        // Semaphores and fences go round.
        let waited = chain.images.iter().map(|i| i.sync.round().waited.len());
        let semaphores = chain.free.len() + waited.sum::<usize>();
        assert!((1..=3).contains(&semaphores), "{semaphores}");
        let known = chain.presents.len() + chain.spare.len();
        assert_eq!(known > 0, fences && device.shared.supported.present_fences);
        assert!(known <= chain.images.len() + 1, "{known}");
        no_errors(&device);
    }
}

#[test]
fn a_resize_replaces_the_chain_and_frees_the_old_one() {
    for fences in [true, false] {
        let Some((instance, device)) = device_with(fences) else {
            return;
        };
        let mut swapchain = swapchain(&instance, &device);
        for side in 20..30 {
            frame(&device, &mut swapchain);
            swapchain.resize([side, side]).unwrap();
            assert_eq!(swapchain.extent(), [side; 2]);
            assert_eq!(frame(&device, &mut swapchain), [side; 2]);
        }
        let same = raw(&swapchain);
        swapchain.resize([29, 29]).unwrap();
        assert_eq!(raw(&swapchain), same, "the same size again");
        device.wait_idle().unwrap();
        for chain in device.shared.retired_chains().iter() {
            device.shared.wait_presents(&chain.presents);
        }
        device.poll();
        assert_eq!(retired(&device), 0);
        // With an image out, the next acquire does it.
        let image = swapchain.acquire().unwrap().unwrap();
        swapchain.resize([8, 8]).unwrap();
        assert_eq!(raw(&swapchain), same);
        submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
        swapchain.present(image);
        assert_eq!(frame(&device, &mut swapchain), [8, 8]);
        no_errors(&device);
    }
}

#[test]
fn an_outdated_surface_skips_a_frame_and_goes_on() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    let first = raw(&swapchain);
    swapchain.forced.acquire = Some(vk::Result::ERROR_OUT_OF_DATE_KHR);
    assert!(swapchain.acquire().unwrap().is_none());
    frame(&device, &mut swapchain);
    let second = raw(&swapchain);
    assert_ne!(first, second);
    // Said by the present, the next acquire already has the new one.
    swapchain.forced.present = Some(Err(vk::Result::ERROR_OUT_OF_DATE_KHR));
    frame(&device, &mut swapchain);
    frame(&device, &mut swapchain);
    assert_ne!(second, raw(&swapchain));
    // A timeout only skips.
    let third = raw(&swapchain);
    swapchain.forced.acquire = Some(vk::Result::TIMEOUT);
    assert!(swapchain.acquire().unwrap().is_none());
    frame(&device, &mut swapchain);
    assert_eq!(third, raw(&swapchain));
    no_errors(&device);
}

#[test]
fn a_suboptimal_chain_is_replaced_once() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let mut chains = vec![raw(&swapchain)];
    let mut say = |swapchain: &mut Swapchain, suboptimal| {
        swapchain.forced.present = Some(Ok(suboptimal));
        frame(&device, swapchain);
        if chains.last() != Some(&raw(swapchain)) {
            chains.push(raw(swapchain));
        }
        chains.len()
    };
    assert_eq!(say(&mut swapchain, true), 1);
    // Replaced, and the new one no better.
    assert_eq!(say(&mut swapchain, true), 2);
    assert_eq!(say(&mut swapchain, true), 2);
    // A frame without the word, and then it counts again.
    assert_eq!(say(&mut swapchain, false), 2);
    assert_eq!(say(&mut swapchain, true), 2);
    assert_eq!(say(&mut swapchain, false), 3);
    no_errors(&device);
}

#[test]
fn a_minimised_window_has_no_images_until_it_is_back() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    swapchain.forced.extent = Some([0, 0]);
    swapchain.forced.acquire = Some(vk::Result::ERROR_OUT_OF_DATE_KHR);
    for _ in 0..3 {
        assert!(swapchain.acquire().unwrap().is_none());
    }
    // A size of zero asks for nothing either.
    swapchain.resize([0, 0]).unwrap();
    assert!(swapchain.acquire().unwrap().is_none());
    swapchain.forced.extent = Some([12, 10]);
    assert_eq!(frame(&device, &mut swapchain), [12, 10]);
    no_errors(&device);
}

#[test]
fn a_lost_surface_is_made_again() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    let first = swapchain.surface.raw;
    swapchain.forced.present = Some(Err(vk::Result::ERROR_SURFACE_LOST_KHR));
    frame(&device, &mut swapchain);
    frame(&device, &mut swapchain);
    assert_ne!(swapchain.surface.raw, first);
    assert_eq!(retired(&device), 0, "no chain outlives its surface's use");
    // While a list names an image, its chain cannot go, and so neither can the surface.
    let image = swapchain.acquire().unwrap().unwrap();
    let list = clearing(&device, image.texture(), 1.0);
    swapchain.present(image);
    swapchain.forced.acquire = Some(vk::Result::ERROR_SURFACE_LOST_KHR);
    assert!(swapchain.acquire().unwrap().is_none());
    let refused = swapchain.acquire().map(|_| ());
    assert!(
        matches!(&refused, Err(RhiError::Surface(m)) if m.contains("still uses an image")),
        "{refused:?}"
    );
    drop(list);
    frame(&device, &mut swapchain);
    no_errors(&device);
}

#[test]
fn a_swapchain_dropped_with_frames_in_flight_waits_for_them() {
    for fences in [true, false] {
        let Some((instance, device)) = device_with(fences) else {
            return;
        };
        // With every frame presented, with one acquired, and with one drawn.
        for left in 0..3 {
            let mut swapchain = swapchain(&instance, &device);
            for _ in 0..3 {
                frame(&device, &mut swapchain);
            }
            let image = (left > 0).then(|| swapchain.acquire().unwrap().unwrap());
            if let Some(image) = image.as_ref().filter(|_| left > 1) {
                submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
            }
            drop(swapchain);
            assert_eq!(retired(&device), 0, "left {left}");
            if let Some(image) = image {
                assert!(device.texture_desc(image.texture()).is_none());
            }
        }
        no_errors(&device);
    }
}

#[test]
fn a_list_that_outlives_its_image_is_refused_and_holds_the_chain() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let image = swapchain.acquire().unwrap().unwrap();
    let late = clearing(&device, image.texture(), 1.0);
    swapchain.present(image);
    let refused = submit(&device, late);
    assert!(refused.is_err(), "{refused:?}");
    one_error(&device, "a swapchain image presented since");
    // Once its image is acquired again it has another handle, and the list is as late.
    let images = swapchain.chain.as_ref().unwrap().images.len();
    let image = swapchain.acquire().unwrap().unwrap();
    let late = clearing(&device, image.texture(), 1.0);
    swapchain.present(image);
    for _ in 0..2 * images {
        frame(&device, &mut swapchain);
    }
    assert!(submit(&device, late).is_err());
    one_error(&device, "a swapchain image presented since");
    // One never submitted keeps the chain until it goes.
    let image = swapchain.acquire().unwrap().unwrap();
    let late = clearing(&device, image.texture(), 1.0);
    swapchain.present(image);
    drop(swapchain);
    device.poll();
    assert_eq!(retired(&device), 1);
    drop(late);
    device.poll();
    assert_eq!(retired(&device), 0);
    no_errors(&device);
}

#[test]
fn a_read_asked_for_before_the_swapchain_goes_still_lands() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let image = swapchain.acquire().unwrap().unwrap();
    submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
    let read = device.read_texture_async(image.texture(), 0, 0).unwrap();
    drop(swapchain);
    assert_eq!(retired(&device), 0, "the read was waited for");
    let data = read.wait(&device).unwrap();
    assert_eq!(data.to_rgba8().unwrap()[0], 255);
    no_errors(&device);
}

#[test]
fn an_image_is_presented_once_by_its_own_swapchain() {
    let Some((instance, device)) = device() else {
        return;
    };
    let (mut ours, mut other) = (swapchain(&instance, &device), swapchain(&instance, &device));
    let image = ours.acquire().unwrap().unwrap();
    let second = ours.acquire().map(|_| ());
    assert!(
        matches!(&second, Err(RhiError::Validation(e)) if e.kind == ValidationKind::EncoderState),
        "{second:?}"
    );
    device.destroy_texture(image.texture());
    one_error(&device, "a swapchain's image");
    other.present(image);
    one_error(&device, "not this swapchain's image");
    // `ours` never gets it back, so it starts again.
    let before = raw(&ours);
    frame(&device, &mut ours);
    assert_ne!(before, raw(&ours));
    frame(&device, &mut other);
    no_errors(&device);
}

#[test]
fn a_refused_submit_leaves_the_acquire_to_the_next() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let refuse = |device: &Device| {
        device
            .shared
            .timeline
            .refuse_next_submit
            .store(true, std::sync::atomic::Ordering::Relaxed);
    };
    let image = swapchain.acquire().unwrap().unwrap();
    refuse(&device);
    assert!(submit(&device, clearing(&device, image.texture(), 1.0)).is_err());
    one_error(&device, "vkQueueSubmit2");
    submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
    swapchain.present(image);
    // A present whose submit is refused shows nothing, and the swapchain starts again.
    let (image, before) = (swapchain.acquire().unwrap().unwrap(), raw(&swapchain));
    refuse(&device);
    swapchain.present(image);
    one_error(&device, "vkQueueSubmit2");
    frame(&device, &mut swapchain);
    assert_ne!(before, raw(&swapchain));
    no_errors(&device);
}

#[test]
fn the_callers_own_move_to_present_is_kept() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    for before in [TextureState::Undefined, TextureState::Present] {
        let image = swapchain.acquire().unwrap().unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        for (before, after) in [
            (before, TextureState::ColorTarget),
            (TextureState::ColorTarget, TextureState::Present),
        ] {
            encoder.barriers(&[Barrier::Texture {
                texture: image.texture(),
                range: SubresourceRange::ALL,
                before,
                after,
                split: SplitPhase::Full,
                queue_transfer: None,
            }]);
        }
        submit(&device, encoder.finish()).unwrap();
        let states = {
            let (index, _) = swapchain.out.as_ref().unwrap();
            Arc::clone(&swapchain.chain.as_ref().unwrap().images[*index].states)
        };
        assert_eq!(states.resting(), [TextureState::Present]);
        swapchain.present(image);
    }
    no_errors(&device);
}

#[test]
fn modes_and_latency_are_as_on_wgpu() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    for mode in [
        PresentMode::Fifo,
        PresentMode::Mailbox,
        PresentMode::Immediate,
        PresentMode::Vrr,
        PresentMode::LowLatency,
    ] {
        swapchain.set_present_mode(mode).unwrap();
        assert_eq!(swapchain.present_mode(), mode);
        let used = swapchain.backend_present_mode();
        let may: Vec<String> = mode.candidates().iter().map(|m| format!("{m:?}")).collect();
        assert!(may.contains(&used), "{mode:?}: {used}");
        for _ in 0..4 {
            frame(&device, &mut swapchain);
        }
        assert!(swapchain.queued.len() <= usize::from(swapchain.max_frame_latency()) + 1);
    }
    assert_eq!(swapchain.max_frame_latency(), 1);
    swapchain.set_max_frame_latency(3).unwrap();
    assert_eq!(swapchain.max_frame_latency(), 1, "low latency queues one");
    swapchain.set_present_mode(PresentMode::Fifo).unwrap();
    assert_eq!(swapchain.max_frame_latency(), 3);
    let same = raw(&swapchain);
    swapchain.set_present_mode(PresentMode::Fifo).unwrap();
    assert_eq!(raw(&swapchain), same, "nothing changed");
    for frames in [0, 4] {
        assert!(matches!(
            swapchain.set_max_frame_latency(frames),
            Err(RhiError::Validation(e)) if e.kind == ValidationKind::Unsupported
        ));
    }
    assert_eq!(swapchain.backend_color_space(), "SRGB_NONLINEAR");
    no_errors(&device);
}

/// Pacing counts frames: with one of latency, an acquire returns with at most one frame unfinished.
#[test]
fn an_acquire_waits_for_the_frames_ahead() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    swapchain.set_present_mode(PresentMode::LowLatency).unwrap();
    for _ in 0..8 {
        let image = swapchain.acquire().unwrap().unwrap();
        // The newest present's own serial may be unfinished, and nothing before it.
        let newest = swapchain.queued.back().map_or(0, |frame| frame.serial);
        let older = swapchain.queued.iter().filter(|f| f.serial < newest);
        assert_eq!(older.count(), 0);
        submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
        swapchain.present(image);
    }
    no_errors(&device);
}

#[test]
fn a_lost_device_ends_its_swapchain() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    let image = swapchain.acquire().unwrap().unwrap();
    device.simulate_loss("test");
    swapchain.present(image);
    assert!(matches!(
        swapchain.acquire().map(|_| ()),
        Err(RhiError::DeviceLost(_))
    ));
    assert!(swapchain.resize([5, 5]).is_err());
    let errors = device.take_validation_errors();
    assert!(
        errors.iter().all(|e| e.message.contains("lost")),
        "{errors:?}"
    );
    drop(swapchain);
    assert_eq!(retired(&device), 1, "kept for the device's end");
}

#[test]
fn adapters_are_listed_for_their_own_instances_surfaces() {
    let Some((instance, device)) = device() else {
        return;
    };
    let surface = instance.create_headless_surface().unwrap();
    let listed = instance.adapters_for_surface(&surface);
    assert_eq!(
        instance.adapter_for_surface(&surface),
        listed.first().map(|a| a.id)
    );
    assert!(listed.iter().any(|a| a.name == device.info().name));
    // A surface of another instance suits none, and no device of this one.
    let other = Instance::new(&InstanceDesc::default()).unwrap();
    let theirs = other.create_headless_surface().unwrap();
    assert!(instance.adapters_for_surface(&theirs).is_empty());
    let refused = device.create_swapchain(theirs, &desc()).map(|_| ());
    assert!(matches!(refused, Err(RhiError::Surface(_))), "{refused:?}");
    no_errors(&device);
}

/// The low-latency provider (`rhi.low_latency`) on this backend's serials.
#[test]
fn the_latency_provider_paces_a_vulkan_device() {
    use euc_kernel::{FramePacingHook, LatencyPoint};
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let provider = FallbackLatency::new(Arc::new(device.clone()), Arc::new(SystemClock));
    provider.set_enabled(true);
    let now = || euc_rhi::PacingClock::now_ns(&SystemClock);
    let mut done = Vec::new();
    for at in 1..=12 {
        provider.sleep(at);
        assert!(provider.report().in_flight <= 1, "{:?}", provider.report());
        provider.marker(at, LatencyPoint::InputSample, now());
        frame(&device, &mut swapchain);
        provider.marker(at, LatencyPoint::Present, now());
        done.extend(provider.take_gpu_done());
        device.end_frame(at);
    }
    device.wait_idle().unwrap();
    done.extend(provider.take_gpu_done());
    let frames: Vec<u64> = done.iter().map(|&(frame, _)| frame).collect();
    assert_eq!(frames, (1..=12).collect::<Vec<_>>());
    assert_eq!(provider.report().timeouts, 0);
    drop(swapchain);
    no_errors(&device);
}

#[test]
fn an_acquires_semaphore_is_free_once_its_submit_has_completed() {
    let semaphore = vk::Semaphore::from_raw(7);
    let (image, mut free) = (Presentable::default(), Vec::new());
    image.acquired(semaphore);
    image.reclaim(u64::MAX, &mut free);
    assert!(free.is_empty(), "nothing waited for it yet");
    image.used(5, false);
    assert_eq!(image.acquire(), None, "only the first use waits");
    image.used(6, true);
    assert!(image.elsewhere());
    image.reclaim(4, &mut free);
    assert!(free.is_empty());
    image.reclaim(5, &mut free);
    assert_eq!(free, [semaphore]);
    image.acquired(semaphore);
    assert!(!image.elsewhere());
}

/// A present whose fence is not signalled holds its chain: made up, as lavapipe's are done at once.
#[test]
fn a_chain_waits_for_its_presents() {
    let Some((instance, device)) = device() else {
        return;
    };
    if !device.shared.supported.present_fences {
        return;
    }
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    let shared = &device.shared;
    let chain = swapchain.chain.as_mut().unwrap();
    let fence = chain.fence(shared).unwrap();
    chain.presents.push(fence);
    swapchain.resize([5, 5]).unwrap();
    device.wait_idle().unwrap();
    assert_eq!(retired(&device), 1);
    let queue = &shared.timeline.queues[shared.plan.graphics];
    // SAFETY: the queue is held, and the fence is unsignalled with nothing pending.
    queue
        .with_raw(|queue| unsafe { shared.raw.queue_submit2(queue, &[], fence) })
        .unwrap();
    shared.wait_presents(&[fence]);
    device.poll();
    assert_eq!(retired(&device), 0);
    no_errors(&device);
}

/// The layer names whatever is left when the device and the instance go.
#[test]
fn nothing_is_left_when_the_device_goes() {
    for fences in [true, false] {
        let Some((instance, device)) = device_with(fences) else {
            return;
        };
        let errors = Arc::clone(&device.shared.errors);
        let mut swapchain = swapchain(&instance, &device);
        for side in 4..7 {
            swapchain.resize([side, side]).unwrap();
            for _ in 0..3 {
                frame(&device, &mut swapchain);
            }
        }
        let late = {
            let image = swapchain.acquire().unwrap().unwrap();
            clearing(&device, image.texture(), 1.0)
        };
        // The list holds its chain until the device's end.
        drop((swapchain, device));
        drop((late, instance));
        let left = errors.take();
        assert!(left.is_empty(), "{left:?}");
    }
}

/// What stands in for a window calls the device as it goes, on the thread that polls.
#[test]
fn a_window_may_use_the_device_as_it_is_dropped() {
    struct Window(Device, Arc<Mutex<u32>>);
    impl Drop for Window {
        fn drop(&mut self) {
            self.0.poll();
            let _ = self.0.submitted_serial();
            *self.1.lock().unwrap() += 1;
        }
    }
    let Some((instance, device)) = device() else {
        return;
    };
    let dropped = Arc::new(Mutex::new(0));
    let window = Arc::new(Window(device.clone(), Arc::clone(&dropped)));
    let surface = instance.create_headless_surface_for(window).unwrap();
    let mut swapchain = device.create_swapchain(surface, &desc()).unwrap();
    let image = swapchain.acquire().unwrap().unwrap();
    let late = clearing(&device, image.texture(), 1.0);
    submit(&device, clearing(&device, image.texture(), 0.0)).unwrap();
    swapchain.present(image);
    drop(swapchain);
    assert_eq!(*dropped.lock().unwrap(), 0, "the list holds the chain");
    drop(late);
    device.poll();
    assert_eq!((*dropped.lock().unwrap(), retired(&device)), (1, 0));
    no_errors(&device);
}

/// The batch that lost the device notes no use, so nothing goes before the device does.
#[test]
fn a_lost_device_keeps_its_retired_chains() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    frame(&device, &mut swapchain);
    let image = swapchain.acquire().unwrap().unwrap();
    let late = clearing(&device, image.texture(), 1.0);
    swapchain.present(image);
    swapchain.resize([5, 5]).unwrap();
    assert_eq!(retired(&device), 1);
    drop(late);
    device.simulate_loss("test");
    device.shared.collect_chains(u64::MAX);
    assert_eq!(retired(&device), 1);
}

/// A read asked for on another thread is carried before the image is given back, or is refused.
#[test]
fn a_read_on_another_thread_never_follows_the_present() {
    let Some((instance, device)) = device() else {
        return;
    };
    let mut swapchain = swapchain(&instance, &device);
    let (send, images) = std::sync::mpsc::channel::<Texture>();
    std::thread::scope(|scope| {
        let reading = device.clone();
        let reader = scope.spawn(move || {
            let (mut landed, mut refused) = (0, 0);
            for texture in images {
                loop {
                    match reading.read_texture_async(texture, 0, 0) {
                        Ok(read) => {
                            read.wait(&reading).unwrap();
                            landed += 1;
                        }
                        Err(RhiError::InvalidHandle(_)) => break refused += 1,
                        Err(err) => panic!("{err}"),
                    }
                }
            }
            (landed, refused)
        });
        for at in 0..40_u32 {
            let image = swapchain.acquire().unwrap().unwrap();
            let index = swapchain.out.as_ref().unwrap().0;
            submit(&device, clearing(&device, image.texture(), 1.0)).unwrap();
            send.send(image.texture()).unwrap();
            // At another point of the reader's loop each time.
            std::thread::sleep(Duration::from_micros(u64::from(at * 37 % 400)));
            swapchain.present(image);
            let states = Arc::clone(&swapchain.chain.as_ref().unwrap().images[index].states);
            std::thread::sleep(Duration::from_micros(200));
            assert_eq!(states.resting(), [TextureState::Present], "frame {at}");
        }
        drop(send);
        let (landed, refused) = reader.join().unwrap();
        assert!(landed > 0 && refused == 40, "{landed} {refused}");
    });
    // Layer 1.3.275 does not read a present's fence. If another thread sees the frame's last submit
    // finish before the layer has recorded the present, it calls `done` in use until something later on
    // the queue has finished. So the queue is waited for here, and the log shows what else there is.
    let shared = &device.shared;
    let queue = &shared.timeline.queues[shared.plan.graphics];
    // SAFETY: a queue of the live device, held.
    let idle = queue.with_raw(|queue| unsafe { shared.raw.queue_wait_idle(queue) });
    idle.unwrap();
    drop(swapchain);
    no_errors(&device);
}
