//! The client's texture streaming (IO-27): a spawned scene's large textures stream their finer
//! mips in and out by distance.
//!
//! A release cook splits a texture whose mips are larger than `cook.stream_tail_px` into
//! levels (IO-06): level 0 is its mip tail, each finer level one larger mip. A scene loads with
//! each such texture at its tail ([`euc_asset_pipeline::Content::streamed_scene`]), and the
//! client keeps one [`LevelStreamer`] over its content's IO service. Each spawn of the scene
//! registers, for each streamed texture, the bounding sphere of every node whose materials
//! sample it; the texture streams over the union of those spheres, laid across the largest
//! one's diameter. Once a frame, before drawing, [`Client::render`] steps the streamer from
//! the camera and uploads a texture again, under the same material name, whenever the levels
//! it holds change: the material never rebinds. A despawn takes the spheres back out, and a
//! texture no spawn draws leaves the streamer and goes back to its tail.
//!
//! The streamer is fed by distance only. The renderer's report of the mip each draw sampled
//! (`LevelStreamer::report_feedback`), textures leaving with world-partition cells, and the
//! drive soak on the simulator are not built yet.
//!
//! [`Client::render`]: crate::Client::render

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_asset_pipeline::{CookedTexture, StreamedTexture};
use euc_io::streaming::LevelState;
use euc_io::{Io, LevelEvent, LevelStreamer, StreamSettings, StreamSource, StreamView};
use euc_materials::{MaterialRuntime, TextureOptions};
use euc_math::WorldPos;

/// A bounding sphere in world metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sphere {
    pub center: [f64; 3],
    pub radius: f32,
}

impl Sphere {
    /// The smallest sphere around both.
    pub fn union(self, other: Sphere) -> Sphere {
        let d = [
            other.center[0] - self.center[0],
            other.center[1] - self.center[1],
            other.center[2] - self.center[2],
        ];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let (r0, r1) = (f64::from(self.radius), f64::from(other.radius));
        if dist + r1 <= r0 {
            return self;
        }
        if dist + r0 <= r1 {
            return other;
        }
        let radius = (dist + r0 + r1) / 2.0;
        // From this centre towards the other by how far the new radius reaches past this one.
        let t = (radius - r0) / dist;
        Sphere {
            center: [
                self.center[0] + d[0] * t,
                self.center[1] + d[1] * t,
                self.center[2] + d[2] * t,
            ],
            radius: radius as f32,
        }
    }
}

/// The spheres each spawn registered, by spawn key: shared with the spawned scenes, so a
/// [`crate::SceneInstance`] moves and despawns without the client at hand.
pub(crate) type Registry = Arc<Mutex<BTreeMap<u64, Vec<(AssetId, Sphere)>>>>;

static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

/// A spawned scene's hold on the textures it streams.
#[derive(Clone)]
pub(crate) struct StreamHold {
    key: u64,
    registry: Registry,
}

impl std::fmt::Debug for StreamHold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StreamHold({})", self.key)
    }
}

impl StreamHold {
    /// Replaces the spheres this spawn streams its textures over.
    pub fn set(&self, spheres: Vec<(AssetId, Sphere)>) {
        if let Ok(mut registry) = self.registry.lock() {
            registry.insert(self.key, spheres);
        }
    }

    /// Lets the textures go.
    pub fn release(&self) {
        if let Ok(mut registry) = self.registry.lock() {
            registry.remove(&self.key);
        }
    }
}

/// One streamed texture: what it uploads as, and the levels the streamer handed over.
struct Streamed {
    name: String,
    srgb: bool,
    options: TextureOptions,
    record: StreamedTexture,
    /// Levels `0..held.len()` as stored.
    held: Vec<Vec<u8>>,
    /// Levels of it on the GPU now: the tail is 1.
    uploaded: usize,
    /// The sphere and world size it streams over, when a spawn draws it.
    added: Option<(Sphere, f32)>,
}

