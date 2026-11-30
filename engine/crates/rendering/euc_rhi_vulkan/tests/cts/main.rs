//! The conformance suite (RHI-09) on the Vulkan backend (RHI-10a): `euc_rhi`'s own area files,
//! included unchanged, against this crate's types through `target`. The areas that apply to
//! what is built run here; the rest join as their slices land (instance, device and queues now;
//! memory in RHI-10b; staging, copies and readback in RHI-10c). Tests of `wgpu`-only promises
//! and of areas not built yet are dropped by `target`'s macros.
//!
//! GPU tests return early without a Vulkan 1.3 adapter, unless `EUC_REQUIRE_GPU=1`; the
//! Khronos validation layer checks every device here when it is installed, and its errors fail
//! the tests that check the validation log.

mod target;
mod util;

// `assert_send_sync` is used only by a test of areas not built yet.
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/device.rs"]
mod device;
#[allow(unused_imports)]
#[path = "../../../euc_rhi/tests/cts/instance.rs"]
mod instance;
#[allow(unused_imports)]
#[path = "../../../euc_rhi/tests/cts/queues.rs"]
mod queues;
