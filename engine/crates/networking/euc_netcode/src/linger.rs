//! Afterimages: a remote proxy that despawns is drawn until render time reaches its despawn
//! (NETC-46).
//!
//! The server despawns a projectile at its impact tick; the client's proxy goes when that
//! despawn arrives, a delay ahead of render time, so without help the projectile vanishes
//! mid-flight. For a type the game opts in ([`crate::Prediction::linger`]), netcode moves the
//! proxy's [`InterpolationBuffer`], `WorldTransform` and `VisualOffset` onto a new local entity,
//! the afterimage, tagged [`Lingering`]. The sampler draws it like any remote entity until render
//! time reaches the despawn tick; then netcode despawns it.
//!
//! An afterimage is a picture, never a live entity: it has no `NetEntity` mapping, no replicated
//! or gameplay component, no body and no collider, so no gameplay query, relevancy or lag
//! compensation finds it. Only the draw components the game names
//! ([`crate::Prediction::linger_carry`]) come with it. Its life is bounded: its end is at most
//! the largest class delay past render time when it spawned, at most [`MAX_AFTERIMAGES`] exist
//! (the oldest goes first, counted), and every one goes on a resync and when the client has no
//! connection; a game unloading its level calls [`clear_afterimages`].
//!
//! **One cue.** Each opted-in remote proxy that despawns yields exactly one [`RenderDespawn`] in
//! the [`Afterimages`] inbox, at render time: when its afterimage ends, or at once when render
//! time is already past the despawn (nothing is spawned then) or the cap ends it early. A game
//! plays its impact or despawn effect from that inbox, never from the proxy's despawn. Clearing
//! (resync, disconnect, unload) yields none.

use std::collections::VecDeque;

use euc_ecs::{Component, Entity, Resource, World};
use euc_physics::{VisualOffset, WorldTransform};

use crate::interp::{Drawn, Interpolated, InterpolationBuffer, InterpolationClock};
use crate::smooth::{compose, NetVisualOffset};
use crate::spawn::Unspawned;
use crate::Predicted;

/// At most this many afterimages exist at once; a new one past it ends the oldest at once.
pub const MAX_AFTERIMAGES: usize = 64;

/// At most this many [`RenderDespawn`]s wait in the inbox; past it the oldest is dropped,
/// counted.
pub const RENDER_DESPAWN_INBOX_CAP: usize = 64;

/// A local afterimage of a despawned remote proxy, drawn until render time reaches
/// `until_tick` (a server tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lingering {
    pub until_tick: u64,
}

impl Component for Lingering {}

/// An opted-in remote proxy's despawn, reached at render time: the one point a game plays its
/// impact or despawn cue from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderDespawn {
    /// The interpolated type the proxy was drawn with.
    pub component: &'static str,
    /// The server tick it despawned at.
    pub tick: u64,
    /// Where it was last drawn.
    pub drawn: WorldTransform,
}

/// Counts for tools and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AfterimageStats {
    pub spawned: u64,
    /// Despawns whose tick render time had already reached: nothing was spawned.
    pub not_needed: u64,
    /// Afterimages that ran to their end.
    pub ended: u64,
    /// Afterimages the cap ended early.
    pub over_cap: u64,
    /// Afterimages removed on a resync, a lost connection or an unload.
    pub cleared: u64,
    /// Render despawns the inbox dropped, full.
    pub cues_dropped: u64,
}

pub(crate) type LingerFn = fn(&mut World, Entity, u64) -> bool;
pub(crate) type CarryFn = fn(&mut World, Entity, Entity);

/// The client's afterimages and their render-time despawns (a resource the client plugin
/// inserts).
pub struct Afterimages {
    /// The opted-in types' afterimage builders and the draw components they carry.
    types: Vec<LingerFn>,
    carried: Vec<CarryFn>,
    /// The largest delay multiplier any interpolated type has: an afterimage's end is at most
    /// `delay × that` past render time.
    max_delay_multiplier: f32,
    /// Live afterimages, oldest first: entity, until tick, component, despawn tick.
    live: VecDeque<(Entity, u64, &'static str, u64)>,
    ended: VecDeque<RenderDespawn>,
    stats: AfterimageStats,
}

impl Resource for Afterimages {}

impl Afterimages {
    pub(crate) fn new(types: Vec<LingerFn>, carried: Vec<CarryFn>, max_multiplier: f32) -> Self {
        Self {
            types,
            carried,
            max_delay_multiplier: max_multiplier.max(1.0),
            live: VecDeque::with_capacity(MAX_AFTERIMAGES),
            ended: VecDeque::with_capacity(RENDER_DESPAWN_INBOX_CAP),
            stats: AfterimageStats::default(),
        }
    }

    /// Afterimages alive now.
    pub fn len(&self) -> usize {
        self.live.len()
    }

    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    pub fn stats(&self) -> AfterimageStats {
        self.stats
    }

    /// Takes the render despawns waiting, oldest first: one per opted-in proxy despawn.
    pub fn drain_despawns(&mut self) -> impl Iterator<Item = RenderDespawn> + '_ {
        self.ended.drain(..)
    }

    fn cue(&mut self, d: RenderDespawn) {
        if self.ended.len() == RENDER_DESPAWN_INBOX_CAP {
            self.ended.pop_front();
            self.stats.cues_dropped += 1;
        }
        self.ended.push_back(d);
    }
}

