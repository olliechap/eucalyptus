//! Window surfaces (RHI-12f): a `VkSurfaceKHR` made from the platform's window handles, through the
//! window system extensions the instance turned on, and the adapters that can present to one.

use std::ffi::{c_void, CStr};
use std::sync::Arc;

use ash::{ext, khr, vk};
use euc_rhi::{AdapterId, AdapterInfo, DeviceType, RhiError};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

use crate::caps::Adapter;
use crate::instance::{Instance, InstanceShared};

/// The instance extensions surfaces use that the loader has, all turned on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SurfaceExtensions {
    /// `VK_KHR_surface`, without which there are no others.
    pub surface: bool,
    pub win32: bool,
    pub xlib: bool,
    pub xcb: bool,
    pub wayland: bool,
    /// Formats in colour spaces other than sRGB, for HDR.
    pub color_spaces: bool,
    /// What `VK_EXT_swapchain_maintenance1` needs of the instance: presents with a fence.
    pub maintenance1: bool,
    /// A surface with no window, for the tests.
    #[cfg(test)]
    pub headless: bool,
}

impl SurfaceExtensions {
    pub(crate) fn new(has: &dyn Fn(&CStr) -> bool) -> Self {
        if !has(khr::surface::NAME) {
            return Self::default();
        }
        Self {
            surface: true,
            win32: has(khr::win32_surface::NAME),
            xlib: has(khr::xlib_surface::NAME),
            xcb: has(khr::xcb_surface::NAME),
            wayland: has(khr::wayland_surface::NAME),
            color_spaces: has(ext::swapchain_colorspace::NAME),
            maintenance1: has(khr::get_surface_capabilities2::NAME)
                && has(ext::surface_maintenance1::NAME),
            #[cfg(test)]
            headless: has(ext::headless_surface::NAME),
        }
    }

    /// Their names, each with what it needs.
    pub(crate) fn names(&self) -> Vec<&'static CStr> {
        let names = [
            (self.surface, khr::surface::NAME),
            (self.win32, khr::win32_surface::NAME),
            (self.xlib, khr::xlib_surface::NAME),
            (self.xcb, khr::xcb_surface::NAME),
            (self.wayland, khr::wayland_surface::NAME),
            (self.color_spaces, ext::swapchain_colorspace::NAME),
            (self.maintenance1, khr::get_surface_capabilities2::NAME),
            (self.maintenance1, ext::surface_maintenance1::NAME),
            #[cfg(test)]
            (self.headless, ext::headless_surface::NAME),
        ];
        names
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect()
    }
}

/// A window as its window system names it.
#[derive(Clone, Copy, Debug)]
enum Native {
    Win32 {
        hinstance: isize,
        hwnd: isize,
    },
    Xlib {
        display: *mut c_void,
        window: u64,
    },
    Xcb {
        connection: *mut c_void,
        window: u32,
    },
    Wayland {
        display: *mut c_void,
        surface: *mut c_void,
    },
    #[cfg(test)]
    Headless,
}

