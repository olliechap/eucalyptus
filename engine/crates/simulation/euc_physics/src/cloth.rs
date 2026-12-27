//! Cloth (PHYS-12a): capes, flags and banners as an XPBD particle system (Macklin et al. 2016,
//! "small steps": one projection of each constraint per substep).
//!
//! A [`ClothSim`] is one piece of cloth and stands alone: it never touches the rigid solver or a
//! [`PhysicsWorld`](crate::PhysicsWorld). The caller steps it after the rigid step, passing the
//! wind at the cloth and the colliders near it at their poses after that step, and reads
//! [`ClothSim::positions`]. Instances share nothing, so a caller with many steps each as its own
//! job.
//!
//! The arithmetic is addition, multiplication, division and square root in a fixed order, so the
//! same calls give the same bits on every platform and for every number of workers. A step
//! allocates nothing.

mod build;
mod collide;
mod contact;
mod solve;

use std::sync::Arc;

use euc_math::{Quat, Vec3, WorldPos};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::CVarRegistry;

use crate::types::{finite, finite_pos, finite_vec, PhysicsError};
use solve::Solver;

/// The most vertices a [`ClothMesh`] may have.
pub const MAX_CLOTH_VERTICES: usize = 16_384;
/// The most colliders one [`ClothSim::step`] takes.
pub const MAX_CLOTH_COLLIDERS: usize = 256;
/// The most planes a [`ClothShape::Convex`] may have.
pub const MAX_CLOTH_PLANES: usize = 64;
/// The most substeps a tick is cut into, after [`ClothQuality`] scales them.
pub const MAX_CLOTH_SUBSTEPS: u32 = 64;
/// The longest tick a cloth steps, in seconds.
pub const MAX_CLOTH_DT: f32 = 0.1;
/// The fastest wind and collider a step takes, in m/s.
pub const MAX_CLOTH_SPEED: f32 = 1_000.0;
/// A frame that moves farther than this between two steps carries the cloth with it, as
/// [`ClothSim::teleport`] does, instead of dragging it.
pub const CLOTH_CARRY_DISTANCE_M: f64 = 16.0;
/// The setting [`ClothQuality`] is read from.
pub const CLOTH_QUALITY_SETTING: &str = "physics.cloth_quality";

/// How far the frame may be from the origin of the positions before the origin follows it.
const REBASE_DISTANCE_M: f64 = 16.0;
/// How far from the frame an attachment target may be.
const MAX_TARGET_M: f32 = 100.0;

/// The rest shape of a cloth: a triangle mesh in the cloth's own frame, in metres.
///
/// Vertices at exactly the same position (the two sides of a texture seam) move as one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClothMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

impl ClothMesh {
    /// A flat sheet in the x–y plane, `columns × rows` vertices, hanging from `y = 0` to
    /// `y = -height` and centred on `x = 0`. Row 0 is the top, and vertex `(column, row)` is
    /// `row * columns + column`. Diagonals alternate, so neither direction shears more easily.
    pub fn sheet(width: f32, height: f32, columns: u32, rows: u32) -> ClothMesh {
        let (cols, rows) = (columns.max(2), rows.max(2));
        let mut mesh = ClothMesh::default();
        for r in 0..rows {
            for c in 0..cols {
                mesh.positions.push(Vec3::new(
                    width * (c as f32 / (cols - 1) as f32 - 0.5),
                    -height * (r as f32 / (rows - 1) as f32),
                    0.0,
                ));
            }
        }
        for r in 0..rows - 1 {
            for c in 0..cols - 1 {
                let a = r * cols + c;
                let (b, d, e) = (a + 1, a + cols, a + cols + 1);
                mesh.triangles.extend(if (r + c) % 2 == 0 {
                    [[a, d, e], [a, e, b]]
                } else {
                    [[a, d, b], [b, d, e]]
                });
            }
        }
        mesh
    }
}

/// Holds one vertex at a point of the cloth's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothAttachment {
    pub vertex: u32,
    /// Where the vertex is held, in the cloth's frame; `None` holds it at its rest position.
    pub target: Option<Vec3>,
}

impl ClothAttachment {
    /// Holds `vertex` at its rest position.
    pub fn at_rest(vertex: u32) -> ClothAttachment {
        ClothAttachment {
            vertex,
            target: None,
        }
    }
}

