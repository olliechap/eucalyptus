//! Skeleton Row as data: the scene file format and the loader that builds the physics world.
//!
//! A scene is a list of named, tagged primitives (box, capsule, beam), each with a surface kind,
//! plus named markers. The loader spawns one static or kinematic `euc_physics` collider per
//! piece. Each collider's `user_tag` carries the engine's climb and ladder bits, one bit for the
//! surface kind and the piece's index, so a query hit names the piece it hit. A piece tagged
//! `lattice` is open steel whose collider is its solid outline: it goes on [`LATTICE_LAYER`],
//! which the camera passes through.

use std::collections::BTreeMap;

use euc_ecs::{Entity, World};
use euc_gameplay::camera::quat_mul;
use euc_gameplay::Checkpoint;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_physics::{Collider, CollisionLayer, RigidBody, ShapeRef, WorldTransform};
use serde::{Deserialize, Serialize};

/// The newest scene format this build reads.
pub const SCENE_VERSION: u16 = 1;
/// Tag bit the engine's movement climbs (`MovementParams::climbable_tag`).
pub const CLIMBABLE_BIT: u32 = 1;
/// Tag bit the engine's movement treats as a ladder (`MovementParams::ladder_tag`).
pub const LADDER_BIT: u32 = 2;
/// The collision layer of open lattices: solid to Troy and to queries, but the camera's sweep
/// leaves it out, so the camera sees through the mast instead of pinning against it.
pub const LATTICE_LAYER: CollisionLayer = CollisionLayer::new(1).unwrap();
const SURFACE_SHIFT: u32 = 4;
const INDEX_SHIFT: u32 = 16;

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    #[error("scene parse: {0}")]
    Parse(String),
    #[error("scene version {0} is newer than this build reads ({SCENE_VERSION})")]
    Version(u16),
    #[error("scene piece {name}: {message}")]
    Piece { name: String, message: String },
    #[error("scene has {0} pieces; at most 65535 fit in a collider tag")]
    TooMany(usize),
    #[error("scene has no marker named {0}")]
    MissingMarker(String),
    #[error("scene has no piece named {0}")]
    MissingPiece(String),
}

/// What a surface is to the game. Water, ladders and checkpoints are trigger volumes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Surface {
    /// Hard ground: a landing on it at speed is a slab.
    Slab,
    /// The pool's water volume.
    Water,
    /// A narrow walkable top (struts, the jib's top chord) with wind push and edge falls.
    Beam,
    Ladder,
    /// Walkable steel or furniture.
    Footing,
    /// The hoist cage, moved by the game.
    Hoist,
    Checkpoint,
    /// The crane's lattice, climbable on every face.
    Mast,
}

impl Surface {
    pub const ALL: [Surface; 8] = [
        Surface::Slab,
        Surface::Water,
        Surface::Beam,
        Surface::Ladder,
        Surface::Footing,
        Surface::Hoist,
        Surface::Checkpoint,
        Surface::Mast,
    ];

    fn index(self) -> u32 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u32
    }

    /// This surface's bit in a collider tag. Use it with `QueryFilter::any_tags`.
    pub fn bit(self) -> u32 {
        1 << (SURFACE_SHIFT + self.index())
    }

    /// The surface a collider tag names.
    pub fn from_tag(tag: u32) -> Option<Surface> {
        Self::ALL.into_iter().find(|s| tag & s.bit() != 0)
    }

    pub fn is_sensor(self) -> bool {
        matches!(self, Surface::Water | Surface::Ladder | Surface::Checkpoint)
    }
}

/// A piece's shape. Corners and end points are world metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// A box between two corners, turned by the piece's `yaw_deg` about its centre.
    Box { min: [f64; 3], max: [f64; 3] },
    /// A capsule between two end points (rebar, cables).
    Capsule {
        a: [f64; 3],
        b: [f64; 3],
        radius: f32,
    },
    /// A beam whose top centre line runs from `from` to `to`.
    Beam {
        from: [f64; 3],
        to: [f64; 3],
        width: f32,
        depth: f32,
    },
}

