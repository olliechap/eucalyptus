//! Handles, descriptors, shapes, materials, collision layers and errors.

use std::sync::Arc;

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec3, WorldPos};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::cooked::CookedShapeRef;
use crate::serde_math;

macro_rules! handle {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
        pub struct $name {
            index: u32,
            generation: u32,
        }

        impl $name {
            pub(crate) const fn new(index: u32, generation: u32) -> Self {
                Self { index, generation }
            }

            pub fn index(self) -> u32 {
                self.index
            }

            pub fn generation(self) -> u32 {
                self.generation
            }

            /// Generation in the high 32 bits, index in the low 32 bits.
            pub fn to_bits(self) -> u64 {
                (u64::from(self.generation) << 32) | u64::from(self.index)
            }

            pub fn from_bits(bits: u64) -> Self {
                Self {
                    index: bits as u32,
                    generation: (bits >> 32) as u32,
                }
            }
        }
    };
}

handle!(
    /// A body in one [`crate::PhysicsWorld`]. Stale handles are rejected, never reused silently.
    BodyHandle
);
handle!(
    /// A collider attached to a body.
    ColliderHandle
);
handle!(
    /// A joint between two bodies, or between a body and the world.
    JointHandle
);
handle!(
    /// A static collider batch in one [`crate::PhysicsWorld`] (PHYS-06b).
    StaticBatchId
);

/// Errors at the crate boundary. Bad content and bad input come back as values.
#[derive(Error, Debug, Clone, PartialEq)]
pub enum PhysicsError {
    #[error("invalid shape: {0}")]
    InvalidShape(String),
    #[error("invalid value: {0}")]
    InvalidValue(String),
    #[error("handle {0:#x} is stale or unknown")]
    StaleHandle(u64),
    #[error("position is {distance:.0} m from the physics origin; the limit is {limit:.0} m")]
    OutOfRegion { distance: f64, limit: f64 },
    #[error("invalid joint: {0}")]
    InvalidJoint(String),
    #[error("invalid world description: {0}")]
    InvalidDesc(String),
    #[error("snapshot from incompatible build or schema")]
    SnapshotMismatch,
    #[error("corrupt snapshot: {0}")]
    SnapshotCorrupt(String),
    #[error("{limit} dynamic bodies are awake, the physics.max_active_bodies limit")]
    TooManyBodies { limit: u32 },
    #[error("rewind time {requested:?} outside window [{oldest}, {newest}]")]
    RewindOutOfRange {
        requested: euc_kernel::TickTime,
        oldest: u64,
        newest: u64,
    },
    #[error("this world does not allow a body to move to another entity (set_allow_rebind)")]
    RebindNotAllowed,
    /// An app in one job mode was asked to run its physics on a pool in another (PHYS-46), such
    /// as a Deterministic app's physics on a Normal pool, which the app's determinism does not
    /// cover.
    #[error(
        "the app runs its jobs in {app:?} mode, but its physics was given a pool in {pool:?} mode"
    )]
    JobModeMismatch {
        app: euc_kernel::JobMode,
        pool: euc_kernel::JobMode,
    },
}

pub(crate) fn finite(name: &str, value: f32) -> Result<f32, PhysicsError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(PhysicsError::InvalidValue(format!("{name} is {value}")))
    }
}

pub(crate) fn finite_vec(name: &str, v: Vec3) -> Result<Vec3, PhysicsError> {
    if v.x.is_finite() && v.y.is_finite() && v.z.is_finite() {
        Ok(v)
    } else {
        Err(PhysicsError::InvalidValue(format!("{name} is {v:?}")))
    }
}

pub(crate) fn finite_pos(name: &str, p: WorldPos) -> Result<WorldPos, PhysicsError> {
    if p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite() {
        Ok(p)
    } else {
        Err(PhysicsError::InvalidValue(format!("{name} is {p:?}")))
    }
}

