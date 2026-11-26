//! Override layers (PROC-23): field deltas added to a generated height field or mask, and lock
//! regions that hold every element or sample of an output inside a rectangle as it was.

use std::collections::BTreeSet;

use euc_procgen::{GridRect, PinRef};
use serde::{Deserialize, Serialize};

use crate::overrides::{Element, LockedElement, OverrideReport};
use crate::sets::{BakedElements, BakedField, BakedSet, FieldKind};
use crate::ElementId;

/// The furthest a layer's rectangle may lie from the origin, in samples: far beyond any world,
/// and small enough that no edge or world position overflows or loses a whole sample.
pub(crate) const MAX_LATTICE: i64 = 1 << 40;

/// A rectangle whose every edge is well inside the lattice.
pub(crate) fn sane_rect(rect: GridRect) -> bool {
    let (x1, z1) = (
        rect.x.saturating_add(i64::from(rect.w)),
        rect.z.saturating_add(i64::from(rect.h)),
    );
    [rect.x, rect.z, x1, z1]
        .iter()
        .all(|v| (-MAX_LATTICE..=MAX_LATTICE).contains(v))
}

/// A hand edit on a generated field: a `.procfield` of the output's kind at the bake's
/// resolution, beside the override file, added sample by sample after generation.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDelta {
    pub pin: PinRef,
    /// The delta's file name, beside the override file.
    pub file: String,
}

/// What a lock region holds.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Held {
    /// Every element of a set whose place lies in the rectangle, by id.
    Elements(Vec<LockedElement>),
    /// A field's samples over exactly the rectangle: a `.procfield` beside the override file.
    Field(String),
}

/// Every element or sample of one output inside `rect` (lattice samples at the bake's
/// resolution), held as it was when the region was locked.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockRegion {
    pub pin: PinRef,
    pub rect: GridRect,
    pub held: Held,
}

impl LockRegion {
    /// Locks the elements of `set` (an output of pin `pin`) whose place lies in `rect`.
    pub fn of_set(pin: PinRef, rect: GridRect, set: &BakedSet) -> Self {
        let within = |at: [f64; 3]| inside(rect, set.resolution_m, at);
        let mut held: Vec<LockedElement> = match &set.elements {
            BakedElements::Points(items) => items
                .iter()
                .filter(|item| within(item.at()))
                .map(|item| LockedElement::Point(item.clone()))
                .collect(),
            BakedElements::Placements(items) => items
                .iter()
                .filter(|item| within(item.at()))
                .map(|item| LockedElement::Placement(item.clone()))
                .collect(),
            BakedElements::Splines(items) => items
                .iter()
                .filter(|item| within(item.at()))
                .map(|item| LockedElement::Spline(item.clone()))
                .collect(),
        };
        held.sort_by_key(LockedElement::id);
        Self {
            pin,
            rect,
            held: Held::Elements(held),
        }
    }

    /// Locks the samples of `field` in `rect`; the held file is the cropped field, written
    /// beside the override file as `file`. `None` when `rect` is not inside the field.
    pub fn of_field(
        pin: PinRef,
        rect: GridRect,
        field: &BakedField,
        file: &str,
    ) -> Option<(Self, BakedField)> {
        let held = field.crop(rect)?;
        Some((
            Self {
                pin,
                rect,
                held: Held::Field(file.to_string()),
            },
            held,
        ))
    }
}

/// Which layer an issue is about.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Layer {
    Delta { file: String },
    Lock { rect: GridRect },
}

/// Why a layer was not applied as written.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum LayerProblem {
    /// The bake does not write the layer's pin. Not applied.
    NoSuchOutput,
    /// A delta on an element set, or a region holding the other kind of value. Not applied.
    WrongKind,
    /// The held or delta value does not fit (another field kind or resolution, a held field
    /// over another rectangle, a held element outside the region). Not applied.
    Mismatch(String),
    /// The layer does not reach the bake's region. Not applied.
    OutsideRegion,
    /// A generated element outside the region had a held element's id and was dropped, so ids
    /// stay unique. The region applied.
    DroppedTwin { element: ElementId },
}

/// One layer that did not apply as written.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerIssue {
    pub pin: PinRef,
    pub layer: Layer,
    pub issue: LayerProblem,
}

/// Whether `at` lies in `rect`'s world rectangle at `resolution_m` (ground plane).
pub(crate) fn inside(rect: GridRect, resolution_m: f32, at: [f64; 3]) -> bool {
    let (x1, z1) = rect.end();
    let min = GridRect::world(rect.x, rect.z, resolution_m);
    let max = GridRect::world(x1, z1, resolution_m);
    at[0] >= min[0] && at[0] < max[0] && at[2] >= min[1] && at[2] < max[1]
}

fn kind_name(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::Height => "height field",
        FieldKind::Mask => "mask",
    }
}

/// Whether `layer` (a delta or held field) fits `field`; the reason when it does not.
fn fits(field: &BakedField, layer: &BakedField) -> Result<(), LayerProblem> {
    if layer.kind != field.kind {
        return Err(LayerProblem::Mismatch(format!(
            "a {} on a {}",
            kind_name(layer.kind),
            kind_name(field.kind)
        )));
    }
    if layer.resolution_m.to_bits() != field.resolution_m.to_bits() {
        return Err(LayerProblem::Mismatch(format!(
            "made at {} m a sample, the bake is at {} m",
            layer.resolution_m, field.resolution_m
        )));
    }
    if !sane_rect(layer.field.rect()) {
        return Err(LayerProblem::Mismatch(
            "its rectangle is out of range".into(),
        ));
    }
    if layer.field.rect().intersect(field.field.rect()).is_empty() {
        return Err(LayerProblem::OutsideRegion);
    }
    Ok(())
}

