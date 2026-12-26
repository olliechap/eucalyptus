//! Sweeps, so that a fast body does not pass through what is thin (PHYS-11a).
//!
//! Contacts are found up to half a metre ahead of a body, and only for the way it was going as the tick began. So after
//! the solver has moved the bodies, each that went more than half of its least thickness is swept from where it was to
//! where it is.
//!
//! - Something solid that it went into by more than [`IN`] stops it where the two first touched. It loses the rest of
//!   the tick, and its contacts take its speed in the next one. What its contacts stopped, or what rolls and
//!   turns on what it touches, is left alone.
//! - A piece that touches something from the start is the contacts' to push out, and may turn. Only its centre is held
//!   before the face, so that it does not go through.
//!
//! Every dynamic body is swept against what is static or kinematic. One that asks for it, [`Ccd::Swept`], and is faster than
//! `physics.ccd_swept_speed_mps`, is swept against all but others of its kind. Each of
//! them is where it ends the tick, and the body comes at it from where it was as seen from there. A sensor that a body passed through whole within the tick is told of as entered and left.

use rapier3d::parry::query::sweep_toi::{sweep_time_of_impact, Sweep, SweepToiStatus, ToiProxy};
use rapier3d::parry::query::{
    cast_shapes_nonlinear, contact, intersection_test, DefaultQueryDispatcher,
    NonlinearRigidMotion, Ray,
};
use rapier3d::parry::shape::{Shape, Triangle, TypedShape};

use super::*;

/// How far behind the face it met a piece may end the tick, in metres, and not be swept back to it: this and no more than
/// [`IN_SHARE`] of its least thickness.
const IN: f32 = 0.005;
const IN_SHARE: f32 = 0.2;
/// A piece that meets something before it has gone this far, in metres, touches it from the start.
const NO_WAY: f32 = 1e-4;
/// The share of its least thickness that a body may go in a tick and not be swept.
const FAST: f32 = 0.5;
/// How far a piece's centre is kept from a face that it would go through, as a share of the piece's least thickness.
const GAP: f32 = 0.5;
/// The cosine of the most that the way into what a piece met may be off that of how the two touch in the end, for that
/// to tell how deep it is.
const FACING: f32 = 0.7;

/// The plane of a triangle, in the world.
#[derive(Clone, Copy)]
struct Face {
    point: Vector,
    normal: Vector,
    /// Met only from where the normal points.
    is_one_sided: bool,
}

/// The face of a triangle at `pose`, which with `up` is met from that side only.
fn face(t: &Triangle, pose: &Pose, up: Option<Vector>) -> Option<Face> {
    let normal = pose.rotation * t.normal()?;
    let is_down = up.is_some_and(|up| normal.dot(up) < 0.0);
    Some(Face {
        point: *pose * t.a,
        normal: if is_down { -normal } else { normal },
        is_one_sided: up.is_some(),
    })
}

/// A body to be swept against what may move: where it was, and where the solver put it.
#[derive(Clone, Copy)]
pub(super) struct Bullet {
    pub(super) body: Body,
    from: Pose,
    pub(super) to: Pose,
}

/// Where a point of the body is to end the tick, if it would end it behind the plane there. It lies on the point's way, so
/// nothing else is in between.
#[derive(Clone, Copy)]
struct Stay {
    /// On the body.
    centre: Vector,
    point: Vector,
    into: Vector,
}

/// Working memory for sweeps, and what they found.
#[derive(Default)]
pub(super) struct Swept {
    /// The other colliders in a collider's way.
    near: Vec<Collider>,
    /// What the middles of its pieces are to stay before.
    held: Vec<Stay>,
    /// Sensors met, each with the collider that met it and when.
    met: Vec<([Collider; 2], f32)>,
    /// Those that were passed through whole.
    pub(super) crossed: Vec<[Collider; 2]>,
    pub(super) bullets: Vec<Bullet>,
}

impl Swept {
    pub(super) fn clear(&mut self) {
        self.crossed.clear();
        self.bullets.clear();
    }
}

/// What sweeps are done with.
#[derive(Clone, Copy)]
pub(super) struct Sweeper<'a> {
    pub st: &'a State,
    pub slots: &'a [Slot],
    pub hooks: &'a Hooks<'a>,
}

