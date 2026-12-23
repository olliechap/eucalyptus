//! Camera shake from gameplay events (GAME-30).
//!
//! The engine names no game event. A game registers, in [`ShakeTriggers`], a function per event
//! type that turns one event into a [`ShakeAt`]; `gameplay.camera_shake` reads last tick's events
//! of each registered type and starts their shakes on the rigs they name, at the
//! [`CameraClock`]'s time. The rigs draw them in `gameplay.camera`, or in
//! [`present_cameras`](crate::present_cameras) with per-frame presentation, as a function of the
//! clock alone, so 60 Hz and 240 Hz presents show the same shake at the same moment.
//!
//! [`ShakeTriggers::kick_on`] does the same for the view's kick as a gun fires (GAME-70): a game maps its shot
//! event, such as `WeaponFired`, to a [`KickAt`], and a rig whose `CameraFeel::kick` is on kicks.
//!
//! Shake is cosmetic: it writes only [`CameraRig`] and, through it, `CameraView`. The player's
//! scale and reduced motion come from [`ShakeSettings`]; without it shakes are drawn at scale 1.
//! Under [`FramePresentationPlugin`](crate::FramePresentationPlugin) the plugin's
//! [`ShakeSettingsFeed`] writes it: whoever applies the player's settings publishes into the feed
//! (a windowed client hands it to `Client::on_settings_applied`), and the next presented frame
//! draws at the new scale. A world without the plugin gets it from the game
//! (`ShakeSettings::from_resolved`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use euc_ecs::{Entity, Event, Resource, World};
use euc_reflect::settings::{Resolved, SettingValue};

use crate::camera::{CameraRig, Kick, Shake, ShakeSettings};
use crate::PlayerController;

/// The presentation clock shakes run on, seconds. `gameplay.camera` advances it by the tick, or
/// [`present_cameras`](crate::present_cameras) by the frame with per-frame presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraClock {
    pub now_s: f64,
}

impl Resource for CameraClock {}

/// A shake to start, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShakeAt {
    /// The rig's entity, or an entity rigs frame (a pawn); `None` shakes every rig.
    pub target: Option<Entity>,
    pub shake: Shake,
}

/// What one event starts on the rigs it names.
enum Start {
    Shake(ShakeAt),
    Kick(KickAt),
}

type Trigger = Box<dyn Fn(&World) -> Vec<Start> + Send + Sync>;

/// The game's mapping from its events to shakes, and to kicks of the view.
#[derive(Default)]
pub struct ShakeTriggers {
    triggers: Vec<Trigger>,
}

impl Resource for ShakeTriggers {}

impl ShakeTriggers {
    /// Each event of type `E` starts the shake `map` returns for it, if any.
    pub fn on<E: Event + Clone>(
        &mut self,
        map: impl Fn(&E) -> Option<ShakeAt> + Send + Sync + 'static,
    ) -> &mut Self {
        self.triggers.push(Box::new(move |world| {
            let events = world.read_events::<E>();
            events.iter().filter_map(&map).map(Start::Shake).collect()
        }));
        self
    }

    /// Each event of type `E`, usually a shot, gives the kick `map` returns for it, if any
    /// (GAME-70). A rig takes it when its
    /// [`CameraFeel::kick`](crate::camera::CameraFeel::kick) is on.
    pub fn kick_on<E: Event + Clone>(
        &mut self,
        map: impl Fn(&E) -> Option<KickAt> + Send + Sync + 'static,
    ) -> &mut Self {
        self.triggers.push(Box::new(move |world| {
            let events = world.read_events::<E>();
            events.iter().filter_map(&map).map(Start::Kick).collect()
        }));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }
}

/// A kick to give, and to whom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KickAt {
    /// The rig's entity, or an entity rigs frame (the pawn that fired); `None` kicks every rig.
    pub target: Option<Entity>,
    pub kick: Kick,
}

/// The screen's width over its height, which `CameraFeel::tall_screen` frames for (GAME-70). The
/// game writes it when its window is resized; without it no rig reframes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewAspect(pub f32);

impl Resource for ViewAspect {}

/// The time shakes are drawn at.
pub(crate) fn clock(world: &World) -> f64 {
    world.resource::<CameraClock>().map_or(0.0, |c| c.now_s)
}

/// Advances the presentation clock by `dt` seconds.
/// Inserts the clock once and writes it in place after, so a frame allocates nothing.
pub(crate) fn advance_clock(world: &mut World, dt: f32) {
    let step = f64::from(dt.max(0.0));
    match world.resource_mut::<CameraClock>() {
        Some(clock) => clock.now_s += step,
        None => world.insert_resource(CameraClock { now_s: step }),
    }
}

