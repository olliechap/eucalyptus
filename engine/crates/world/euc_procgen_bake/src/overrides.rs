//! Hand edits on top of generated elements: patches keyed by the output pin and the element's
//! stable id, applied again on every bake, and the report of the ones that no longer fit.

use std::collections::{BTreeMap, BTreeSet};

use euc_procgen::{GridRect, PinRef};
use serde::{Deserialize, Serialize};

use crate::layers::{sane_rect, FieldDelta, Held, LayerIssue, LockRegion};
use crate::sets::{
    pretty, BakedElements, BakedPlacement, BakedPoint, BakedSet, BakedSpline, FIELD_EXTENSION,
};
use crate::spec::good_name;
use crate::{BakeError, ElementId};

/// What a patch does to its element.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum PatchOp {
    /// Puts a point or placement somewhere else (`pos`; a point uses `x` and `z`), and turns
    /// or scales it when those are given.
    Move {
        pos: [f64; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        yaw: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
    },
    /// Takes the element out.
    Delete,
    /// Places another template (placements only).
    Replace { template: String },
    /// Keeps the element exactly as this value, whatever generation now makes, and puts it
    /// back when generation no longer makes it.
    Lock(LockedElement),
}

impl PatchOp {
    fn name(&self) -> &'static str {
        match self {
            PatchOp::Move { .. } => "move",
            PatchOp::Delete => "delete",
            PatchOp::Replace { .. } => "replace",
            PatchOp::Lock(_) => "lock",
        }
    }
}

/// A locked element's whole value.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum LockedElement {
    Point(BakedPoint),
    Placement(BakedPlacement),
    Spline(BakedSpline),
}

impl LockedElement {
    pub fn id(&self) -> ElementId {
        match self {
            LockedElement::Point(p) => p.id,
            LockedElement::Placement(p) => p.id,
            LockedElement::Spline(s) => s.id,
        }
    }
}

/// One edit to one generated element.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    /// The output pin the element came out of.
    pub pin: PinRef,
    /// The element's stable id.
    pub element: ElementId,
    /// Where the generated element stood when the patch was made (a spline: its first control
    /// point). A re-bake that finds the id far from here reports the patch as drifted.
    pub at: [f64; 3],
    pub op: PatchOp,
}

/// A bake's overrides: `<bake>.procoverrides.ron`, beside the bake file and its outputs, in
/// version control.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverrideSet {
    pub version: u32,
    /// The bake these patches are for.
    pub bake: String,
    #[serde(default)]
    pub patches: Vec<Patch>,
    /// Hand edits on generated fields, one per field output (PROC-23).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deltas: Vec<FieldDelta>,
    /// Regions held as they were (PROC-23). Regions on one output do not overlap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locks: Vec<LockRegion>,
}

/// Whether `name` can name a layer's file beside the override file: lower-case letters,
/// digits, `_`, `-` and `.`, ending `.procfield`, no folder.
fn good_file(name: &str) -> bool {
    name.len() <= 128
        && name.len() > FIELD_EXTENSION.len() + 1
        && name.ends_with(&format!(".{FIELD_EXTENSION}"))
        && !name.starts_with('.')
        && !name.contains("..")
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-' || b == b'.'
        })
}

impl OverrideSet {
    /// The newest format this engine reads: 2 adds `deltas` and `locks`. A file without
    /// either is written as format 1, as before.
    pub const FORMAT_VERSION: u32 = 2;
    pub const EXTENSION: &'static str = "procoverrides.ron";

    /// No overrides for the bake `bake`.
    pub fn empty(bake: &str) -> Self {
        Self {
            version: 1,
            bake: bake.to_string(),
            patches: Vec::new(),
            deltas: Vec::new(),
            locks: Vec::new(),
        }
    }

    /// Reads an override file and checks it ([`OverrideSet::check`]).
    pub fn from_ron(text: &str) -> Result<Self, BakeError> {
        let set: Self = ron::from_str(text).map_err(|e| BakeError::Overrides(e.to_string()))?;
        set.check()?;
        Ok(set)
    }

    /// The file's text, patches by pin and then element: the same edits give the same text
    /// whatever order they were made in.
    pub fn to_ron(&self) -> String {
        pretty(&self.canonical())
    }

