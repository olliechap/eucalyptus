//! `euc_world_render`: draws world partition's HLOD proxies. The client side of
//! `euc_world`; the shared crate never links a renderer, and geometry never learns about
//! cells.
//!
//! Built so far (WPART-27): [`HlodProxies`] mirrors `HlodRuntime::shown()` once a tick
//! ([`HlodProxies::sync`]) and interpolates each proxy's opacity between ticks once a frame
//! ([`HlodProxies::set_alpha`]); [`HlodFeature`] draws the proxy meshes into the G-buffer with
//! a screen-door fade, and the descriptors' impostors draw through geometry's
//! [`euc_geometry::ImpostorFeature`] as one group per proxy, at the same opacity.
//!
//! A client wires it as:
//!
//! ```ignore
//! let impostors = Impostors::new();
//! let proxies = HlodProxies::new(impostors.clone());
//! renderer.add_feature(Box::new(ImpostorFeature::new(impostors)))?;
//! renderer.add_feature(Box::new(HlodFeature::new(proxies.clone())))?;
//! // Each tick, after the partition's update:
//! proxies.sync(partition.hlod(), partition.manifest().grid(), &mut assets);
//! // Each frame, before render:
//! proxies.set_alpha(time.alpha());
//! ```

#![forbid(unsafe_code)]

mod feature;
mod proxies;

pub use feature::{HlodFeature, HlodFeatureCounters, HLOD_DRAW, HLOD_PASS};
pub use proxies::{
    interpolate_opacity, HlodAssets, HlodDrawCounters, HlodProxies, NoHlodAssets, ProxyMesh,
    ProxySubmesh,
};