/// Returns a unit rotation, or an error for a zero or non-finite quaternion.
pub(crate) fn unit_quat(name: &str, q: Quat) -> Result<Quat, PhysicsError> {
    let n = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
    if !n.is_finite() || n < 1e-6 {
        return Err(PhysicsError::InvalidValue(format!("{name} is {q:?}")));
    }
    Ok(Quat {
        x: q.x / n,
        y: q.y / n,
        z: q.z / n,
        w: q.w / n,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BodyKind {
    #[default]
    Dynamic,
    /// Moved by the caller through kinematic targets; pushes dynamics, is not pushed.
    Kinematic,
    Static,
}

/// How a dynamic body gets its mass.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum MassProps {
    /// From the colliders' shapes and their material density.
    #[default]
    Auto,
    /// Given directly. Collider densities are ignored.
    Explicit {
        mass: f32,
        #[serde(with = "serde_math::vec3")]
        center_of_mass: Vec3,
        /// Principal moments of inertia about the centre of mass.
        #[serde(with = "serde_math::vec3")]
        inertia: Vec3,
    },
}

/// Continuous collision detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Ccd {
    /// Discrete contacts only.
    Off,
    /// Contacts are predicted one tick ahead at the swept-CCD speed.
    #[default]
    Speculative,
    /// Speculative, plus time-of-impact sweeps while faster than `ccd_swept_speed_mps`.
    Swept,
}

/// A collision shape. All sizes are in metres and must be finite and positive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShapeRef {
    Sphere {
        radius: f32,
    },
    /// Along local Y. `half_height` is the half length of the straight part.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    Box {
        #[serde(with = "serde_math::vec3")]
        half_extents: Vec3,
    },
    /// Along local Y. The cooker never emits one, but a game's code or data can place one, and a
    /// capsule's contact with a level cylinder whose axis lies inside it is not exact (PHYS-26).
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// The convex hull of the points.
    ConvexHull {
        #[serde(with = "serde_math::vec3_list")]
        points: Vec<Vec3>,
    },
    /// Triangles; static or kinematic bodies only in practice.
    TriMesh {
        #[serde(with = "serde_math::vec3_list")]
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
    },
    /// A grid of heights, row-major: `heights[row * cols + col]`. Rows run along local Z and
    /// columns along local X. `scale` is the total size of the grid on each axis. It is ground: solid below, and
    /// met from above. A ceiling is a mesh. (The default step still turns most bodies back that come from below. The in-house one
    /// lets them up.)
    HeightField {
        rows: u32,
        cols: u32,
        heights: Vec<f32>,
        #[serde(with = "serde_math::vec3")]
        scale: Vec3,
    },
    /// A cooked `.mphys` shape (PHYS-04): loaded without rebuilding hulls, and shared by every
    /// collider in a world that uses the same bytes.
    Cooked(CookedShapeRef),
}

impl ShapeRef {
    /// Whether it is a triangle mesh or a height field, cooked or not.
    pub(crate) fn is_surface(&self) -> bool {
        use euc_physics_format::ShapeKind;
        match self {
            Self::TriMesh { .. } | Self::HeightField { .. } => true,
            Self::Cooked(cooked) => {
                matches!(cooked.kind(), ShapeKind::TriMesh | ShapeKind::HeightField)
            }
            _ => false,
        }
    }

    pub fn sphere(radius: f32) -> Self {
        Self::Sphere { radius }
    }

    pub fn capsule(half_height: f32, radius: f32) -> Self {
        Self::Capsule {
            half_height,
            radius,
        }
    }

    pub fn cuboid(half_extents: Vec3) -> Self {
        Self::Box { half_extents }
    }

    /// Checks sizes, point data, PHYS-24's hull cap and PHYS-29's triangle cap, as
    /// `attach_collider` does.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        let shape = crate::convert::shared_shape(self)?;
        crate::convert::check_caps(&*shape).map_err(PhysicsError::InvalidShape)
    }
}

/// One of 64 collision layers. Layer names and presets are project data.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct CollisionLayer(u8);