    /// The set with its patches by pin and then element, its deltas by pin, its regions by
    /// pin and then corner, held elements by id, and the oldest format that holds it.
    pub fn canonical(&self) -> Self {
        let mut set = self.clone();
        set.patches
            .sort_by(|a, b| (&a.pin, a.element).cmp(&(&b.pin, b.element)));
        set.deltas.sort_by(|a, b| a.pin.cmp(&b.pin));
        set.locks.sort_by(|a, b| {
            let key = |l: &LockRegion| (l.rect.z, l.rect.x, l.rect.h, l.rect.w);
            a.pin.cmp(&b.pin).then_with(|| key(a).cmp(&key(b)))
        });
        for lock in &mut set.locks {
            if let Held::Elements(held) = &mut lock.held {
                held.sort_by_key(LockedElement::id);
            }
        }
        set.version = if set.deltas.is_empty() && set.locks.is_empty() {
            1
        } else {
            2
        };
        set
    }

    /// The layer files the set names (deltas and held fields), in name order, once each.
    pub fn files(&self) -> Vec<&str> {
        let deltas = self.deltas.iter().map(|d| d.file.as_str());
        let held = self.locks.iter().filter_map(|l| match &l.held {
            Held::Field(file) => Some(file.as_str()),
            Held::Elements(_) => None,
        });
        let files: BTreeSet<&str> = deltas.chain(held).collect();
        files.into_iter().collect()
    }

    /// Adds a delta for `delta.pin`, in place of one already there.
    pub fn set_delta(&mut self, delta: FieldDelta) {
        self.deltas.retain(|d| d.pin != delta.pin);
        self.deltas.push(delta);
    }

    /// Adds a lock region, in place of any region on its pin that it overlaps.
    pub fn lock(&mut self, region: LockRegion) {
        self.locks
            .retain(|l| l.pin != region.pin || l.rect.intersect(region.rect).is_empty());
        self.locks.push(region);
    }

    /// Adds `patch`, in place of any patch already on its element.
    pub fn upsert(&mut self, patch: Patch) {
        self.patches
            .retain(|p| !(p.pin == patch.pin && p.element == patch.element));
        self.patches.push(patch);
    }

    /// Refuses a newer format, a bad bake name, two patches on one element, a lock whose value
    /// has another id, and a position or number that is not finite.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |reason: String| Err(BakeError::Overrides(reason));
        if self.version > Self::FORMAT_VERSION {
            return bad(format!(
                "format {} is newer than this engine's {}",
                self.version,
                Self::FORMAT_VERSION
            ));
        }
        if !good_name(&self.bake) {
            return bad(format!("`{}` is not a bake name", self.bake));
        }
        let mut seen = BTreeSet::new();
        for patch in &self.patches {
            let what = format!("{} element {}", patch.pin, patch.element);
            if !seen.insert((&patch.pin, patch.element)) {
                return bad(format!("{what} has two patches"));
            }
            if !patch.at.iter().all(|v| v.is_finite()) {
                return bad(format!("{what}: `at` is not a position"));
            }
            match &patch.op {
                PatchOp::Move { pos, yaw, scale } => {
                    let finite = pos.iter().all(|v| v.is_finite())
                        && yaw.is_none_or(f32::is_finite)
                        && scale.is_none_or(|s| s.is_finite() && s > 0.0);
                    if !finite {
                        return bad(format!(
                            "{what}: the move is not a position, turn and scale"
                        ));
                    }
                }
                PatchOp::Lock(value) if value.id() != patch.element => {
                    return bad(format!(
                        "{what}: the locked value is element {}",
                        value.id()
                    ));
                }
                _ => {}
            }
        }
        let mut delta_pins = BTreeSet::new();
        for delta in &self.deltas {
            if !delta_pins.insert(&delta.pin) {
                return bad(format!("{} has two deltas", delta.pin));
            }
            if !good_file(&delta.file) {
                return bad(format!(
                    "{}: `{}` is not a layer file name (a .{FIELD_EXTENSION} beside the override file)",
                    delta.pin, delta.file
                ));
            }
        }
        for (i, lock) in self.locks.iter().enumerate() {
            let what = format!("{} lock {:?}", lock.pin, lock.rect);
            if lock.rect.is_empty() || !sane_rect(lock.rect) {
                return bad(format!("{what}: the region is empty or out of range"));
            }
            match &lock.held {
                Held::Field(file) if !good_file(file) => {
                    return bad(format!("{what}: `{file}` is not a layer file name"));
                }
                Held::Elements(held) => {
                    let mut ids = BTreeSet::new();
                    if !held.iter().all(|value| ids.insert(value.id())) {
                        return bad(format!("{what}: two held elements share an id"));
                    }
                }
                Held::Field(_) => {}
            }
            let overlaps = self.locks[i + 1..]
                .iter()
                .any(|other| other.pin == lock.pin && !other.rect.intersect(lock.rect).is_empty());
            if overlaps {
                return bad(format!("{what} overlaps another region on its output"));
            }
        }
        Ok(())
    }

    /// Refuses a set made for another bake.
    pub(crate) fn check_for(&self, bake: &str) -> Result<(), BakeError> {
        self.check()?;
        if self.bake != bake {
            return Err(BakeError::Overrides(format!(
                "the file is for the bake `{}`, not `{bake}`",
                self.bake
            )));
        }
        Ok(())
    }

    /// BLAKE3 of the canonical text: what the manifest records.
    pub fn content_hash(&self) -> [u8; 32] {
        *blake3::hash(self.to_ron().as_bytes()).as_bytes()
    }
}

