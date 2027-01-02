//! The Vulkan instance: the loader opened at run time, the validation layer when asked for and
//! installed, and the adapters this backend can use.

use std::ffi::{c_void, CStr};
use std::sync::Arc;

use ash::vk;
use euc_rhi::{
    AdapterId, AdapterInfo, BackendKind, BackendPreference, DeviceDesc, InstanceDesc, RhiError,
};

use crate::caps::{self, Adapter};
use crate::device::{Device, MemoryHeap};
use crate::log::LayerSink;
use crate::surface::{speed_rank, SurfaceExtensions};

/// The Khronos validation layer, turned on by [`InstanceDesc::api_validation`] when installed.
pub const VALIDATION_LAYER: &CStr = c"VK_LAYER_KHRONOS_validation";

/// The live Vulkan instance, kept by every device made from it.
pub(crate) struct InstanceShared {
    /// Kept so the loader stays open for the instance's life.
    pub entry: ash::Entry,
    pub raw: ash::Instance,
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    /// The messenger's user data; freed after the messenger.
    sink: *const LayerSink,
    pub validation_layer: bool,
    /// Made with `VK_EXT_debug_utils`: devices name their objects and mark their commands.
    pub debug_utils: bool,
    /// The window system extensions it was made with (RHI-12f).
    pub surfaces: SurfaceExtensions,
}

// SAFETY: `sink` points at a `LayerSink` (itself `Send + Sync`) that lives until `Drop` below;
// every other field is `Send + Sync` (ash's handles and tables are).
unsafe impl Send for InstanceShared {}
// SAFETY: as for `Send`: shared access only reads the pointer, and `LayerSink` locks inside.
unsafe impl Sync for InstanceShared {}

impl InstanceShared {
    pub(crate) fn sink(&self) -> &LayerSink {
        // SAFETY: `sink` came from `Box::into_raw` in `Instance::new` and is freed only in
        // `Drop`, after which no `&self` exists.
        unsafe { &*self.sink }
    }
}

impl Drop for InstanceShared {
    fn drop(&mut self) {
        // SAFETY: every device holds an `Arc` of this, so all child objects (devices) were
        // destroyed first (VUID-vkDestroyInstance-instance-00629); the messenger was created on
        // this instance and is destroyed before it (VUID-vkDestroyInstance-instance-00630).
        unsafe {
            if let Some((debug, messenger)) = self.debug.take() {
                debug.destroy_debug_utils_messenger(messenger, None);
            }
            self.raw.destroy_instance(None);
            drop(Box::from_raw(self.sink.cast_mut()));
        }
    }
}

/// The layer's callback: errors go to every live device's validation log; warnings and info
/// are dropped.
unsafe extern "system" fn layer_callback(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    user: *mut c_void,
) -> vk::Bool32 {
    if !severity.contains(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR)
        || data.is_null()
        || user.is_null()
    {
        return vk::FALSE;
    }
    // SAFETY: the loader passes a valid callback data struct for the call's duration, and
    // `user` is the `LayerSink` the messenger was made with, alive until after the messenger is
    // destroyed (`InstanceShared::drop`).
    let (message, sink) = unsafe {
        (
            (*data)
                .message_as_c_str()
                .map(|m| m.to_string_lossy().into_owned())
                .unwrap_or_default(),
            &*user.cast::<LayerSink>(),
        )
    };
    sink.error(&message);
    // The spec: the application should always return false.
    vk::FALSE
}

/// The Vulkan instance and the adapters it found.
pub struct Instance {
    pub(crate) shared: Option<Arc<InstanceShared>>,
    pub(crate) adapters: Vec<Adapter>,
}

