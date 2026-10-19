//! Placing actors: one where a click lands, many painted over surfaces, copies in a grid, and
//! the drop-to-floor and align helpers.
//!
//! Everything here plans a [`WorldEdit`]; the studio and the agent tools run it, so each
//! placement, paint stroke or helper is one undo step. Surfaces come from the level's query
//! world ([`LevelPhysics`]) as a point and its normal.

use std::collections::BTreeMap;

use crate::actor::{fresh_guid, Actor};
use crate::component::{
    Collider, Light, LightKind, Marker, MeshShape, StaticMesh, Transform, COLLIDER, LIGHT, MARKER,
    STATIC_MESH,
};
use crate::document::WorldDocument;
use crate::edit::{self, WorldEdit};
use crate::error::WorldEditorError;
use crate::math::{Quatd, Ray, Vec3d, Xform};
use crate::physics::LevelPhysics;

/// What to place.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A mesh file, relative to the project root.
    Mesh(String),
    /// A primitive shape, one metre across, with a matching collider.
    Primitive(MeshShape),
    Light(LightKind),
    /// A marker of a kind such as `spawn`.
    Marker(String),
    /// A prefab file: places an instance.
    Prefab(String),
}

impl Source {
    /// Reads `mesh:<path>`, `prefab:<path>`, `box`, `sphere`, `capsule`, `cylinder`, `plane`,
    /// `point_light`, `spot_light`, `sun` and `marker:<kind>`.
    pub fn parse(text: &str) -> Option<Source> {
        let text = text.trim();
        if let Some(path) = text.strip_prefix("mesh:") {
            return Some(Source::Mesh(path.to_string()));
        }
        if let Some(path) = text.strip_prefix("prefab:") {
            return Some(Source::Prefab(path.to_string()));
        }
        if let Some(kind) = text.strip_prefix("marker:") {
            return Some(Source::Marker(kind.to_string()));
        }
        Some(match text {
            "box" => Source::Primitive(MeshShape::Box),
            "sphere" => Source::Primitive(MeshShape::Sphere),
            "capsule" => Source::Primitive(MeshShape::Capsule),
            "cylinder" => Source::Primitive(MeshShape::Cylinder),
            "plane" => Source::Primitive(MeshShape::Plane),
            "point_light" => Source::Light(LightKind::Point),
            "spot_light" => Source::Light(LightKind::Spot),
            "sun" => Source::Light(LightKind::Directional),
            "marker" => Source::Marker("spawn".into()),
            _ if text.ends_with(".gltf") || text.ends_with(".glb") => Source::Mesh(text.into()),
            _ if text.ends_with(".prefab.ron") => Source::Prefab(text.into()),
            _ => return None,
        })
    }

    /// The name a new actor gets.
    pub fn name(&self) -> String {
        match self {
            Source::Mesh(path) | Source::Prefab(path) => {
                let file = path.rsplit('/').next().unwrap_or(path);
                let stem = file.split('.').next().unwrap_or(file);
                let mut chars = stem.chars();
                chars.next().map_or_else(String::new, |c| {
                    c.to_uppercase().collect::<String>() + chars.as_str()
                })
            }
            Source::Primitive(shape) => match shape {
                MeshShape::Box => "Box",
                MeshShape::Sphere => "Sphere",
                MeshShape::Capsule => "Capsule",
                MeshShape::Cylinder => "Cylinder",
                MeshShape::Plane => "Plane",
                MeshShape::Asset => "Mesh",
            }
            .into(),
            Source::Light(LightKind::Directional) => "Sun".into(),
            Source::Light(LightKind::Spot) => "Spot light".into(),
            Source::Light(LightKind::Point) => "Point light".into(),
            Source::Marker(kind) => {
                let mut chars = kind.chars();
                chars.next().map_or_else(
                    || "Marker".into(),
                    |c| c.to_uppercase().collect::<String>() + chars.as_str(),
                )
            }
        }
    }

