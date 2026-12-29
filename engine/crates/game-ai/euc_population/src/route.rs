//! Coarse routes for virtual agents (module spec, Virtual simulation: Routes; POP-03): the
//! router a caller supplies, and the shared cache the store keeps.

use std::collections::BTreeMap;

use euc_math::{DVec3, WorldPos};

use crate::{AgentKind, RouteId, SpawnTile};

/// One point of a coarse route and the time to reach it from the route's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoarsePoint {
    pub pos: WorldPos,
    /// Seconds from the route's start; rising along the route.
    pub t_s: f32,
}

/// How far a route is that is searched in parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutePart {
    There,
    NoWay,
    /// Ask again with the same trip in the next tick.
    GoesOn,
}

/// Plans coarse routes for virtual agents. Population does not pathfind (invariant 6): a router
/// asks navigation, as [`crate::LaneRouter`] does, or anything else a game has.
pub trait CoarseRouter {
    /// A route for `kind` from `from` to `to` into `out`, which is cleared first: at least two
    /// points, times rising from 0. False when there is none; the trip then goes direct.
    fn route(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool;

    /// As [`Self::route`], but may stop once `nodes` is used up. One that may stop must take from
    /// `nodes` what it used, or all that wait are served in one tick. The default does the whole
    /// route and leaves `nodes` alone, which is right as nobody waits then.
    fn route_part(
        &mut self,
        kind: AgentKind,
        from: WorldPos,
        to: WorldPos,
        nodes: &mut u32,
        out: &mut Vec<CoarsePoint>,
    ) -> RoutePart {
        let _ = nodes;
        if self.route(kind, from, to, out) {
            RoutePart::There
        } else {
            RoutePart::NoWay
        }
    }
}

/// A router with no routes: every trip goes direct, at the modelled speed.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRouter;

impl CoarseRouter for NoRouter {
    fn route(
        &mut self,
        _: AgentKind,
        _: WorldPos,
        _: WorldPos,
        out: &mut Vec<CoarsePoint>,
    ) -> bool {
        out.clear();
        false
    }
}

/// Agents of one kind going from one spawn tile to another share a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RouteKey {
    pub kind: AgentKind,
    pub from: SpawnTile,
    pub to: SpawnTile,
}

#[derive(Clone, Debug, Default)]
struct Entry {
    key: Option<RouteKey>,
    points: Vec<CoarsePoint>,
    refs: u32,
}

/// Routes in use, by (kind, origin tile, destination tile), counted by the agents on them. A
/// route nobody uses is freed and its slot (and vector) reused.
#[derive(Clone, Debug, Default)]
pub struct RouteCache {
    entries: Vec<Entry>,
    free: Vec<u32>,
    by_key: BTreeMap<RouteKey, u32>,
}

impl RouteCache {
    /// Routes in use.
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    /// The route's points, while some agent uses it.
    pub fn points(&self, id: RouteId) -> Option<&[CoarsePoint]> {
        self.entries
            .get(id.0 as usize)
            .filter(|e| e.key.is_some())
            .map(|e| e.points.as_slice())
    }

    /// Agents on the route.
    pub fn refs(&self, id: RouteId) -> u32 {
        self.entries.get(id.0 as usize).map_or(0, |e| e.refs)
    }

    /// Seconds from the route's start to its end.
    pub fn duration_s(&self, id: RouteId) -> f32 {
        self.points(id)
            .and_then(|p| p.last())
            .map_or(0.0, |p| p.t_s)
    }

    pub(crate) fn find(&self, key: &RouteKey) -> Option<RouteId> {
        self.by_key.get(key).map(|&slot| RouteId(slot))
    }

    /// Builds the route for `key` with `router`, or a part of it, and once it is there caches it
    /// with no references. [`RoutePart::NoWay`] when the router has none or gives points that are
    /// not a route.
    pub(crate) fn build_part(
        &mut self,
        key: RouteKey,
        from: WorldPos,
        to: WorldPos,
        nodes: &mut u32,
        router: &mut impl CoarseRouter,
    ) -> Result<RouteId, RoutePart> {
        let slot = match self.free.pop() {
            Some(slot) => slot,
            None => {
                self.entries.push(Entry::default());
                (self.entries.len() - 1) as u32
            }
        };
        let entry = &mut self.entries[slot as usize];
        let mut part = router.route_part(key.kind, from, to, nodes, &mut entry.points);
        if part == RoutePart::There && !clean(&mut entry.points) {
            part = RoutePart::NoWay;
        }
        if part != RoutePart::There {
            entry.points.clear();
            self.free.push(slot);
            return Err(part);
        }
        entry.key = Some(key);
        entry.refs = 0;
        self.by_key.insert(key, slot);
        Ok(RouteId(slot))
    }

    pub(crate) fn acquire(&mut self, id: RouteId) {
        if let Some(e) = self.entries.get_mut(id.0 as usize) {
            e.refs += 1;
        }
    }

