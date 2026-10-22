//! The native gamepad backend when `euc_platform` is built without the `gamepads` feature:
//! it never starts, so [`RawInput`] runs headless and says why.

use crate::{DeviceId, HapticsCommand, PlatformError, RawInput};

/// Never constructed: [`NativePads::new`] always fails.
pub(crate) enum NativePads {}

impl NativePads {
    pub(crate) fn new() -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(
            "native gamepads: euc_platform was built without the `gamepads` feature",
        ))
    }

    pub(crate) fn poll(&mut self, _input: &mut RawInput) {
        match *self {}
    }

    pub(crate) fn send_haptics(
        &mut self,
        _device: DeviceId,
        _cmd: &HapticsCommand,
    ) -> Result<(), PlatformError> {
        match *self {}
    }
}
