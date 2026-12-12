//! Several places, one active, and a timed move between them (GAME-58, GAME-59).
//!
//! A game with outdoor areas and rooms keeps each as its own `P` (typically a
//! [`CollisionWorld`](euc_tilemap::CollisionWorld), the level's chunk cache and its ground and
//! scenery functions) instead of laying them side by side in one world. [`Places::go`] starts a
//! transition; [`Places::tick`] reports the switch once, at its midpoint, so the game moves the
//! player and the camera while the screen is darkest; [`Places::fade`] rises from 0 to 1 and
//! back to 0 over the transition, for a canvas grade or a dither dissolve. [`ExitZone`]s are
//! rectangles the game tests the player's position against.
//!
//! Beside a move (GAME-59): [`Places::set_active`] puts the player in a place at once (a loaded
//! save, a test), [`Places::go_to`] and [`Places::hop`] move within the active place too (a
//! teleport that lands in the same area), [`Places::fade_in`] fades the screen in with no move
//! (a first frame, the start of a day), and [`Places::cancel`] turns a move back before its
//! midpoint.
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

/// Where and how the player arrives from a transition, carried to its [`PlaceChange`]: a point
/// in the destination's metres, a facing, and a game's own tag. All are optional: the default
/// names no point, no facing and tag 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Arrival {
    /// Where the player arrives.
    pub at: Option<Vec2>,
    /// The heading the player arrives with, in radians from +x toward +y (as
    /// [`Dir8::from_heading`](crate::Dir8::from_heading) reads one).
    pub facing: Option<f32>,
    /// A game's own number for the move (a door's sound, a spawn rule); the engine only carries
    /// it.
    pub tag: u32,
}

impl Arrival {
    /// An arrival at `pos`, with no facing and tag 0.
    pub fn at(pos: Vec2) -> Self {
        Self {
            at: Some(pos),
            ..Self::default()
        }
    }

    /// This arrival with a facing, in radians from +x toward +y.
    pub fn facing(self, heading: f32) -> Self {
        Self {
            facing: Some(heading),
            ..self
        }
    }

    /// This arrival with a game's tag.
    pub fn tag(self, tag: u32) -> Self {
        Self { tag, ..self }
    }
}

impl From<&ExitZone> for Arrival {
    /// The zone's `arrive`, `facing` and `tag`.
    fn from(exit: &ExitZone) -> Self {
        Self {
            at: Some(exit.arrive),
            facing: exit.facing,
            tag: exit.tag,
        }
    }
}

/// The switch a transition made, reported once by [`Places::tick`] at its midpoint. `from` and
/// `to` are the same place for a hop ([`Places::hop`], or [`Places::go_to`] the active place).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceChange {
    /// The place that was active.
    pub from: PlaceId,
    /// The place that is active now.
    pub to: PlaceId,
    /// Where the player arrives, when the transition named a point ([`Places::take_exit`],
    /// [`Places::go_to`], [`Places::hop`]).
    pub arrive: Option<Vec2>,
    /// The heading the player arrives with, when the transition named one (an exit zone's
    /// `facing`, or an [`Arrival`]'s).
    pub facing: Option<f32>,
    /// The game's tag from the exit zone or [`Arrival`]; 0 when none was given.
    pub tag: u32,
}

impl PlaceChange {
    /// True for a move within one place: `from == to`.
    pub fn is_hop(&self) -> bool {
        self.from == self.to
    }
}

/// A rectangle in a place that sends the player to another place: `min..=max` in the place's
/// metres, the place it leads to, where the player arrives there, and optionally the heading
/// they arrive with and a game's tag, both carried to the [`PlaceChange`]. Keep `arrive` outside
/// the destination's own exit zones, or the player is sent straight back once the transition
/// ends. [`ExitZone::new`] leaves `facing` unset and `tag` 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExitZone {
    pub min: Vec2,
    pub max: Vec2,
    pub to: PlaceId,
    pub arrive: Vec2,
    /// The heading the player arrives with, in radians from +x toward +y; `None` keeps the
    /// player's own.
    pub facing: Option<f32>,
    /// A game's own number for this exit (which door, which sound); the engine only carries it.
    pub tag: u32,
}

impl ExitZone {
    /// A zone from `min` to `max` that leads to `to`, arriving at `arrive`, with no facing and
    /// tag 0.
    pub fn new(min: Vec2, max: Vec2, to: PlaceId, arrive: Vec2) -> Self {
        Self {
            min,
            max,
            to,
            arrive,
            facing: None,
            tag: 0,
        }
    }

    /// This zone with the heading the player arrives with, in radians from +x toward +y.
    pub fn with_facing(self, heading: f32) -> Self {
        Self {
            facing: Some(heading),
            ..self
        }
    }