/// The element nearest to where a patch was made, offered in place of the one it lost.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nearest {
    pub element: ElementId,
    pub at: [f64; 3],
    /// Along the ground (`x` and `z`).
    pub distance_m: f64,
}

/// Why a patch was not applied as written.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Issue {
    /// The element is gone (an orphan). Not applied.
    Orphan { nearest: Option<Nearest> },
    /// The id is there but further than the output's `drift_m` from where the patch was made:
    /// it names another element now (a spacing change re-lays the lattice). Not applied.
    Drifted {
        generated_at: [f64; 3],
        distance_m: f64,
        nearest: Option<Nearest>,
    },
    /// The move or the locked value lies outside the bake's region. Not applied.
    OutsideRegion,
    /// The op does not fit the output (a move on a spline, a replace on a point). Not applied.
    WrongKind,
    /// The bake does not write the patch's pin. Not applied.
    NoSuchOutput,
    /// A lock holds an element generation no longer makes. Applied: the element is kept.
    LockedOrphan,
    /// The patch was made inside a lock region of its output, which holds that place as it
    /// is (PROC-23). Not applied.
    InsideLock,
}

/// One patch that did not apply as written.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchIssue {
    pub pin: PinRef,
    pub element: ElementId,
    pub op: String,
    pub issue: Issue,
}

/// What applying a bake's overrides did.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverrideReport {
    /// Patches applied, locks that put back an element included.
    pub applied: u32,
    /// Patches that did not apply as written, by pin and then element.
    pub issues: Vec<PatchIssue>,
    /// Deltas and lock regions applied (PROC-23).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub layers_applied: u32,
    /// Deltas and lock regions that did not apply as written, and elements a region dropped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerIssue>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl OverrideReport {
    /// The patches whose elements are gone or now stand somewhere else: what the editor lists
    /// for a person to re-attach or drop.
    pub fn orphans(&self) -> impl Iterator<Item = &PatchIssue> {
        self.issues
            .iter()
            .filter(|i| matches!(i.issue, Issue::Orphan { .. } | Issue::Drifted { .. }))
    }

    pub(crate) fn push(&mut self, patch: &Patch, issue: Issue) {
        self.issues.push(PatchIssue {
            pin: patch.pin.clone(),
            element: patch.element,
            op: patch.op.name().to_string(),
            issue,
        });
    }
}

/// Something with an id and a place.
pub(crate) trait Element: Clone {
    fn id(&self) -> ElementId;
    fn at(&self) -> [f64; 3];
}

impl Element for BakedPoint {
    fn id(&self) -> ElementId {
        self.id
    }
    fn at(&self) -> [f64; 3] {
        [self.x, 0.0, self.z]
    }
}

impl Element for BakedPlacement {
    fn id(&self) -> ElementId {
        self.id
    }
    fn at(&self) -> [f64; 3] {
        self.pos
    }
}

impl Element for BakedSpline {
    fn id(&self) -> ElementId {
        self.id
    }
    fn at(&self) -> [f64; 3] {
        self.points.first().map_or([0.0; 3], |p| p.pos)
    }
}

fn ground_distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dz) = (a[0] - b[0], a[2] - b[2]);
    (dx * dx + dz * dz).sqrt()
}