/// What a [`ClothSim`] is made from. [`ClothDesc::new`] gives woven cloth.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothDesc {
    pub mesh: ClothMesh,
    /// Where the cloth's frame starts.
    pub position: WorldPos,
    pub rotation: Quat,
    /// Vertices at one position may each have one, with the same target.
    pub attachments: Vec<ClothAttachment>,
    /// How easily the triangles' edges stretch, in m/N; 0 is rigid. The edges resist shear too.
    pub stretch_compliance: f32,
    /// How far from an attachment a vertex may get, over its rest distance along the cloth: the
    /// long-range attachments. 1 for cloth, more for something elastic.
    pub max_stretch: f32,
    /// How easily two triangles fold about their shared edge, in m/N of the edge's distance from
    /// the line between the corners across it; 0 keeps the rest shape's folds. A creased rest shape
    /// keeps the size of its creases and not their side, so one pushed through flat rests reversed.
    pub bend_compliance: f32,
    /// Substeps per tick at [`ClothQuality::High`]; see [`ClothQuality::substeps`].
    pub substeps: u8,
    /// Mass per area, kg/m².
    pub density: f32,
    /// How far the cloth stays off a collider's surface, in metres.
    pub thickness: f32,
    /// Coulomb friction against colliders.
    pub friction: f32,
    /// Whether the cloth keeps out of itself. For cloth that folds over, such as a sheet on a
    /// table; a cape or flag seldom needs it, and it costs more than the rest of the step.
    /// Its folds stay a little over half the longest edge apart, since a particle could slip
    /// through a triangle nearer than that: a finer mesh folds tighter. Layers that close on each
    /// other faster than about twice that distance a tick can still pass through, and stay so: about
    /// 2 m/s for 3 cm edges at 60 Hz.
    pub self_collision: bool,
    /// The rate motion dies away without wind, per second.
    pub damping: f32,
    /// Drag coefficient against the air; about 1 for a flat sheet, 0 for no wind at all.
    pub air_drag: f32,
    /// Acceleration of gravity, m/s².
    pub gravity: Vec3,
}

impl ClothDesc {
    /// Woven cloth of 0.25 kg/m² at the world's origin, held by `attachments`.
    pub fn new(mesh: ClothMesh, attachments: Vec<ClothAttachment>) -> ClothDesc {
        ClothDesc {
            mesh,
            position: WorldPos::default(),
            rotation: Quat::IDENTITY,
            attachments,
            stretch_compliance: 1e-6,
            max_stretch: 1.0,
            bend_compliance: 0.5,
            substeps: 8,
            density: 0.25,
            thickness: 0.01,
            friction: 0.3,
            self_collision: false,
            damping: 0.5,
            air_drag: 1.0,
            gravity: Vec3::new(0.0, -9.81, 0.0),
        }
    }

    fn check(&self) -> Result<(), PhysicsError> {
        let bad = |what: String| Err(PhysicsError::InvalidDesc(what));
        let n = self.mesh.positions.len();
        if n > MAX_CLOTH_VERTICES {
            return bad(format!(
                "a cloth of {n} vertices; the most is {MAX_CLOTH_VERTICES}"
            ));
        }
        // An edge of a cloth joins two triangles, so a mesh has about two a vertex.
        if self.mesh.triangles.len() > 4 * MAX_CLOTH_VERTICES {
            return bad(format!(
                "a cloth of {} triangles; the most is {}",
                self.mesh.triangles.len(),
                4 * MAX_CLOTH_VERTICES
            ));
        }
        for p in &self.mesh.positions {
            finite_vec("cloth vertex", *p)?;
            if p.length() > MAX_TARGET_M {
                return bad(format!(
                    "a cloth vertex is over {MAX_TARGET_M} m from its frame"
                ));
            }
        }
        if let Some(t) = self
            .mesh
            .triangles
            .iter()
            .find(|t| t.iter().any(|&i| i as usize >= n))
        {
            return bad(format!("cloth triangle {t:?} is outside its {n} vertices"));
        }
        finite_pos("cloth position", self.position)?;
        unit("cloth rotation", self.rotation)?;
        for (name, v, max) in [
            ("stretch_compliance", self.stretch_compliance, 1e6),
            ("bend_compliance", self.bend_compliance, 1e6),
            ("thickness", self.thickness, 1.0),
            ("friction", self.friction, 10.0),
            ("damping", self.damping, 1e3),
            ("air_drag", self.air_drag, 1e3),
        ] {
            finite(name, v)?;
            if !(0.0..=max).contains(&v) {
                return bad(format!("cloth {name} {v} is outside 0 to {max}"));
            }
        }
        finite("max_stretch", self.max_stretch)?;
        if !(1.0..=100.0).contains(&self.max_stretch) {
            return bad(format!(
                "cloth max_stretch {} is outside 1 to 100",
                self.max_stretch
            ));
        }
        finite("density", self.density)?;
        if !(1e-3..=1e3).contains(&self.density) {
            return bad(format!(
                "cloth density {} is outside 0.001 to 1000 kg/m²",
                self.density
            ));
        }
        finite_vec("cloth gravity", self.gravity)?;
        if self.gravity.length() > MAX_CLOTH_SPEED {
            return bad("cloth gravity is over 1000 m/s²".into());
        }
        if self.substeps == 0 {
            return bad("a cloth needs at least one substep".into());
        }
        Ok(())
    }
}