/// A checkpoint on a `Checkpoint` piece: where a slab respawns Troy.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckpointDef {
    pub id: u32,
    pub respawn: [f64; 3],
    #[serde(default)]
    pub yaw_deg: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub name: String,
    pub surface: Surface,
    /// Free tags, such as `crane`, `deck` or `round:2`.
    #[serde(default)]
    pub tags: Vec<String>,
    pub shape: Shape,
    /// Turn about +Y, for boxes. A ladder's climber stands on its local +Z side.
    #[serde(default)]
    pub yaw_deg: f32,
    #[serde(default)]
    pub checkpoint: Option<CheckpointDef>,
    /// Pieces the game moves, by name: `hoist` (the cage) and `trolley`.
    #[serde(default)]
    pub mover: Option<String>,
}

/// A named point, such as a jump spot or where the crowd gathers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub name: String,
    pub pos: [f64; 3],
    #[serde(default)]
    pub yaw_deg: f32,
}

/// A scene file (`content/scenes/*.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneFile {
    pub version: u16,
    pub name: String,
    #[serde(default)]
    pub pieces: Vec<Piece>,
    #[serde(default)]
    pub markers: Vec<Marker>,
}

pub fn pos(p: [f64; 3]) -> WorldPos {
    WorldPos(DVec3::new(p[0], p[1], p[2]))
}

fn finite3(p: [f64; 3]) -> bool {
    p.iter().all(|v| v.is_finite())
}

/// Yaw in radians from a scene's degrees.
pub fn yaw_rad(deg: f32) -> f32 {
    deg.to_radians()
}

/// A beam's top centre line, for the beam walk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamTop {
    pub from: WorldPos,
    pub to: WorldPos,
    pub half_width: f32,
}

impl BeamTop {
    /// Unit direction along the beam, on the ground plane.
    pub fn along(&self) -> Vec3 {
        let d = self.to.relative_to(self.from);
        Vec3::new(d.x, 0.0, d.z).normalize_or_zero()
    }

    /// Unit direction across the beam, on the ground plane.
    pub fn across(&self) -> Vec3 {
        let a = self.along();
        Vec3::new(-a.z, 0.0, a.x)
    }

    /// Signed distance of `p` from the centre line, across the beam.
    pub fn offset(&self, p: WorldPos) -> f32 {
        p.relative_to(self.from).dot(self.across())
    }

    /// Distance of `p` along the beam from `from`.
    pub fn station(&self, p: WorldPos) -> f32 {
        p.relative_to(self.from).dot(self.along())
    }

    pub fn length(&self) -> f32 {
        let d = self.to.relative_to(self.from);
        Vec3::new(d.x, 0.0, d.z).length()
    }
}