    pub(crate) fn release(&mut self, id: RouteId) {
        let Some(e) = self.entries.get_mut(id.0 as usize) else {
            return;
        };
        e.refs = e.refs.saturating_sub(1);
        if e.refs == 0
            && let Some(key) = e.key.take()
        {
            self.by_key.remove(&key);
            e.points.clear();
            self.free.push(id.0);
        }
    }
}

/// A route must have two points, finite positions and times, and times that do not fall; the
/// times are moved to start at 0.
fn clean(points: &mut [CoarsePoint]) -> bool {
    if points.len() < 2 {
        return false;
    }
    let t0 = points[0].t_s;
    let mut last = t0;
    for p in points.iter() {
        let finite = p.pos.0.x.is_finite() && p.pos.0.y.is_finite() && p.pos.0.z.is_finite();
        if !finite || !p.t_s.is_finite() || p.t_s < last {
            return false;
        }
        last = p.t_s;
    }
    for p in points.iter_mut() {
        p.t_s -= t0;
    }
    true
}

/// The point `t_s` seconds along `points`, clamped to its ends.
pub(crate) fn point_at_time(points: &[CoarsePoint], t_s: f64) -> WorldPos {
    let Some(last) = points.last() else {
        return WorldPos::ORIGIN;
    };
    if t_s <= 0.0 {
        return points[0].pos;
    }
    if t_s >= f64::from(last.t_s) {
        return last.pos;
    }
    let i = points.partition_point(|p| f64::from(p.t_s) <= t_s).max(1) - 1;
    let (a, b) = (points[i], points[i + 1]);
    let span = f64::from(b.t_s - a.t_s);
    let f = if span > 0.0 {
        ((t_s - f64::from(a.t_s)) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    lerp(a.pos, b.pos, f)
}

pub(crate) fn lerp(a: WorldPos, b: WorldPos, f: f64) -> WorldPos {
    let (a, b) = (a.0, b.0);
    WorldPos(DVec3::new(
        a.x + (b.x - a.x) * f,
        a.y + (b.y - a.y) * f,
        a.z + (b.z - a.z) * f,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    impl RouteCache {
        pub(crate) fn build(
            &mut self,
            key: RouteKey,
            from: WorldPos,
            to: WorldPos,
            router: &mut impl CoarseRouter,
        ) -> Option<RouteId> {
            self.build_part(key, from, to, &mut 0, router).ok()
        }
    }

    struct Straight(u32);

    impl CoarseRouter for Straight {
        fn route(
            &mut self,
            _: AgentKind,
            from: WorldPos,
            to: WorldPos,
            out: &mut Vec<CoarsePoint>,
        ) -> bool {
            self.0 += 1;
            out.clear();
            out.push(CoarsePoint {
                pos: from,
                t_s: 5.0,
            });
            out.push(CoarsePoint { pos: to, t_s: 15.0 });
            true
        }
    }

    fn at(x: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, 0.0))
    }

    fn key(to: u32) -> RouteKey {
        RouteKey {
            kind: AgentKind::Vehicle,
            from: SpawnTile { z: 0, x: 0 },
            to: SpawnTile { z: 0, x: to },
        }
    }

    #[test]
    fn routes_are_shared_by_key_and_freed_when_unused() {
        let mut cache = RouteCache::default();
        let mut router = Straight(0);
        let a = cache
            .build(key(1), at(0.0), at(100.0), &mut router)
            .unwrap();
        assert_eq!(cache.find(&key(1)), Some(a));
        assert_eq!(cache.find(&key(2)), None);
        // Times start at 0.
        assert_eq!(cache.duration_s(a), 10.0);
        assert_eq!(point_at_time(cache.points(a).unwrap(), 5.0), at(50.0));
        cache.acquire(a);
        cache.acquire(a);
        cache.release(a);
        assert_eq!(cache.len(), 1);
        cache.release(a);
        assert!(cache.is_empty());
        assert_eq!(cache.points(a), None);
        // The slot is reused for the next route.
        let b = cache.build(key(2), at(0.0), at(10.0), &mut router).unwrap();
        assert_eq!(b, a);
        cache.acquire(b);
        cache.release(b);
        assert!(cache.is_empty());
        // A router with no route caches nothing.
        assert_eq!(cache.build(key(3), at(0.0), at(1.0), &mut NoRouter), None);
        assert!(cache.is_empty());
    }

    #[test]
    fn bad_routes_are_refused() {
        let mut one = vec![CoarsePoint {
            pos: at(0.0),
            t_s: 0.0,
        }];
        assert!(!clean(&mut one));
        let mut falling = vec![
            CoarsePoint {
                pos: at(0.0),
                t_s: 2.0,
            },
            CoarsePoint {
                pos: at(1.0),
                t_s: 1.0,
            },
        ];
        assert!(!clean(&mut falling));
        let mut nan = vec![
            CoarsePoint {
                pos: at(0.0),
                t_s: 0.0,
            },
            CoarsePoint {
                pos: at(f64::NAN),
                t_s: 1.0,
            },
        ];
        assert!(!clean(&mut nan));
    }
}
