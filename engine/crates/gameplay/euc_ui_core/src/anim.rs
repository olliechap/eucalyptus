//! Style transitions (UI-08): when a restyle changes a property that the new style lists in
//! `transition`, the drawn value eases from where it was to the new one over the transition's
//! time. Layout always uses the target style; only painting sees the eased values.
//!
//! Keyframe animations (UI-42) play over them: each of an element's `animation` entries runs
//! the tracks of its `@keyframes`, from what the element would otherwise be painted with.

use crate::geom::Color;
use crate::style::{Animation, Easing, Style, Transition, TransitionProperty};

/// The properties that can ease, one at a time.
const PROPERTIES: [TransitionProperty; 6] = [
    TransitionProperty::Opacity,
    TransitionProperty::Transform,
    TransitionProperty::Color,
    TransitionProperty::Background,
    TransitionProperty::BorderColor,
    TransitionProperty::AccentColor,
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    Number(f32),
    Color(Color),
    Transform((f32, f32), f32),
}

fn get(style: &Style, property: TransitionProperty) -> Value {
    match property {
        TransitionProperty::Opacity => Value::Number(style.opacity),
        TransitionProperty::Transform => Value::Transform(style.translate, style.scale),
        TransitionProperty::Color => Value::Color(style.color),
        TransitionProperty::Background => Value::Color(style.background),
        TransitionProperty::BorderColor => Value::Color(style.border_color),
        TransitionProperty::AccentColor | TransitionProperty::All => Value::Color(style.accent),
    }
}

fn set(style: &mut Style, property: TransitionProperty, value: Value) {
    match (property, value) {
        (TransitionProperty::Opacity, Value::Number(v)) => style.opacity = v,
        (TransitionProperty::Transform, Value::Transform(t, s)) => {
            style.translate = t;
            style.scale = s;
        }
        (TransitionProperty::Color, Value::Color(c)) => style.color = c,
        (TransitionProperty::Background, Value::Color(c)) => style.background = c,
        (TransitionProperty::BorderColor, Value::Color(c)) => style.border_color = c,
        (TransitionProperty::AccentColor, Value::Color(c)) => style.accent = c,
        _ => {}
    }
}

fn lerp(from: Value, to: Value, k: f32) -> Value {
    let mix = |a: f32, b: f32| a + (b - a) * k;
    match (from, to) {
        (Value::Number(a), Value::Number(b)) => Value::Number(mix(a, b)),
        (Value::Color(a), Value::Color(b)) => Value::Color(Color::rgba(
            mix(a.r, b.r),
            mix(a.g, b.g),
            mix(a.b, b.b),
            mix(a.a, b.a),
        )),
        (Value::Transform(ta, sa), Value::Transform(tb, sb)) => {
            Value::Transform((mix(ta.0, tb.0), mix(ta.1, tb.1)), mix(sa, sb))
        }
        _ => to,
    }
}

/// One property easing on one node.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Anim {
    property: TransitionProperty,
    from: Value,
    to: Value,
    elapsed: f32,
    transition: Transition,
}

impl Anim {
    fn value(&self) -> Value {
        let t = self.transition;
        let run = self.elapsed - t.delay;
        if run <= 0.0 {
            return self.from;
        }
        let k = if t.duration > 0.0 {
            t.easing.apply(run / t.duration)
        } else {
            1.0
        };
        lerp(self.from, self.to, k)
    }

    fn done(&self) -> bool {
        self.elapsed >= self.transition.delay + self.transition.duration
    }
}

/// Starts or drops transitions for a restyle from `old` to `new`, starting each from what was
/// drawn (`shown`). An unchanged property keeps any transition it has running. With
/// `reduced_motion` nothing eases.
pub(crate) fn restyled(
    old: &Style,
    shown: &Style,
    new: &Style,
    anims: &mut Vec<Anim>,
    reduced_motion: bool,
) {
    for property in PROPERTIES {
        let to = get(new, property);
        if get(old, property) == to {
            continue;
        }
        anims.retain(|a| a.property != property);
        if reduced_motion {
            continue;
        }
        let from = get(shown, property);
        if let Some(transition) = new.transition_for(property)
            && transition.duration + transition.delay > 0.0
            && from != to
        {
            anims.push(Anim {
                property,
                from,
                to,
                elapsed: 0.0,
                transition: *transition,
            });
        }
    }
}

/// The style to paint: the target with every running transition's current value, and the
/// keyframe animations over that.
pub(crate) fn shown(
    target: &Style,
    anims: &[Anim],
    playing: &[Playing],
    reduced_motion: bool,
) -> Style {
    let mut style = target.clone();
    for anim in anims {
        set(&mut style, anim.property, anim.value());
    }
    let base = (!playing.is_empty()).then(|| style.clone());
    if let Some(base) = base {
        for p in playing {
            p.apply(&base, &mut style, reduced_motion);
        }
    }
    style
}

/// One property of a `@keyframes`: its values in time order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PropertyTrack {
    pub(crate) property: TransitionProperty,
    /// The time (0 to 1), the value, and the curve to the next one when the keyframe sets it.
    stops: Vec<(f32, Value, Option<Easing>)>,
}