/// How much work cloth does: a factor on [`ClothDesc::substeps`]. Compliance is a property of
/// the cloth, so fewer substeps settle to nearly the same shape, only softer in fast motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ClothQuality {
    /// A quarter of the authored substeps.
    Low,
    /// Half.
    Medium,
    /// The authored substeps.
    #[default]
    High,
    /// Twice.
    Ultra,
}

impl ClothQuality {
    /// `physics.cloth_quality` from resolved settings; [`ClothQuality::High`] when it is missing.
    pub fn from_settings(settings: &Resolved) -> ClothQuality {
        Self::from_value(settings.get(CLOTH_QUALITY_SETTING))
    }

    /// `physics.cloth_quality` from console variables; [`ClothQuality::High`] when it is missing.
    pub fn from_cvars(cvars: &CVarRegistry) -> ClothQuality {
        Self::from_value(
            cvars
                .get::<SettingValue>(CLOTH_QUALITY_SETTING)
                .ok()
                .as_ref(),
        )
    }

    /// `physics.cloth_quality` from its value; [`ClothQuality::High`] when it is missing or not one
    /// of the setting's.
    pub fn from_value(value: Option<&SettingValue>) -> ClothQuality {
        match value {
            Some(SettingValue::Text(v)) => match v.as_str() {
                "low" => ClothQuality::Low,
                "medium" => ClothQuality::Medium,
                "ultra" => ClothQuality::Ultra,
                _ => ClothQuality::High,
            },
            _ => ClothQuality::High,
        }
    }

    /// The substeps a cloth authored with `authored` runs: at least 1 and at most
    /// [`MAX_CLOTH_SUBSTEPS`].
    pub fn substeps(self, authored: u8) -> u32 {
        let n = u32::from(authored);
        match self {
            ClothQuality::Low => n.div_ceil(4),
            ClothQuality::Medium => n.div_ceil(2),
            ClothQuality::High => n,
            ClothQuality::Ultra => n * 2,
        }
        .clamp(1, MAX_CLOTH_SUBSTEPS)
    }
}

/// One face of a convex [`ClothShape`]: the inside is where `normal · p < offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothPlane {
    /// Unit length, pointing out.
    pub normal: Vec3,
    pub offset: f32,
}

/// The shape of a [`ClothCollider`], in its own frame.
#[derive(Clone, Debug, PartialEq)]
pub enum ClothShape {
    Sphere {
        radius: f32,
    },
    /// Along the y axis; `half_height` leaves out the caps.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    /// The inside of every plane. One plane is solid ground.
    Convex(Arc<[ClothPlane]>),
}

impl ClothShape {
    /// A box.
    pub fn cuboid(half: Vec3) -> ClothShape {
        let face = |x: f32, y: f32, z: f32, offset: f32| ClothPlane {
            normal: Vec3::new(x, y, z),
            offset,
        };
        ClothShape::Convex(Arc::new([
            face(1.0, 0.0, 0.0, half.x),
            face(-1.0, 0.0, 0.0, half.x),
            face(0.0, 1.0, 0.0, half.y),
            face(0.0, -1.0, 0.0, half.y),
            face(0.0, 0.0, 1.0, half.z),
            face(0.0, 0.0, -1.0, half.z),
        ]))
    }

    /// Solid ground below `y = 0`.
    pub fn ground() -> ClothShape {
        ClothShape::Convex(Arc::new([ClothPlane {
            normal: Vec3::new(0.0, 1.0, 0.0),
            offset: 0.0,
        }]))
    }
}

/// Something solid the cloth stays outside, at its pose at the end of the tick.
#[derive(Clone, Debug, PartialEq)]
pub struct ClothCollider {
    pub shape: ClothShape,
    pub position: WorldPos,
    pub rotation: Quat,
    /// How it moved over the tick, m/s: the substeps see it on its way to `position`, and it
    /// drags the cloth by friction. Turning within the tick is not followed.
    pub velocity: Vec3,
}

impl ClothCollider {
    /// A still, unturned collider.
    pub fn new(shape: ClothShape, position: WorldPos) -> ClothCollider {
        ClothCollider {
            shape,
            position,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
        }
    }