/// Calls `f(out, layer)` on each sample of `field` the layer covers.
fn over(field: &mut BakedField, layer: &BakedField, mut f: impl FnMut(&mut f32, f32)) {
    let overlap = layer.field.rect().intersect(field.field.rect());
    for z in overlap.z..overlap.end().1 {
        for x in overlap.x..overlap.end().0 {
            let value = layer.field.get(x, z).expect("in the overlap");
            let rect = field.field.rect();
            let at = (z - rect.z) as usize * rect.w as usize + (x - rect.x) as usize;
            f(&mut field.field.data_mut()[at], value);
        }
    }
}

/// Adds `delta` to `field` where they overlap; a mask is held to 0 to 1 after.
pub(crate) fn apply_delta(field: &mut BakedField, delta: &BakedField) -> Result<(), LayerProblem> {
    fits(field, delta)?;
    let mask = field.kind == FieldKind::Mask;
    over(field, delta, |out, d| {
        let sum = *out + d;
        *out = if mask { sum.clamp(0.0, 1.0) } else { sum };
    });
    Ok(())
}

/// Writes `held` over `field` where they overlap; `held` must cover exactly `rect`.
pub(crate) fn apply_held_field(
    field: &mut BakedField,
    rect: GridRect,
    held: &BakedField,
) -> Result<(), LayerProblem> {
    fits(field, held)?;
    if held.field.rect() != rect {
        return Err(LayerProblem::Mismatch(format!(
            "the held field covers {:?}, the region is {:?}",
            held.field.rect(),
            rect
        )));
    }
    over(field, held, |out, value| *out = value);
    Ok(())
}

/// Refuses held elements that are not all inside `rect`, or that share an id.
fn check_held<T: Element>(
    held: &[T],
    rect: GridRect,
    resolution_m: f32,
) -> Result<(), LayerProblem> {
    if let Some(stray) = held
        .iter()
        .find(|item| !inside(rect, resolution_m, item.at()))
    {
        return Err(LayerProblem::Mismatch(format!(
            "held element {} lies outside the region",
            stray.id()
        )));
    }
    let ids: BTreeSet<ElementId> = held.iter().map(Element::id).collect();
    if ids.len() != held.len() {
        return Err(LayerProblem::Mismatch(
            "two held elements share an id".into(),
        ));
    }
    Ok(())
}

/// Replaces the elements of `items` whose place lies in `rect` with `held`, and drops any
/// other element with a held id (reported). The caller puts the result in canonical order.
fn hold<T: Element>(
    items: Vec<T>,
    rect: GridRect,
    resolution_m: f32,
    held: Vec<T>,
    twins: &mut Vec<ElementId>,
) -> Vec<T> {
    let ids: BTreeSet<ElementId> = held.iter().map(Element::id).collect();
    let mut out = Vec::with_capacity(items.len() + held.len());
    for item in items {
        if inside(rect, resolution_m, item.at()) {
            continue;
        }
        if ids.contains(&item.id()) {
            twins.push(item.id());
            continue;
        }
        out.push(item);
    }
    out.extend(held);
    out
}

/// Applies the lock regions `locks` (all for this set's pin) to `set`. Returns how many
/// applied; issues go to `report`.
pub(crate) fn apply_locks(
    set: &mut BakedSet,
    locks: &[&LockRegion],
    report: &mut OverrideReport,
) -> u32 {
    let mut applied = 0;
    for lock in locks {
        let push = |report: &mut OverrideReport, issue| {
            report.layers.push(LayerIssue {
                pin: lock.pin.clone(),
                layer: Layer::Lock { rect: lock.rect },
                issue,
            });
        };
        let Held::Elements(held) = &lock.held else {
            push(report, LayerProblem::WrongKind);
            continue;
        };
        if lock.rect.intersect(set.rect).is_empty() {
            push(report, LayerProblem::OutsideRegion);
            continue;
        }
        let mut twins = Vec::new();
        let res = set.resolution_m;
        let elements = std::mem::replace(&mut set.elements, BakedElements::Points(Vec::new()));
        macro_rules! kind {
            ($items:expr, $variant:ident, $wrap:ident) => {{
                let wanted: Option<Vec<_>> = held
                    .iter()
                    .map(|value| match value {
                        LockedElement::$variant(item) => Some(item.clone()),
                        _ => None,
                    })
                    .collect();
                match wanted
                    .ok_or(LayerProblem::WrongKind)
                    .and_then(|wanted| check_held(&wanted, lock.rect, res).map(|()| wanted))
                {
                    Ok(wanted) => Ok(BakedElements::$wrap(hold(
                        $items, lock.rect, res, wanted, &mut twins,
                    ))),
                    Err(problem) => Err((BakedElements::$wrap($items), problem)),
                }
            }};
        }
        let result = match elements {
            BakedElements::Points(items) => kind!(items, Point, Points),
            BakedElements::Placements(items) => kind!(items, Placement, Placements),
            BakedElements::Splines(items) => kind!(items, Spline, Splines),
        };
        match result {
            Ok(elements) => {
                set.elements = elements;
                applied += 1;
                for element in twins {
                    push(report, LayerProblem::DroppedTwin { element });
                }
            }
            Err((elements, problem)) => {
                set.elements = elements;
                push(report, problem);
            }
        }
    }
    applied
}
