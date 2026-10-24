//! Style transitions (UI-08): when a restyle changes a property that the new style lists in
//! `transition`, the drawn value eases from where it was to the new one over the transition's
//! time. Layout always uses the target style; only painting sees the eased values.

use crate::geom::Color;
use crate::style::{Style, Transition, TransitionProperty};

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

/// The style to paint: the target with every running transition's current value.
pub(crate) fn shown(target: &Style, anims: &[Anim]) -> Style {
    let mut style = target.clone();
    for anim in anims {
        set(&mut style, anim.property, anim.value());
    }
    style
}

/// Moves every transition on by `dt` seconds and drops the finished ones.
pub(crate) fn advance(anims: &mut Vec<Anim>, dt: f32) {
    for anim in anims.iter_mut() {
        anim.elapsed += dt.max(0.0);
    }
    anims.retain(|a| !a.done());
}
