//! Bodies and colliders by the hundred, for destruction (PHYS-13a): a static swapped for a
//! compound of its chunks, chunks let go into bodies, bodies made, removed, frozen and unfrozen
//! together.
//!
//! Each call checks everything first, so one that is refused changes nothing, and does once what
//! the single calls do for each body or collider: the count of awake bodies, a body's mass, the
//! rewind window's records and, on a grid, the copy of the handle maps. A world with a region
//! grid routes the same steps to its regions (`bulk_grid.rs`).
//!
//! **Static groups.** The loose statics' query tree is built again whenever a loose static comes
//! or goes, in proportion to every loose static. What these calls make static has a tree of its
//! own instead, one leaf of the layer the static batches are in: one for each compound, and one
//! for all the bodies a call freezes or creates. A chunk that goes leaves its tree by one bit. A
//! single call on such a body (`attach_collider`, say) puts it among the loose statics.
//!
//! **Frozen bodies** are static to the engine and to the backend, where a kinematic body keeps its
//! region stepping and is copied into the regions around it. While anything moves, one costs a step
//! 0.03 to 0.05 µs. The backend's step (`PhysicsWorldDesc::in_house_step` off) also keeps one that was
//! frozen while awake on its list of awake bodies until it is let go or removed: about 0.26 µs a
//! step, against 1.6 µs for one that moves. The in-house step has no such list (PHYS-13b).

use super::*;
use crate::query::LeafKey;

/// A body one of the bulk calls made, with its colliders in the order they were asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyParts {
    pub body: BodyHandle,
    pub colliders: Vec<ColliderHandle>,
}

/// What the bulk calls keep in a world's state. The groups are of the world, or of each region,
/// that holds the colliders; a grid world keeps `owned` and `frozen` itself, by its own handles.
#[derive(Clone, Default)]
pub(super) struct BulkState {
    /// The static groups' query trees.
    pub(super) groups: BTreeMap<u32, Arc<QueryTree>>,
    /// The group each body in one is in.
    pub(super) group_of: BTreeMap<BodyHandle, u32>,
    next_group: u32,
    /// Bodies made to hold a compound, which go with its last chunk.
    pub(super) owned: BTreeSet<BodyHandle>,
    /// Bodies that were dynamic and are frozen.
    pub(super) frozen: BTreeSet<BodyHandle>,
}

/// The static a compound takes the place of.
#[derive(Clone, Copy, Debug)]
pub(super) enum Replaced {
    /// A loose collider, on its body.
    Loose(BodyHandle, ColliderHandle),
    /// A part of a static batch.
    Part(StaticBatchId, u32),
}

/// A static chunk taken off its body.
pub(super) struct Lifted {
    pub(super) body: BodyHandle,
    body_entity: Option<Entity>,
    /// Its pose in the frame of the world it was taken from.
    at: Pose,
    collider: rp::Collider,
    meta: ColliderMeta,
}

pub(super) fn refuse(why: impl Into<String>) -> PhysicsError {
    PhysicsError::InvalidValue(why.into())
}

/// Refuses a handle given twice.
pub(super) fn all_different<H: Ord + Copy>(
    handles: impl Iterator<Item = H>,
    bits: impl Fn(H) -> u64,
) -> Result<(), PhysicsError> {
    let mut seen = BTreeSet::new();
    for h in handles {
        if !seen.insert(h) {
            return Err(refuse(format!("handle {:#x} is given twice", bits(h))));
        }
    }
    Ok(())
}

/// Which of `bodies`, given least important first, to freeze so that at most `keep` of them are
/// left: the sleeping ones first, then the rest, each in the order given.
fn to_freeze(bodies: &[(BodyHandle, bool)], keep: usize) -> Vec<BodyHandle> {
    let over = bodies.len().saturating_sub(keep);
    let some = |asleep: bool| bodies.iter().filter(move |b| b.1 == asleep).map(|b| b.0);
    some(true).chain(some(false)).take(over).collect()
}

/// The calls.
impl PhysicsWorld {
    /// Swaps a static collider for a compound of `children`: static too, so it costs the solver
    /// nothing, but each child is a collider with its own handle, in the order given, that
    /// [`PhysicsWorld::detach_children`] can let go.
    ///
    /// `collider` is a loose collider on a static body, or a static batch's part
    /// ([`PreparedStaticBatch::part_collider`](crate::PreparedStaticBatch::part_collider), as a
    /// query hit names it); the rest of the batch stays as it is. A child's `local` is its pose
    /// from the replaced collider's. The children of a loose collider are on its body and take
    /// its entity where they give none; those of a batch's part are on a new static body at the
    /// part's pose, which goes when its last child does. With no children the static is taken
    /// away.
    ///
    /// A rewound view from before the call sees the static whole. A cell's batch that is
    /// inserted again is whole again too, with the same handles, so the caller swaps its parts
    /// again. The first part taken from a batch costs a one-off in the batch's parts unless
    /// [`PreparedStaticBatch::prepare_part_removal`](crate::PreparedStaticBatch::prepare_part_removal)
    /// has done it, and wakes every body the batch's bounds hold; later ones, and the first from a batch marked
    /// [`destructible`](crate::PreparedStaticBatch::destructible), wake only those near the part.
    pub fn replace_static_with_compound(
        &mut self,
        collider: ColliderHandle,
        children: &[ColliderDesc],
    ) -> Result<Vec<ColliderHandle>, PhysicsError> {
        let mut made = self.replace_statics_with_compounds(&[(collider, children)])?;
        Ok(made.pop().unwrap_or_default())
    }