/// A convex piece of the body that is swept.
struct Piece<'a> {
    shape: &'a dyn Shape,
    /// From the body.
    local: Pose,
    proxy: Option<ToiProxy<'a>>,
    sweep: Sweep,
    /// Its least half-thickness.
    thin: f32,
    /// A point well inside it.
    centre: Vector,
}

impl<'a> Piece<'a> {
    fn new(shape: &'a dyn Shape, local: Pose, (from, to, com): &(Pose, Pose, Vector)) -> Self {
        let com = local.inverse_transform_point(*com);
        Self {
            shape,
            local,
            proxy: ToiProxy::from_shape(shape),
            sweep: Sweep::from_poses(&(*from * local), &(*to * local), com),
            thin: match shape.as_typed_shape() {
                // The backend takes a flat one's radius.
                TypedShape::Cylinder(c) => c.half_height.min(c.radius),
                _ => shape.ccd_thickness(),
            },
            centre: match shape.as_typed_shape() {
                TypedShape::ConvexPolyhedron(hull) => {
                    let points = hull.points();
                    points.iter().sum::<Vector>() / points.len().max(1) as f32
                }
                _ => shape.compute_local_aabb().center(),
            },
        }
    }

    /// Whether at `pose` it is before a plane, or as little behind it as it may end the tick.
    fn is_before(&self, pose: &Pose, point: Vector, into: Vector) -> bool {
        let most = IN.min(IN_SHARE * self.thin);
        let shape = self.shape.as_support_map();
        shape.is_some_and(|s| (s.support_point(pose, into) - point).dot(into) <= most)
    }
}

/// Whether a shape is a surface, which is never swept: its body's contacts are found ahead of it and no more.
fn is_surface(shape: &dyn Shape) -> bool {
    use TypedShape::{HeightField, Polyline, TriMesh, Voxels};
    let shape = shape.as_typed_shape();
    matches!(shape, TriMesh(_) | Polyline(_) | HeightField(_) | Voxels(_))
}

fn local(c: &rp::Collider) -> Pose {
    c.position_wrt_parent().copied().unwrap_or_default()
}

/// Where a body is when the tick ends. The solver has moved the dynamic ones and the kinematic ones are yet to go.
fn end_of(rb: &rp::RigidBody, dt: f32) -> Pose {
    match rb.body_type() {
        rp::RigidBodyType::KinematicPositionBased => *rb.next_position(),
        rp::RigidBodyType::KinematicVelocityBased => rb.predict_position_using_velocity(dt),
        _ => *rb.position(),
    }
}

