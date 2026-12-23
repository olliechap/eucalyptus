//! Static collider batches in a world (PHYS-06b): insert, remove and the query layer.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rapier3d::parry::shape::SharedShape;
use rapier3d::prelude as rp;

use super::{combine, v3, GeometryChanged, PhysicsWorld, Published};
use crate::query::{BatchLayer, LeafKey, QueryEntry, QueryTree};
use crate::static_batch::{BatchCollider, PreparedStaticBatch};
use crate::types::{ColliderHandle, PhysicsError, StaticBatchId};

/// A batch in a world's state: what a snapshot keeps and a remove takes away.
#[derive(Clone)]
pub(crate) struct BatchRecord {
    pub batch: PreparedStaticBatch,
    /// Posed for this world; `None` for a ghost, which has backend colliders only.
    pub tree: Option<Arc<QueryTree>>,
    pub body: rp::RigidBodyHandle,
    /// The backend's handle of each of the batch's colliders.
    pub colliders: Vec<rp::ColliderHandle>,
    /// What has been taken out of it (PHYS-13a).
    pub taken: Option<Arc<Taken>>,
}

/// What a world has taken out of a batch.
#[derive(Clone, Default)]
pub(crate) struct Taken {
    /// The parts that are gone.
    parts: BTreeSet<u32>,
    /// The pieces that stand for each backend compound a part has gone from.
    pieces: BTreeMap<u32, Vec<Option<rp::ColliderHandle>>>,
}

