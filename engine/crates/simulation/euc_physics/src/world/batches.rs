//! Static collider batches in a world (PHYS-06b): insert, remove and the query layer.

use std::sync::Arc;

use rapier3d::prelude as rp;

use super::{combine, v3, GeometryChanged, PhysicsWorld, Published};
use crate::query::{BatchLayer, QueryTree};
use crate::static_batch::PreparedStaticBatch;
use crate::types::{PhysicsError, StaticBatchId};

/// A batch in a world's state: what a snapshot keeps and a remove takes away.
#[derive(Clone)]
pub(crate) struct BatchRecord {
    pub batch: PreparedStaticBatch,
    /// Posed for this world; `None` for a ghost, which has backend colliders only.
    pub tree: Option<Arc<QueryTree>>,
    pub body: rp::RigidBodyHandle,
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
        let dt = self.desc.tick_dt();
        let mut colliders = Vec::with_capacity(batch.0.colliders.len());
        for c in &batch.0.colliders {
            let mat = self.desc.materials.get(c.material).clone();
            let builder = rp::ColliderBuilder::new(c.shape.clone())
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
                    rp::ActiveHooks::FILTER_CONTACT_PAIRS
                        | rp::ActiveHooks::FILTER_INTERSECTION_PAIR,
                )
                .contact_force_event_threshold(self.desc.impact_impulse_threshold / dt);
            colliders.push(builder);
        }
        let st = &mut self.state;
        let body = st
            .bodies
            .insert(rp::RigidBodyBuilder::fixed().translation(v3(at)));
        for c in colliders {
            st.colliders.insert_with_parent(c, body, &mut st.bodies);
        }
        let tree = (!ghost).then(|| batch.tree_for(self.desc.origin));
        let (i, g) = self.state.batch_slots.insert(());
        let id = StaticBatchId::new(i, g);
        self.state.batches.insert(
            id,
            BatchRecord {
                batch: batch.clone(),
                tree: tree.clone(),
                body,
            },
        );
        self.change_layer(|layer| {
            if let Some(t) = tree {
                layer.insert(t);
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
        self.change_layer(|layer| {
            if let Some(t) = &tree {
                layer.remove_tree(t);
            }
        });
        if report && tree.is_some() {
            self.batch_geometry(&rec.batch);
        }
        Ok(())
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
    fn change_layer(&mut self, f: impl FnOnce(&mut BatchLayer)) {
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
        if self.state.batches.values().all(|r| r.tree.is_none()) {
            return loose;
        }
        let layer = match &published.batches {
            Some(l) if l.epoch == self.state.batch_epoch => Arc::clone(l),
            _ => {
                let mut layer = BatchLayer::default();
                for r in self.state.batches.values() {
                    if let Some(t) = &r.tree {
                        layer.insert(Arc::clone(t));
                    }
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
