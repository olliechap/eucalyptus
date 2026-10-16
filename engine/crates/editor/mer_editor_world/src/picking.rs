//! Picking: the actor under a pixel, and the actors inside a marquee.
//!
//! The GPU viewport answers first. The renderer writes each instance's slot into the G-buffer
//! ID target; the viewport reads it back with the frame (through the lighting feature's
//! capture) and maps slots to actors, so a pick is exact to the pixel and costs no extra pass.
//! Without a frame (no GPU, or before the first frame) a ray through the level's query world
//! answers clicks, and actor origins projected to the screen answer marquees.
//!
//! Lights and markers are not in the ID buffer: they draw as overlay icons and pick by their
//! icon, within [`ICON_RADIUS`] points, ahead of what is behind them.
//!
//! A pick lands on the top of a prefab instance unless that instance is open for editing, and
//! skips hidden and locked actors.

use std::collections::BTreeSet;

use crate::camera::Camera;
use crate::component::{LIGHT, MARKER};
use crate::document::WorldDocument;
use crate::physics::LevelPhysics;
use crate::viewport::Frame;

/// What may be picked.
#[derive(Clone, Copy, Debug)]
pub struct PickRules<'a> {
    pub hidden: &'a BTreeSet<u64>,
    pub locked: &'a BTreeSet<u64>,
    /// The prefab instance open for editing in place: its parts pick one by one.
    pub open_prefab: Option<u64>,
}

impl PickRules<'_> {
    fn allows(&self, guid: u64) -> bool {
        !self.hidden.contains(&guid) && !self.locked.contains(&guid)
    }
}

/// The actor a pick of `guid` selects: the instance root for a prefab part, unless that
/// instance is open.
pub fn owner(doc: &WorldDocument, guid: u64, open_prefab: Option<u64>) -> u64 {
    match doc.actor(guid).and_then(|a| a.member) {
        Some(member) if Some(member.root) != open_prefab => member.root,
        _ => guid,
    }
}

/// How near an icon's centre a click picks it, in points.
pub const ICON_RADIUS: f64 = 11.0;

/// Actors drawn as icons (lights and markers) and where their icons are on screen.
fn icons(doc: &WorldDocument, camera: &Camera, size: [f64; 2]) -> Vec<(u64, [f64; 2])> {
    doc.actors()
        .filter(|a| a.components.contains_key(LIGHT) || a.components.contains_key(MARKER))
        .filter_map(|a| {
            let p = doc.world_xform(a.guid).position;
            camera
                .project(p, size[0], size[1])
                .map(|[x, y, _]| (a.guid, [x, y]))
        })
        .collect()
}

/// Where the viewport sizes are: `point` and `size` in the same units (egui points), the frame
/// in pixels.
fn to_pixel(frame: &Frame, point: [f64; 2], size: [f64; 2]) -> [u32; 2] {
    let sx = f64::from(frame.width) / size[0].max(1.0);
    let sy = f64::from(frame.height) / size[1].max(1.0);
    [
        (point[0] * sx).clamp(0.0, f64::from(frame.width.saturating_sub(1))) as u32,
        (point[1] * sy).clamp(0.0, f64::from(frame.height.saturating_sub(1))) as u32,
    ]
}

/// The actor under `point` (relative to the viewport's corner), if any may be picked there.
pub fn pick(
    doc: &WorldDocument,
    frame: Option<&Frame>,
    physics: Option<&LevelPhysics>,
    camera: &Camera,
    point: [f64; 2],
    size: [f64; 2],
    rules: &PickRules<'_>,
) -> Option<u64> {
    let icon = icons(doc, camera, size)
        .into_iter()
        .filter(|(guid, _)| rules.allows(*guid))
        .map(|(guid, at)| (guid, (at[0] - point[0]).hypot(at[1] - point[1])))
        .filter(|(_, d)| *d <= ICON_RADIUS)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(guid, _)| guid);
    let hit = match frame.filter(|f| f.has_ids()) {
        _ if icon.is_some() => icon,
        Some(frame) => {
            let [x, y] = to_pixel(frame, point, size);
            frame.actor_at(x, y)
        }
        None => {
            let ray = camera.ray(point[0], point[1], size[0], size[1]);
            physics?
                .raycast_filtered(&ray, 1.0e6, &|guid| rules.allows(guid))
                .map(|hit| hit.guid)
        }
    }?;
    let guid = owner(doc, hit, rules.open_prefab);
    (rules.allows(hit) && rules.allows(guid)).then_some(guid)
}