impl CollisionLayer {
    pub const DEFAULT: Self = Self(0);
    pub const COUNT: u8 = 64;

    /// `None` when `index` is 64 or more.
    pub const fn new(index: u8) -> Option<Self> {
        if index < Self::COUNT {
            Some(Self(index))
        } else {
            None
        }
    }

    pub const fn index(self) -> u8 {
        self.0
    }

    pub const fn mask(self) -> LayerMask {
        LayerMask(1u64 << self.0)
    }
}

/// A set of collision layers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LayerMask(pub u64);

impl LayerMask {
    pub const ALL: Self = Self(u64::MAX);
    pub const NONE: Self = Self(0);

    pub fn from_layers(layers: &[CollisionLayer]) -> Self {
        Self(layers.iter().fold(0, |acc, l| acc | (1u64 << l.0)))
    }

    pub const fn contains(self, layer: CollisionLayer) -> bool {
        self.0 & (1u64 << layer.0) != 0
    }

    pub const fn with(self, layer: CollisionLayer) -> Self {
        Self(self.0 | (1u64 << layer.0))
    }

    pub const fn without(self, layer: CollisionLayer) -> Self {
        Self(self.0 & !(1u64 << layer.0))
    }
}

impl Default for LayerMask {
    fn default() -> Self {
        Self::ALL
    }
}

/// Which layers make contacts and trigger events with which. Symmetric; every pair collides
/// by default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<u64>", into = "Vec<u64>")]
pub struct CollisionMatrix {
    rows: Vec<u64>,
}

impl CollisionMatrix {
    pub fn all() -> Self {
        Self {
            rows: vec![u64::MAX; CollisionLayer::COUNT as usize],
        }
    }

    pub fn set(&mut self, a: CollisionLayer, b: CollisionLayer, collide: bool) {
        let (ai, bi) = (a.0 as usize, b.0 as usize);
        if collide {
            self.rows[ai] |= 1u64 << b.0;
            self.rows[bi] |= 1u64 << a.0;
        } else {
            self.rows[ai] &= !(1u64 << b.0);
            self.rows[bi] &= !(1u64 << a.0);
        }
    }

    pub fn collides(&self, a: CollisionLayer, b: CollisionLayer) -> bool {
        self.rows[a.0 as usize] & (1u64 << b.0) != 0
    }

    /// The layers `layer` collides with.
    pub fn row(&self, layer: CollisionLayer) -> LayerMask {
        LayerMask(self.rows[layer.0 as usize])
    }
}

impl Default for CollisionMatrix {
    fn default() -> Self {
        Self::all()
    }
}

impl TryFrom<Vec<u64>> for CollisionMatrix {
    type Error = String;

    fn try_from(rows: Vec<u64>) -> Result<Self, Self::Error> {
        if rows.len() != CollisionLayer::COUNT as usize {
            return Err(format!(
                "collision matrix needs 64 rows, found {}",
                rows.len()
            ));
        }
        for (i, row) in rows.iter().enumerate() {
            for (j, other) in rows.iter().enumerate() {
                let ij = row & (1u64 << j) != 0;
                let ji = other & (1u64 << i) != 0;
                if ij != ji {
                    return Err(format!("collision matrix is not symmetric at ({i}, {j})"));
                }
            }
        }
        Ok(Self { rows })
    }
}

impl From<CollisionMatrix> for Vec<u64> {
    fn from(m: CollisionMatrix) -> Self {
        m.rows
    }
}

/// How two colliders' coefficients combine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CombineMode {
    #[default]
    Average,
    Min,
    Max,
    Multiply,
}

