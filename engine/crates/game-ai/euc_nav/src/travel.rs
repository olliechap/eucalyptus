//! How a crowd agent moves off the mesh: along a link, or falling from one.
//!
//! Climbs and ladders go up, over and down as separate legs, so a body never cuts through the
//! corner of a wall. Every other kind is a timed straight slide.

use euc_math::{Vec3, WorldPos};

use crate::{LinkId, NavLayer, NavLinkKind, NavMesh, PolyRef, QueryFilter};

/// Legs shorter than this are left out.
const SHORT_M: f32 = 1e-3;
/// A link end this far above an agent is still level with it.
const LEVEL_M: f64 = 0.1;

/// The part of a link an agent is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkPhase {
    /// Straight from end to end: every kind but climbs and ladders.
    Slide,
    /// The last steps on the ground to the foot of the climb.
    Approach,
    /// Straight up.
    Up,
    /// Level, across the top.
    Over,
    /// Straight down.
    Down,
}

/// How an agent is moving along a link.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkMotion {
    pub link: LinkId,
    pub kind: NavLinkKind,
    pub phase: LinkPhase,
    /// The level direction to turn the body: at the wall while going up or down, so it turns
    /// round on the far side of a fence, and otherwise the way it is going. Zero when the link
    /// goes nowhere sideways.
    pub facing: Vec3,
    /// What is left of this phase, in metres.
    pub left_m: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Travel {
    Link(LinkTravel),
    Fall(Fall),
}