impl Piece {
    fn error(&self, message: impl Into<String>) -> SceneError {
        SceneError::Piece {
            name: self.name.clone(),
            message: message.into(),
        }
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    fn validate(&self) -> Result<(), SceneError> {
        if self.name.is_empty() {
            return Err(self.error("needs a name"));
        }
        if !self.yaw_deg.is_finite() {
            return Err(self.error("yaw_deg must be a number"));
        }
        match &self.shape {
            Shape::Box { min, max } => {
                if !finite3(*min) || !finite3(*max) || (0..3).any(|i| max[i] <= min[i]) {
                    return Err(self.error("box max must be above min on every axis"));
                }
            }
            Shape::Capsule { a, b, radius } => {
                if !finite3(*a) || !finite3(*b) || !(radius.is_finite() && *radius > 0.0) {
                    return Err(self.error("capsule needs finite ends and a radius above 0"));
                }
            }
            Shape::Beam {
                from,
                to,
                width,
                depth,
            } => {
                let ok = finite3(*from)
                    && finite3(*to)
                    && width.is_finite()
                    && *width > 0.0
                    && depth.is_finite()
                    && *depth > 0.0
                    && pos(*to).distance(pos(*from)) > 0.01;
                if !ok {
                    return Err(self.error("beam needs two distinct ends, width and depth"));
                }
            }
        }
        if self.surface == Surface::Ladder && !matches!(self.shape, Shape::Box { .. }) {
            return Err(self.error("a ladder must be a box"));
        }
        match (&self.checkpoint, self.surface) {
            (Some(cp), Surface::Checkpoint) if finite3(cp.respawn) && cp.yaw_deg.is_finite() => {}
            (None, Surface::Checkpoint) => {
                return Err(self.error("a checkpoint needs `checkpoint`"))
            }
            (Some(_), Surface::Checkpoint) => return Err(self.error("bad checkpoint respawn")),
            (Some(_), _) => return Err(self.error("only a Checkpoint piece has `checkpoint`")),
            (None, _) => {}
        }
        Ok(())
    }

    /// Centre, rotation and collider shape.
    pub fn placement(&self) -> (WorldPos, Quat, ShapeRef) {
        match &self.shape {
            Shape::Box { min, max } => {
                let (min, max) = (pos(*min), pos(*max));
                let half = max.relative_to(min) * 0.5;
                (
                    min.offset(half),
                    Quat::from_axis_angle(Vec3::UP, yaw_rad(self.yaw_deg)),
                    ShapeRef::cuboid(half),
                )
            }
            Shape::Capsule { a, b, radius } => {
                let (a, b) = (pos(*a), pos(*b));
                let d = b.relative_to(a);
                let len = d.length();
                (
                    a.offset(d * 0.5),
                    rotation_from_up(d * (1.0 / len.max(1e-6))),
                    ShapeRef::capsule(len * 0.5, *radius),
                )
            }
            Shape::Beam {
                from,
                to,
                width,
                depth,
            } => {
                let (from, to) = (pos(*from), pos(*to));
                let d = to.relative_to(from);
                let horizontal = (d.x * d.x + d.z * d.z).sqrt();
                let yaw = Quat::from_axis_angle(Vec3::UP, (-d.z).atan2(d.x));
                let pitch = Quat::from_axis_angle(Vec3::Z, d.y.atan2(horizontal));
                let rot = quat_mul(yaw, pitch);
                let down = rot.rotate(Vec3::Y) * (-0.5 * depth);
                (
                    from.offset(d * 0.5 + down),
                    rot,
                    ShapeRef::cuboid(Vec3::new(d.length() * 0.5, depth * 0.5, width * 0.5)),
                )
            }
        }
    }

    /// The beam's top line, for `Beam` pieces with a beam shape.
    pub fn beam_top(&self) -> Option<BeamTop> {
        match &self.shape {
            Shape::Beam {
                from, to, width, ..
            } => Some(BeamTop {
                from: pos(*from),
                to: pos(*to),
                half_width: width * 0.5,
            }),
            _ => None,
        }
    }

    /// World-axis bounds of a box piece (ignoring yaw).
    pub fn box_bounds(&self) -> Option<(WorldPos, WorldPos)> {
        match &self.shape {
            Shape::Box { min, max } => Some((pos(*min), pos(*max))),
            _ => None,
        }
    }
}

/// Rotation that turns +Y onto `dir`.
fn rotation_from_up(dir: Vec3) -> Quat {
    let axis = Vec3::Y.cross(dir);
    let s = axis.length();
    let c = Vec3::Y.dot(dir);
    if s < 1e-6 {
        return if c >= 0.0 {
            Quat::IDENTITY
        } else {
            Quat::from_axis_angle(Vec3::X, std::f32::consts::PI)
        };
    }
    Quat::from_axis_angle(axis, s.atan2(c))
}

/// The tag a piece's collider carries.
pub fn piece_tag(surface: Surface, index: usize) -> u32 {
    let engine = match surface {
        Surface::Mast => CLIMBABLE_BIT,
        Surface::Ladder => LADDER_BIT,
        _ => 0,
    };
    engine | surface.bit() | ((index as u32 + 1) << INDEX_SHIFT)
}

/// The piece index a collider tag names.
pub fn piece_index(tag: u32) -> Option<usize> {
    let i = tag >> INDEX_SHIFT;
    (i > 0).then(|| i as usize - 1)
}

impl SceneFile {
    pub fn from_ron(text: &str) -> Result<Self, SceneError> {
        let scene: Self =
            euc_reflect::from_ron(text).map_err(|e| SceneError::Parse(e.to_string()))?;
        scene.validate()?;
        Ok(scene)
    }