/// Counters for tools and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextureStreamStats {
    /// Textures loaded at their tail, ready to stream.
    pub textures: usize,
    /// Of those, the ones a spawned scene draws, which the streamer holds.
    pub streaming: usize,
    /// Levels held over every streamed texture.
    pub resident_levels: usize,
    /// Uploads of a texture at a new level.
    pub uploads: u64,
    /// Levels that failed to read or upload; the texture stays at what it had.
    pub failures: u64,
}

/// The client's texture streamer. See the module docs.
pub(crate) struct TextureStreaming {
    streamer: LevelStreamer,
    textures: BTreeMap<AssetId, Streamed>,
    /// `(path, texture index)` of each streamed texture, for [`crate::Client::streamed_texture_level`].
    by_source: BTreeMap<(String, usize), AssetId>,
    registry: Registry,
    last_camera: Option<([f64; 3], f64)>,
    uploads: u64,
    failures: u64,
}

impl TextureStreaming {
    pub fn new(settings: StreamSettings) -> Self {
        Self {
            streamer: LevelStreamer::new(settings),
            textures: BTreeMap::new(),
            by_source: BTreeMap::new(),
            registry: Registry::default(),
            last_camera: None,
            uploads: 0,
            failures: 0,
        }
    }

    /// Keeps `texture` ready to stream: it was uploaded as `name` at its tail.
    pub fn insert(
        &mut self,
        source: (String, usize),
        name: String,
        srgb: bool,
        options: TextureOptions,
        texture: StreamedTexture,
    ) -> Option<AssetId> {
        let id = texture.id.filter(|_| texture.levels() > 1)?;
        self.by_source.insert(source, id);
        self.textures.entry(id).or_insert(Streamed {
            name,
            srgb,
            options,
            record: texture,
            held: Vec::new(),
            uploaded: 1,
            added: None,
        });
        Some(id)
    }

    /// A new hold for one spawn.
    pub fn hold(&self) -> StreamHold {
        StreamHold {
            key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            registry: Arc::clone(&self.registry),
        }
    }

    pub fn level(&self, path: &str, texture: usize) -> Option<LevelState> {
        let id = self.by_source.get(&(path.to_string(), texture))?;
        self.streamer.level_state(*id)
    }

    pub fn stats(&self) -> TextureStreamStats {
        TextureStreamStats {
            textures: self.textures.len(),
            streaming: self.textures.values().filter(|t| t.added.is_some()).count(),
            resident_levels: self.textures.values().map(|t| t.held.len()).sum(),
            uploads: self.uploads,
            failures: self.failures,
        }
    }

    /// One frame: the streamer follows the spawns and the camera, and each texture whose held
    /// levels changed uploads again. `time` is the client's clock in seconds.
    pub fn tick(
        &mut self,
        io: &Io,
        runtime: &mut MaterialRuntime,
        camera: WorldPos,
        view: StreamView,
        time: f64,
    ) {
        if self.textures.is_empty() {
            return;
        }
        self.follow_spawns(io);
        let position = [camera.0.x, camera.0.y, camera.0.z];
        let mut source = StreamSource::at(position);
        if let Some((last, at)) = self.last_camera {
            let dt = time - at;
            if dt > 0.0 {
                source.velocity = [0, 1, 2].map(|k| ((position[k] - last[k]) / dt) as f32);
            }
        }
        self.last_camera = Some((position, time));
        self.streamer.set_view(view);
        self.streamer.set_sources(&[source]);
        self.streamer.tick(io);
        for event in self.streamer.drain_events() {
            match event {
                LevelEvent::Ready { id, level, bytes } => {
                    if let Some(texture) = self.textures.get_mut(&id)
                        && usize::from(level) == texture.held.len()
                    {
                        texture.held.push(bytes);
                    }
                }
                LevelEvent::Dropped { id, level } => {
                    if let Some(texture) = self.textures.get_mut(&id) {
                        texture.held.truncate(usize::from(level));
                    }
                }
                LevelEvent::Failed { .. } => self.failures += 1,
            }
        }
        for texture in self.textures.values_mut() {
            let levels = texture.held.len().max(1);
            if levels == texture.uploaded {
                continue;
            }
            let image = if texture.held.len() <= 1 {
                Ok(texture.record.tail.clone())
            } else {
                CookedTexture::from_stream_levels(&texture.held)
            };
            let uploaded = image.map_err(|e| e.to_string()).and_then(|image| {
                let rgba = image.level_rgba8(0).map_err(|e| e.to_string())?;
                runtime
                    .upload_texture_with(
                        texture.name.clone(),
                        image.width,
                        image.height,
                        &rgba,
                        texture.srgb,
                        texture.options,
                    )
                    .map_err(|e| e.to_string())
            });
            match uploaded {
                Ok(_) => {
                    texture.uploaded = levels;
                    self.uploads += 1;
                }
                Err(_) => {
                    // Hold what is on the GPU; the levels it could not take go.
                    texture.held.truncate(texture.uploaded);
                    self.failures += 1;
                }
            }
        }
    }

