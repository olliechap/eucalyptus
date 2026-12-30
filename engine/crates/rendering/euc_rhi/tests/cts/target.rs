//! The backend the suite runs on (RHI-10a). Each area file takes its API from here, so a native
//! backend's own test target can include the area files that apply to it, with a `target`
//! module of its own that names its types (`euc_rhi_vulkan/tests/cts`). Here it is `euc_rhi`
//! itself, on `wgpu`, and every test is compiled.
//!
//! Two macros gate tests, and here both keep everything:
//! - `wgpu_only!` holds tests of what a `wgpu`-class backend promises and a native one does not
//!   (one queue, no adapter memory);
//! - `needs!(areas; ...)` holds tests that need an area a native backend may not have built yet:
//!   `memory` (buffers and textures), `staging` (uploads), `readback`, `pipelines` (pipelines,
//!   bind groups, views and samplers), `compute` (compute passes and dispatches), `commands` (the
//!   rest of recording: render passes and their pipelines, and markers), `timestamps` (timestamp
//!   pools, breadcrumbs and device-lost reports), and `copies`, the commands that only move bytes
//!   (buffer and texture copies, clears, updates and in-stream reads), which a backend has before
//!   it has passes. A backend's
//!   target drops the items of areas it lacks.

pub use euc_rhi::*;

macro_rules! wgpu_only {
    ($($item:item)*) => { $($item)* };
}

macro_rules! needs {
    ($($area:ident),+; $($item:item)*) => { $($item)* };
}

pub(crate) use {needs, wgpu_only};