    fn check(&self) -> Result<(), PhysicsError> {
        let size = |name: &str, v: f32, min: f32| {
            finite(name, v)?;
            if v < min {
                return Err(PhysicsError::InvalidShape(format!("cloth {name} {v}")));
            }
            Ok(())
        };
        match &self.shape {
            ClothShape::Sphere { radius } => size("sphere radius", *radius, 0.0)?,
            ClothShape::Capsule {
                half_height,
                radius,
            } => {
                size("capsule half height", *half_height, 0.0)?;
                size("capsule radius", *radius, 0.0)?;
            }
            ClothShape::Convex(planes) => {
                if planes.is_empty() || planes.len() > MAX_CLOTH_PLANES {
                    return Err(PhysicsError::InvalidShape(format!(
                        "a cloth convex of {} planes; it takes 1 to {MAX_CLOTH_PLANES}",
                        planes.len()
                    )));
                }
                for p in planes.iter() {
                    finite("cloth plane offset", p.offset)?;
                    finite_vec("cloth plane normal", p.normal)?;
                    if (p.normal.dot(p.normal) - 1.0).abs() > 1e-3 {
                        return Err(PhysicsError::InvalidShape(
                            "a cloth plane's normal is not unit length".into(),
                        ));
                    }
                }
            }
        }
        finite_pos("cloth collider position", self.position)?;
        unit("cloth collider rotation", self.rotation)?;
        slow("cloth collider velocity", self.velocity)
    }
}

fn unit(name: &str, q: Quat) -> Result<(), PhysicsError> {
    if [q.x, q.y, q.z, q.w].iter().all(|v| v.is_finite()) && q.is_normalized() {
        return Ok(());
    }
    Err(PhysicsError::InvalidValue(format!(
        "{name} is not a unit quaternion"
    )))
}

fn slow(name: &str, v: Vec3) -> Result<(), PhysicsError> {
    finite_vec(name, v)?;
    if v.x.abs().max(v.y.abs()).max(v.z.abs()) > MAX_CLOTH_SPEED {
        return Err(PhysicsError::InvalidValue(format!(
            "{name} is over {MAX_CLOTH_SPEED} m/s"
        )));
    }
    Ok(())
}

/// One piece of cloth. A clone carries the whole state and steps on identically.
#[derive(Clone, Debug)]
pub struct ClothSim {
    solver: Solver,
    /// What the positions are relative to.
    origin: WorldPos,
    /// The cloth's frame, and where it was at the end of the last step.
    frame: (WorldPos, Quat),
    stepped: (WorldPos, Quat),
    /// Attachment targets in the frame.
    targets: Vec<Vec3>,
    /// Rest positions of the particles, in the frame.
    rest: Vec<Vec3>,
    /// The particle of each authored vertex.
    particle_of: Vec<u16>,
    /// Authored order, relative to `origin`.
    out: Vec<Vec3>,
    authored_substeps: u8,
    quality: ClothQuality,
}

impl ClothSim {
    /// Builds the cloth at rest in its frame, at [`ClothQuality::High`].
    pub fn new(desc: &ClothDesc) -> Result<ClothSim, PhysicsError> {
        desc.check()?;
        let built = build::build(desc)?;
        for t in &built.targets {
            check_target(*t)?;
        }
        let mut sim = ClothSim {
            solver: built.solver,
            origin: desc.position,
            frame: (desc.position, desc.rotation),
            stepped: (desc.position, desc.rotation),
            targets: built.targets,
            rest: built.rest,
            particle_of: built.particle_of,
            out: vec![Vec3::ZERO; desc.mesh.positions.len()],
            authored_substeps: desc.substeps,
            quality: ClothQuality::High,
        };
        sim.reset();
        Ok(sim)
    }

    /// Sets how many substeps the next steps run.
    pub fn set_quality(&mut self, quality: ClothQuality) {
        self.quality = quality;
    }

    /// Moves the cloth's frame, and so its attachments, to where they are at the end of the next
    /// step; the step takes them there evenly. A move over [`CLOTH_CARRY_DISTANCE_M`] since the
    /// last step carries the cloth along.
    pub fn set_frame(&mut self, position: WorldPos, rotation: Quat) -> Result<(), PhysicsError> {
        finite_pos("cloth position", position)?;
        unit("cloth rotation", rotation)?;
        if position.distance(self.stepped.0) > CLOTH_CARRY_DISTANCE_M {
            self.carry(position, rotation);
        }
        self.frame = (position, rotation);
        Ok(())
    }