impl PropertyTrack {
    pub(crate) fn new(property: TransitionProperty) -> Self {
        Self {
            property,
            stops: Vec::new(),
        }
    }

    /// Adds `style`'s value at `at`, which is no earlier than any before; the same time again
    /// replaces it.
    pub(crate) fn set(&mut self, at: f32, style: &Style, easing: Option<Easing>) {
        if self.stops.last().is_some_and(|s| s.0 == at) {
            self.stops.pop();
        }
        self.stops.push((at, get(style, self.property), easing));
    }

    /// The value at `t`. `own` is the element's, for a start or end the keyframes leave out.
    fn at(&self, t: f32, own: Value, easing: Easing) -> Value {
        let next = self.stops.partition_point(|s| s.0 <= t);
        let from = next
            .checked_sub(1)
            .map_or((0.0, own, None), |i| self.stops[i]);
        let to = match self.stops.get(next) {
            Some(s) => (s.0, s.1),
            None if from.0 >= 1.0 => return from.1,
            None => (1.0, own),
        };
        let k = (t - from.0) / (to.0 - from.0);
        lerp(from.1, to.1, from.2.unwrap_or(easing).apply(k))
    }
}

/// A keyframe animation on one node. It stays in the node's list after its end, so a restyle
/// does not start it again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Playing {
    animation: Animation,
    tracks: Vec<PropertyTrack>,
    elapsed: f32,
    ended: bool,
}

impl Playing {
    /// Whether time changes it.
    pub(crate) fn moving(&self, reduced_motion: bool) -> bool {
        !self.ended && !(reduced_motion && self.animation.iterations.is_none())
    }

    pub(crate) fn name(&self) -> &str {
        &self.animation.name
    }

    /// Back to its start. Returns whether that changed anything.
    pub(crate) fn rewind(&mut self) -> bool {
        let was = self.ended || self.elapsed > 0.0;
        self.elapsed = 0.0;
        self.ended = false;
        was
    }

    /// Moves on by `dt` seconds. Returns true when this ended it.
    pub(crate) fn advance(&mut self, dt: f32) -> bool {
        let a = &self.animation;
        self.elapsed += dt.max(0.0);
        let run = self.elapsed - a.delay;
        match a.iterations {
            Some(n) => self.ended = run >= a.duration * n as f32,
            // Two runs back is the same picture, so the time stays small and exact.
            None if run >= a.duration * 2.0 => {
                self.elapsed = a.delay + run.rem_euclid(a.duration * 2.0);
            }
            None => {}
        }
        self.ended
    }

    /// How far through its keyframes it is (0 to 1), or `None` when it shows nothing.
    fn progress(&self) -> Option<f32> {
        let a = &self.animation;
        let run = self.elapsed - a.delay;
        if self.ended {
            let back = a.alternate && a.iterations.is_some_and(|n| n % 2 == 0);
            return a.fill_forwards.then_some(if back { 0.0 } else { 1.0 });
        }
        if run < 0.0 {
            return a.fill_backwards.then_some(0.0);
        }
        if a.duration <= 0.0 {
            return Some(0.0);
        }
        let runs = (run / a.duration).floor();
        let t = (run / a.duration - runs).clamp(0.0, 1.0);
        Some(if a.alternate && runs % 2.0 == 1.0 {
            1.0 - t
        } else {
            t
        })
    }

    /// Writes its values into `style`. With reduced motion nothing moves (`transform` is left
    /// alone) and an animation without an end shows nothing.
    fn apply(&self, base: &Style, style: &mut Style, reduced_motion: bool) {
        if reduced_motion && self.animation.iterations.is_none() {
            return;
        }
        let Some(t) = self.progress() else {
            return;
        };
        for track in &self.tracks {
            if reduced_motion && track.property == TransitionProperty::Transform {
                continue;
            }
            let value = track.at(t, get(base, track.property), self.animation.easing);
            set(style, track.property, value);
        }
    }
}

/// Makes `playing` follow `animations` after a restyle: one whose name is already playing goes
/// on from where it is, a new one starts, and the rest stop. `tracks` looks a `@keyframes` up;
/// a name it does not know plays nothing.
pub(crate) fn follow(
    animations: &[Animation],
    playing: &mut Vec<Playing>,
    tracks: impl Fn(&str) -> Option<Vec<PropertyTrack>>,
) {
    let mut old = std::mem::take(playing);
    for animation in animations {
        let Some(tracks) = tracks(&animation.name) else {
            continue;
        };
        let kept = old
            .iter()
            .position(|p| p.animation.name == animation.name)
            .map(|i| old.remove(i));
        playing.push(Playing {
            animation: animation.clone(),
            tracks,
            elapsed: kept.as_ref().map_or(0.0, |p| p.elapsed),
            ended: kept.is_some_and(|p| p.ended),
        });
    }
}

/// Moves every transition on by `dt` seconds and drops the finished ones.
pub(crate) fn advance(anims: &mut Vec<Anim>, dt: f32) {
    for anim in anims.iter_mut() {
        anim.elapsed += dt.max(0.0);
    }
    anims.retain(|a| !a.done());
}