    /// A new actor of this source at `world` (no parent), with a fresh GUID.
    pub fn actor(&self, world: &Xform) -> Actor {
        let mut actor = Actor::new(fresh_guid(), self.name())
            .with_transform(Transform::from_xform(world, None));
        match self {
            Source::Mesh(path) => {
                actor = actor.with(STATIC_MESH, StaticMesh::asset(path.clone()).to_value());
            }
            Source::Primitive(shape) => {
                actor = actor.with(
                    STATIC_MESH,
                    StaticMesh::primitive(*shape, [1.0; 3]).to_value(),
                );
                let size = if *shape == MeshShape::Plane {
                    [1.0, 0.02, 1.0]
                } else {
                    [1.0; 3]
                };
                actor = actor.with(COLLIDER, Collider::boxed(size, "default").to_value());
            }
            Source::Light(kind) => {
                let light = match kind {
                    LightKind::Directional => Light::sun(),
                    other => Light {
                        kind: *other,
                        ..Light::default()
                    },
                };
                actor = actor.with(LIGHT, light.to_value());
            }
            Source::Marker(kind) => actor = actor.with(MARKER, Marker::new(kind).to_value()),
            Source::Prefab(path) => actor = actor.with_prefab(path.clone()),
        }
        actor
    }

    /// How far above a surface its origin rests: the distance from its origin to its bottom.
    pub fn lift(&self, doc: &WorldDocument) -> f64 {
        match self {
            Source::Mesh(path) => crate::meshes::load_mesh_file(&doc.root, path)
                .ok()
                .map_or(0.0, |file| -file.bounds().0[1].min(0.0)),
            Source::Primitive(MeshShape::Plane) => 0.0,
            Source::Primitive(_) => 0.5,
            Source::Light(LightKind::Directional) => 10.0,
            Source::Light(_) => 1.5,
            Source::Marker(_) | Source::Prefab(_) => 0.0,
        }
    }
}

/// The world transform for something resting on `point` with surface `normal`: its up follows
/// the normal when `align` is on, and its origin sits `lift` above the surface.
pub fn rest_on(point: Vec3d, normal: Vec3d, lift: f64, align: bool, yaw_deg: f64) -> Xform {
    let up = if align {
        normal.normalize_or_zero()
    } else {
        Vec3d::Y
    };
    let tilt = if align {
        Quatd::from_to(Vec3d::Y, up)
    } else {
        Quatd::IDENTITY
    };
    let rotation = (tilt * Quatd::from_axis_angle(Vec3d::Y, yaw_deg.to_radians())).normalize();
    Xform {
        position: point + up * lift,
        rotation,
        scale: Vec3d::ONE,
    }
}

/// One actor of `source` resting where `ray` meets the level, or at `fallback` (a point on
/// the ground plane) when it meets nothing.
pub fn place(
    doc: &WorldDocument,
    physics: Option<&LevelPhysics>,
    source: &Source,
    ray: &Ray,
    align: bool,
) -> Result<WorldEdit, WorldEditorError> {
    let hit = physics.and_then(|p| p.raycast(ray, 1.0e5));
    let (point, normal) = match hit {
        Some(hit) => (hit.position, hit.normal),
        None => {
            let t = ray.plane_hit(Vec3d::ZERO, Vec3d::Y).ok_or_else(|| {
                WorldEditorError::Invalid("aim at a surface or the ground to place".into())
            })?;
            (ray.at(t), Vec3d::Y)
        }
    };
    let world = rest_on(point, normal, source.lift(doc), align, 0.0);
    place_at(doc, source, &world)
}

/// One actor of `source` at `world`.
pub fn place_at(
    doc: &WorldDocument,
    source: &Source,
    world: &Xform,
) -> Result<WorldEdit, WorldEditorError> {
    if let Source::Prefab(path) = source {
        return edit::prefab_place(doc, path, world, None);
    }
    let actor = source.actor(world);
    let mut e = WorldEdit::new(format!("Place {}", actor.name));
    e.select = Some(vec![actor.guid]);
    e.spawn.push(actor);
    Ok(e)
}

/// How a paint stroke scatters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaintSettings {
    /// Brush radius in metres.
    pub radius: f64,
    /// Instances per square metre the brush aims for.
    pub density: f64,
    /// No two instances closer than this, in metres.
    pub spacing: f64,
    /// Turn each one to a random heading.
    pub random_yaw: bool,
    /// Each one's uniform scale, between these.
    pub scale: [f64; 2],
    /// Up follows the surface.
    pub align_to_normal: bool,
}

impl Default for PaintSettings {
    fn default() -> Self {
        Self {
            radius: 2.0,
            density: 0.5,
            spacing: 0.8,
            random_yaw: true,
            scale: [0.8, 1.2],
            align_to_normal: false,
        }
    }
}