impl Instance {
    /// Opens the Vulkan loader and lists the adapters this backend can use (Vulkan 1.3 with
    /// timeline semaphores, `synchronization2` and dynamic rendering). A machine with no loader,
    /// or a preference for another backend, gives an instance with no adapters, as `euc_rhi`'s
    /// does. With [`InstanceDesc::api_validation`] the Khronos validation layer is turned on
    /// when it is installed, with its synchronisation checks, and never required.
    pub fn new(desc: &InstanceDesc) -> Result<Instance, RhiError> {
        let empty = Instance {
            shared: None,
            adapters: Vec::new(),
        };
        if !matches!(
            desc.backend,
            BackendPreference::Auto | BackendPreference::Vulkan
        ) {
            return Ok(empty);
        }
        // SAFETY: loading the library runs its initialisers; the Vulkan loader is built to be
        // loaded this way (ash's `Entry::load` contract).
        let Ok(entry) = (unsafe { ash::Entry::load() }) else {
            return Ok(empty);
        };
        // SAFETY: a global command; the entry is loaded.
        let layers = unsafe { entry.enumerate_instance_layer_properties() }.unwrap_or_default();
        // SAFETY: a global command; the entry is loaded.
        let extensions =
            unsafe { entry.enumerate_instance_extension_properties(None) }.unwrap_or_default();
        let has_extension = |name: &CStr| {
            extensions
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(name))
        };
        let validation_layer = desc.api_validation
            && layers
                .iter()
                .any(|l| l.layer_name_as_c_str() == Ok(VALIDATION_LAYER));
        let debug_utils = has_extension(ash::ext::debug_utils::NAME);
        // Only the layer has errors to say.
        let messages = debug_utils && validation_layer;
        // The layer's own extension, which its synchronisation checks are asked for with (RHI-11a).
        let sync_validation = validation_layer
            // SAFETY: a global command, on a layer the loader just listed.
            && unsafe { entry.enumerate_instance_extension_properties(Some(VALIDATION_LAYER)) }
                .unwrap_or_default()
                .iter()
                .any(|e| {
                    e.extension_name_as_c_str() == Ok(ash::ext::validation_features::NAME)
                });
        let portability = has_extension(ash::khr::portability_enumeration::NAME);
        let surfaces = SurfaceExtensions::new(&has_extension);
        let mut enabled_extensions: Vec<_> =
            surfaces.names().into_iter().map(CStr::as_ptr).collect();
        if debug_utils {
            enabled_extensions.push(ash::ext::debug_utils::NAME.as_ptr());
        }
        if sync_validation {
            enabled_extensions.push(ash::ext::validation_features::NAME.as_ptr());
        }
        if portability {
            enabled_extensions.push(ash::khr::portability_enumeration::NAME.as_ptr());
        }
        let enabled_layers = if validation_layer {
            vec![VALIDATION_LAYER.as_ptr()]
        } else {
            Vec::new()
        };
        let app = vk::ApplicationInfo::default()
            .application_name(c"eucalyptus")
            .engine_name(c"eucalyptus")
            .api_version(caps::MIN_API_VERSION);
        let flags = if portability {
            vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR
        } else {
            vk::InstanceCreateFlags::empty()
        };
        let sink = Box::into_raw(Box::new(LayerSink::default()));
        let mut messenger_info = vk::DebugUtilsMessengerCreateInfoEXT::default()
            .message_severity(vk::DebugUtilsMessageSeverityFlagsEXT::ERROR)
            .message_type(
                vk::DebugUtilsMessageTypeFlagsEXT::GENERAL
                    | vk::DebugUtilsMessageTypeFlagsEXT::VALIDATION
                    | vk::DebugUtilsMessageTypeFlagsEXT::PERFORMANCE,
            )
            .pfn_user_callback(Some(layer_callback))
            .user_data(sink.cast());
        let mut create_info = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_layer_names(&enabled_layers)
            .enabled_extension_names(&enabled_extensions)
            .flags(flags);
        if messages {
            // Also catches errors in instance creation and destruction themselves.
            create_info = create_info.push_next(&mut messenger_info);
        }
        let checks = [vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION];
        let mut features =
            vk::ValidationFeaturesEXT::default().enabled_validation_features(&checks);
        if sync_validation {
            create_info = create_info.push_next(&mut features);
        }
        // SAFETY: every name pointer is a `'static` C string from ash or this module; the layer
        // and extensions were listed by the loader above (VUID-vkCreateInstance-ppEnabledLayerNames
        // and -ppEnabledExtensionNames), or by the layer itself; the validation features struct is
        // chained only with its extension on; the chained messenger info's user data outlives the
        // instance (freed in `InstanceShared::drop`).
        let raw = match unsafe { entry.create_instance(&create_info, None) } {
            Ok(raw) => raw,
            Err(err) => {
                // SAFETY: nothing else holds the sink: the instance was not made.
                drop(unsafe { Box::from_raw(sink) });
                // A loader with no 1.3-capable driver can refuse the instance: no adapters.
                return match err {
                    vk::Result::ERROR_INCOMPATIBLE_DRIVER
                    | vk::Result::ERROR_INITIALIZATION_FAILED => Ok(empty),
                    other => Err(RhiError::Device(format!("vkCreateInstance: {other}"))),
                };
            }
        };
        let debug = messages.then(|| {
            let loader = ash::ext::debug_utils::Instance::new(&entry, &raw);
            // SAFETY: the extension is enabled on this instance and the info's callback and user
            // data stay valid until the messenger is destroyed.
            let messenger =
                unsafe { loader.create_debug_utils_messenger(&messenger_info, None) }.ok();
            messenger.map(|m| (loader, m))
        });
        let shared = Arc::new(InstanceShared {
            entry,
            raw,
            debug: debug.flatten(),
            sink,
            validation_layer,
            debug_utils,
            surfaces,
        });
        // SAFETY: the instance is live.
        let physical = unsafe { shared.raw.enumerate_physical_devices() }.unwrap_or_default();
        let adapters = physical
            .into_iter()
            .filter_map(|raw| caps::query(&shared.raw, raw, AdapterId(0), &surfaces))
            .enumerate()
            .map(|(i, mut adapter)| {
                adapter.info.id = AdapterId(i as u32);
                adapter
            })
            .collect();
        Ok(Instance {
            shared: Some(shared),
            adapters,
        })
    }

    /// Every adapter, in the order [`AdapterId`] numbers them.
    pub fn adapters(&self) -> Vec<AdapterInfo> {
        self.adapters.iter().map(|a| a.info.clone()).collect()
    }

    /// The adapter a game would pick: discrete, then integrated, then anything, then software
    /// (`euc_rhi`'s rule).
    pub fn best_adapter(&self) -> Option<AdapterId> {
        self.adapters
            .iter()
            .map(|a| &a.info)
            .min_by_key(|info| (speed_rank(info.device_type), info.id.0))
            .map(|info| info.id)
    }

    /// The memory heaps of an adapter, as the driver reports them.
    pub fn memory_heaps(&self, adapter: AdapterId) -> Option<Vec<MemoryHeap>> {
        self.adapters
            .get(adapter.0 as usize)
            .map(|a| a.heaps.clone())
    }

    /// Whether the Khronos validation layer is on for this instance.
    pub fn validation_layer(&self) -> bool {
        self.shared.as_ref().is_some_and(|s| s.validation_layer)
    }

    /// The backend every adapter of this instance is on.
    pub fn backend(&self) -> BackendKind {
        BackendKind::Vulkan
    }

    pub fn create_device(&self, adapter: AdapterId, desc: &DeviceDesc) -> Result<Device, RhiError> {
        let (Some(shared), Some(adapter)) =
            (self.shared.as_ref(), self.adapters.get(adapter.0 as usize))
        else {
            return Err(RhiError::NoAdapter);
        };
        Device::create(Arc::clone(shared), adapter, desc)
    }

    /// A device on the best adapter as `edit` changes it, so tests can lower a limit or share a
    /// queue between kinds; `None` without an adapter.
    #[cfg(test)]
    pub(crate) fn create_edited(&self, edit: impl FnOnce(&mut Adapter)) -> Option<Device> {
        let mut adapter = self.adapters[self.best_adapter()?.0 as usize].clone();
        edit(&mut adapter);
        let shared = Arc::clone(self.shared.as_ref()?);
        Some(Device::create(shared, &adapter, &DeviceDesc::for_test()).unwrap())
    }
}