    pub fn to_ron(&self) -> Result<String, SceneError> {
        euc_reflect::to_ron(self).map_err(|e| SceneError::Parse(e.to_string()))
    }

    /// Version, unique names and every piece's shape.
    pub fn validate(&self) -> Result<(), SceneError> {
        if self.version > SCENE_VERSION {
            return Err(SceneError::Version(self.version));
        }
        if self.pieces.len() >= 0xffff {
            return Err(SceneError::TooMany(self.pieces.len()));
        }
        let mut names = BTreeMap::new();
        for p in &self.pieces {
            p.validate()?;
            if names.insert(p.name.as_str(), ()).is_some() {
                return Err(p.error("name is used twice"));
            }
        }
        for m in &self.markers {
            if !finite3(m.pos) || !m.yaw_deg.is_finite() {
                return Err(SceneError::Piece {
                    name: m.name.clone(),
                    message: "marker needs a finite position".into(),
                });
            }
        }
        Ok(())
    }

    pub fn piece(&self, name: &str) -> Result<&Piece, SceneError> {
        self.pieces
            .iter()
            .find(|p| p.name == name)
            .ok_or_else(|| SceneError::MissingPiece(name.to_string()))
    }

    pub fn marker(&self, name: &str) -> Result<&Marker, SceneError> {
        self.markers
            .iter()
            .find(|m| m.name == name)
            .ok_or_else(|| SceneError::MissingMarker(name.to_string()))
    }

    /// Spawns a collider entity per piece. See [`build_physics`].
    pub fn spawn(&self, world: &mut World) -> LoadedScene {
        build_physics(world, &self.pieces)
    }
}

/// Builds the physics world from a list of named, tagged primitives: one collider entity per
/// piece, in a world that has the physics plugin. This is the only place a scene's source meets
/// the engine, so the source can change (the world editor's level files) without the rules.
pub fn build_physics(world: &mut World, pieces: &[Piece]) -> LoadedScene {
    let mut entities = Vec::with_capacity(pieces.len());
    let mut movers: BTreeMap<String, Vec<MoverPart>> = BTreeMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        let (center, rotation, shape) = piece.placement();
        let tag = piece_tag(piece.surface, index);
        let collider = if piece.surface.is_sensor() {
            Collider::sensor(shape)
        } else {
            Collider::new(shape)
        };
        let e = world.spawn();
        let transform = WorldTransform {
            position: center,
            rotation,
        };
        let _ = world.insert(e, transform);
        let _ = world.insert(
            e,
            Collider {
                user_tag: tag,
                layer: if piece.has_tag("lattice") {
                    LATTICE_LAYER
                } else {
                    collider.layer
                },
                ..collider
            },
        );
        if let Some(mover) = &piece.mover {
            let _ = world.insert(e, RigidBody::kinematic());
            movers.entry(mover.clone()).or_default().push(MoverPart {
                entity: e,
                home: transform,
            });
        }
        if let Some(cp) = piece.checkpoint {
            let _ = world.insert(
                e,
                Checkpoint {
                    id: cp.id,
                    respawn: pos(cp.respawn),
                    respawn_yaw: yaw_rad(cp.yaw_deg),
                },
            );
        }
        entities.push(e);
    }
    LoadedScene { entities, movers }
}

/// One collider of a moving piece and where the scene put it.
#[derive(Clone, Copy, Debug)]
pub struct MoverPart {
    pub entity: Entity,
    pub home: WorldTransform,
}

/// The entities a scene spawned, by piece index, and its moving parts by mover name.
#[derive(Clone, Debug, Default)]
pub struct LoadedScene {
    pub entities: Vec<Entity>,
    pub movers: BTreeMap<String, Vec<MoverPart>>,
}