/// The element of `items` nearest `at` along the ground, leaving out `skip`; ties go to the
/// lower id.
fn nearest<T: Element>(items: &[T], at: [f64; 3], skip: Option<ElementId>) -> Option<Nearest> {
    items
        .iter()
        .filter(|item| Some(item.id()) != skip)
        .map(|item| (ground_distance(item.at(), at), item))
        .min_by(|(da, a), (db, b)| da.total_cmp(db).then_with(|| a.id().cmp(&b.id())))
        .map(|(distance_m, item)| Nearest {
            element: item.id(),
            at: item.at(),
            distance_m,
        })
}

/// What a patch does to one element, given the generated element (if any).
enum Outcome<T> {
    Keep,
    Remove,
    Set(T),
}

/// Applies `patches` (all for one pin) to `items`, the generated elements in canonical order.
/// Elements come back in the same order, locks put back at the end; the caller puts them in
/// canonical order again.
fn apply_to<T: Element>(
    items: &[T],
    patches: &[&Patch],
    drift_m: f64,
    inside: &dyn Fn([f64; 3]) -> bool,
    edit: &dyn Fn(&T, &PatchOp) -> Option<Outcome<T>>,
    locked: &dyn Fn(&LockedElement) -> Option<T>,
    report: &mut OverrideReport,
) -> (Vec<T>, u32) {
    let index: BTreeMap<ElementId, usize> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.id(), i))
        .collect();
    let mut outcome: BTreeMap<usize, Outcome<T>> = BTreeMap::new();
    let mut put_back = Vec::new();
    let mut applied = 0;
    for patch in patches {
        let found = index.get(&patch.element).copied();
        if let PatchOp::Lock(value) = &patch.op {
            let Some(value) = locked(value) else {
                report.push(patch, Issue::WrongKind);
                continue;
            };
            if !inside(value.at()) {
                report.push(patch, Issue::OutsideRegion);
                continue;
            }
            applied += 1;
            match found {
                Some(i) => {
                    outcome.insert(i, Outcome::Set(value));
                }
                None => {
                    report.push(patch, Issue::LockedOrphan);
                    put_back.push(value);
                }
            }
            continue;
        }
        let Some(i) = found else {
            let nearest = nearest(items, patch.at, None);
            report.push(patch, Issue::Orphan { nearest });
            continue;
        };
        let generated_at = items[i].at();
        let distance_m = ground_distance(generated_at, patch.at);
        // A distance that is not a number is drift too.
        if distance_m.is_nan() || distance_m > drift_m {
            let nearest = nearest(items, patch.at, Some(patch.element));
            report.push(
                patch,
                Issue::Drifted {
                    generated_at,
                    distance_m,
                    nearest,
                },
            );
            continue;
        }
        if let PatchOp::Move { pos, .. } = &patch.op
            && !inside(*pos)
        {
            report.push(patch, Issue::OutsideRegion);
            continue;
        }
        match edit(&items[i], &patch.op) {
            Some(result) => {
                applied += 1;
                outcome.insert(i, result);
            }
            None => report.push(patch, Issue::WrongKind),
        }
    }
    let mut out = Vec::with_capacity(items.len() + put_back.len());
    for (i, item) in items.iter().enumerate() {
        match outcome.remove(&i) {
            None | Some(Outcome::Keep) => out.push(item.clone()),
            Some(Outcome::Remove) => {}
            Some(Outcome::Set(value)) => out.push(value),
        }
    }
    out.extend(put_back);
    (out, applied)
}