/// Where `e` is drawn: its `WorldTransform` with its `VisualOffset` on top.
fn drawn_at(world: &World, e: Entity) -> Option<WorldTransform> {
    let wt = *world.get::<WorldTransform>(e)?;
    let Some(off) = world.get::<VisualOffset>(e) else {
        return Some(wt);
    };
    let p = wt.position.0;
    Some(WorldTransform {
        position: euc_math::WorldPos(euc_math::DVec3::new(
            p.x + f64::from(off.translation.x),
            p.y + f64::from(off.translation.y),
            p.z + f64::from(off.translation.z),
        )),
        rotation: compose(wt.rotation, off.rotation),
    })
}

/// Called by both netcode sinks when replication says a proxy went (`SinkRemoval::Despawned`),
/// before anything is taken off it: each opted-in type gets a look, and the first that draws
/// the entity makes its afterimage. Allocates only when one is spawned.
pub fn on_despawned(world: &mut World, entity: Entity, tick: u64) {
    let n = world.resource::<Afterimages>().map_or(0, |a| a.types.len());
    for k in 0..n {
        let Some(f) = world.resource::<Afterimages>().map(|a| a.types[k]) else {
            return;
        };
        if f(world, entity, tick) {
            return;
        }
    }
}

/// [`LingerFn`] for `T`: whether `entity` was a remote proxy drawn with `T` (then its despawn
/// is handled: an afterimage, or its cue at once).
pub(crate) fn linger<T: Interpolated>(world: &mut World, entity: Entity, tick: u64) -> bool {
    // A predicted entity is the client's own: its despawn is already on its timeline.
    if world.get::<InterpolationBuffer<T>>(entity).is_none()
        || world.get::<Predicted>(entity).is_some()
        || world.get::<Unspawned>(entity).is_some()
        || world.get::<Lingering>(entity).is_some()
    {
        return false;
    }
    let Some(drawn) = drawn_at(world, entity) else {
        return false;
    };
    let cue = RenderDespawn {
        component: T::NAME,
        tick,
        drawn,
    };
    let clock = world
        .resource::<InterpolationClock>()
        .and_then(|c| c.render_tick().map(|r| (r, c.delay_ticks())));
    let Some(images) = world.resource_mut::<Afterimages>() else {
        return false;
    };
    let Some((render, delay)) = clock else {
        images.stats.not_needed += 1;
        images.cue(cue);
        return true;
    };
    if render >= tick as f64 {
        images.stats.not_needed += 1;
        images.cue(cue);
        return true;
    }
    // At most the largest class delay past now: render time reaches any despawn by then.
    let bound = (render + delay * f64::from(images.max_delay_multiplier)).ceil();
    let until = tick.min(bound.max(0.0) as u64);
    let carried = images.carried.clone();
    // Copied, then taken off the proxy: the sink's own removal finds nothing left to drop.
    let Some(buffer) = world.get::<InterpolationBuffer<T>>(entity).cloned() else {
        return false;
    };
    let _ = world.remove::<InterpolationBuffer<T>>(entity);
    let wt = world.get::<WorldTransform>(entity).copied();
    let offset = world.get::<VisualOffset>(entity).copied();
    let net = world.get::<NetVisualOffset>(entity).copied();
    let shown = world.get::<Drawn<T>>(entity).cloned();
    let image = world.spawn();
    let _ = world.insert(image, buffer);
    let _ = world.insert(image, Lingering { until_tick: until });
    if let Some(wt) = wt {
        let _ = world.insert(image, wt);
    }
    if let Some(v) = offset {
        let _ = world.insert(image, v);
    }
    if let Some(v) = net {
        let _ = world.insert(image, v);
    }
    if let Some(v) = shown {
        let _ = world.insert(image, v);
    }
    for f in carried {
        f(world, entity, image);
    }
    let mut over = None;
    if let Some(images) = world.resource_mut::<Afterimages>() {
        if images.live.len() >= MAX_AFTERIMAGES {
            over = images.live.pop_front();
        }
        images.live.push_back((image, until, T::NAME, tick));
        images.stats.spawned += 1;
    }
    if let Some((old, _, component, tick)) = over {
        end(world, old, component, tick);
        if let Some(images) = world.resource_mut::<Afterimages>() {
            images.stats.over_cap += 1;
        }
    }
    true
}

/// [`CarryFn`] for a draw component `C`: copied from the proxy onto its afterimage.
pub(crate) fn carry<C: Component + Clone>(world: &mut World, from: Entity, to: Entity) {
    if let Some(v) = world.get::<C>(from).cloned() {
        let _ = world.insert(to, v);
    }
}

/// Despawns afterimage `e`, with its cue.
fn end(world: &mut World, e: Entity, component: &'static str, tick: u64) {
    let drawn = drawn_at(world, e);
    let _ = world.despawn(e);
    if let (Some(drawn), Some(images)) = (drawn, world.resource_mut::<Afterimages>()) {
        images.cue(RenderDespawn {
            component,
            tick,
            drawn,
        });
    }
}

/// Ends every afterimage render time has reached, after the frame's samplers drew them.
/// Allocates nothing.
pub(crate) fn end_due(world: &mut World, render_tick: f64) {
    loop {
        let due = world.resource_mut::<Afterimages>().and_then(|images| {
            let k = images
                .live
                .iter()
                .position(|&(_, until, _, _)| until as f64 <= render_tick)?;
            images.stats.ended += 1;
            images.live.remove(k)
        });
        let Some((e, _, component, tick)) = due else {
            return;
        };
        end(world, e, component, tick);
    }
}

/// Removes every afterimage, with no cue: a resync, a lost connection, or a game unloading its
/// level.
pub fn clear_afterimages(world: &mut World) {
    loop {
        let next = world.resource_mut::<Afterimages>().and_then(|images| {
            let e = images.live.pop_front()?;
            images.stats.cleared += 1;
            Some(e.0)
        });
        let Some(e) = next else {
            return;
        };
        let _ = world.despawn(e);
    }
}