/// A paint stroke: dabs under the pointer, each scattering instances that keep their spacing
/// from the stroke's and from what was there already.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub settings: PaintSettings,
    pub source: Source,
    lift: f64,
    /// Positions to keep away from.
    taken: Vec<Vec3d>,
    pub placed: Vec<Actor>,
    seed: u64,
}

impl Stroke {
    /// Starts a stroke; actors of the same source already in the level keep their space.
    pub fn new(doc: &WorldDocument, source: Source, settings: PaintSettings, seed: u64) -> Self {
        let same = |a: &Actor| match &source {
            Source::Mesh(path) => a
                .component(STATIC_MESH)
                .and_then(StaticMesh::from_value)
                .is_some_and(|m| m.asset == *path),
            Source::Primitive(shape) => a
                .component(STATIC_MESH)
                .and_then(StaticMesh::from_value)
                .is_some_and(|m| m.shape == *shape),
            _ => a.name == source.name(),
        };
        let taken = doc
            .actors()
            .filter(|a| same(a))
            .map(|a| doc.world_xform(a.guid).position)
            .collect();
        Self {
            lift: source.lift(doc),
            settings,
            source,
            taken,
            placed: Vec::new(),
            seed: seed | 1,
        }
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// One dab centred on `centre`: new actors, already added to [`Stroke::placed`].
    /// `surface` answers where a downward ray meets the level.
    pub fn dab(
        &mut self,
        centre: Vec3d,
        surface: &dyn Fn(&Ray) -> Option<(Vec3d, Vec3d)>,
    ) -> Vec<Actor> {
        let s = self.settings;
        let r = s.radius.max(0.01);
        let area = std::f64::consts::PI * r * r;
        // Each dab fills the brush towards its density; existing instances count.
        let wanted = (s.density.max(0.0) * area).round() as usize;
        let have = self
            .taken
            .iter()
            .filter(|p| (**p - centre).with_component(1, 0.0).length() <= r)
            .count();
        let mut out = Vec::new();
        let mut tries = 0;
        while have + out.len() < wanted && tries < wanted * 8 + 8 {
            tries += 1;
            let angle = self.random() * std::f64::consts::TAU;
            let dist = r * self.random().sqrt();
            let at = centre + Vec3d::new(angle.cos() * dist, 0.0, angle.sin() * dist);
            let ray = Ray::new(at + Vec3d::Y * (r * 2.0 + 2.0), Vec3d::new(0.0, -1.0, 0.0));
            let Some((point, normal)) = surface(&ray) else {
                continue;
            };
            if self
                .taken
                .iter()
                .any(|p| p.distance(point + Vec3d::Y * self.lift) < s.spacing)
            {
                continue;
            }
            let yaw = if s.random_yaw {
                self.random() * 360.0
            } else {
                0.0
            };
            let scale = s.scale[0] + (s.scale[1] - s.scale[0]).max(0.0) * self.random();
            let mut world = rest_on(point, normal, self.lift * scale, s.align_to_normal, yaw);
            world.scale = Vec3d::ONE * scale.max(0.01);
            let actor = self.source.actor(&world);
            self.taken.push(world.position);
            out.push(actor);
        }
        self.placed.extend(out.iter().cloned());
        out
    }

    /// The whole stroke as one edit.
    pub fn finish(&self) -> WorldEdit {
        let mut e = WorldEdit::new(format!(
            "Paint {} × {}",
            self.placed.len(),
            self.source.name()
        ));
        e.spawn = self.placed.clone();
        e
    }
}

/// Copies of the selection in a grid: `counts` along X, Y and Z (the selection is the first
/// cell), `spacing` metres apart.
pub fn grid_array(
    doc: &WorldDocument,
    guids: &[u64],
    counts: [usize; 3],
    spacing: [f64; 3],
) -> Result<WorldEdit, WorldEditorError> {
    let total = counts.iter().map(|c| (*c).max(1)).product::<usize>();
    if total > 10_000 {
        return Err(WorldEditorError::Invalid(format!(
            "{total} copies is more than one array makes; 10,000 at most"
        )));
    }
    let roots = edit::roots_of(doc, guids);
    if roots.is_empty() {
        return Err(WorldEditorError::Invalid(
            "select actors to copy first".into(),
        ));
    }
    let mut e = WorldEdit::new(format!(
        "Array {} × {} × {}",
        counts[0], counts[1], counts[2]
    ));
    for x in 0..counts[0].max(1) {
        for y in 0..counts[1].max(1) {
            for z in 0..counts[2].max(1) {
                if x == 0 && y == 0 && z == 0 {
                    continue;
                }
                let offset = Vec3d::new(
                    x as f64 * spacing[0],
                    y as f64 * spacing[1],
                    z as f64 * spacing[2],
                );
                let copy = edit::duplicate(doc, &roots, offset);
                e.spawn.extend(copy.spawn);
            }
        }
    }
    e.select = Some(roots);
    Ok(e)
}

/// Drops each selected actor straight down onto what is below it, resting its bottom there.
/// `physics` must leave the selection out.
pub fn drop_to_floor(
    doc: &WorldDocument,
    physics: &LevelPhysics,
    guids: &[u64],
    bottoms: &BTreeMap<u64, f64>,
) -> WorldEdit {
    let mut items = Vec::new();
    for guid in edit::roots_of(doc, guids) {
        let mut world = doc.world_xform(guid);
        let lift = bottoms.get(&guid).copied().unwrap_or(0.0);
        let ray = Ray::new(
            world.position - Vec3d::Y * (lift - 0.01),
            Vec3d::new(0.0, -1.0, 0.0),
        );
        if let Some(hit) = physics.raycast(&ray, 1.0e5) {
            world.position.y = hit.position.y + lift;
            items.push((guid, world));
        }
    }
    let label = match items.as_slice() {
        [(guid, _)] => format!(
            "Drop {} to the floor",
            doc.actor(*guid).map_or("actor", |a| a.name.as_str())
        ),
        all => format!("Drop {} actors to the floor", all.len()),
    };
    edit::set_world_transforms(doc, &label, &items)
}

/// Where along an axis [`align`] lines things up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Min,
    Centre,
    Max,
    /// The first actor listed.
    First,
    /// Evenly between the two outermost.
    Distribute,
}