    /// This zone with a game's tag.
    pub fn with_tag(self, tag: u32) -> Self {
        Self { tag, ..self }
    }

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

/// A transition in progress. A fade-in and a cancelled move are transitions already past their
/// switch (`switched` with `to == from`), so they only fade out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Transition {
    from: PlaceId,
    to: PlaceId,
    arrival: Arrival,
    secs: f32,
    elapsed: f32,
    switched: bool,
}

/// `secs` when positive and finite, else 0.
fn duration(secs: f32) -> f32 {
    if secs.is_finite() && secs > 0.0 {
        secs
    } else {
        0.0
    }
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
    /// set, or a transition (a fade-in included) is already under way, so an exit zone tested
    /// every tick starts one transition only. A `secs` of 0, below or not finite switches at the
    /// next tick.
    pub fn go(&mut self, to: PlaceId, secs: f32) -> bool {
        to != self.active && self.start(to, secs, Arrival::default())
    }

    /// [`Places::go`] through an exit zone: the [`PlaceChange`] carries the zone's `arrive`,
    /// `facing` and `tag`. Like `go`, it refuses a zone that leads to the active place; take such
    /// a zone with `go_to(exit.to, secs, exit.into())`.
    pub fn take_exit(&mut self, exit: &ExitZone, secs: f32) -> bool {
        exit.to != self.active && self.start(exit.to, secs, Arrival::from(exit))
    }

    /// [`Places::go`] with an [`Arrival`] the [`PlaceChange`] carries, and `to` may be the active
    /// place: a hop within it, which still fades and still reports a change (`from == to`) at
    /// its midpoint, where the game moves the player. False when `to` is not in the set or a
    /// transition is under way.
    pub fn go_to(&mut self, to: PlaceId, secs: f32, arrival: Arrival) -> bool {
        self.start(to, secs, arrival)
    }

    /// A hop within the active place to `arrive`: [`Places::go_to`] the active place.
    pub fn hop(&mut self, secs: f32, arrive: Vec2) -> bool {
        self.go_to(self.active, secs, Arrival::at(arrive))
    }

    fn start(&mut self, to: PlaceId, secs: f32, arrival: Arrival) -> bool {
        if self.transition.is_some() || self.get(to).is_none() {
            return false;
        }
        self.transition = Some(Transition {
            from: self.active,
            to,
            arrival,
            secs: duration(secs),
            elapsed: 0.0,
            switched: false,
        });
        true
    }

    /// Makes `id` the active place at once, with no transition and no [`PlaceChange`]: for a
    /// loaded save, waking up somewhere, or a test that puts the player somewhere. A transition
    /// under way (a fade-in included) is dropped: its switch never comes, and [`Places::fade`]
    /// is 0 from here. Follow it with [`Places::fade_in`] to fade the new place in. True when
    /// `id` is in the set (the active place included); otherwise false and nothing changes.
    pub fn set_active(&mut self, id: PlaceId) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.active = id;
        self.transition = None;
        true
    }

    /// Fades the screen in over `secs` seconds with no change of place: [`Places::fade`] falls
    /// from 1 to 0, for a first frame or the start of a day. [`Places::tick`] reports nothing
    /// for it. It counts as a transition: [`Places::is_moving`] is true until it ends, and a
    /// move cannot start meanwhile. False (and nothing happens) while a transition is under way.
    /// A `secs` of 0, below or not finite ends at the next tick.
    pub fn fade_in(&mut self, secs: f32) -> bool {
        if self.transition.is_some() {
            return false;
        }
        let secs = duration(secs);
        // The second half of a move to the active place, already switched.
        self.transition = Some(Transition {
            from: self.active,
            to: self.active,
            arrival: Arrival::default(),
            secs: 2.0 * secs,
            elapsed: secs,
            switched: true,
        });
        true
    }

    /// Cancels the move under way. Before its midpoint the move turns back: the screen fades
    /// back out over the time it has run so far, with no change of place and no
    /// [`PlaceChange`], and true is returned. From the midpoint on it is too late: the place has
    /// changed (the game has had its [`PlaceChange`]), the move runs on to its end, and false is
    /// returned. False too with no transition, for a fade-in, and for a move already cancelled.
    pub fn cancel(&mut self) -> bool {
        match &mut self.transition {
            Some(t) if !t.switched => {
                // Mirror the time run so far into the second half: the fade retraces its rise.
                t.elapsed = (t.secs - t.elapsed).max(0.0);
                t.switched = true;
                t.to = t.from;
                true
            }
            _ => false,
        }
    }

    /// True while a transition runs, from [`Places::go`] (or a hop, a fade-in or a cancelled
    /// move's fade back) to the tick that ends it.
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
                arrive: t.arrival.at,
                facing: t.arrival.facing,
                tag: t.arrival.tag,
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
    /// 0 at the end, linearly. A fade-in starts at 1; a cancelled move falls back from where it
    /// was.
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
