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
//! Shadows (WPART-31): [`HlodFeature::casters`] casts the proxy meshes into lighting's shadow
//! maps at the same opacity, and lighting casts the proxies' impostor groups through
//! `with_impostors`; `world.hlod_shadows` turns both off.
//!
//! Static meshes (REND-31): [`WorldStatics`] puts a streamed world's `static_meshes` payloads
//! into the GPU scene as compact static instances, one static cell per world cell (and data
//! layer), and hands the partition's local origin to the renderer
//! ([`WorldStatics::sync`]).
//!
//! A client wires it as:
//!
//! ```ignore
//! let impostors = Impostors::new();
//! let proxies = HlodProxies::new(impostors.clone());
//! renderer.add_feature(Box::new(ImpostorFeature::new(impostors)))?;
//! let hlod = HlodFeature::new(proxies.clone());
//! let lighting = LightingFeature::new()
//!     .with_impostors(impostors.clone())
//!     .with_casters(hlod.casters());
//! renderer.add_feature(Box::new(hlod))?;
//! renderer.add_feature(Box::new(lighting))?;
//! // Each tick, after the partition's update:
//! proxies.sync(partition.hlod(), partition.manifest().grid(), &mut assets);
//! // Each frame, before render:
//! proxies.set_alpha(time.alpha());
//! // Static meshes: register the payload kind once, sync once a tick.
//! let statics = WorldStatics::new();
//! partition.register_payload_kind(Box::new(statics.payload_kind()))?;
//! statics.sync(&partition, &mut renderer, &mut static_assets);
//! ```

#![forbid(unsafe_code)]

mod feature;
mod proxies;
mod statics;

pub use feature::{HlodFeature, HlodFeatureCounters, HLOD_DRAW, HLOD_PASS, HLOD_SHADOWS};
pub use proxies::{
    drawn_opacity, interpolate_opacity, HlodAssets, HlodDrawCounters, HlodProxies, NoHlodAssets,
    ProxyMesh, ProxySubmesh,
};
pub use statics::{
    static_cell_frame, StaticAssets, StaticCounters, StaticMeshesKind, WorldStatics,
};