/// A project-defined surface id (concrete, metal, glass) for VFX, audio and footsteps.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct SurfaceType(pub u16);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhysicsMaterial {
    pub name: String,
    /// Kept for authoring. The v1 backend uses one friction coefficient, `dynamic_friction`.
    pub static_friction: f32,
    pub dynamic_friction: f32,
    pub restitution: f32,
    pub density_kg_m3: f32,
    pub friction_combine: CombineMode,
    pub restitution_combine: CombineMode,
    pub surface: SurfaceType,
    /// How much what rolls on this, or is made of it, is held back, as a share of its weight at its radius: about 0.001 for steel and 0.1
    /// for long grass. None leaves it to what it touches, and to
    /// [`PhysicsWorldDesc::rolling_resistance`](crate::PhysicsWorldDesc::rolling_resistance) if that has none either. Where both have one, the
    /// greater holds. From about the pair's friction on, a ball slides and does not roll. Not on the `rapier` backend.
    #[serde(default)]
    pub rolling_resistance: Option<f32>,
}

impl Default for PhysicsMaterial {
    fn default() -> Self {
        Self {
            name: "default".to_string(),
            static_friction: 0.6,
            dynamic_friction: 0.5,
            restitution: 0.0,
            density_kg_m3: 1000.0,
            friction_combine: CombineMode::Average,
            restitution_combine: CombineMode::Average,
            surface: SurfaceType(0),
            rolling_resistance: None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub struct PhysicsMaterialId(pub u16);

impl PhysicsMaterialId {
    pub const DEFAULT: Self = Self(0);
}

/// Dense material table. Id 0 is the default material. Ids are never reused.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialTable {
    materials: Vec<PhysicsMaterial>,
}

impl MaterialTable {
    pub const MAX: usize = 4096;

    pub fn new() -> Self {
        Self {
            materials: vec![PhysicsMaterial::default()],
        }
    }

    pub fn add(&mut self, material: PhysicsMaterial) -> Result<PhysicsMaterialId, PhysicsError> {
        if self.materials.len() >= Self::MAX {
            return Err(PhysicsError::InvalidValue(format!(
                "material table is full ({} entries)",
                Self::MAX
            )));
        }
        for (name, value) in [
            ("static_friction", material.static_friction),
            ("dynamic_friction", material.dynamic_friction),
            ("restitution", material.restitution),
            ("density_kg_m3", material.density_kg_m3),
            (
                "rolling_resistance",
                material.rolling_resistance.unwrap_or(0.0),
            ),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(PhysicsError::InvalidValue(format!(
                    "material {} {name} is {value}",
                    material.name
                )));
            }
        }
        self.materials.push(material);
        Ok(PhysicsMaterialId((self.materials.len() - 1) as u16))
    }

    /// The material, or the default material for an unknown id.
    pub fn get(&self, id: PhysicsMaterialId) -> &PhysicsMaterial {
        self.materials
            .get(id.0 as usize)
            .unwrap_or(&self.materials[0])
    }

    pub fn len(&self) -> usize {
        self.materials.len()
    }

    pub fn is_empty(&self) -> bool {
        self.materials.is_empty()
    }
}

impl Default for MaterialTable {
    fn default() -> Self {
        Self::new()
    }
}

/// A body to create.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyDesc {
    pub kind: BodyKind,
    pub position: WorldPos,
    pub rotation: Quat,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
    pub mass: MassProps,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub gravity_scale: f32,
    pub ccd: Ccd,
    pub can_sleep: bool,
    /// The ECS entity this body mirrors, reported in events and query hits.
    pub entity: Option<Entity>,
}

impl BodyDesc {
    pub fn new(kind: BodyKind, position: WorldPos) -> Self {
        Self {
            kind,
            position,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass: MassProps::Auto,
            linear_damping: 0.0,
            angular_damping: 0.05,
            gravity_scale: 1.0,
            ccd: Ccd::Speculative,
            can_sleep: true,
            entity: None,
        }
    }

    pub fn dynamic(position: WorldPos) -> Self {
        Self::new(BodyKind::Dynamic, position)
    }

    pub fn kinematic(position: WorldPos) -> Self {
        Self::new(BodyKind::Kinematic, position)
    }