/// Applies `patches` (all for this set's pin, by element) to `set`. Returns the patched set
/// and how many patches applied; issues go to `report`.
pub(crate) fn apply(
    set: &BakedSet,
    patches: &[&Patch],
    drift_m: f64,
    report: &mut OverrideReport,
) -> (BakedSet, u32) {
    let (x1, z1) = set.rect.end();
    let min = GridRect::world(set.rect.x, set.rect.z, set.resolution_m);
    let max = GridRect::world(x1, z1, set.resolution_m);
    let inside = |p: [f64; 3]| p[0] >= min[0] && p[0] < max[0] && p[2] >= min[1] && p[2] < max[1];
    let (elements, applied) = match &set.elements {
        BakedElements::Points(items) => {
            let (items, applied) = apply_to(
                items,
                patches,
                drift_m,
                &inside,
                &|item: &BakedPoint, op| match op {
                    PatchOp::Move { pos, yaw, scale } => Some(Outcome::Set(BakedPoint {
                        x: pos[0],
                        z: pos[2],
                        yaw: yaw.unwrap_or(item.yaw),
                        scale: scale.unwrap_or(item.scale),
                        ..item.clone()
                    })),
                    PatchOp::Delete => Some(Outcome::Remove),
                    PatchOp::Replace { .. } => None,
                    PatchOp::Lock(_) => Some(Outcome::Keep),
                },
                &|value| match value {
                    LockedElement::Point(p) => Some(p.clone()),
                    _ => None,
                },
                report,
            );
            (BakedElements::Points(items), applied)
        }
        BakedElements::Placements(items) => {
            let (items, applied) = apply_to(
                items,
                patches,
                drift_m,
                &inside,
                &|item: &BakedPlacement, op| match op {
                    PatchOp::Move { pos, yaw, scale } => Some(Outcome::Set(BakedPlacement {
                        pos: *pos,
                        yaw: yaw.unwrap_or(item.yaw),
                        scale: scale.unwrap_or(item.scale),
                        ..item.clone()
                    })),
                    PatchOp::Delete => Some(Outcome::Remove),
                    PatchOp::Replace { template } => Some(Outcome::Set(BakedPlacement {
                        template: template.clone(),
                        ..item.clone()
                    })),
                    PatchOp::Lock(_) => Some(Outcome::Keep),
                },
                &|value| match value {
                    LockedElement::Placement(p) => Some(p.clone()),
                    _ => None,
                },
                report,
            );
            (BakedElements::Placements(items), applied)
        }
        BakedElements::Splines(items) => {
            // A spline set holds every spline that reaches its region, whole; a locked spline
            // need only start somewhere, so its region check is the set's own on the way back.
            let (items, applied) = apply_to(
                items,
                patches,
                drift_m,
                &|_| true,
                &|_: &BakedSpline, op| match op {
                    PatchOp::Delete => Some(Outcome::Remove),
                    PatchOp::Lock(_) => Some(Outcome::Keep),
                    PatchOp::Move { .. } | PatchOp::Replace { .. } => None,
                },
                &|value| match value {
                    LockedElement::Spline(s) => Some(s.clone()),
                    _ => None,
                },
                report,
            );
            (BakedElements::Splines(items), applied)
        }
    };
    (
        BakedSet {
            elements,
            ..set.clone()
        },
        applied,
    )
}

#[cfg(test)]
mod tests {
    use euc_procgen::NodeStableId;

    use super::*;

    fn point(id: u64, x: f64, z: f64) -> BakedPoint {
        BakedPoint {
            id: ElementId(id),
            x,
            z,
            yaw: 0.0,
            scale: 1.0,
            variant: 0,
        }
    }

    #[test]
    fn the_nearest_element_breaks_ties_by_id() {
        let items = vec![point(9, 1.0, 0.0), point(3, -1.0, 0.0), point(5, 0.0, 2.0)];
        let found = nearest(&items, [0.0, 0.0, 0.0], None).expect("one");
        assert_eq!(found.element, ElementId(3));
        assert_eq!(found.distance_m, 1.0);
        let found = nearest(&items, [0.0, 0.0, 0.0], Some(ElementId(3))).expect("one");
        assert_eq!(found.element, ElementId(9));
        assert!(nearest::<BakedPoint>(&[], [0.0; 3], None).is_none());
    }

    #[test]
    fn an_override_file_round_trips_in_canonical_order() {
        let pin = PinRef::new(NodeStableId(2), "points");
        let mut set = OverrideSet::empty("zone");
        for id in [7, 3, 5] {
            set.upsert(Patch {
                pin: pin.clone(),
                element: ElementId(id),
                at: [1.0, 0.0, 2.0],
                op: PatchOp::Delete,
            });
        }
        set.upsert(Patch {
            pin: pin.clone(),
            element: ElementId(3),
            at: [1.0, 0.0, 2.0],
            op: PatchOp::Move {
                pos: [0.5, 0.0, 0.25],
                yaw: Some(0.1),
                scale: None,
            },
        });
        assert_eq!(set.patches.len(), 3);
        let text = set.to_ron();
        let back = OverrideSet::from_ron(&text).expect("reads");
        assert_eq!(back, set.canonical());
        assert_eq!(back.to_ron(), text);
        assert_eq!(back.content_hash(), set.content_hash());
        let ids: Vec<u64> = back.patches.iter().map(|p| p.element.0).collect();
        assert_eq!(ids, [3, 5, 7]);
    }
}