impl Travel {
    /// The polygon it comes down on, when that is known.
    pub fn landing(&self) -> Option<PolyRef> {
        match self {
            Self::Link(link) => link.land,
            Self::Fall(fall) => fall.poly,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LinkTravel {
    pub link: LinkId,
    pub kind: NavLinkKind,
    pub reverse: bool,
    /// The ends in the direction of travel.
    pub start: WorldPos,
    pub to: WorldPos,
    /// The polygon it lands on, for an agent that has no corridor to say so.
    pub land: Option<PolyRef>,
    pub way: LinkWay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Leg {
    phase: LinkPhase,
    to: WorldPos,
    length: f32,
    facing: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LinkWay {
    Slide {
        from: WorldPos,
        t: f32,
        duration: f32,
    },
    /// The legs in order, and the one it is on.
    Upright { legs: [Option<Leg>; 4], at: usize },
}

/// How fast an agent goes on an upright link.
pub(crate) struct ClimbSpeeds {
    pub walk: f32,
    /// The kind's pace, up and down.
    pub pace: f32,
    pub settle_s: f32,
    /// The agent's own speed on every leg but the approach.
    pub set: Option<f32>,
}

impl ClimbSpeeds {
    fn on(&self, leg: &Leg) -> f32 {
        match (leg.phase, self.set) {
            (LinkPhase::Approach, _) => self.walk,
            (_, Some(v)) => v,
            (LinkPhase::Over, None) => leg.length / (leg.length / self.walk + self.settle_s),
            _ => self.pace,
        }
    }
}

fn level(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

fn at_height(p: WorldPos, y: f64) -> WorldPos {
    let mut p = p;
    p.0.y = y;
    p
}

impl LinkWay {
    pub fn slide(from: WorldPos, duration: f32) -> Self {
        Self::Slide {
            from,
            t: 0.0,
            duration,
        }
    }

    /// From `pos`, near `start`, up to `lip` above the higher end, across, and down to `to`. An
    /// agent that stands to one side climbs there, up to `aside` metres off, so that a crowd
    /// spreads a little along the wall; it comes in over the top.
    pub fn upright(pos: WorldPos, start: WorldPos, to: WorldPos, lip: f32, aside: f32) -> Self {
        let dir = level(to.relative_to(start)).normalize_or_zero();
        let side = Vec3::new(-dir.z, 0.0, dir.x);
        let off = pos.relative_to(start).dot(side).clamp(-aside, aside);
        let foot = start.offset(side * off);
        let top = start.0.y.max(to.0.y) + f64::from(lip);
        let mut legs = [None; 4];
        let (mut n, mut from) = (0, pos);
        for (phase, to, facing) in [
            (LinkPhase::Approach, foot, dir),
            (LinkPhase::Up, at_height(foot, top), dir),
            (LinkPhase::Over, at_height(to, top), dir),
            (LinkPhase::Down, to, -dir),
        ] {
            let d = to.relative_to(from);
            let length = d.length();
            if length < SHORT_M {
                continue;
            }
            let facing = match phase {
                LinkPhase::Approach | LinkPhase::Over => match level(d).normalize_or_zero() {
                    v if v == Vec3::ZERO => facing,
                    v => v,
                },
                _ => facing,
            };
            legs[n] = Some(Leg {
                phase,
                to,
                length,
                facing,
            });
            n += 1;
            from = to;
        }
        Self::Upright { legs, at: 0 }
    }
}

impl LinkTravel {
    /// Moves `pos` for `dt` seconds. True once it is at the far end.
    pub fn step(
        &mut self,
        pos: &mut WorldPos,
        vel: &mut Vec3,
        speeds: &ClimbSpeeds,
        dt: f32,
    ) -> bool {
        match &mut self.way {
            LinkWay::Slide { from, t, duration } => {
                *t += dt;
                let f = (*t / *duration).min(1.0);
                let d = self.to.relative_to(*from);
                *pos = from.offset(d * f);
                *vel = d * (1.0 / *duration);
                f >= 1.0
            }
            LinkWay::Upright { legs, at } => {
                let before = *pos;
                let mut time = dt;
                while let Some(leg) = legs.get(*at).copied().flatten() {
                    let speed = speeds.on(&leg);
                    let d = leg.to.relative_to(*pos);
                    let left = d.length();
                    if left > speed * time {
                        if left > 0.0 {
                            *pos = pos.offset(d * (speed * time / left));
                        }
                        *vel = pos.relative_to(before) * (1.0 / dt);
                        return false;
                    }
                    // What is left of the step goes into the next leg.
                    if speed > 0.0 {
                        time -= left / speed;
                    }
                    *pos = leg.to;
                    *at += 1;
                }
                true
            }
        }
    }

    pub fn motion(&self, pos: WorldPos) -> LinkMotion {
        let (phase, to, facing) = match &self.way {
            LinkWay::Upright { legs, at } => match legs.get(*at).copied().flatten() {
                Some(leg) => (leg.phase, leg.to, leg.facing),
                None => (LinkPhase::Over, self.to, Vec3::ZERO),
            },
            LinkWay::Slide { from, .. } => {
                let dir = level(self.to.relative_to(*from)).normalize_or_zero();
                (LinkPhase::Slide, self.to, dir)
            }
        };
        LinkMotion {
            link: self.link,
            kind: self.kind,
            phase,
            facing,
            left_m: to.distance(pos) as f32,
        }
    }

    /// Kinds that cross open air, where there may be floor below.
    pub fn open_air(&self) -> bool {
        matches!(self.kind, NavLinkKind::Jump | NavLinkKind::Custom(_))
    }

    /// The end of the link an agent knocked off at `pos` falls to, then the other. The mesh
    /// under a wall's top is the room behind it as often as not, so a climber only ever falls to
    /// an end.
    pub fn falls_to(&self, pos: WorldPos, push: Vec3) -> (WorldPos, WorldPos) {
        let (near, far) = (self.start, self.to);
        let phase = self.motion(pos).phase;
        let across = push.dot(level(far.relative_to(near)));
        let far_first = match phase {
            LinkPhase::Approach | LinkPhase::Up => false,
            LinkPhase::Down => true,
            LinkPhase::Over if across != 0.0 => across > 0.0,
            _ => {
                let d = |end: WorldPos| level(end.relative_to(pos)).length();
                d(far) < d(near)
            }
        };
        let (first, second) = if far_first { (far, near) } else { (near, far) };
        let above = |end: WorldPos| end.0.y > pos.0.y + LEVEL_M;
        if above(first) && !above(second) {
            (second, first)
        } else {
            (first, second)
        }
    }
}

/// A fall from a link onto the mesh below.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fall {
    /// The mesh point it is above, and its polygon.
    ground: WorldPos,
    poly: Option<PolyRef>,
    /// How far to the side of `ground` it still is. It comes clear of the wall it was on before
    /// it falls.
    clear: Vec3,
    from_y: f64,
    /// Height above `from_y`, below zero as it falls.
    drop: f32,
    down_mps: f32,
    push: Vec3,
}

pub(crate) struct Landing {
    pub poly: Option<PolyRef>,
    pub fell_m: f32,
    pub speed_mps: f32,
}

impl Fall {
    pub fn new(pos: WorldPos, poly: PolyRef, ground: WorldPos, push: Vec3) -> Self {
        Self {
            ground,
            poly: Some(poly),
            clear: level(pos.relative_to(ground)),
            from_y: pos.0.y,
            drop: 0.0,
            down_mps: (-push.y).max(0.0),
            push: level(push),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        mesh: &NavMesh,
        layer: NavLayer,
        filter: &QueryFilter,
        extents: Vec3,
        (walk, gravity): (f32, f32),
        dt: f32,
        pos: &mut WorldPos,
        vel: &mut Vec3,
    ) -> Option<Landing> {
        let before = *pos;
        let gravity = if gravity.is_finite() && gravity > 0.0 {
            gravity
        } else {
            9.81
        };
        let mut time = dt;
        let aside = self.clear.length();
        if aside > 0.0 {
            let speed = walk.max(self.push.length()).max(1.0);
            let moved = (speed * time).min(aside);
            self.clear *= 1.0 - moved / aside;
            time -= moved / speed;
            if moved >= aside {
                self.clear = Vec3::ZERO;
            }
        }
        if self.clear == Vec3::ZERO && time > 0.0 {
            if self.poly.is_none_or(|p| !mesh.is_valid(p)) {
                self.poly = mesh
                    .nearest_poly(layer, self.ground, extents, filter)
                    .map(|(p, _)| p);
            }
            if self.push != Vec3::ZERO
                && let Some(poly) = self.poly
                && let Ok((p, at, _)) = mesh.move_along_surface(
                    poly,
                    self.ground,
                    self.ground.offset(self.push * time),
                    filter,
                )
            {
                (self.poly, self.ground) = (Some(p), at);
            }
            self.drop -= self.down_mps * time + 0.5 * gravity * time * time;
            self.down_mps += gravity * time;
        }
        let y = self.from_y + f64::from(self.drop);
        if self.clear == Vec3::ZERO && y <= self.ground.0.y {
            *pos = self.ground;
            // The speed at the ground, not at the end of the step that passed it.
            let past = (self.ground.0.y - y) as f32;
            let v = self.down_mps;
            return Some(Landing {
                poly: self.poly,
                fell_m: (self.from_y - self.ground.0.y).max(0.0) as f32,
                speed_mps: (v * v - 2.0 * gravity * past).max(0.0).sqrt(),
            });
        }
        *pos = at_height(self.ground, y).offset(self.clear);
        *vel = pos.relative_to(before) * (1.0 / dt);
        None
    }
}