    /// Moves the frame and carries the cloth with it as it hangs, turned with the frame, so a
    /// respawn or a camera cut does not whip it.
    pub fn teleport(&mut self, position: WorldPos, rotation: Quat) -> Result<(), PhysicsError> {
        finite_pos("cloth position", position)?;
        unit("cloth rotation", rotation)?;
        self.carry(position, rotation);
        self.frame = (position, rotation);
        Ok(())
    }

    /// Moves attachment `index` (its place in [`ClothDesc::attachments`]) to `target` in the
    /// cloth's frame by the end of the next step, for a cloth held by several bones. Of two
    /// attachments on one place (a texture seam) the later one wins, so move both.
    pub fn set_attachment(&mut self, index: usize, target: Vec3) -> Result<(), PhysicsError> {
        check_target(target)?;
        let count = self.targets.len();
        match self.targets.get_mut(index) {
            Some(t) => {
                *t = target;
                Ok(())
            }
            None => Err(PhysicsError::InvalidValue(format!(
                "cloth attachment {index} of {count}"
            ))),
        }
    }

    /// Puts the cloth back at rest in its frame, still.
    pub fn reset(&mut self) {
        self.stepped = self.frame;
        self.origin = self.frame.0;
        let q = self.frame.1;
        for (i, p) in self.rest.iter().enumerate() {
            self.solver.place(i, q.rotate(*p));
        }
        for (i, t) in self.targets.iter().enumerate() {
            self.solver.jump_anchor(i, q.rotate(*t));
        }
        self.publish();
    }

    /// Steps the cloth by `dt` seconds in `wind` (m/s, the air's velocity at the cloth), staying
    /// outside `colliders`. On an error nothing has moved.
    pub fn step(
        &mut self,
        dt: f32,
        wind: Vec3,
        colliders: &[ClothCollider],
    ) -> Result<(), PhysicsError> {
        finite("cloth dt", dt)?;
        if !(1e-5..=MAX_CLOTH_DT).contains(&dt) {
            return Err(PhysicsError::InvalidValue(format!(
                "cloth dt {dt} s is outside 0.00001 to {MAX_CLOTH_DT}"
            )));
        }
        slow("wind", wind)?;
        if colliders.len() > MAX_CLOTH_COLLIDERS {
            return Err(PhysicsError::InvalidValue(format!(
                "{} cloth colliders; the most is {MAX_CLOTH_COLLIDERS}",
                colliders.len()
            )));
        }
        for c in colliders {
            c.check()?;
        }

        if self.frame.0.distance(self.origin) > REBASE_DISTANCE_M {
            self.rebase();
        }
        let base = self.frame.0.relative_to(self.origin);
        for (i, t) in self.targets.iter().enumerate() {
            self.solver.aim_anchor(i, base + self.frame.1.rotate(*t));
        }
        let substeps = self.quality.substeps(self.authored_substeps);
        self.solver.step(dt, substeps, wind, colliders, self.origin);
        self.stepped = self.frame;
        self.publish();
        Ok(())
    }

    /// The origin, and the vertices relative to it in authored order. No normals: the renderer
    /// rebuilds them. The origin moves only when the frame has gone 16 m from it.
    pub fn positions(&self) -> (WorldPos, &[Vec3]) {
        (self.origin, &self.out)
    }

    /// Moves the origin to a whole-metre point by the frame, so the next shift is exact.
    fn rebase(&mut self) {
        let p = self.frame.0 .0;
        let origin = WorldPos(euc_math::DVec3::new(p.x.round(), p.y.round(), p.z.round()));
        self.solver.shift(self.origin.relative_to(origin));
        self.origin = origin;
    }

    fn carry(&mut self, position: WorldPos, rotation: Quat) {
        let (from, turn) = (
            self.stepped.0.relative_to(self.origin),
            (rotation * self.stepped.1.inverse()).normalize_or_identity(),
        );
        self.solver.carry(from, turn);
        self.origin = position;
        for (i, t) in self.targets.iter().enumerate() {
            self.solver.jump_anchor(i, rotation.rotate(*t));
        }
        self.stepped = (position, rotation);
        self.publish();
    }

    fn publish(&mut self) {
        for (out, &p) in self.out.iter_mut().zip(&self.particle_of) {
            *out = self.solver.position(p as usize);
        }
    }
}

fn check_target(t: Vec3) -> Result<(), PhysicsError> {
    finite_vec("cloth attachment target", t)?;
    if t.length() > MAX_TARGET_M {
        return Err(PhysicsError::InvalidValue(format!(
            "a cloth attachment is over {MAX_TARGET_M} m from its frame"
        )));
    }
    Ok(())
}