impl PhysicsWorld {
    /// Puts a prepared static batch into the world: one fixed backend body with the batch's
    /// colliders and one leaf in the static query layer. The tick-thread cost does not grow
    /// with the batch's parts or with the statics already loaded, except on a world without a
    /// grid whose origin is not the one the batch was prepared for
    /// ([`PreparedStaticBatch::prepare_at`]): there the batch's query tree is moved first, in
    /// its parts.
    ///
    /// Refused when the batch was prepared for another region grid (or for one when the world
    /// has none, or none when it has one), when the world already holds a batch whose handles
    /// it shares (the same batch twice), or when the batch origin is out of the world's range.
    pub fn insert_static_batch(
        &mut self,
        batch: &PreparedStaticBatch,
    ) -> Result<StaticBatchId, PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_insert_static_batch(batch));
        }
        if batch.0.grid.is_some() {
            return Err(PhysicsError::InvalidDesc(
                "the static batch was prepared for a region grid; this world has none".into(),
            ));
        }
        self.insert_batch_here(batch, false)
    }

    /// Takes a batch out of the world: its body, its colliders and its query leaf.
    pub fn remove_static_batch(&mut self, id: StaticBatchId) -> Result<(), PhysicsError> {
        if self.grid.is_some() {
            return self.lent(|w| w.grid_remove_static_batch(id));
        }
        self.remove_batch_here(id, true)
    }

    /// How many static batches the world holds.
    pub fn static_batches(&self) -> usize {
        if let Some(g) = self.grid.as_deref() {
            return g.static_batches();
        }
        self.state.batches.len()
    }

    /// Inserts into this (non-grid or region) world; a ghost gets backend colliders only.
    pub(super) fn insert_batch_here(
        &mut self,
        batch: &PreparedStaticBatch,
        ghost: bool,
    ) -> Result<StaticBatchId, PhysicsError> {
        if let Some(r) = self
            .state
            .batches
            .values()
            .find(|r| batch.clashes(&r.batch.0))
        {
            return Err(PhysicsError::InvalidValue(format!(
                "a static batch with these handles is already in the world (body {:?})",
                r.batch.body()
            )));
        }
        let at = self.local("static batch origin", batch.0.origin)?;
        let builders: Vec<rp::ColliderBuilder> = batch
            .0
            .colliders
            .iter()
            .map(|c| self.batch_collider(c, c.shape.clone()))
            .collect();
        let st = &mut self.state;
        let body = st
            .bodies
            .insert(rp::RigidBodyBuilder::fixed().translation(v3(at)));
        let colliders = builders
            .into_iter()
            .map(|c| st.colliders.insert_with_parent(c, body, &mut st.bodies))
            .collect();
        let tree = (!ghost).then(|| batch.tree_for(self.desc.origin));
        let (i, g) = self.state.batch_slots.insert(());
        let id = StaticBatchId::new(i, g);
        self.state.batches.insert(
            id,
            BatchRecord {
                batch: batch.clone(),
                tree: tree.clone(),
                body,
                colliders,
                taken: None,
            },
        );
        self.change_layer(|layer| {
            if let Some(t) = tree {
                layer.insert(LeafKey::Batch(id), t);
            }
        });
        if !ghost {
            self.batch_geometry(batch);
        }
        Ok(id)
    }

    pub(super) fn remove_batch_here(
        &mut self,
        id: StaticBatchId,
        report: bool,
    ) -> Result<(), PhysicsError> {
        let Some(rec) = self.state.batches.remove(&id) else {
            return Err(PhysicsError::StaleHandle(id.to_bits()));
        };
        self.state.batch_slots.remove(id.index(), id.generation());
        let st = &mut self.state;
        st.bodies.remove(
            rec.body,
            &mut st.islands,
            &mut st.colliders,
            &mut st.impulse_joints,
            &mut st.multibody_joints,
            &mut st.soft_bodies,
            true,
        );
        let tree = rec.tree;
        self.change_layer(|layer| layer.remove(LeafKey::Batch(id)));
        if report && tree.is_some() {
            self.batch_geometry(&rec.batch);
        }
        Ok(())
    }

    /// The backend collider for one of a batch's colliders, or for a piece of it (`shape`).
    fn batch_collider(&self, c: &BatchCollider, shape: SharedShape) -> rp::ColliderBuilder {
        let mat = self.desc.materials.get(c.material).clone();
        rp::ColliderBuilder::new(shape)
            .position(c.pose)
            .friction(mat.dynamic_friction)
            .restitution(mat.restitution)
            .friction_combine_rule(combine(mat.friction_combine))
            .restitution_combine_rule(combine(mat.restitution_combine))
            // A fixed body needs no mass, and a density would have the backend sum every
            // part's mass properties here.
            .density(0.0)
            .user_data(u128::from(c.layer.index()))
            .active_hooks(
                rp::ActiveHooks::FILTER_CONTACT_PAIRS | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
            )
            .contact_force_event_threshold(self.desc.impact_impulse_threshold / self.desc.tick_dt())
    }

    /// The batches here that queries see, by their handles' index.
    pub(super) fn batches_by_index(&self) -> BTreeMap<u32, Vec<StaticBatchId>> {
        let mut out: BTreeMap<u32, Vec<StaticBatchId>> = BTreeMap::new();
        for (id, r) in self.state.batches.iter().filter(|(_, r)| r.tree.is_some()) {
            out.entry(r.batch.body().index()).or_default().push(*id);
        }
        out
    }

    /// The query entry of the batch part `collider` names, if it is still in batch `id`.
    pub(super) fn batch_part(
        &self,
        id: StaticBatchId,
        collider: ColliderHandle,
    ) -> Option<(u32, &QueryEntry)> {
        let rec = self.state.batches.get(&id)?;
        let part = rec.batch.part_of(collider)?;
        Some((part, rec.tree.as_ref()?.find(collider)?))
    }

    /// Takes `parts` (each still there) out of batch `id` (PHYS-13a): out of its backend
    /// colliders here, and where queries see the batch out of its query tree, into the rewind
    /// window's cover, with a geometry change for each. The first part to go from a compound
    /// puts the compound's pieces in its place, and each later one builds its own piece again.
    pub(super) fn take_batch_parts(&mut self, id: StaticBatchId, parts: &[u32]) {
        let Some(rec) = self.state.batches.get(&id).cloned() else {
            return;
        };
        let batch = &rec.batch;
        let mut taken = rec.taken.as_deref().cloned().unwrap_or_default();
        taken.parts.extend(parts.iter().copied());
        // The backend colliders to touch, each with its pieces to build again.
        let mut touched: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for p in parts {
            let place = batch.0.places[*p as usize];
            let pieces = touched.entry(place.collider).or_default();
            if place.count > 0
                && let Some(cut) = &batch.cuts()[place.collider as usize]
            {
                pieces.insert(cut.piece_of[place.first as usize]);
            }
        }
        // The children gone from the touched compounds.
        let mut gone: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for p in &taken.parts {
            let place = batch.0.places[*p as usize];
            if touched.contains_key(&place.collider) {
                gone.entry(place.collider)
                    .or_default()
                    .extend(place.first..place.first + place.count);
            }
        }
        for (n, pieces) in touched {
            let collider = &batch.0.colliders[n as usize];
            let Some(cut) = &batch.cuts()[n as usize] else {
                self.remove_backend_collider(rec.colliders[n as usize]);
                continue;
            };
            let gone = &gone[&n];
            let build = |i: u32| -> Option<SharedShape> {
                let all = collider.shape.as_compound()?.shapes();
                let left: Vec<_> = cut.pieces[i as usize]
                    .0
                    .iter()
                    .filter(|c| !gone.contains(c))
                    .map(|c| all[*c as usize].clone())
                    .collect();
                (!left.is_empty()).then(|| SharedShape::compound(left))
            };
            let mut here = match taken.pieces.remove(&n) {
                Some(here) => here,
                None => {
                    self.remove_backend_collider(rec.colliders[n as usize]);
                    let mut here = vec![None; cut.pieces.len()];
                    for (i, (_, shape)) in cut.pieces.iter().enumerate() {
                        if !pieces.contains(&(i as u32)) {
                            here[i] = Some(self.insert_piece(rec.body, collider, shape.clone()));
                        }
                    }
                    here
                }
            };
            for i in pieces {
                if let Some(old) = here[i as usize].take() {
                    self.remove_backend_collider(old);
                }
                here[i as usize] = build(i).map(|s| self.insert_piece(rec.body, collider, s));
            }
            taken.pieces.insert(n, here);
        }
        let mut tree = None;
        if let Some(old) = &rec.tree {
            let handles: Vec<ColliderHandle> =
                parts.iter().map(|p| batch.part_collider(*p)).collect();
            let entries: Vec<QueryEntry> = handles
                .iter()
                .filter_map(|h| old.find(*h).cloned())
                .collect();
            self.static_geometry(entries.iter().map(|e| (e.aabb, e.layer)), false);
            self.keep_covers(entries);
            let new = Arc::new(old.without(&handles, false));
            tree = Some(Arc::clone(&new));
            self.change_layer(|layer| layer.prune(LeafKey::Batch(id), new));
        }
        if let Some(r) = self.state.batches.get_mut(&id) {
            r.taken = Some(Arc::new(taken));
            r.tree = tree;
        }
    }

    fn remove_backend_collider(&mut self, c: rp::ColliderHandle) {
        let st = &mut self.state;
        st.colliders.remove(
            c,
            &mut st.islands,
            &mut st.bodies,
            &mut st.soft_bodies,
            true,
        );
    }

    fn insert_piece(
        &mut self,
        body: rp::RigidBodyHandle,
        c: &BatchCollider,
        shape: SharedShape,
    ) -> rp::ColliderHandle {
        let builder = self.batch_collider(c, shape);
        let st = &mut self.state;
        st.colliders
            .insert_with_parent(builder, body, &mut st.bodies)
    }

    fn batch_geometry(&mut self, batch: &PreparedStaticBatch) {
        let (min, max) = batch.bounds();
        self.geometry_changes.push(GeometryChanged {
            min,
            max,
            layers: batch.0.layers,
            tick: self.state.tick,
        });
    }

    /// Moves the state to a new batch epoch, changing the kept layer in place by `f` when it
    /// is the state's; otherwise the next query builds it again.
    pub(super) fn change_layer(&mut self, f: impl FnOnce(&mut BatchLayer)) {
        self.batch_epochs += 1;
        let epoch = self.batch_epochs;
        let was = self.state.batch_epoch;
        self.state.batch_epoch = epoch;
        let published = self
            .published
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        published.query = None;
        match published.batches.as_mut() {
            Some(layer) if layer.epoch == was => {
                let layer = Arc::make_mut(layer);
                f(layer);
                layer.epoch = epoch;
            }
            _ => published.batches = None,
        }
    }

    /// The statics a query sees: the loose statics' tree alone, or with the batch layer.
    pub(super) fn with_batches(
        &self,
        published: &mut Published,
        loose: Arc<QueryTree>,
    ) -> Arc<QueryTree> {
        if self.state.bulk.groups.is_empty()
            && self.state.batches.values().all(|r| r.tree.is_none())
        {
            return loose;
        }
        let layer = match &published.batches {
            Some(l) if l.epoch == self.state.batch_epoch => Arc::clone(l),
            _ => {
                let mut layer = BatchLayer::default();
                for (id, r) in &self.state.batches {
                    if let Some(t) = &r.tree {
                        layer.insert(LeafKey::Batch(*id), Arc::clone(t));
                    }
                }
                for (n, t) in &self.state.bulk.groups {
                    layer.insert(LeafKey::Group(*n), Arc::clone(t));
                }
                layer.epoch = self.state.batch_epoch;
                let layer = Arc::new(layer);
                published.batches = Some(Arc::clone(&layer));
                layer
            }
        };
        Arc::new(QueryTree::layered(loose, layer))
    }
}
