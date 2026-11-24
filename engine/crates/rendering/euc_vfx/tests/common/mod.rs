//! Shared setup of the GPU tests: a renderer with the material feature and VFX, whose sprites
//! draw through the material runtime's particle domain (VFX-07).

#![allow(dead_code)]

pub mod capture;
pub mod rig;

use std::time::Duration;

use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings, SharedRuntime};
use euc_renderer::{Renderer, RendererDesc};
use euc_rhi::Device;
use euc_vfx::{Vfx, VfxFeature};

/// How long a test waits for material pipelines.
pub const WAIT: Duration = Duration::from_secs(300);

/// A renderer with `MaterialFeature` and a [`VfxFeature`] over the same runtime, its default
/// sprite materials compiled. Returns `None` without an adapter.
pub fn renderer() -> Option<(Renderer, SharedRuntime, VfxFeature)> {
    let device = Device::headless_for_test()?;
    Some(renderer_on(&device, MaterialSettings::default()))
}

/// [`renderer`] on `device` with `settings`, before the VFX feature is added.
pub fn renderer_on(
    device: &Device,
    settings: MaterialSettings,
) -> (Renderer, SharedRuntime, VfxFeature) {
    let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
    let runtime = MaterialRuntime::new(device, settings)
        .expect("materials")
        .shared();
    r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
        .expect("material feature");
    let feature = VfxFeature::new(runtime.clone());
    (r, runtime, feature)
}

/// Adds `feature` to `r` and waits for the default sprite materials. Returns its handle.
pub fn add_vfx(r: &mut Renderer, runtime: &SharedRuntime, feature: VfxFeature) -> Vfx {
    let vfx = feature.vfx();
    r.add_feature(Box::new(feature)).expect("feature");
    wait(runtime);
    vfx
}

/// Waits until every material pipeline has compiled.
pub fn wait(runtime: &SharedRuntime) {
    runtime.lock().unwrap().wait_idle(WAIT);
}