impl Anchor {
    pub fn parse(text: &str) -> Option<Anchor> {
        Some(match text {
            "min" => Anchor::Min,
            "centre" | "center" => Anchor::Centre,
            "max" => Anchor::Max,
            "first" => Anchor::First,
            "distribute" => Anchor::Distribute,
            _ => return None,
        })
    }
}

/// Lines the actors' origins up along world `axis` (0 X, 1 Y, 2 Z), or spaces them evenly.
pub fn align(doc: &WorldDocument, guids: &[u64], axis: usize, anchor: Anchor) -> WorldEdit {
    let roots = edit::roots_of(doc, guids);
    let axis = axis.min(2);
    let worlds: Vec<(u64, Xform)> = roots.iter().map(|g| (*g, doc.world_xform(*g))).collect();
    let values: Vec<f64> = worlds
        .iter()
        .map(|(_, w)| w.position.component(axis))
        .collect();
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let name = ["X", "Y", "Z"][axis];
    let mut items = Vec::new();
    match anchor {
        Anchor::Distribute => {
            let mut order: Vec<usize> = (0..worlds.len()).collect();
            order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
            let n = order.len().max(2) - 1;
            for (rank, index) in order.into_iter().enumerate() {
                let (guid, mut world) = worlds[index];
                world.position = world
                    .position
                    .with_component(axis, lo + (hi - lo) * rank as f64 / n as f64);
                items.push((guid, world));
            }
        }
        _ => {
            let target = match anchor {
                Anchor::Min => lo,
                Anchor::Max => hi,
                Anchor::Centre => (lo + hi) * 0.5,
                _ => values.first().copied().unwrap_or(0.0),
            };
            for (guid, mut world) in worlds {
                world.position = world.position.with_component(axis, target);
                items.push((guid, world));
            }
        }
    }
    let label = match anchor {
        Anchor::Distribute => format!("Space {} actors along {name}", items.len()),
        _ => format!("Align {} actors on {name}", items.len()),
    };
    edit::set_world_transforms(doc, &label, &items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::tags_value;
    use crate::physics::QueryOptions;

    fn floor() -> WorldDocument {
        let mut doc = WorldDocument::new("/nowhere");
        doc.insert(
            Actor::new(1, "Floor")
                .with_transform(Transform::at([0.0, -0.5, 0.0]))
                .with(
                    COLLIDER,
                    Collider::boxed([40.0, 1.0, 40.0], "concrete").to_value(),
                ),
        );
        doc
    }

    fn physics(doc: &WorldDocument) -> LevelPhysics {
        LevelPhysics::build(doc, &QueryOptions::default()).unwrap()
    }

    #[test]
    fn a_click_rests_a_box_on_the_floor() {
        let doc = floor();
        let world = physics(&doc);
        let ray = Ray::new(Vec3d::new(3.0, 10.0, 2.0), Vec3d::new(0.0, -1.0, 0.0));
        let e = place(
            &doc,
            Some(&world),
            &Source::Primitive(MeshShape::Box),
            &ray,
            false,
        )
        .unwrap();
        let p = e.spawn[0].transform().position;
        assert!(
            (p[1] - 0.5).abs() < 1e-6 && (p[0] - 3.0).abs() < 1e-9,
            "{p:?}"
        );
        assert_eq!(e.select, Some(vec![e.spawn[0].guid]));
        assert_eq!(
            Source::parse("point_light"),
            Some(Source::Light(LightKind::Point))
        );
        assert_eq!(Source::parse("mesh:a/rock.gltf").unwrap().name(), "Rock");
        assert_eq!(Source::parse("nonsense"), None);
    }

    #[test]
    fn a_paint_stroke_keeps_its_spacing_and_density() {
        let doc = floor();
        let world = physics(&doc);
        let surface = |ray: &Ray| world.raycast(ray, 1e5).map(|h| (h.position, h.normal));
        let settings = PaintSettings {
            radius: 3.0,
            density: 1.0,
            spacing: 1.0,
            ..PaintSettings::default()
        };
        let mut stroke = Stroke::new(&doc, Source::Primitive(MeshShape::Sphere), settings, 42);
        for step in 0..5 {
            stroke.dab(Vec3d::new(step as f64 * 0.5, 0.0, 0.0), &surface);
        }
        let placed: Vec<Vec3d> = stroke
            .placed
            .iter()
            .map(|a| Vec3d::from_array(a.transform().position))
            .collect();
        assert!(placed.len() >= 10, "{} placed", placed.len());
        for (i, a) in placed.iter().enumerate() {
            for b in &placed[i + 1..] {
                assert!(a.distance(*b) >= 1.0 - 1e-9);
            }
        }
        // A second stroke over the same ground keeps away from the first.
        let mut doc2 = doc.clone();
        for actor in &stroke.placed {
            doc2.insert(actor.clone());
        }
        let mut again = Stroke::new(&doc2, Source::Primitive(MeshShape::Sphere), settings, 7);
        let more = again.dab(Vec3d::ZERO, &surface);
        for a in &more {
            let p = Vec3d::from_array(a.transform().position);
            assert!(placed.iter().all(|q| q.distance(p) >= 1.0 - 1e-9));
        }
        assert_eq!(stroke.finish().spawn.len(), placed.len());
    }

    #[test]
    fn helpers_drop_align_and_array() {
        let mut doc = floor();
        for (guid, x, y) in [(2u64, 0.0, 3.0), (3, 4.0, 5.0), (4, 1.0, 1.0)] {
            doc.insert(
                Actor::new(guid, format!("Crate {guid}"))
                    .with_transform(Transform::at([x, y, 0.0]))
                    .with(crate::component::TAGS, tags_value(&["prop"])),
            );
        }
        let skip = [2, 3, 4].into_iter().collect();
        let world = LevelPhysics::build(
            &doc,
            &QueryOptions {
                skip,
                ..QueryOptions::default()
            },
        )
        .unwrap();
        let bottoms = [(2, 0.5), (3, 0.5), (4, 0.5)].into_iter().collect();
        let dropped = drop_to_floor(&doc, &world, &[2, 3], &bottoms);
        assert_eq!(dropped.set.len(), 2);
        let aligned = align(&doc, &[2, 3, 4], 0, Anchor::Max);
        assert_eq!(aligned.set.len(), 3);
        let spaced = align(&doc, &[2, 3, 4], 1, Anchor::Distribute);
        assert_eq!(spaced.set.len(), 3);
        let array = grid_array(&doc, &[2], [3, 1, 2], [2.0, 0.0, 2.0]).unwrap();
        assert_eq!(array.spawn.len(), 5);
        assert!(grid_array(&doc, &[2], [200, 200, 1], [1.0; 3]).is_err());
    }
}
