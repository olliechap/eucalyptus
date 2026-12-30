//! The conformance suite (RHI-09) on the Vulkan backend (RHI-10a): `euc_rhi`'s own area files,
//! included unchanged, against this crate's types through `target`. The areas that apply to
//! what is built run here; the rest join as their slices land (instance, device and queues now;
//! memory, placed resources and budgets in RHI-10b; staging and copies in RHI-10c; readback and
//! texture copies in RHI-10d; barriers in RHI-11a; views, samplers, bind groups, compute pipelines
//! and passes in RHI-12a; render pipelines, render passes and markers in RHI-12b). Tests of
//! `wgpu`-only promises and of areas not built yet are dropped by `target`'s macros.
//!
//! GPU tests return early without a Vulkan 1.3 adapter, unless `EUC_REQUIRE_GPU=1`; the
//! Khronos validation layer checks every device here when it is installed, and its errors fail
//! the tests that check the validation log.

#[path = "../../../euc_rhi/tests/cts/shaders.rs"]
mod shaders;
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
// The helpers of the files below that only tests of areas not built yet use.
#[allow(unused_imports)]
#[path = "../../../euc_rhi/tests/cts/barriers.rs"]
mod barriers;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/binding.rs"]
mod binding;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/buffers.rs"]
mod buffers;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/commands.rs"]
mod commands;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/formats.rs"]
mod formats;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/labels.rs"]
mod labels;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/lifetime.rs"]
mod lifetime;
#[path = "../../../euc_rhi/tests/cts/memory.rs"]
mod memory;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/pipelines.rs"]
mod pipelines;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/raster.rs"]
mod raster;
#[allow(unused_imports, dead_code)]
#[path = "../../../euc_rhi/tests/cts/readback.rs"]
mod readback;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/release.rs"]
mod release;
#[path = "../../../euc_rhi/tests/cts/staging.rs"]
mod staging;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/textures.rs"]
mod textures;
#[allow(unused_imports, unused_macros, dead_code)]
#[path = "../../../euc_rhi/tests/cts/views_samplers.rs"]
mod views_samplers;
