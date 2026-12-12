//! Several places, one active, and a timed move between them (GAME-58).
//!
//! A game with outdoor areas and rooms keeps each as its own `P` (typically a
//! [`CollisionWorld`](euc_tilemap::CollisionWorld), the level's chunk cache and its ground and
//! scenery functions) instead of laying them side by side in one world. [`Places::go`] starts a
//! transition; [`Places::tick`] reports the switch once, at its midpoint, so the game moves the
//! player and the camera while the screen is darkest; [`Places::fade`] rises from 0 to 1 and
//! back to 0 over the transition, for a canvas grade or a dither dissolve. [`ExitZone`]s are
//! rectangles the game tests the player's position against.
//!
//! It runs on ticks and keeps no clock, so it is deterministic and safe in sim code. It knows
//! nothing of what a place holds: no renderer, iso or tilemap type is named here.

use euc_math::Vec2;
use serde::{Deserialize, Serialize};

/// The slack, in seconds, with which a transition's midpoint is reached, so a whole number of
/// fixed ticks that sums to the midpoint with rounding error still switches on that tick.
const MIDPOINT_SLACK: f32 = 1e-4;

/// A place in a [`Places`], by the order it was added: the first is `PlaceId(0)`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct PlaceId(pub u16);

/// The switch a transition made, reported once by [`Places::tick`] at its midpoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceChange {
    /// The place that was active.
    pub from: PlaceId,
    /// The place that is active now.
    pub to: PlaceId,
    /// Where the player arrives, when the transition was started by [`Places::take_exit`].
    pub arrive: Option<Vec2>,
}

/// A rectangle in a place that sends the player to another place: `min..=max` in the place's
/// metres, the place it leads to, and where the player arrives there. Keep `arrive` outside the
/// destination's own exit zones, or the player is sent straight back once the transition ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitZone {
    pub min: Vec2,
    pub max: Vec2,
    pub to: PlaceId,
    pub arrive: Vec2,
}

impl ExitZone {
    /// True when `pos` is inside the rectangle, edges included. A position that is not finite
    /// is in no zone.
    pub fn contains(&self, pos: Vec2) -> bool {
        pos.x >= self.min.x && pos.x <= self.max.x && pos.y >= self.min.y && pos.y <= self.max.y
    }

    /// The first of `zones` that holds `pos`, in slice order.
    pub fn find(zones: &[ExitZone], pos: Vec2) -> Option<&ExitZone> {
        zones.iter().find(|zone| zone.contains(pos))
    }
}

/// A transition in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: PlaceId,
    to: PlaceId,
    arrive: Option<Vec2>,
    secs: f32,
    elapsed: f32,
    switched: bool,
}

/// One `P` per place, the active one, and the transition under way, if any.
#[derive(Clone, Debug)]
pub struct Places<P> {
    places: Vec<P>,
    active: PlaceId,
    transition: Option<Transition>,
}

impl<P> Places<P> {
    /// A set holding `first`, which is active as `PlaceId(0)`. There is always an active place.
    pub fn new(first: P) -> Self {
        Self {
            places: vec![first],
            active: PlaceId(0),
            transition: None,
        }
    }

    /// Adds a place and returns its id, the next in order.
    ///
    /// # Panics
    ///
    /// When the set already holds 65,536 places, the most a [`PlaceId`] names.
    pub fn add(&mut self, place: P) -> PlaceId {
        let id = u16::try_from(self.places.len()).expect("a Places holds at most 65,536 places");
        self.places.push(place);
        PlaceId(id)
    }

    /// How many places the set holds (at least 1).
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Always false: a set holds its first place from [`Places::new`]. Here for clippy's sake.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The active place: the one the player is in. It changes at a transition's midpoint.
    pub fn active(&self) -> PlaceId {
        self.active
    }

    pub fn get(&self, id: PlaceId) -> Option<&P> {
        self.places.get(usize::from(id.0))
    }

    pub fn get_mut(&mut self, id: PlaceId) -> Option<&mut P> {
        self.places.get_mut(usize::from(id.0))
    }

    /// The active place's `P`.
    pub fn current(&self) -> &P {
        &self.places[usize::from(self.active.0)]
    }

    /// The active place's `P`, to change.
    pub fn current_mut(&mut self) -> &mut P {
        &mut self.places[usize::from(self.active.0)]
    }

    /// Every place with its id, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (PlaceId, &P)> + '_ {
        self.places
            .iter()
            .enumerate()
            .map(|(i, p)| (PlaceId(i as u16), p))
    }

    /// Starts a transition of `secs` seconds to `to`; the switch comes at its midpoint. True
    /// when it started. Nothing happens (false) when `to` is the active place, is not in the
    /// set, or a transition is already under way, so an exit zone tested every tick starts one
    /// transition only. A `secs` of 0, below or not finite switches at the next tick.
    pub fn go(&mut self, to: PlaceId, secs: f32) -> bool {
        self.start(to, secs, None)
    }

    /// [`Places::go`] through an exit zone: the [`PlaceChange`] carries the zone's `arrive`.
    pub fn take_exit(&mut self, exit: &ExitZone, secs: f32) -> bool {
        self.start(exit.to, secs, Some(exit.arrive))
    }

    fn start(&mut self, to: PlaceId, secs: f32, arrive: Option<Vec2>) -> bool {
        if self.transition.is_some() || to == self.active || self.get(to).is_none() {
            return false;
        }
        self.transition = Some(Transition {
            from: self.active,
            to,
            arrive,
            secs: if secs.is_finite() && secs > 0.0 {
                secs
            } else {
                0.0
            },
            elapsed: 0.0,
            switched: false,
        });
        true
    }

    /// True while a transition runs, from [`Places::go`] to the tick that ends it.
    pub fn is_moving(&self) -> bool {
        self.transition.is_some()
    }

    /// Advances the transition by `dt` seconds (negative or not finite counts as 0). Returns the
    /// switch on the tick that reaches the midpoint, once per transition; the active place
    /// changes on that tick. A `dt` longer than the transition switches and ends it at once.
    pub fn tick(&mut self, dt: f32) -> Option<PlaceChange> {
        let t = self.transition.as_mut()?;
        if dt.is_finite() && dt > 0.0 {
            t.elapsed += dt;
        }
        let mut change = None;
        if !t.switched && t.elapsed + MIDPOINT_SLACK >= 0.5 * t.secs {
            t.switched = true;
            change = Some(PlaceChange {
                from: t.from,
                to: t.to,
                arrive: t.arrive,
            });
        }
        let done = t.switched && t.elapsed + MIDPOINT_SLACK >= t.secs;
        if let Some(c) = change {
            self.active = c.to;
        }
        if done {
            self.transition = None;
        }
        change
    }

    /// How covered the screen is: 0 with no transition, rising to 1 at the midpoint and back to
    /// 0 at the end, linearly.
    pub fn fade(&self) -> f32 {
        match self.transition {
            Some(t) if t.secs > 0.0 => {
                let s = (t.elapsed / t.secs).clamp(0.0, 1.0);
                (1.0 - (2.0 * s - 1.0).abs()).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }
}