    pub fn fixed(position: WorldPos) -> Self {
        Self::new(BodyKind::Static, position)
    }
}

/// How two characters meet in [`crate::move_and_slide`], from hardest to softest (PHYS-37).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum CharacterContact {
    /// Each stops at the other, as at a wall, and can stand on its head.
    #[default]
    Solid,
    /// They walk into each other and are pushed apart sideways, no faster than each mover's
    /// [`crate::QueryFilter::as_character`] allows. Neither can block the other or stand on it.
    Soft,
    /// They walk through each other.
    PassThrough,
}

/// How a character meets other characters: one choice for its own group and one for every other. The two sides of a
/// pair may choose differently: **the softer choice holds for both**, so it does not matter which of them moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CharacterContacts {
    /// Characters with the same number are of one group: a team, a squad, a horde.
    pub group: u8,
    /// How it meets its own group.
    pub same: CharacterContact,
    /// How it meets everyone else.
    pub other: CharacterContact,
}

impl CharacterContacts {
    /// Whatever the other character is, `contact` or softer.
    pub fn all(contact: CharacterContact) -> Self {
        Self {
            group: 0,
            same: contact,
            other: contact,
        }
    }

    /// How the pair meets: the same from both sides.
    pub fn with(self, other: Self) -> CharacterContact {
        if self.group == other.group {
            self.same.max(other.same)
        } else {
            self.other.max(other.other)
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A collider to attach to a body.
#[derive(Clone, Debug, PartialEq)]
pub struct ColliderDesc {
    pub shape: ShapeRef,
    /// Offset from the body. Scale is ignored.
    pub local: Transform,
    pub material: PhysicsMaterialId,
    pub layer: CollisionLayer,
    /// A trigger volume: events, no contact response.
    pub sensor: bool,
    /// Recorded for rewound hit checks ([`crate::RewindBuffer`]). On a dynamic or kinematic
    /// body its pose is recorded every tick; on a static body it is kept as removed cover for
    /// the rewind window when it is removed or teleported. Doors, lifts and other moving cover
    /// must be kinematic bodies so that they rewind exactly.
    pub hit_relevant: bool,
    /// Caller-owned tag returned in every hit (gameplay keeps hit zones and surface tags here).
    pub user_tag: u32,
    /// A character's own collider (a pawn's capsule). The character controller reports a push
    /// out of one apart from other pushes ([`crate::MoveResult::character_push`], ACHT-11).
    pub character: bool,
    /// How this character meets others (PHYS-37). Read only with `character` set.
    pub contacts: CharacterContacts,
    pub entity: Option<Entity>,
    /// A material per triangle of a [`ShapeRef::TriMesh`], in index order, so one level mesh
    /// can be concrete, metal and glass. Ray, sweep and triangle queries report the triangle's
    /// material. `None` (the default) uses `material` for the whole collider at no extra cost.
    /// So do contacts: friction, restitution and rolling resistance are those of the triangles touched, by how hard each is pushed, and
    /// an impact names the material that was pushed most.
    pub triangle_materials: Option<Arc<[PhysicsMaterialId]>>,
}

impl ColliderDesc {
    pub fn new(shape: ShapeRef) -> Self {
        Self {
            shape,
            local: Transform::IDENTITY,
            material: PhysicsMaterialId::DEFAULT,
            layer: CollisionLayer::DEFAULT,
            sensor: false,
            hit_relevant: false,
            user_tag: 0,
            character: false,
            contacts: CharacterContacts::default(),
            entity: None,
            triangle_materials: None,
        }
    }

    /// Checks `triangle_materials` against the shape: only a triangle mesh takes them, one per
    /// triangle.
    pub fn validate_triangle_materials(&self) -> Result<(), PhysicsError> {
        let Some(materials) = &self.triangle_materials else {
            return Ok(());
        };
        match &self.shape {
            ShapeRef::TriMesh { indices, .. } if indices.len() == materials.len() => Ok(()),
            ShapeRef::TriMesh { indices, .. } => Err(PhysicsError::InvalidShape(format!(
                "{} triangle materials for {} triangles",
                materials.len(),
                indices.len()
            ))),
            ShapeRef::Cooked(cooked) => match cooked.triangle_count() {
                Some(count) if count == materials.len() => Ok(()),
                Some(count) => Err(PhysicsError::InvalidShape(format!(
                    "{} triangle materials for {count} triangles",
                    materials.len()
                ))),
                None => Err(PhysicsError::InvalidShape(
                    "only a triangle mesh takes per-triangle materials".into(),
                )),
            },
            _ => Err(PhysicsError::InvalidShape(
                "only a triangle mesh takes per-triangle materials".into(),
            )),
        }
    }
}

/// The constraint a joint applies. Axes are in the joint's two frames, `frame_a` and `frame_b`: where those are not turned, each body's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JointKind {
    Fixed,
    /// A hinge. `limits`, in radians, are how far `frame_b` turns from `frame_a` about `axis`, so the frames' rotations set where 0
    /// is. Limits that joints in a ring cannot all meet pull against each other for as long as the ring lasts, and it may gain speed.
    Revolute {
        #[serde(with = "serde_math::vec3")]
        axis: Vec3,
        limits: Option<[f32; 2]>,
    },
    /// A slider. `limits`, in metres, are how far `frame_b` is from `frame_a` along `axis`.
    Prismatic {
        #[serde(with = "serde_math::vec3")]
        axis: Vec3,
        limits: Option<[f32; 2]>,
    },
    Spherical,
    /// A ball joint with angle limits, in radians, about its frames' X (`twist`), Y and Z
    /// (`swing_y`, `swing_z`): a ragdoll's shoulder, hip or neck. The limits are measured
    /// between `frame_a` and `frame_b`, so their rotations set the rest pose and the axes.
    SphericalLimited {
        twist: [f32; 2],
        swing_y: [f32; 2],
        swing_z: [f32; 2],
    },
    /// Keeps the anchors no further apart than `max`.
    Distance {
        max: f32,
    },
    /// Each way of `frame_b` along and about the axes of `frame_a` by itself.
    D6(Box<D6Desc>),
}

/// How far a body on a [`JointKind::D6`] goes one way: in metres along an axis, in radians about one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum AxisMotion {
    #[default]
    Locked,
    /// Free from `lo` to `hi`. An angle is within half a turn either way.
    Limited {
        lo: f32,
        hi: f32,
        /// How stiff the spring past either end is, as how often a second the two bodies would swing on it freely: `(2πf)²` over
        /// `1/m₁ + 1/m₂`, and about an axis the same with the mean of each body's moments of inertia. Where all three straight ways
        /// are locked, what each body has out on its arm counts too, as it does with the two frames in line, and so do the
        /// locked ways of turning; what hangs on by other joints does not. 0 for an end that does not give. The backend's step holds every end hard.
        #[serde(default)]
        stiffness_hz: f32,
        /// That spring's damping: 1 for the least that stops a swing.
        #[serde(default)]
        damping: f32,
    },
    Free,
}

/// A joint of which each way is shut, limited or free, with springs and motors in those that are not shut.
///
/// `frame_b` is measured from `frame_a`: how far along each axis, and how far turned about each. Where two or three ways of
/// turning are open the angles are those of [`JointKind::SphericalLimited`], which tell apart less the nearer they come to half
/// a turn. One that is free beside two that are not turns round and round, on the backend's step not always. Two that are free
/// beside one that is not are pushed about near half a turn: for a wheel that steers and spins, join a hub to the car and the
/// wheel to the hub.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct D6Desc {
    /// Along X, Y and Z of `frame_a`.
    pub linear: [AxisMotion; 3],
    /// About them.
    pub angular: [AxisMotion; 3],
    pub drive: Option<JointDrive>,
}