impl Sweeper<'_> {
    /// Where a body that the solver put at `to` ends the tick. One to be swept against what may move is put by for
    /// [`Sweeper::bullet`], once all others have ended theirs.
    pub(super) fn end(&self, body: Body, to: Pose, by: &mut Swept) -> Pose {
        let Some(rb) = self.st.bodies.get(body) else {
            return to;
        };
        let from = *rb.position();
        if !self.is_fast(rb, &from, &to) {
            return to;
        }
        if rb.is_ccd_enabled() {
            by.bullets.push(Bullet { body, from, to });
            return to;
        }
        self.sweep(Bullet { body, from, to }, false, by)
    }

    /// The same for one that was put by.
    pub(super) fn bullet(&self, bullet: Bullet, by: &mut Swept) -> Pose {
        self.sweep(bullet, true, by)
    }

    /// The velocity of a body that ends the tick at `end` and not at `to`, so that it gains no energy: it turns as it did
    /// as seen from itself, and has not the speed of a fall it did not make.
    pub(super) fn held_back(
        &self,
        rb: &rp::RigidBody,
        to: &Pose,
        end: &Pose,
        [linear, angular]: [Vector; 2],
    ) -> [Vector; 2] {
        let turned = end.rotation * (to.rotation.inverse() * angular);
        let com = rb.mass_properties().local_mprops.local_com;
        let gravity = self.hooks.gravity * rb.gravity_scale();
        let g = gravity.length();
        let fall = (*to * com - *end * com).dot(gravity);
        if fall <= 0.0 || g <= 0.0 {
            return [linear, turned];
        }
        let down = gravity / g;
        let speed = linear.dot(down);
        let slower = (speed * speed - 2.0 * fall).max(0.0).sqrt().copysign(speed);
        [linear + down * (slower - speed), turned]
    }

    fn is_fast(&self, rb: &rp::RigidBody, from: &Pose, to: &Pose) -> bool {
        let props = rb.mass_properties();
        let went = drift(from, to, props.local_mprops.local_com, props.max_extent());
        if went == 0.0 || !went.is_finite() {
            return false;
        }
        let colliders = rb.colliders().iter();
        let mut shapes = colliders.filter_map(|c| Some(self.st.colliders.get(*c)?.shape()));
        shapes.any(|s| !is_surface(s) && went > FAST * s.ccd_thickness())
    }

    /// Where the body is as it first meets something solid, or `to`.
    fn sweep(&self, Bullet { body, from, to }: Bullet, all: bool, by: &mut Swept) -> Pose {
        let (st, hooks) = (self.st, self.hooks);
        let Some(rb) = st.bodies.get(body) else {
            return to;
        };
        let filter = if all {
            rp::QueryFilter::default()
        } else {
            rp::QueryFilter::exclude_dynamic()
        };
        let tree = st.broad_phase.as_query_pipeline(
            &DefaultQueryDispatcher,
            &st.bodies,
            &st.colliders,
            filter,
        );
        let com = rb.mass_properties().local_mprops.local_com;
        let (mut until, mut end) = (1.0, to);
        by.met.clear();
        by.held.clear();
        for own in rb.colliders() {
            let Some(c) = st
                .colliders
                .get(*own)
                .filter(|c| c.is_enabled() && !is_surface(c.shape()))
            else {
                continue;
            };
            let at = local(c);
            let boxes = [from, to].map(|p| c.shape().compute_aabb(&(p * at)));
            by.near.clear();
            let near = tree.intersect_aabb_conservative(boxes[0].merged(&boxes[1]));
            by.near.extend(near.map(|(other, _)| other));
            // The tree gives them in an order of its own.
            by.near.sort_unstable_by_key(|c| key(*c));
            for i in 0..by.near.len() {
                let other = by.near[i];
                let Some((is_sensor, pose)) = self.meets(body, *own, other, all) else {
                    continue;
                };
                let Some(target) = st.colliders.get(other) else {
                    continue;
                };
                let mut hit = None;
                // The other is where it ends the tick, and the body comes at it from where it was as seen from there. How
                // a loose one turns is left out: a small one may do so many times in a tick.
                let was = target.position();
                let seen_from = if self.is_loose(target) {
                    Pose::from_translation(pose.translation - was.translation) * from
                } else {
                    pose * was.inverse() * from
                };
                let way = (seen_from, to, com);
                each_piece(c.shape(), at, &way, &mut |piece| {
                    let most = hit.unwrap_or(until);
                    let held = &mut by.held;
                    let found =
                        self.cast(piece, &way, (target.shape(), &pose), most, is_sensor, held);
                    hit = found.or(hit);
                });
                match hit {
                    Some(hit) if is_sensor => by.met.push(([*own, other], hit)),
                    Some(hit) => {
                        until = hit;
                        end = Sweep::from_poses(&seen_from, &to, com).transform_at(hit);
                    }
                    None => {}
                }
            }
        }
        for hold in &by.held {
            let off = end * hold.centre - hold.point;
            if off.dot(hold.into) > 0.0 {
                end.translation -= off;
            }
        }
        let events = |c: &rp::Collider| {
            c.active_events()
                .contains(rp::ActiveEvents::COLLISION_EVENTS)
        };
        for ([own, other], at) in by.met.drain(..) {
            let (Some(a), Some(b)) = (st.colliders.get(own), st.colliders.get(other)) else {
                continue;
            };
            let Some(pose) = b
                .parent()
                .and_then(|p| st.bodies.get(p))
                .map(|p| (end_of(p, hooks.dt), *b.position()))
            else {
                continue;
            };
            let is_in = |here: Pose, there: Pose| {
                intersection_test(&(here * local(a)), a.shape(), &there, b.shape())
                    .is_ok_and(|met| met.intersecting)
            };
            // One that it is in before or after has a pair, which tells of it.
            if at < until
                && (events(a) || events(b))
                && !is_in(from, pose.1)
                && !is_in(end, pose.0 * local(b))
            {
                by.crossed.push([own, other]);
            }
        }
        end
    }

    fn is_loose(&self, c: &rp::Collider) -> bool {
        let body = c.parent().and_then(|p| self.st.bodies.get(p));
        body.is_some_and(rp::RigidBody::is_dynamic)
    }

    /// Whether a collider of a swept body can meet another: whether as a sensor, and where the other is.
    fn meets(&self, body: Body, own: Collider, other: Collider, all: bool) -> Option<(bool, Pose)> {
        let st = self.st;
        let (a, b) = (st.colliders.get(own)?, st.colliders.get(other)?);
        let to = b.parent().filter(|to| *to != body)?;
        let rb = st.bodies.get(to)?;
        let is_bullet = rb.is_dynamic() && rb.is_ccd_enabled();
        if self
            .slots
            .get(index(to))
            .is_none_or(|s| s.kind == Kind::Absent)
            || (all && is_bullet)
        {
            return None;
        }
        let kinds = (rp::RigidBodyType::Dynamic, rb.body_type());
        if ![a, b]
            .iter()
            .any(|c| c.active_collision_types().test(kinds.0, kinds.1))
        {
            return None;
        }
        let context = rp::PairFilterContext {
            bodies: &st.bodies,
            colliders: &st.colliders,
            rigid_body1: Some(body),
            rigid_body2: Some(to),
            collider1: own,
            collider2: other,
        };
        let is_sensor = a.is_sensor() || b.is_sensor();
        let may = if is_sensor {
            rp::PhysicsHooks::filter_intersection_pair(self.hooks, &context)
        } else {
            let flags = rp::PhysicsHooks::filter_contact_pair(self.hooks, &context);
            flags.is_some_and(|f| !f.is_empty()) && !is_joined(st, [body, to])
        };
        may.then(|| (is_sensor, end_of(rb, self.hooks.dt) * local(b)))
    }

    /// When a piece meets a shape at `pose`, as a part of the tick before `most`.
    fn cast(
        &self,
        piece: &Piece,
        way: &(Pose, Pose, Vector),
        (shape, pose): (&dyn Shape, &Pose),
        most: f32,
        is_sensor: bool,
        held: &mut Vec<Stay>,
    ) -> Option<f32> {
        let mut found = None;
        let mut one = |part: &dyn Shape, at: &Pose, face: Option<Face>| {
            let most = found.unwrap_or(most);
            let hit = self.cast_at(piece, way, (part, at, face), most, is_sensor);
            if hit.is_none() && !is_sensor {
                self.hold(piece, (part, at, face), held);
            }
            found = hit.or(found);
        };
        let reach = || {
            let [a, b] = [0.0, 1.0].map(|t| pose.inv_mul(&piece.sweep.transform_at(t)));
            let mut reach = piece
                .shape
                .compute_aabb(&a)
                .merged(&piece.shape.compute_aabb(&b));
            reach.loosen(self.hooks.prediction);
            reach
        };
        match shape.as_typed_shape() {
            TypedShape::TriMesh(mesh) => {
                let reach = reach();
                for i in mesh.bvh().intersect_aabb(&reach) {
                    let t = mesh.triangle(i);
                    one(&t, pose, face(&t, pose, None));
                }
            }
            TypedShape::HeightField(field) => {
                let up = pose.rotation * Vector::Y;
                field.map_elements_in_local_aabb(&reach(), &mut |_, t| {
                    one(t, pose, face(t, pose, Some(up)))
                });
            }
            TypedShape::Compound(parts) => {
                let reach = reach();
                for i in parts.bvh().intersect_aabb(&reach) {
                    let (local, part) = &parts.shapes()[i as usize];
                    one(part.as_ref(), &(*pose * *local), None);
                }
            }
            _ => one(shape, pose, None),
        }
        found
    }

    /// The same for one convex part of what may be in the way, a triangle with its face. What the contacts stopped the
    /// piece at is not met: they were found ahead of it, and it ends no more than [`IN`] behind the face. To stop it again
    /// where it touched would take from its turn and its bounce.
    fn cast_at(
        &self,
        piece: &Piece,
        way: &(Pose, Pose, Vector),
        (part, pose, face): (&dyn Shape, &Pose, Option<Face>),
        most: f32,
        is_sensor: bool,
    ) -> Option<f32> {
        let slop = self.hooks.apart;
        let proxies = piece.proxy.as_ref().zip(ToiProxy::from_shape(part));
        // When, where, and which way into the part.
        let (at, point, into) = if let Some((proxy, target)) = proxies {
            let still = Sweep::constant(pose, Vector::ZERO);
            let hit = sweep_time_of_impact(&target, &still, proxy, &piece.sweep, most, slop);
            if hit.status == SweepToiStatus::Separated {
                return None;
            }
            (hit.fraction, hit.point, -hit.normal)
        } else {
            let (from, to, com) = *way;
            let (linear, angular) = velocity(&from, &to, com, 1.0);
            let motion = NonlinearRigidMotion::new(from, com, linear, angular).prepend(piece.local);
            let still = NonlinearRigidMotion::constant_position(*pose);
            let hit =
                cast_shapes_nonlinear(&motion, piece.shape, &still, part, 0.0, most, is_sensor);
            // What it is in from the start and does not go deeper into at first is no hit, wherever it goes next.
            let hit = hit.ok().flatten()?;
            let then = motion.position_at_time(hit.time_of_impact);
            let point = then * hit.witness1;
            (hit.time_of_impact, point, then.rotation * hit.normal1)
        };
        if is_sensor {
            return (at <= most).then_some(at);
        }
        let is_below = face.is_some_and(|f| f.is_one_sided && into.dot(f.normal) > 0.0);
        if is_below || at >= most {
            return None;
        }
        let went = (way.1.translation - way.0.translation).length();
        if at * went <= NO_WAY {
            return None;
        }
        let [start, end] = [0.0, 1.0].map(|t| piece.sweep.transform_at(t));
        // The way into an edge says little: a body that slides meets the next triangle of the same ground from the
        // side, and a round one meets any at a slant. A plane that it was before and is still before, it did not go through.
        let stays = |point: Vector, into: Vector| {
            [start, end]
                .iter()
                .all(|at| piece.is_before(at, point, into))
        };
        let is_stopped = piece.is_before(&end, point, into)
            || match face {
                Some(f) if f.is_one_sided => stays(f.point, -f.normal),
                Some(f) => stays(f.point, f.normal) || stays(f.point, -f.normal),
                None => contact(&end, piece.shape, pose, part, slop)
                    .ok()
                    .flatten()
                    .is_some_and(|c| {
                        let is_near = c.normal1.dot(into) > FACING;
                        c.dist >= -IN.min(IN_SHARE * piece.thin)
                            && (is_near || piece.is_before(&start, c.point2, c.normal1))
                    }),
            };
        (!is_stopped).then_some(at)
    }

    /// What a piece's centre is to stay before, when it goes through a part or nearly so and the piece was not stopped: one
    /// that touched the part from the start, whose contact at one end turns it and leaves its middle to go on, or
    /// one whose sweep found nothing, as can be with round shapes.
    fn hold(
        &self,
        piece: &Piece,
        (part, pose, face): (&dyn Shape, &Pose, Option<Face>),
        held: &mut Vec<Stay>,
    ) {
        let [start, end] = [0.0, 1.0].map(|t| piece.sweep.transform_at(t) * piece.centre);
        let Some(way) = (end - start).try_normalize() else {
            return;
        };
        let gap = GAP * piece.thin;
        let ray = Ray::new(start, way);
        let hit = part.cast_ray_and_get_normal(pose, &ray, (end - start).length() + gap, true);
        let Some(hit) = hit.filter(|h| h.time_of_impact > 0.0) else {
            return;
        };
        let is_from_above = hit.normal.dot(way) < 0.0;
        let into = if is_from_above {
            -hit.normal
        } else {
            hit.normal
        };
        if face.is_some_and(|f| f.is_one_sided && into.dot(f.normal) > 0.0) {
            return;
        }
        let back = gap / way.dot(into).max(1e-3);
        held.push(Stay {
            centre: piece.local * piece.centre,
            point: ray.point_at((hit.time_of_impact - back).max(0.0)),
            into,
        });
    }
}

/// Calls `f` with each convex piece of a shape at `at` on a body that goes from one pose to another.
fn each_piece<'a>(
    shape: &'a dyn Shape,
    at: Pose,
    way: &(Pose, Pose, Vector),
    f: &mut dyn FnMut(&Piece<'a>),
) {
    let mut one = |shape: &'a dyn Shape, local: Pose| {
        f(&Piece::new(shape, local, way));
    };
    match shape.as_compound() {
        Some(parts) => parts
            .shapes()
            .iter()
            .for_each(|(local, part)| one(part.as_ref(), at * *local)),
        None => one(shape, at),
    }
}
