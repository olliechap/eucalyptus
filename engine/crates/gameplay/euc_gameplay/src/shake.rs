//! Camera shake from gameplay events (GAME-30).
//!
//! The engine names no game event. A game registers, in [`ShakeTriggers`], a function per event
//! type that turns one event into a [`ShakeAt`]; `gameplay.camera_shake` reads last tick's events
//! of each registered type and starts their shakes on the rigs they name, at the
//! [`CameraClock`]'s time. The rigs draw them in `gameplay.camera`, or in
//! [`present_cameras`](crate::present_cameras) with per-frame presentation, as a function of the
//! clock alone, so 60 Hz and 240 Hz presents show the same shake at the same moment.
//!
//! Shake is cosmetic: it writes only [`CameraRig`] and, through it, `CameraView`. The player's
//! scale and reduced motion come from [`ShakeSettings`], which a game puts in the world from its
//! resolved settings (`ShakeSettings::from_resolved`); without it shakes are drawn at scale 1.

use euc_ecs::{Entity, Event, Resource, World};

use crate::camera::{CameraRig, Shake, ShakeSettings};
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

type Trigger = Box<dyn Fn(&World) -> Vec<ShakeAt> + Send + Sync>;

/// The game's mapping from its events to shakes.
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
            world.read_events::<E>().iter().filter_map(&map).collect()
        }));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }
}

/// The time shakes are drawn at.
pub(crate) fn clock(world: &World) -> f64 {
    world.resource::<CameraClock>().map_or(0.0, |c| c.now_s)
}

/// Advances the presentation clock by `dt` seconds.
pub(crate) fn advance_clock(world: &mut World, dt: f32) {
    let now = clock(world) + f64::from(dt.max(0.0));
    world.insert_resource(CameraClock { now_s: now });
}

/// The scale shakes are drawn at.
pub(crate) fn scale(world: &World) -> f32 {
    world
        .resource::<ShakeSettings>()
        .copied()
        .unwrap_or_default()
        .effective()
}

/// `gameplay.camera_shake`: starts the shakes last tick's events map to.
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
        let hits: Vec<Shake> = starts
            .iter()
            .filter(|s| match s.target {
                None => true,
                Some(t) => t == rig_entity || Some(t) == framed,
            })
            .map(|s| s.shake)
            .collect();
        if hits.is_empty() {
            continue;
        }
        let mut rig = rig.clone();
        for shake in hits {
            rig.start_shake(shake, now);
        }
        let _ = world.insert(rig_entity, rig);
    }
}
