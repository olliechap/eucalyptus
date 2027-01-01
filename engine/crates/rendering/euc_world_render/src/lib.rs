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
//! Material atlases (WPART-42): a proxy the cook baked an atlas for (`hlod_atlas`) is drawn with
//! its albedo, normal, occlusion, roughness, metallic and emission in place of its materials'
//! constants. One whose atlas cannot be used is counted and drawn untextured. Shadows are the
//! mesh's alone.
//!
//! Shadows (WPART-31): [`HlodFeature::casters`] casts the proxy meshes into lighting's shadow
//! maps at the same opacity, and lighting casts the proxies' impostor groups through
//! `with_impostors`; `world.hlod_shadows` turns both off.
//!
//! Static meshes (REND-31): [`WorldStatics`] puts a streamed world's `static_meshes` payloads
//! into the GPU scene as compact static instances, one static cell per world cell (and data
//! layer), and hands the partition's local origin to the renderer
//! ([`WorldStatics::sync`]). An active interior's meshes are a set of their own beside its
//! host's (WPART-41).
//!
//! Baked lighting (LGT-37): [`WorldBakedLighting`] streams each cell's baked probe volumes and
//! lightmaps (the `baked_lighting` and deferred `baked_lighting_key` payloads the cell bake
//! writes) into lighting as the cell activates, reading only the time keys the sun wants, and
//! places the cell's lightmapped static instances as receivers.
//!
//! Lamps (LGT-72): [`WorldLamps`] sets the light that falls straight from the static point lamps
//! of the world file (the `static_lighting` payload) while their cell or room is active; what they
//! send on from the walls is in the baked lighting.
//!
//! Reflection captures (LGT-27): [`WorldCaptures`] keeps the active cells' baked reflection
//! captures nearest the view placed in lighting (the `reflection_captures` index and deferred
//! `reflection_capture` parts), at most `r.gi.capture_slots`, with only the sun terms of the
//! keys the sun wants.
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
//! // Baked lighting: register once, sync once a tick after the statics.
//! let baked = WorldBakedLighting::new();
//! baked.register(&mut partition)?;
//! baked.sync(&partition, &mut io, &lighting_handle, &statics, &mut |light| {
//!     Some(WorldLamps::light_key(light))
//! });
//! // The world file's lamps (LGT-72): register once, sync once a tick.
//! let lamps = WorldLamps::new();
//! lamps.register(&mut partition)?;
//! lamps.sync(&partition, &lighting_handle);
//! // Reflection captures (LGT-27): register once, sync once a tick with the camera.
//! let captures = WorldCaptures::new();
//! captures.register(&mut partition)?;
//! captures.sync(&partition, &mut io, &lighting_handle, camera_position);
//! ```

#![forbid(unsafe_code)]

mod baked_lighting;
mod feature;
mod lamps;
mod proxies;
mod statics;
mod streamed_captures;

pub use baked_lighting::{
    interior_receiver_key, receiver_key, BakedLightingCounters, BakedLightingKind,
    WorldBakedLighting,
};
pub use feature::{HlodFeature, HlodFeatureCounters, HLOD_DRAW, HLOD_PASS, HLOD_SHADOWS};
pub use lamps::{world_lamp_key, LampId, WorldLamp, WorldLampCounters, WorldLamps, WorldLampsKind};
pub use proxies::{
    drawn_opacity, interpolate_opacity, HlodAssets, HlodDrawCounters, HlodProxies, NoHlodAssets,
    ProxyMesh, ProxySubmesh, HLOD_ATLAS_LEVELS,
};
pub use statics::{
    static_cell_frame, StaticAssets, StaticCounters, StaticMeshesKind, WorldStatics,
};
pub use streamed_captures::{
    streamed_capture_id, StreamedCaptureCounters, StreamedCapturesKind, WorldCaptures,
};