/// What springs and motors push `frame_b` to, as seen from `frame_a`: [`crate::PhysicsWorld::set_joint_drive`]. Ways that are shut
/// have none. On the step of `physics.backend: engine` a drive goes for at most 400 m/s and 1,000 rad/s.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JointDrive {
    /// Where the springs rest. Beyond a limit it counts as at the limit.
    #[serde(with = "serde_math::vec3")]
    pub position: Vec3,
    #[serde(with = "serde_math::quat")]
    pub rotation: Quat,
    /// How fast the dampers want it to go, in metres and radians per second.
    #[serde(with = "serde_math::vec3")]
    pub linear_velocity: Vec3,
    #[serde(with = "serde_math::vec3")]
    pub angular_velocity: Vec3,
    /// Along X, Y and Z.
    pub linear: [AxisDrive; 3],
    /// About them.
    pub angular: [AxisDrive; 3],
}

impl Default for JointDrive {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            linear: Default::default(),
            angular: Default::default(),
        }
    }
}

/// A spring and a damper in one way of a [`JointDrive`]. With `stiffness` 0 it is a motor that keeps a speed. By default nothing.
///
/// A motor does not keep its bodies awake: one that is slow, or slow to start, stops when they fall asleep. Give them
/// [`BodyDesc::can_sleep`] `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AxisDrive {
    /// In newtons per metre, or newton metres per radian.
    pub stiffness: f32,
    /// In newtons, or newton metres, for each metre or radian per second.
    pub damping: f32,
    /// The most it pushes, in newtons or newton metres.
    pub max_force: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JointDesc {
    pub body_a: BodyHandle,
    /// `None` joins `body_a` to the world.
    pub body_b: Option<BodyHandle>,
    pub frame_a: Transform,
    pub frame_b: Transform,
    pub kind: JointKind,
    /// Newtons. The joint breaks when its linear force goes above this. The backend's step tells what the joint bore in the last of
    /// a tick's substeps and takes that for all of them, so a steady load is told right, but a blow as anything from
    /// next to nothing to as many times too much as there are substeps, by where in the tick it falls.
    pub break_force: Option<f32>,
    /// Newton metres.
    pub break_torque: Option<f32>,
    pub contacts_enabled: bool,
    pub entity: Option<Entity>,
}