impl LoadedScene {
    /// Moves every part of `mover` by `offset` from where the scene put it.
    pub fn place_mover(&self, world: &mut World, mover: &str, offset: Vec3) {
        for part in self.movers.get(mover).into_iter().flatten() {
            let _ = world.insert(
                part.entity,
                WorldTransform {
                    position: part.home.position.offset(offset),
                    rotation: part.home.rotation,
                },
            );
        }
    }
}

/// The scene shipped with the game.
pub const SKELETON_ROW: &str = include_str!("../content/scenes/skeleton-row.ron");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skeleton_row_loads_and_names_every_kind() {
        let scene = SceneFile::from_ron(SKELETON_ROW).unwrap();
        assert_eq!(scene.version, SCENE_VERSION);
        for kind in Surface::ALL {
            assert!(
                scene.pieces.iter().any(|p| p.surface == kind),
                "no {kind:?} piece"
            );
        }
        let water = scene.piece("pool.water").unwrap();
        assert_eq!(water.surface, Surface::Water);
        let (min, max) = water.box_bounds().unwrap();
        assert_eq!((max.0.x - min.0.x, max.0.z - min.0.z), (12.0, 5.0));
        assert!((max.0.y - 127.7).abs() < 1e-9);
        assert!(scene.marker("pool.centre").is_ok());
    }

    #[test]
    fn tags_round_trip() {
        for (i, s) in Surface::ALL.into_iter().enumerate() {
            let tag = piece_tag(s, i * 7);
            assert_eq!(Surface::from_tag(tag), Some(s));
            assert_eq!(piece_index(tag), Some(i * 7));
        }
        assert_eq!(piece_tag(Surface::Mast, 0) & CLIMBABLE_BIT, CLIMBABLE_BIT);
        assert_eq!(piece_tag(Surface::Ladder, 0) & LADDER_BIT, LADDER_BIT);
        assert_eq!(
            piece_tag(Surface::Slab, 0) & (CLIMBABLE_BIT | LADDER_BIT),
            0
        );
    }

    #[test]
    fn beam_placement_puts_the_top_on_the_line() {
        let piece = Piece {
            name: "b".into(),
            surface: Surface::Beam,
            tags: vec![],
            shape: Shape::Beam {
                from: [0.0, 10.0, 0.0],
                to: [0.0, 10.0, 8.0],
                width: 0.6,
                depth: 0.4,
            },
            yaw_deg: 0.0,
            checkpoint: None,
            mover: None,
        };
        let (c, rot, _) = piece.placement();
        assert!((c.0.y - 9.8).abs() < 1e-6 && (c.0.z - 4.0).abs() < 1e-5);
        let x = rot.rotate(Vec3::X);
        assert!((x.z - 1.0).abs() < 1e-5, "{x:?}");
        let top = piece.beam_top().unwrap();
        assert!((top.offset(pos([0.2, 10.0, 3.0])).abs() - 0.2).abs() < 1e-5);
        assert!((top.station(pos([0.0, 10.0, 3.0])) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn bad_scenes_are_refused() {
        let bad = r#"(version: 1, name: "x", pieces: [
            (name: "a", surface: Slab, shape: Box(min: (0.0, 0.0, 0.0), max: (0.0, 1.0, 1.0))),
        ])"#;
        assert!(matches!(
            SceneFile::from_ron(bad),
            Err(SceneError::Piece { .. })
        ));
        assert!(matches!(
            SceneFile::from_ron(r#"(version: 9, name: "x")"#),
            Err(SceneError::Version(9))
        ));
        assert!(matches!(
            SceneFile::from_ron("nope"),
            Err(SceneError::Parse(_))
        ));
        let dup = r#"(version: 1, name: "x", pieces: [
            (name: "a", surface: Slab, shape: Box(min: (0.0, 0.0, 0.0), max: (1.0, 1.0, 1.0))),
            (name: "a", surface: Slab, shape: Box(min: (0.0, 0.0, 0.0), max: (1.0, 1.0, 1.0))),
        ])"#;
        assert!(SceneFile::from_ron(dup).is_err());
    }
}
