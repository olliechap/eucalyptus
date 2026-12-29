//! Names and markers for frame captures and the validation layer's messages, through
//! `VK_EXT_debug_utils` (RHI-12b). Nothing here does anything on a machine without the extension.

use std::cell::RefCell;
use std::ffi::CStr;

use ash::ext::debug_utils;
use ash::vk;

thread_local! {
    /// The text of the last name, NUL-terminated: naming allocates only as names grow.
    static TEXT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` on `text` as a C string, cut at a NUL inside it.
fn with_c_str<R>(text: &str, f: impl FnOnce(&CStr) -> R) -> R {
    TEXT.with_borrow_mut(|bytes| {
        bytes.clear();
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
        f(CStr::from_bytes_until_nul(bytes).unwrap_or_default())
    })
}

/// The device's side of the extension, where the instance has it.
#[derive(Clone)]
pub(crate) struct Names(Option<debug_utils::Device>);

impl Names {
    /// `on` says that `instance` was made with the extension.
    pub(crate) fn new(instance: &ash::Instance, raw: &ash::Device, on: bool) -> Self {
        Self(on.then(|| debug_utils::Device::new(instance, raw)))
    }

    /// Names an object nothing else uses yet.
    pub(crate) fn set(&self, object: impl vk::Handle, name: &str) {
        let Some(debug) = &self.0 else { return };
        with_c_str(name, |name| {
            let info = vk::DebugUtilsObjectNameInfoEXT::default()
                .object_handle(object)
                .object_name(name);
            // SAFETY: the extension is on; the object is a live one of this device that its caller
            // just made, so no other thread uses it (VUID-vkSetDebugUtilsObjectNameEXT-
            // pNameInfo-02587, -02588). A name that could not be kept is no matter.
            let _ = unsafe { debug.set_debug_utils_object_name(&info) };
        });
    }

    /// Opens a labelled span of `cmd`'s commands.
    ///
    /// # Safety
    /// `cmd` is recording, and only the caller has it.
    pub(crate) unsafe fn begin(&self, cmd: vk::CommandBuffer, name: &str) {
        let Some(debug) = &self.0 else { return };
        with_c_str(name, |name| {
            let label = vk::DebugUtilsLabelEXT::default().label_name(name);
            // SAFETY: the extension is on, and the caller's contract
            // (VUID-vkCmdBeginDebugUtilsLabelEXT-commandBuffer-recording).
            unsafe { debug.cmd_begin_debug_utils_label(cmd, &label) };
        });
    }

    /// Closes the newest open span.
    ///
    /// # Safety
    /// As [`Self::begin`], and one is open in `cmd`.
    pub(crate) unsafe fn end(&self, cmd: vk::CommandBuffer) {
        if let Some(debug) = &self.0 {
            // SAFETY: the extension is on, and the caller's contract
            // (VUID-vkCmdEndDebugUtilsLabelEXT-commandBuffer-01912).
            unsafe { debug.cmd_end_debug_utils_label(cmd) };
        }
    }

    /// Marks this place in `cmd`.
    ///
    /// # Safety
    /// As [`Self::begin`].
    pub(crate) unsafe fn insert(&self, cmd: vk::CommandBuffer, name: &str) {
        let Some(debug) = &self.0 else { return };
        with_c_str(name, |name| {
            let label = vk::DebugUtilsLabelEXT::default().label_name(name);
            // SAFETY: as in `begin`.
            unsafe { debug.cmd_insert_debug_utils_label(cmd, &label) };
        });
    }
}