    /// Adds, moves and removes the streamer's textures to match the spawns' spheres.
    fn follow_spawns(&mut self, io: &Io) {
        let mut wanted: BTreeMap<AssetId, (Sphere, f32)> = BTreeMap::new();
        if let Ok(registry) = self.registry.lock() {
            for (id, sphere) in registry.values().flatten() {
                let size = 2.0 * sphere.radius;
                wanted
                    .entry(*id)
                    .and_modify(|(union, world)| {
                        *union = union.union(*sphere);
                        *world = world.max(size);
                    })
                    .or_insert((*sphere, size));
            }
        }
        for (id, texture) in &mut self.textures {
            let want = wanted.get(id).copied();
            match (texture.added, want) {
                (None, None) => {}
                (Some(_), None) => {
                    self.streamer.remove(io, *id);
                    texture.added = None;
                }
                (Some((was, size)), Some((now, new_size)))
                    if was.radius == now.radius && size == new_size =>
                {
                    if was.center != now.center {
                        self.streamer.move_asset(*id, now.center);
                        texture.added = want;
                    }
                }
                (_, Some((sphere, size))) => {
                    let Some(asset) = texture.record.asset(sphere.center, sphere.radius, size)
                    else {
                        continue;
                    };
                    // Adding again drops what it held; its levels load again for the new sphere.
                    match self.streamer.add(io, asset) {
                        Ok(()) => texture.added = want,
                        Err(_) => self.failures += 1,
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sphere(x: f64, radius: f32) -> Sphere {
        Sphere {
            center: [x, 0.0, 0.0],
            radius,
        }
    }

    #[test]
    fn the_union_of_spheres_holds_both() {
        let u = sphere(0.0, 1.0).union(sphere(4.0, 1.0));
        assert_eq!(u.center, [2.0, 0.0, 0.0]);
        assert_eq!(u.radius, 3.0);
        // One inside the other is the larger.
        assert_eq!(sphere(0.0, 5.0).union(sphere(1.0, 1.0)), sphere(0.0, 5.0));
        assert_eq!(sphere(1.0, 1.0).union(sphere(0.0, 5.0)), sphere(0.0, 5.0));
        // Unequal sizes: the far edges are each side's.
        let u = sphere(0.0, 1.0).union(sphere(10.0, 3.0));
        assert_eq!(u.radius, 7.0);
        assert_eq!(u.center, [6.0, 0.0, 0.0]);
    }

    #[test]
    fn holds_register_and_release_their_spheres() {
        let streaming = TextureStreaming::new(StreamSettings::default());
        let (a, b) = (streaming.hold(), streaming.hold());
        let id = AssetId::from_bytes([7; 16]);
        a.set(vec![(id, sphere(0.0, 1.0))]);
        b.set(vec![(id, sphere(4.0, 1.0))]);
        assert_eq!(streaming.registry.lock().unwrap().len(), 2);
        a.release();
        let registry = streaming.registry.lock().unwrap();
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.values().next().unwrap()[0].1, sphere(4.0, 1.0));
    }
}