/// The player's shake settings as published last, for the frame driver to write into
/// [`ShakeSettings`] (GAME-52). A cheap handle: clones share one value. Publishing and reading
/// take no lock and allocate nothing, so a settings thread may publish while frames present.
///
/// Until something is published the driver leaves `ShakeSettings` alone, so a game that writes
/// the resource itself keeps working.
#[derive(Clone, Debug, Default)]
pub struct ShakeSettingsFeed {
    /// 0 when nothing was published; otherwise [`PUBLISHED`], the reduced-motion bit and the
    /// scale's `f32` bits.
    packed: Arc<AtomicU64>,
}

const PUBLISHED: u64 = 1 << 63;
const REDUCED_MOTION: u64 = 1 << 32;

impl ShakeSettingsFeed {
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes `settings`; the next presented frame draws shakes with them.
    pub fn publish(&self, settings: ShakeSettings) {
        let packed = PUBLISHED
            | if settings.reduced_motion {
                REDUCED_MOTION
            } else {
                0
            }
            | u64::from(settings.scale.to_bits());
        self.packed.store(packed, Ordering::Release);
    }

    /// Publishes the two settings read by key (`ShakeSettings::from_settings`). Its signature
    /// is a settings listener's: `move |get| feed.publish_from(get)`.
    pub fn publish_from(&self, get: &dyn Fn(&str) -> Option<SettingValue>) {
        self.publish(ShakeSettings::from_settings(get));
    }

    /// Publishes the two settings from resolved values.
    pub fn publish_resolved(&self, values: &Resolved) {
        self.publish(ShakeSettings::from_resolved(values));
    }

    /// The settings published last, or `None` before the first.
    pub fn latest(&self) -> Option<ShakeSettings> {
        unpack(self.packed.load(Ordering::Acquire))
    }

    pub(crate) fn packed(&self) -> u64 {
        self.packed.load(Ordering::Acquire)
    }
}

fn unpack(packed: u64) -> Option<ShakeSettings> {
    (packed & PUBLISHED != 0).then(|| ShakeSettings {
        scale: f32::from_bits(packed as u32),
        reduced_motion: packed & REDUCED_MOTION != 0,
    })
}

/// Writes a feed's value into the world when it changed since `seen`, the value last written.
/// Inserts the resource the first time and writes it in place after: no allocation per change.
pub(crate) fn apply_feed(world: &mut World, feed: &ShakeSettingsFeed, seen: &mut u64) {
    let packed = feed.packed();
    if packed == *seen {
        return;
    }
    *seen = packed;
    let Some(settings) = unpack(packed) else {
        return;
    };
    match world.resource_mut::<ShakeSettings>() {
        Some(current) => *current = settings,
        None => world.insert_resource(settings),
    }
}

/// The scale shakes are drawn at.
pub(crate) fn scale(world: &World) -> f32 {
    world
        .resource::<ShakeSettings>()
        .copied()
        .unwrap_or_default()
        .effective()
}

/// `gameplay.camera_shake`: starts the shakes and gives the kicks last tick's events map to.
// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
pub(crate) fn start_shakes(world: &mut World) {
    let starts = match world.resource::<ShakeTriggers>() {
        Some(t) if !t.is_empty() => t.triggers.iter().flat_map(|f| f(world)).collect::<Vec<_>>(),
        _ => return,
    };
    if starts.is_empty() {
        return;
    }
    let now = clock(world);
    let mut rigs = world.entities_with::<CameraRig>();
    rigs.sort_by_key(|e| e.to_bits());
    for rig_entity in rigs {
        let Some(rig) = world.get::<CameraRig>(rig_entity) else {
            continue;
        };
        let framed = rig.target.or_else(|| {
            world
                .get::<PlayerController>(rig_entity)
                .and_then(|c| c.pawn)
        });
        let hit = |target: Option<Entity>| match target {
            None => true,
            Some(t) => t == rig_entity || Some(t) == framed,
        };
        let hits: Vec<&Start> = starts
            .iter()
            .filter(|start| match start {
                Start::Shake(s) => hit(s.target),
                Start::Kick(k) => hit(k.target),
            })
            .collect();
        if hits.is_empty() {
            continue;
        }
        let mut rig = rig.clone();
        for start in hits {
            match start {
                Start::Shake(s) => rig.start_shake(s.shake, now),
                Start::Kick(k) => rig.kick(k.kick),
            }
        }
        let _ = world.insert(rig_entity, rig);
    }
}