    /// [`PhysicsWorld::replace_static_with_compound`] for many statics at once, such as every
    /// broken wall of a cell that streams in. Refused, with nothing changed, if any is.
    pub fn replace_statics_with_compounds(
        &mut self,
        swaps: &[(ColliderHandle, &[ColliderDesc])],
    ) -> Result<Vec<Vec<ColliderHandle>>, PhysicsError> {
        all_different(swaps.iter().map(|s| s.0), ColliderHandle::to_bits)?;
        for (collider, children) in swaps {
            let body = self.collider_body(*collider);
            self.refuse_surfaces(body.is_some_and(|b| self.moves_freely(b)), children)?;
        }
        if self.grid.is_some() {
            return self.lent_for_bulk(|w| w.grid_replace_statics(swaps));
        }
        let batches = self.batches_by_index();
        let mut plan = Vec::with_capacity(swaps.len());
        for (collider, children) in swaps {
            let what = self.replaced(*collider, &batches)?;
            let body = match what {
                Replaced::Loose(body, _) => Some(body),
                Replaced::Part(..) => None,
            };
            let ready = self.ready_all(body, children)?;
            // The new body of a part's compound: a part may be past the range that its batch's
            // origin is within.
            let own = match self.compound_desc(&what) {
                Some(desc) if !children.is_empty() => {
                    let at = check_body(&desc, self.desc.origin)?;
                    Some((desc, at))
                }
                _ => None,
            };
            plan.push((what, own, *children, ready));
        }
        let mut out = Vec::with_capacity(plan.len());
        let mut parts: BTreeMap<StaticBatchId, Vec<u32>> = BTreeMap::new();
        for (what, own, children, ready) in plan {
            if let Replaced::Part(batch, part) = what {
                parts.entry(batch).or_default().push(part);
            }
            let made = match (what, own) {
                (Replaced::Part(..), Some((desc, at))) => {
                    let body = self.place_body(&desc, at);
                    self.state.bulk.owned.insert(body);
                    self.put_children(body, children, ready)
                }
                (Replaced::Loose(body, old), _) => self.swap_loose(body, old, children, ready),
                (Replaced::Part(..), None) => Vec::new(),
            };
            out.push(made);
        }
        for (batch, parts) in parts {
            self.take_batch_parts(batch, &parts);
        }
        Ok(out)
    }

    /// Lets static colliders go as one new body: `children` leave their bodies, keep where they
    /// are in the world, their material, layer and tags, and get new handles, in the order
    /// given. They are usually chunks of a compound
    /// ([`PhysicsWorld::replace_static_with_compound`]), of one or of several; any loose collider
    /// on a static body will do, but not a static batch's part.
    ///
    /// `body` is the new body, dynamic or kinematic, where the caller wants its origin: at the
    /// compound's own pose the chunks keep their local poses. With [`MassProps::Auto`] its mass
    /// comes from the chunks' materials. On a region grid it starts in the region its position
    /// is in, wherever the chunks were.
    ///
    /// A chunk that names its body's entity names the new body's instead; one with an entity of
    /// its own keeps it.
    pub fn detach_children(
        &mut self,
        children: &[ColliderHandle],
        body: &BodyDesc,
    ) -> Result<BodyParts, PhysicsError> {
        let mut made = self.detach_groups(&[(children, body.clone())])?;
        Ok(made.pop().expect("one group gives one body"))
    }

    /// [`PhysicsWorld::detach_children`] for many bodies at once, such as everything an
    /// explosion breaks loose. Refused, with nothing changed, if any is.
    pub fn detach_groups(
        &mut self,
        groups: &[(&[ColliderHandle], BodyDesc)],
    ) -> Result<Vec<BodyParts>, PhysicsError> {
        let children = groups.iter().flat_map(|g| g.0.iter().copied());
        all_different(children, ColliderHandle::to_bits)?;
        for (children, desc) in groups {
            if children.is_empty() {
                return Err(refuse("a body detached with no colliders"));
            }
            if desc.kind == BodyKind::Static {
                return Err(refuse("detached children need a body that can move"));
            }
            if desc.kind == BodyKind::Dynamic {
                self.refuse_surface_children(children)?;
            }
        }
        let dynamic = groups.iter().filter(|g| g.1.kind == BodyKind::Dynamic);
        self.room_for(dynamic.count())?;
        if self.grid.is_some() {
            return self.lent_for_bulk(|w| w.grid_detach(groups));
        }
        for c in groups.iter().flat_map(|g| g.0) {
            self.check_child(*c)?;
        }
        let bodies = self.insert_bodies(groups.iter().map(|g| &g.1))?;
        let mut lifted = self.lift(
            groups
                .iter()
                .enumerate()
                .flat_map(|(n, g)| g.0.iter().map(move |c| (n, *c))),
        );
        let mut emptied: Vec<BodyHandle> = lifted.iter().map(|l| l.body).collect();
        let origin = self.desc.origin;
        let mut out = Vec::with_capacity(groups.len());
        for ((children, _), body) in groups.iter().zip(bodies) {
            let mine = lifted.drain(..children.len()).map(|l| (origin, l));
            let colliders = self.set_down(body, mine);
            out.push(BodyParts { body, colliders });
        }
        emptied.sort_unstable();
        emptied.dedup();
        for body in emptied {
            self.drop_emptied(body);
        }
        self.invalidate(false);
        Ok(out)
    }