/// The actors inside the rectangle from `a` to `b` (relative to the viewport's corner).
pub fn marquee(
    doc: &WorldDocument,
    frame: Option<&Frame>,
    camera: &Camera,
    a: [f64; 2],
    b: [f64; 2],
    size: [f64; 2],
    rules: &PickRules<'_>,
) -> Vec<u64> {
    let (lo, hi) = (
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    );
    let inside = |[x, y]: [f64; 2]| x >= lo[0] && x <= hi[0] && y >= lo[1] && y <= hi[1];
    let mut found: BTreeSet<u64> = match frame.filter(|f| f.has_ids()) {
        Some(frame) => frame.actors_in(to_pixel(frame, a, size), to_pixel(frame, b, size)),
        None => doc
            .actors()
            .filter(|actor| {
                let p = doc.world_xform(actor.guid).position;
                camera
                    .project(p, size[0], size[1])
                    .is_some_and(|[x, y, _]| inside([x, y]))
            })
            .map(|actor| actor.guid)
            .collect(),
    };
    found.extend(
        icons(doc, camera, size)
            .into_iter()
            .filter(|(_, at)| inside(*at))
            .map(|(guid, _)| guid),
    );
    let mut out: Vec<u64> = found
        .into_iter()
        .filter(|g| rules.allows(*g))
        .map(|g| owner(doc, g, rules.open_prefab))
        .filter(|g| rules.allows(*g))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::Actor;
    use crate::component::{Collider, Transform, COLLIDER};
    use crate::math::Vec3d;
    use crate::physics::QueryOptions;

    fn level() -> WorldDocument {
        let mut doc = WorldDocument::new("/nowhere");
        for (guid, x) in [(1u64, -2.0), (2, 2.0)] {
            doc.insert(
                Actor::new(guid, format!("Box {guid}"))
                    .with_transform(Transform::at([x, 0.5, 0.0]))
                    .with(COLLIDER, Collider::boxed([1.0; 3], "wood").to_value()),
            );
        }
        doc
    }

    /// Without a GPU frame, clicks go through the query world and marquees through projected
    /// origins; locked and hidden actors are skipped.
    #[test]
    fn the_fallback_picks_by_ray_and_projected_origins() {
        let doc = level();
        let camera = Camera::looking_at(Vec3d::new(0.0, 0.5, 10.0), Vec3d::new(0.0, 0.5, 0.0));
        let physics = LevelPhysics::build(&doc, &QueryOptions::default()).unwrap();
        let size = [400.0, 300.0];
        let empty = BTreeSet::new();
        let rules = PickRules {
            hidden: &empty,
            locked: &empty,
            open_prefab: None,
        };
        let at = |x: f64| {
            camera
                .project(Vec3d::new(x, 0.5, 0.0), 400.0, 300.0)
                .unwrap()
        };
        let left = at(-2.0);
        let right = at(2.0);
        let pick_at = |p: [f64; 3], rules: &PickRules<'_>| {
            pick(
                &doc,
                None,
                Some(&physics),
                &camera,
                [p[0], p[1]],
                size,
                rules,
            )
        };
        assert_eq!(pick_at(left, &rules), Some(1));
        assert_eq!(pick_at(right, &rules), Some(2));
        assert_eq!(pick_at([200.0, 20.0, 0.0], &rules), None, "sky");
        let locked: BTreeSet<u64> = [1].into();
        let no_one = PickRules {
            locked: &locked,
            ..rules
        };
        assert_eq!(pick_at(left, &no_one), None);
        let all = marquee(
            &doc,
            None,
            &camera,
            [0.0, 0.0],
            [400.0, 300.0],
            size,
            &rules,
        );
        assert_eq!(all, [1, 2]);
        let half = marquee(
            &doc,
            None,
            &camera,
            [0.0, 0.0],
            [200.0, 300.0],
            size,
            &rules,
        );
        assert_eq!(half, [1]);
        assert!(
            marquee(
                &doc,
                None,
                &camera,
                [0.0, 0.0],
                [400.0, 300.0],
                size,
                &no_one
            ) == [2]
        );
        // A light picks by its icon, a few points off its centre.
        let mut doc = doc;
        doc.insert(
            Actor::new(3, "Lamp")
                .with_transform(Transform::at([0.0, 2.0, 0.0]))
                .with(
                    crate::component::LIGHT,
                    crate::component::Light::default().to_value(),
                ),
        );
        let lamp = camera
            .project(Vec3d::new(0.0, 2.0, 0.0), 400.0, 300.0)
            .unwrap();
        let picked = pick(
            &doc,
            None,
            Some(&physics),
            &camera,
            [lamp[0] + 6.0, lamp[1]],
            size,
            &rules,
        );
        assert_eq!(picked, Some(3));
        let around = [lamp[0] - 5.0, lamp[1] - 5.0];
        let boxed = marquee(
            &doc,
            None,
            &camera,
            around,
            [lamp[0] + 5.0, lamp[1] + 5.0],
            size,
            &rules,
        );
        assert_eq!(boxed, [3]);
    }
}