impl JointDesc {
    pub fn new(body_a: BodyHandle, body_b: Option<BodyHandle>, kind: JointKind) -> Self {
        Self {
            body_a,
            body_b,
            frame_a: Transform::IDENTITY,
            frame_b: Transform::IDENTITY,
            kind,
            break_force: None,
            break_torque: None,
            contacts_enabled: false,
            entity: None,
        }
    }
}

/// How a dynamic body moves between two steps, and what a push does to it
/// ([`crate::PhysicsWorld::body_motion`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyMotion {
    /// The body's origin.
    pub position: WorldPos,
    pub rotation: Quat,
    pub centre_of_mass: WorldPos,
    /// The velocity of the centre of mass.
    pub linear: Vec3,
    pub angular: Vec3,
    /// Along each world axis: 0 where the body is locked.
    pub inverse_mass: Vec3,
    /// The columns of the inverse inertia about the centre of mass, in world axes.
    pub inverse_inertia: [Vec3; 3],
}

impl BodyMotion {
    pub fn velocity_at(&self, point: WorldPos) -> Vec3 {
        self.linear + self.angular.cross(point.relative_to(self.centre_of_mass))
    }

    /// How much speed along `along`, a unit vector, a newton second along it at `point` gives that
    /// point.
    pub fn yields_at(&self, point: WorldPos, along: Vec3) -> f32 {
        let twist = point.relative_to(self.centre_of_mass).cross(along);
        let [x, y, z] = self.inverse_inertia;
        let spin = x * twist.x + y * twist.y + z * twist.z;
        let carried = Vec3::new(
            along.x * self.inverse_mass.x,
            along.y * self.inverse_mass.y,
            along.z * self.inverse_mass.z,
        );
        along.dot(carried) + twist.dot(spin)
    }
}