    /// Takes static colliders away: chunks that turn to dust, or that a client draws itself.
    /// What [`PhysicsWorld::detach_collider`] does for one, without building the loose statics'
    /// query tree again. Refused, with nothing changed, if any is not on a static body.
    pub fn remove_children(&mut self, children: &[ColliderHandle]) -> Result<(), PhysicsError> {
        all_different(children.iter().copied(), ColliderHandle::to_bits)?;
        if self.grid.is_some() {
            return self.lent_for_bulk(|w| w.grid_remove_children(children));
        }
        for c in children {
            self.check_child(*c)?;
        }
        let lifted = self.lift(children.iter().map(|c| (0, *c)));
        let emptied: BTreeSet<BodyHandle> = lifted.iter().map(|l| l.body).collect();
        for body in emptied {
            self.drop_emptied(body);
        }
        Ok(())
    }

    /// Makes many bodies at once, each with its colliders. Handles come from the slots removed
    /// bodies left, so a steady coming and going of debris takes no more memory over time.
    /// Refused, with no body made, if any is.
    pub fn create_bodies(
        &mut self,
        bodies: &[(BodyDesc, &[ColliderDesc])],
    ) -> Result<Vec<BodyParts>, PhysicsError> {
        let dynamic = bodies.iter().filter(|b| b.0.kind == BodyKind::Dynamic);
        self.room_for(dynamic.count())?;
        for (desc, colliders) in bodies {
            self.refuse_surfaces(desc.kind == BodyKind::Dynamic, colliders)?;
        }
        if self.grid.is_some() {
            return self.lent_for_bulk(|w| w.grid_create_bodies(bodies));
        }
        let mut ready = Vec::with_capacity(bodies.len());
        for (_, colliders) in bodies {
            ready.push(self.ready_all(None, colliders)?);
        }
        let made = self.insert_bodies(bodies.iter().map(|b| &b.0))?;
        Ok(self.fill_bodies(made, bodies.iter().map(|b| b.1), ready))
    }

    /// Removes many bodies at once, with their colliders and joints, as
    /// [`PhysicsWorld::destroy_body`] removes one. Refused, with nothing changed, if any handle
    /// is unknown or given twice.
    pub fn destroy_bodies(&mut self, bodies: &[BodyHandle]) -> Result<(), PhysicsError> {
        all_different(bodies.iter().copied(), BodyHandle::to_bits)?;
        if self.grid.is_some() {
            return self.lent_for_bulk(|w| w.grid_destroy_bodies(bodies));
        }
        for b in bodies {
            self.meta(*b)?;
        }
        self.remove_bodies(bodies);
        Ok(())
    }

    /// Freezes the least important of `bodies` until at most `keep` of them move. A frozen body
    /// is a static where it is, with its handles, colliders and entity: it costs a step next to nothing
    /// (0.03 to 0.05 µs while anything moves), bodies rest on it, and nothing moves it until [`PhysicsWorld::unfreeze_bodies`].
    ///
    /// `bodies` are dynamic, least important first; ones frozen before are passed over and count
    /// as not moving. Sleeping bodies are frozen first, then awake ones, each in the order given.
    /// Returns what it froze. The choice rests on counts and on the simulation's own state, never
    /// on how long a step took, so a server and a replay make the same one.
    ///
    /// Refused, with nothing changed, for a body that is kinematic or static, held out of the
    /// step, joined to another, unknown or given twice. A body asleep against a frozen one that
    /// is not frozen with it wakes, and settles again. The change of kind shows wherever a
    /// body's kind does: a body-state snapshot from before it does not restore the body
    /// ([`PhysicsWorld::restore_present`] leaves it out); a full snapshot does.
    pub fn freeze_to_count(
        &mut self,
        bodies: &[BodyHandle],
        keep: usize,
    ) -> Result<Vec<BodyHandle>, PhysicsError> {
        all_different(bodies.iter().copied(), BodyHandle::to_bits)?;
        let mut moving = Vec::with_capacity(bodies.len());
        for h in bodies {
            if self.is_frozen(*h) {
                continue;
            }
            match self.body_kind(*h) {
                None => return Err(PhysicsError::StaleHandle(h.to_bits())),
                Some(BodyKind::Dynamic) => {}
                Some(kind) => {
                    return Err(refuse(format!(
                        "body {:#x} is {kind:?}; only a dynamic body is frozen",
                        h.to_bits()
                    )));
                }
            }
            let why = if self.is_held(*h) {
                "is held out of the step"
            } else if self.is_jointed(*h) {
                "is joined to another"
            } else {
                moving.push((*h, self.is_sleeping(*h) == Some(true)));
                continue;
            };
            let bits = h.to_bits();
            return Err(refuse(format!("body {bits:#x} {why} and cannot freeze")));
        }
        let chosen = to_freeze(&moving, keep);
        if chosen.is_empty() {
            return Ok(chosen);
        }
        if self.grid.is_some() {
            self.lent_for_bulk(|w| w.grid_freeze(&chosen));
        } else {
            self.freeze_here(&chosen);
        }
        self.state.bulk.frozen.extend(chosen.iter().copied());
        Ok(chosen)
    }

