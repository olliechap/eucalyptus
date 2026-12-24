//! The `euc_rhi` conformance suite (RHI-09). Every test uses the public API only and tests
//! what the API documentation and the module spec promise, so a native backend has a target.
//! GPU tests return early, and pass, on a machine with no adapter; tests of optional features
//! check the device's caps first.

mod barriers;
mod binding;
mod buffers;
mod commands;
mod device;
mod formats;
mod instance;
mod labels;
mod lifetime;
mod memory;
mod pipelines;
mod pso_disk;
mod queues;
mod raster;
mod readback;
mod release;
mod settings;
mod shaders;
mod sprites;
mod staging;
mod target;
mod textures;
mod timestamps;
mod util;
mod views_samplers;