impl Native {
    fn new(display: RawDisplayHandle, window: RawWindowHandle) -> Result<Self, RhiError> {
        let missing = |what: &str| RhiError::Surface(format!("the window has no {what}"));
        Ok(match (display, window) {
            (_, RawWindowHandle::Win32(window)) => Self::Win32 {
                hinstance: window.hinstance.ok_or_else(|| missing("instance"))?.get(),
                hwnd: window.hwnd.get(),
            },
            (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => Self::Xlib {
                display: display.display.ok_or_else(|| missing("display"))?.as_ptr(),
                // 32 bits on Windows, where no X window is.
                #[allow(clippy::useless_conversion)]
                window: window.window.into(),
            },
            (RawDisplayHandle::Xcb(display), RawWindowHandle::Xcb(window)) => Self::Xcb {
                connection: display
                    .connection
                    .ok_or_else(|| missing("connection"))?
                    .as_ptr(),
                window: window.window.get(),
            },
            (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => {
                Self::Wayland {
                    display: display.display.as_ptr(),
                    surface: window.surface.as_ptr(),
                }
            }
            (_, other) => {
                return Err(RhiError::Surface(format!(
                    "the Vulkan backend has no surface for this window system ({other:?})"
                )))
            }
        })
    }

    /// The window's surface.
    ///
    /// # Safety
    /// The handles are of a live window, which outlives the surface.
    unsafe fn surface(&self, instance: &InstanceShared) -> Result<vk::SurfaceKHR, RhiError> {
        let on = &instance.surfaces;
        let (entry, raw) = (&instance.entry, &instance.raw);
        let lacks = |name: &CStr| {
            Err(RhiError::Surface(format!(
                "the Vulkan driver lacks {}",
                name.to_string_lossy()
            )))
        };
        let made = match *self {
            Self::Win32 { hinstance, hwnd } => {
                if !on.win32 {
                    return lacks(khr::win32_surface::NAME);
                }
                let info = vk::Win32SurfaceCreateInfoKHR::default()
                    .hinstance(hinstance)
                    .hwnd(hwnd);
                let loader = khr::win32_surface::Instance::new(entry, raw);
                // SAFETY: the extension is on, and the caller's contract
                // (VUID-VkWin32SurfaceCreateInfoKHR-hinstance-01307, -hwnd-01308).
                unsafe { loader.create_win32_surface(&info, None) }
            }
            Self::Xlib { display, window } => {
                if !on.xlib {
                    return lacks(khr::xlib_surface::NAME);
                }
                let info = vk::XlibSurfaceCreateInfoKHR::default()
                    .dpy(display)
                    .window(window as vk::Window);
                let loader = khr::xlib_surface::Instance::new(entry, raw);
                // SAFETY: as above (VUID-VkXlibSurfaceCreateInfoKHR-dpy-01313, -window-01314).
                unsafe { loader.create_xlib_surface(&info, None) }
            }
            Self::Xcb { connection, window } => {
                if !on.xcb {
                    return lacks(khr::xcb_surface::NAME);
                }
                let info = vk::XcbSurfaceCreateInfoKHR::default()
                    .connection(connection)
                    .window(window);
                let loader = khr::xcb_surface::Instance::new(entry, raw);
                // SAFETY: as above (VUID-VkXcbSurfaceCreateInfoKHR-connection-01310,
                // -window-01311).
                unsafe { loader.create_xcb_surface(&info, None) }
            }
            Self::Wayland { display, surface } => {
                if !on.wayland {
                    return lacks(khr::wayland_surface::NAME);
                }
                let info = vk::WaylandSurfaceCreateInfoKHR::default()
                    .display(display)
                    .surface(surface);
                let loader = khr::wayland_surface::Instance::new(entry, raw);
                // SAFETY: as above (VUID-VkWaylandSurfaceCreateInfoKHR-display-01304,
                // -surface-01305).
                unsafe { loader.create_wayland_surface(&info, None) }
            }
            #[cfg(test)]
            Self::Headless => {
                if !on.headless {
                    return lacks(ext::headless_surface::NAME);
                }
                let info = vk::HeadlessSurfaceCreateInfoEXT::default();
                let loader = ext::headless_surface::Instance::new(entry, raw);
                // SAFETY: the extension is on; it has no window.
                unsafe { loader.create_headless_surface(&info, None) }
            }
        };
        made.map_err(|err| RhiError::Surface(format!("no surface for the window: {err}")))
    }
}

/// A live `VkSurfaceKHR` with its window and instance, kept by the swapchains made on it.
pub(crate) struct SurfaceShared {
    pub raw: vk::SurfaceKHR,
    loader: khr::surface::Instance,
    native: Native,
    /// Dropped after the surface (fields drop after `Drop::drop`).
    window: Arc<dyn Send + Sync>,
    instance: Arc<InstanceShared>,
}

// SAFETY: the pointers in `native` are only handed back to Vulkan, by whichever thread has this.
// `window`, whose handles they are, is `Send + Sync` and kept alive here. Xlib's display may be used so
// only if `XInitThreads` was the first Xlib call, which Vulkan asks of every X11 program and
// `create_surface` passes on. Every other field is `Send + Sync`.
unsafe impl Send for SurfaceShared {}
// SAFETY: as for `Send`; shared access only reads the handles.
unsafe impl Sync for SurfaceShared {}

impl Drop for SurfaceShared {
    fn drop(&mut self) {
        // SAFETY: every swapchain on the surface holds an `Arc` of this until it is destroyed
        // (VUID-vkDestroySurfaceKHR-surface-01266), and the instance is live.
        unsafe { self.loader.destroy_surface(self.raw, None) };
    }
}

impl SurfaceShared {
    /// # Safety
    /// `native` names `window`'s own handles, which are live for as long as it is.
    unsafe fn new(
        instance: &Arc<InstanceShared>,
        native: Native,
        window: Arc<dyn Send + Sync>,
    ) -> Result<Arc<Self>, RhiError> {
        // SAFETY: the caller's contract; the window is kept beside the surface.
        let raw = unsafe { native.surface(instance) }?;
        Ok(Arc::new(Self {
            raw,
            loader: khr::surface::Instance::new(&instance.entry, &instance.raw),
            native,
            window,
            instance: Arc::clone(instance),
        }))
    }

    /// A new surface for the same window, once this one is lost.
    pub(crate) fn again(&self) -> Result<Arc<Self>, RhiError> {
        // SAFETY: `native` came from this window, which both keep alive.
        unsafe { Self::new(&self.instance, self.native, Arc::clone(&self.window)) }
    }

    /// Whether queues of `family` can present to the surface.
    fn presents(&self, adapter: vk::PhysicalDevice, family: u32) -> bool {
        // SAFETY: the adapter and the surface are of one live instance, and the family is one of the
        // adapter's (VUID-vkGetPhysicalDeviceSurfaceSupportKHR-queueFamilyIndex-01269).
        unsafe {
            self.loader
                .get_physical_device_surface_support(adapter, family, self.raw)
        }
        .unwrap_or(false)
    }

    /// What a swapchain on the surface may be now.
    ///
    /// The adapter must be able to present to it
    /// (VUID-vkGetPhysicalDeviceSurfaceCapabilitiesKHR-surface-06211).
    pub(crate) fn offers(&self, adapter: vk::PhysicalDevice) -> Result<Offers, vk::Result> {
        // SAFETY: the adapter and the surface are of one live instance, and the caller checked that
        // one presents to the other (also VUID-vkGetPhysicalDeviceSurfaceFormatsKHR-surface-06525
        // and VUID-vkGetPhysicalDeviceSurfacePresentModesKHR-surface-06525).
        unsafe {
            Ok(Offers {
                caps: self
                    .loader
                    .get_physical_device_surface_capabilities(adapter, self.raw)?,
                formats: self
                    .loader
                    .get_physical_device_surface_formats(adapter, self.raw)?,
                modes: self
                    .loader
                    .get_physical_device_surface_present_modes(adapter, self.raw)?,
            })
        }
    }
}

/// What a surface offers an adapter's swapchains.
#[derive(Clone, Debug, Default)]
pub(crate) struct Offers {
    pub caps: vk::SurfaceCapabilitiesKHR,
    pub formats: Vec<vk::SurfaceFormatKHR>,
    pub modes: Vec<vk::PresentModeKHR>,
}

/// A window surface from [`Instance::create_surface`], to create a [`crate::Swapchain`] on. It keeps
/// its window alive.
pub struct Surface {
    pub(crate) shared: Arc<SurfaceShared>,
}

impl Surface {
    /// Whether a device on `adapter` can present to the surface: its graphics queue presents, as on
    /// every desktop driver.
    fn suits(&self, adapter: &Adapter) -> bool {
        let family = adapter.plan.queues[adapter.plan.graphics].family;
        adapter.supported.swapchain && self.shared.presents(adapter.raw, family)
    }

    pub(crate) fn suits_device(&self, device: &crate::device::Shared) -> bool {
        let family = device.plan.queues[device.plan.graphics].family;
        // Handles of two instances do not mix.
        Arc::ptr_eq(&self.shared.instance, &device.instance)
            && device.swapchains.is_some()
            && self.shared.presents(device.physical, family)
    }
}

impl Instance {
    /// A surface for a window: on Windows, X11 or Wayland. An Xlib window's program must have called
    /// `XInitThreads` before any other Xlib call, as Vulkan asks.
    ///
    /// The surface, and a swapchain made on it, keep the window. The last hold on it may be let go by any
    /// thread that polls the device or ends a frame, once nothing uses an old swapchain's images.
    pub fn create_surface<W>(&self, window: Arc<W>) -> Result<Surface, RhiError>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = self.shared.as_ref().ok_or(RhiError::NoAdapter)?;
        let gone = |err| RhiError::Surface(format!("the window has no handle: {err}"));
        let native = Native::new(
            window.display_handle().map_err(gone)?.as_raw(),
            window.window_handle().map_err(gone)?.as_raw(),
        )?;
        // SAFETY: the handles are the window's, which the surface keeps alive, as it does them
        // (`HasWindowHandle`'s and `HasDisplayHandle`'s promise).
        let shared = unsafe { SurfaceShared::new(instance, native, window) }?;
        Ok(Surface { shared })
    }

    /// A surface with no window, where the driver has `VK_EXT_headless_surface`.
    #[cfg(test)]
    pub(crate) fn create_headless_surface(&self) -> Result<Surface, RhiError> {
        self.create_headless_surface_for(Arc::new(()))
    }

    /// The same, with something to keep in the window's place.
    #[cfg(test)]
    pub(crate) fn create_headless_surface_for(
        &self,
        window: Arc<dyn Send + Sync>,
    ) -> Result<Surface, RhiError> {
        let instance = self.shared.as_ref().ok_or(RhiError::NoAdapter)?;
        // SAFETY: it names no window.
        let shared = unsafe { SurfaceShared::new(instance, Native::Headless, window) }?;
        Ok(Surface { shared })
    }

    /// The best adapter that can present to `surface`.
    pub fn adapter_for_surface(&self, surface: &Surface) -> Option<AdapterId> {
        self.adapters_for_surface(surface)
            .first()
            .map(|info| info.id)
    }

    /// Every adapter that can present to `surface`, best first: hardware before software, and a card
    /// of its own before one built into the processor (`euc_rhi`'s rule).
    pub fn adapters_for_surface(&self, surface: &Surface) -> Vec<AdapterInfo> {
        let same = self
            .shared
            .as_ref()
            .is_some_and(|shared| Arc::ptr_eq(shared, &surface.shared.instance));
        let mut found: Vec<AdapterInfo> = self
            .adapters
            .iter()
            .filter(|adapter| same && surface.suits(adapter))
            .map(|adapter| adapter.info.clone())
            .collect();
        found.sort_by_key(|info| (speed_rank(info.device_type), info.id.0));
        found
    }
}

/// How fast an adapter of this type is likely to be, the fastest first.
pub(crate) fn speed_rank(device_type: DeviceType) -> u8 {
    match device_type {
        DeviceType::Discrete => 0,
        DeviceType::Integrated => 1,
        DeviceType::Virtual | DeviceType::Other => 2,
        DeviceType::Cpu => 3,
    }
}