    /// Lets frozen bodies move again, at rest and awake: the first `most` of `bodies` that are
    /// frozen, in the order given. Ones that are not frozen are passed over. Returns what it let
    /// go.
    ///
    /// Refused, with nothing changed, for an unknown handle or one given twice, a body joined to
    /// another since it froze, and past `max_active_bodies`.
    pub fn unfreeze_bodies(
        &mut self,
        bodies: &[BodyHandle],
        most: usize,
    ) -> Result<Vec<BodyHandle>, PhysicsError> {
        all_different(bodies.iter().copied(), BodyHandle::to_bits)?;
        if let Some(h) = bodies.iter().find(|h| !self.contains_body(**h)) {
            return Err(PhysicsError::StaleHandle(h.to_bits()));
        }
        let frozen = bodies.iter().copied().filter(|h| self.is_frozen(*h));
        let chosen: Vec<BodyHandle> = frozen.take(most).collect();
        if let Some(h) = chosen.iter().find(|h| self.is_jointed(**h)) {
            let bits = h.to_bits();
            return Err(refuse(format!("body {bits:#x} was joined while frozen")));
        }
        self.room_for(chosen.len())?;
        if chosen.is_empty() {
            return Ok(chosen);
        }
        if self.grid.is_some() {
            self.lent_for_bulk(|w| w.grid_unfreeze(&chosen));
        } else {
            self.unfreeze_here(&chosen);
        }
        for h in &chosen {
            self.state.bulk.frozen.remove(h);
        }
        Ok(chosen)
    }

    /// Whether `body` is frozen ([`PhysicsWorld::freeze_to_count`]).
    pub fn is_frozen(&self, body: BodyHandle) -> bool {
        self.state.bulk.frozen.contains(&body)
    }

    fn is_jointed(&self, body: BodyHandle) -> bool {
        match self.grid.as_deref() {
            Some(g) => g.maps.joints.of_body(body).next().is_some(),
            None => {
                let joints = &self.state.impulse_joints;
                joints.attached_joints(raw_body(body)).next().is_some()
            }
        }
    }

    /// Refuses `more` dynamic bodies past the limit of awake ones.
    pub(super) fn room_for(&self, more: usize) -> Result<(), PhysicsError> {
        let limit = self.desc.max_active_bodies;
        if more > 0 && self.active_bodies() + more > limit as usize {
            return Err(PhysicsError::TooManyBodies { limit });
        }
        Ok(())
    }

    pub(super) fn not_frozen(&self, body: BodyHandle) -> Result<(), PhysicsError> {
        if self.is_frozen(body) {
            return Err(refuse(format!(
                "body {:#x} is frozen; unfreeze it before it is teleported",
                body.to_bits()
            )));
        }
        Ok(())
    }

    /// Forgets what the bulk calls kept about a body that is about to go.
    pub(super) fn forget_bulk(&mut self, body: BodyHandle) {
        self.ungroup(body);
        self.state.bulk.owned.remove(&body);
        self.state.bulk.frozen.remove(&body);
    }
}

/// One world's part: a world without a grid, or a region of one.
impl PhysicsWorld {
    /// What a collider handle names, if a compound can take its place.
    pub(super) fn replaced(
        &self,
        collider: ColliderHandle,
        batches: &BTreeMap<u32, Vec<StaticBatchId>>,
    ) -> Result<Replaced, PhysicsError> {
        let stale = PhysicsError::StaleHandle(collider.to_bits());
        if crate::static_batch::is_batch_index(collider.index()) {
            let ids = batches.get(&collider.index()).ok_or(stale.clone())?;
            return ids
                .iter()
                .find_map(|id| Some(Replaced::Part(*id, self.batch_part(*id, collider)?.0)))
                .ok_or(stale);
        }
        let body = self.check_child(collider)?;
        Ok(Replaced::Loose(body, collider))
    }

    /// The new static body a batch part's compound is on: at the part's pose.
    pub(super) fn compound_desc(&self, what: &Replaced) -> Option<BodyDesc> {
        let Replaced::Part(id, part) = *what else {
            return None;
        };
        let handle = self.state.batches.get(&id)?.batch.part_collider(part);
        let (_, e) = self.batch_part(id, handle)?;
        Some(BodyDesc {
            rotation: mquat(e.pose.rotation),
            ..BodyDesc::fixed(self.world_pos(e.pose.translation))
        })
    }

    /// The body of a live collider on a static body.
    pub(super) fn check_child(&self, collider: ColliderHandle) -> Result<BodyHandle, PhysicsError> {
        let bits = collider.to_bits();
        if crate::static_batch::is_batch_index(collider.index()) {
            return Err(refuse(format!(
                "collider {bits:#x} is a static batch's part; replace it first"
            )));
        }
        let meta = self.state.collider_meta.get(&collider);
        let body = meta.ok_or(PhysicsError::StaleHandle(bits))?.body;
        if self.meta(body)?.kind != BodyKind::Static {
            return Err(refuse(format!(
                "collider {bits:#x} is not on a static body"
            )));
        }
        Ok(body)
    }

    /// Checks colliders to come; `body` is for the message, if there is one yet.
    pub(super) fn ready_all(
        &mut self,
        body: Option<BodyHandle>,
        descs: &[ColliderDesc],
    ) -> Result<Vec<ReadyCollider>, PhysicsError> {
        descs.iter().map(|d| self.ready_collider(body, d)).collect()
    }

    /// Makes empty bodies, all or none: every description is checked before the first is made, so
    /// a refusal leaves each entity the body it has.
    pub(super) fn insert_bodies<'a>(
        &mut self,
        descs: impl Iterator<Item = &'a BodyDesc>,
    ) -> Result<Vec<BodyHandle>, PhysicsError> {
        let mut checked = Vec::new();
        for d in descs {
            checked.push((d, check_body(d, self.desc.origin)?));
        }
        let made = checked.into_iter().map(|(d, at)| self.place_body(d, at));
        Ok(made.collect())
    }

    /// Puts checked colliders on new bodies. The static ones of a call share one group.
    pub(super) fn fill_bodies<'a>(
        &mut self,
        bodies: Vec<BodyHandle>,
        colliders: impl Iterator<Item = &'a [ColliderDesc]>,
        ready: Vec<Vec<ReadyCollider>>,
    ) -> Vec<BodyParts> {
        let mut statics = Vec::new();
        let mut out = Vec::with_capacity(bodies.len());
        for ((body, descs), ready) in bodies.into_iter().zip(colliders).zip(ready) {
            if self.state.body_meta.get(&body).map(|m| m.kind) == Some(BodyKind::Static) {
                statics.push(body);
            }
            let colliders = self.insert_all(body, descs, ready);
            out.push(BodyParts { body, colliders });
        }
        self.come_to_rest(&statics);
        self.invalidate(false);
        out
    }

    /// Checked colliders onto one body, with its mass found once. A static body's get no
    /// density: it needs no mass, and the backend would sum every one's inertia, here and again
    /// in the next step. A chunk let go gets its material's ([`PhysicsWorld::set_down`]).
    fn insert_all(
        &mut self,
        body: BodyHandle,
        descs: &[ColliderDesc],
        ready: Vec<ReadyCollider>,
    ) -> Vec<ColliderHandle> {
        let Some(meta) = self.state.body_meta.get(&body).copied() else {
            return Vec::new();
        };
        let still = meta.kind == BodyKind::Static;
        let weightless = BodyMeta {
            explicit_mass: meta.explicit_mass || still,
            ..meta
        };
        let made = descs
            .iter()
            .zip(ready)
            .map(|(d, r)| collider_handle(self.insert_ready(body, &weightless, d, r)))
            .collect();
        if !still {
            self.find_mass(body);
        }
        made
    }

    fn find_mass(&mut self, body: BodyHandle) {
        let st = &mut self.state;
        if let Some(rb) = st.bodies.get_mut(raw_body(body)) {
            rb.recompute_mass_properties_from_colliders(&st.colliders);
        }
    }

    /// The children of a compound onto its new, empty body.
    pub(super) fn put_children(
        &mut self,
        body: BodyHandle,
        children: &[ColliderDesc],
        ready: Vec<ReadyCollider>,
    ) -> Vec<ColliderHandle> {
        let made = self.insert_all(body, children, ready);
        self.come_to_rest(&[body]);
        made
    }

    /// Swaps a loose collider for its children on the same body.
    pub(super) fn swap_loose(
        &mut self,
        body: BodyHandle,
        old: ColliderHandle,
        children: &[ColliderDesc],
        mut ready: Vec<ReadyCollider>,
    ) -> Vec<ColliderHandle> {
        let entity = self.state.collider_meta.get(&old).and_then(|m| m.entity);
        let local = self
            .state
            .colliders
            .get(raw_collider(old))
            .and_then(|c| c.position_wrt_parent().copied())
            .unwrap_or_default();
        for r in &mut ready {
            r.local = local * r.local;
        }
        let kept: Vec<ColliderHandle> = self.own_colliders(body);
        self.lift(std::iter::once((0, old)));
        let made = self.insert_all(body, children, ready);
        for (c, d) in made.iter().zip(children) {
            if let Some(m) = self.state.collider_meta.get_mut(c) {
                m.entity = d.entity.or(entity);
            }
        }
        self.keep_new(body, &made);
        let boxes = self.boxes_of(&made);
        self.static_geometry(boxes.into_iter(), true);
        // The whole body has one tree from now on.
        self.leave_tree(body, &kept);
        self.group(&[body]);
        made
    }

    /// Static bodies that are new, or have stopped moving: their group, their place in the
    /// rewind window and their geometry changes.
    fn come_to_rest(&mut self, bodies: &[BodyHandle]) {
        for b in bodies {
            let mine = self.own_colliders(*b);
            self.keep_new(*b, &mine);
            let boxes = self.boxes_of(&mine);
            self.static_geometry(boxes.into_iter(), true);
        }
        self.group(bodies);
    }

    fn keep_new(&mut self, body: BodyHandle, colliders: &[ColliderHandle]) {
        let since = self.state.tick + 1;
        if let Some(buf) = self.rewind.as_mut() {
            buf.new_statics(body, colliders, since);
        }
    }

    pub(super) fn keep_covers(&mut self, entries: Vec<QueryEntry>) {
        let removed_at = self.state.tick + 1;
        if let Some(buf) = self.rewind.as_mut() {
            buf.remove_covers(entries, removed_at);
        }
    }

    fn own_colliders(&self, body: BodyHandle) -> Vec<ColliderHandle> {
        let rb = self.state.bodies.get(raw_body(body));
        rb.map_or(&[][..], rp::RigidBody::colliders)
            .iter()
            .map(|c| collider_handle(*c))
            .collect()
    }

    fn boxes_of(&self, colliders: &[ColliderHandle]) -> Vec<(Aabb, CollisionLayer)> {
        colliders
            .iter()
            .filter_map(|h| {
                let c = self.state.colliders.get(raw_collider(*h))?;
                let layer = self.state.collider_meta.get(h)?.layer;
                Some((c.shape().compute_aabb(&self.parent_pose(c)), layer))
            })
            .collect()
    }

    /// Reports that static geometry came or went: one change around all of it, or one for each.
    pub(super) fn static_geometry(
        &mut self,
        boxes: impl Iterator<Item = (Aabb, CollisionLayer)>,
        together: bool,
    ) {
        let changes = &mut self.geometry_changes;
        let (origin, tick) = (self.desc.origin, self.state.tick);
        let mut add = |b: Aabb, layers: LayerMask| {
            changes.push(GeometryChanged {
                min: origin.offset(m3(b.mins)),
                max: origin.offset(m3(b.maxs)),
                layers,
                tick,
            });
        };
        let mut all: Option<(Aabb, LayerMask)> = None;
        for (b, layer) in boxes {
            if !together {
                add(b, layer.mask());
                continue;
            }
            all = Some(match all {
                None => (b, layer.mask()),
                Some((a, layers)) => (a.merged(&b), LayerMask(layers.0 | layer.mask().0)),
            });
        }
        if let Some((b, layers)) = all {
            add(b, layers);
        }
    }

    // ------------------------------------------------------- the query trees

    fn entries_of(&self, body: BodyHandle) -> Vec<QueryEntry> {
        let Some(b) = self.state.body_meta.get(&body) else {
            return Vec::new();
        };
        self.own_colliders(body)
            .into_iter()
            .filter_map(|h| self.query_entry(h, self.state.collider_meta.get(&h)?, b.kind))
            .collect()
    }

    /// Gives static bodies a query tree of their own, together, with every collider they have.
    fn group(&mut self, bodies: &[BodyHandle]) {
        let entries: Vec<QueryEntry> = bodies.iter().flat_map(|b| self.entries_of(*b)).collect();
        if entries.is_empty() {
            return;
        }
        let bulk = &mut self.state.bulk;
        let n = bulk.next_group;
        bulk.next_group = n.wrapping_add(1);
        bulk.group_of.extend(bodies.iter().map(|b| (*b, n)));
        let tree = Arc::new(QueryTree::new(entries));
        bulk.groups.insert(n, Arc::clone(&tree));
        self.change_layer(|layer| layer.insert(LeafKey::Group(n), tree));
    }

    /// Takes a static body, with `colliders`, out of the tree it is in: its group's or the loose
    /// statics'.
    fn leave_tree(&mut self, body: BodyHandle, colliders: &[ColliderHandle]) {
        self.leave_trees(&[(body, colliders.to_vec())], true);
    }

    /// Takes colliders out of their bodies' trees, in one change for each tree. With `whole` the
    /// bodies leave with them.
    fn leave_trees(&mut self, bodies: &[(BodyHandle, Vec<ColliderHandle>)], whole: bool) {
        let mut loose: Vec<ColliderHandle> = Vec::new();
        let mut grouped: BTreeMap<u32, Vec<ColliderHandle>> = BTreeMap::new();
        for (body, colliders) in bodies {
            let bulk = &mut self.state.bulk;
            let group = match whole {
                true => bulk.group_of.remove(body),
                false => bulk.group_of.get(body).copied(),
            };
            match group {
                Some(n) => grouped.entry(n).or_default().extend(colliders),
                None => loose.extend(colliders),
            }
        }
        for (n, gone) in grouped {
            let Some(old) = self.state.bulk.groups.get(&n) else {
                continue;
            };
            let tree = Arc::new(old.without(&gone, true));
            if tree.len() == 0 {
                self.state.bulk.groups.remove(&n);
                self.change_layer(|layer| layer.remove(LeafKey::Group(n)));
            } else {
                self.state.bulk.groups.insert(n, Arc::clone(&tree));
                self.change_layer(|layer| layer.prune(LeafKey::Group(n), tree));
            }
        }
        if !loose.is_empty() {
            let published = self
                .published
                .get_mut()
                .unwrap_or_else(PoisonError::into_inner);
            published.query = None;
            if let Some(tree) = published.statics.as_mut() {
                *tree = Arc::new(tree.without(&loose, true));
            }
        }
    }

    /// Puts a body that is in a group among the loose statics, before one of the single calls
    /// changes it.
    pub(super) fn ungroup(&mut self, body: BodyHandle) {
        if self.state.bulk.group_of.contains_key(&body) {
            let mine = self.own_colliders(body);
            self.leave_tree(body, &mine);
            self.invalidate(true);
        }
    }

    // ------------------------------------------------- chunks and bodies

    /// Takes static colliders off their bodies, each with the number of its group (its colliders
    /// one after another): into the rewind window's cover, with one geometry change for each
    /// group. In the order given.
    pub(super) fn lift(
        &mut self,
        colliders: impl Iterator<Item = (usize, ColliderHandle)>,
    ) -> Vec<Lifted> {
        let mut out: Vec<Lifted> = Vec::new();
        let mut covers = Vec::new();
        let mut boxes: Vec<(usize, Aabb, CollisionLayer)> = Vec::new();
        let mut from: BTreeMap<BodyHandle, Vec<ColliderHandle>> = BTreeMap::new();
        for (group, h) in colliders {
            let Some(e) = self.state.collider_meta.get(&h).and_then(|m| {
                let kind = self.state.body_meta.get(&m.body)?.kind;
                self.query_entry(h, m, kind)
            }) else {
                continue;
            };
            boxes.push((group, e.aabb, e.layer));
            from.entry(e.body).or_default().push(h);
            let st = &mut self.state;
            let removed = st.colliders.remove(
                raw_collider(h),
                &mut st.islands,
                &mut st.bodies,
                &mut st.soft_bodies,
                true,
            );
            if let (Some(collider), Some(meta)) = (removed, st.collider_meta.remove(&h)) {
                st.removed_colliders.insert(h, meta.clone());
                out.push(Lifted {
                    body: e.body,
                    body_entity: st.body_meta.get(&e.body).and_then(|b| b.entity),
                    at: e.pose,
                    collider,
                    meta,
                });
            }
            covers.push(e);
        }
        for group in boxes.chunk_by(|a, b| a.0 == b.0) {
            self.static_geometry(group.iter().map(|b| (b.1, b.2)), true);
        }
        self.keep_covers(covers);
        let from: Vec<_> = from.into_iter().collect();
        self.leave_trees(&from, false);
        out
    }

    /// Puts lifted colliders on a new body here that can move, each where it was in the world.
    /// Each comes with the origin its pose is measured from.
    pub(super) fn set_down(
        &mut self,
        body: BodyHandle,
        lifted: impl Iterator<Item = (WorldPos, Lifted)>,
    ) -> Vec<ColliderHandle> {
        let to = self.desc.origin;
        let (Some(meta), Some(rb)) = (
            self.state.body_meta.get(&body).copied(),
            self.state.bodies.get(raw_body(body)),
        ) else {
            return Vec::new();
        };
        let inverse = rb.position().inverse();
        let mut made = Vec::new();
        for (from, l) in lifted {
            let mut at = l.at;
            if from != to {
                at.translation = v3(from.offset(m3(at.translation)).relative_to(to));
            }
            let mut c = l.collider;
            c.set_position_wrt_parent(inverse * at);
            c.set_density(if meta.explicit_mass {
                0.0
            } else {
                self.desc.materials.get(l.meta.material).density_kg_m3
            });
            let of = l.meta.triangle_materials.as_ref();
            let cover = Cover::new(c.shared_shape(), of, l.meta.material);
            let st = &mut self.state;
            let raw = st
                .colliders
                .insert_with_parent(c, raw_body(body), &mut st.bodies);
            st.covers.put(raw, cover, &st.colliders);
            self.grow_radius(body, raw);
            let h = collider_handle(raw);
            let st = &mut self.state;
            if l.meta.hit_relevant {
                st.hit_index.insert(h, (body, meta.kind));
            }
            let entity = if l.meta.entity == l.body_entity {
                meta.entity
            } else {
                l.meta.entity
            };
            st.collider_meta.insert(
                h,
                ColliderMeta {
                    body,
                    entity,
                    ..l.meta
                },
            );
            made.push(h);
        }
        self.find_mass(body);
        made
    }

    /// Whether `body` has no collider left.
    pub(super) fn is_bare(&self, body: BodyHandle) -> bool {
        let rb = self.state.bodies.get(raw_body(body));
        rb.is_some_and(|rb| rb.colliders().is_empty())
    }

    /// Removes a body made for a compound once its last chunk has gone.
    fn drop_emptied(&mut self, body: BodyHandle) {
        if self.is_bare(body) && self.state.bulk.owned.contains(&body) {
            self.remove_bodies(&[body]);
        }
    }

    /// Removes bodies that are known to be here.
    pub(super) fn remove_bodies(&mut self, bodies: &[BodyHandle]) {
        let mut covers = Vec::new();
        let mut statics = Vec::new();
        let mut jointed = false;
        for b in bodies {
            let mine = self.own_colliders(*b);
            jointed |= self.is_jointed(*b);
            if self.state.body_meta.get(b).map(|m| m.kind) == Some(BodyKind::Static) {
                let entries = self.entries_of(*b);
                self.static_geometry(entries.iter().map(|e| (e.aabb, e.layer)), true);
                covers.extend(entries);
                statics.push((*b, mine.clone()));
            }
            let st = &mut self.state;
            st.bodies.remove(
                raw_body(*b),
                &mut st.islands,
                &mut st.colliders,
                &mut st.impulse_joints,
                &mut st.multibody_joints,
                &mut st.soft_bodies,
                true,
            );
            if let Some(e) = st.body_meta.remove(b).and_then(|m| m.entity)
                && st.entity_bodies.get(&e.to_bits()) == Some(b)
            {
                st.entity_bodies.remove(&e.to_bits());
            }
            for h in mine {
                st.hit_index.remove(&h);
                if let Some(m) = st.collider_meta.remove(&h) {
                    st.removed_colliders.insert(h, m);
                }
            }
            st.bulk.owned.remove(b);
            st.bulk.frozen.remove(b);
        }
        self.keep_covers(covers);
        self.leave_trees(&statics, true);
        if jointed {
            let st = &mut self.state;
            let joints = &st.impulse_joints;
            st.joint_meta
                .retain(|h, _| joints.get(raw_joint(*h)).is_some());
        }
        self.invalidate(false);
    }

    // ------------------------------------------------------------ freezing

    /// Turns dynamic bodies static where they are.
    pub(super) fn freeze_here(&mut self, bodies: &[BodyHandle]) {
        for b in bodies {
            let st = &mut self.state;
            if let Some(rb) = st.bodies.get_mut(raw_body(*b)) {
                rb.set_body_type(rp::RigidBodyType::Fixed, false);
                rb.reset_forces(false);
                rb.reset_torques(false);
                for c in rb.colliders() {
                    st.hit_index.remove(&collider_handle(*c));
                }
            }
            if let Some(m) = st.body_meta.get_mut(b) {
                m.kind = BodyKind::Static;
                m.sleeping = false;
            }
        }
        self.come_to_rest(bodies);
        self.invalidate(false);
    }

    /// Turns frozen bodies dynamic again, at rest and awake.
    pub(super) fn unfreeze_here(&mut self, bodies: &[BodyHandle]) {
        let mut covers = Vec::new();
        let mut leaving = Vec::with_capacity(bodies.len());
        for b in bodies {
            let entries = self.entries_of(*b);
            self.static_geometry(entries.iter().map(|e| (e.aabb, e.layer)), true);
            leaving.push((*b, entries.iter().map(|e| e.collider).collect()));
            let explicit = (self.state.body_meta.get(b)).is_some_and(|m| m.explicit_mass);
            let st = &mut self.state;
            for e in entries.iter().filter(|e| e.hit_relevant) {
                st.hit_index.insert(e.collider, (*b, BodyKind::Dynamic));
            }
            // A collider swapped for others while the body was frozen left it no weight.
            for e in entries.iter().filter(|_| !explicit) {
                let density = self.desc.materials.get(e.material).density_kg_m3;
                if let Some(c) = st.colliders.get_mut(raw_collider(e.collider))
                    && c.density() != density
                {
                    c.set_density(density);
                }
            }
            covers.extend(entries);
            if let Some(rb) = st.bodies.get_mut(raw_body(*b)) {
                rb.set_body_type(rp::RigidBodyType::Dynamic, true);
                rb.wake_up(true);
            }
            if let Some(m) = st.body_meta.get_mut(b) {
                m.kind = BodyKind::Dynamic;
            }
            self.find_mass(*b);
        }
        self.keep_covers(covers);
        self.leave_trees(&leaving, true);
        self.invalidate(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_important_sleepers_freeze_first() {
        let b = |i, asleep| (BodyHandle::new(i, 0), asleep);
        let bodies = [b(0, false), b(1, true), b(2, false), b(3, true)];
        let chosen = |keep| -> Vec<u32> {
            let all = to_freeze(&bodies, keep);
            all.iter().map(|h| h.index()).collect()
        };
        assert!(chosen(4).is_empty());
        assert!(chosen(9).is_empty());
        assert_eq!(chosen(3), [1]);
        assert_eq!(chosen(1), [1, 3, 0]);
        assert_eq!(chosen(0), [1, 3, 0, 2]);
    }
}
