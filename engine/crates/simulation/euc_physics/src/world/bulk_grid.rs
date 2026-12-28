//! [`super::bulk`]'s calls on a world with a region grid (PHYS-13a): each collider and body is
//! worked on in its own region, and the engine's handles are kept here.
//!
//! A compound and a body go to the region that holds their position, so a wall by an edge can
//! lose pieces to the region beyond it. What the regions copy of each other is brought up to
//! date by the next step, as for the single calls (`seams.rs`): a compound's copies because its
//! body is noted as a changed static, a loose piece's because it is a moving body near an edge.

use super::bulk::{all_different, refuse, Lifted, Replaced};
use super::grid::{route_of, BodyRoute, ColliderRoute, Grid};
use super::*;
use crate::region::HandleMaps;

/// Where a compound goes: a region, and what it takes the place of there.
struct Swap<'a> {
    from: RegionId,
    what: Replaced,
    /// The static batch, by the engine's handle.
    batch: Option<StaticBatchId>,
    /// The compound's own body, its region and its pose there, for a batch's part.
    to: Option<(RegionId, BodyDesc, Pose)>,
    children: &'a [ColliderDesc],
    ready: Vec<ReadyCollider>,
}

impl Grid {
    /// Gives a region's new body an engine handle.
    fn adopt_body(&mut self, region: RegionId, inner: BodyHandle, desc: &BodyDesc) -> BodyHandle {
        let (i, g) = self.maps.bodies.insert(BodyRoute { region, inner });
        let body = BodyHandle::new(i, g);
        self.region_mut(region).rank_body(inner, body);
        Arc::make_mut(&mut self.maps.handles).add_body(region, inner, body);
        if let Some(e) = desc.entity {
            self.maps.entity_bodies.insert(e.to_bits(), body);
        }
        if desc.kind == BodyKind::Static {
            self.seams.statics.insert(body);
        }
        self.maps.body_descs.insert(body, desc.clone());
        body
    }

    /// Gives a region's new colliders on `body` engine handles, in order.
    fn adopt_colliders(
        &mut self,
        region: RegionId,
        body: BodyHandle,
        made: &[ColliderHandle],
        descs: impl Iterator<Item = ColliderDesc>,
    ) -> Vec<ColliderHandle> {
        let world = self
            .regions
            .get_mut(&region)
            .expect("a region that has colliders");
        let handles = Arc::make_mut(&mut self.maps.handles);
        made.iter()
            .zip(descs)
            .map(|(inner, desc)| {
                let (i, g) = self.maps.colliders.insert(ColliderRoute {
                    region,
                    inner: *inner,
                    body,
                });
                let h = ColliderHandle::new(i, g);
                world.rank_collider(*inner, h);
                handles.add_collider(region, *inner, h);
                self.maps.collider_descs.insert(h, desc);
                h
            })
            .collect()
    }

    /// Forgets engine colliders whose region has let them go. Gives what each was made from.
    fn retire_colliders(&mut self, colliders: &[ColliderHandle], tick: u64) -> Vec<ColliderDesc> {
        self.check_pairs_of(colliders);
        let handles = Arc::make_mut(&mut self.maps.handles);
        let mut out = Vec::with_capacity(colliders.len());
        for h in colliders {
            self.maps.colliders.remove(h.index(), h.generation());
            handles.retire_collider(*h, tick);
            out.extend(self.maps.collider_descs.remove(h));
        }
        out
    }

    /// Forgets engine bodies whose region has let them go, and that have no joints.
    fn retire_bodies(&mut self, bodies: &[BodyHandle], tick: u64) {
        let handles = Arc::make_mut(&mut self.maps.handles);
        for b in bodies {
            self.maps.bodies.remove(b.index(), b.generation());
            handles.retire_body(*b, tick);
            self.seams.statics.insert(*b);
            if let Some(e) = self.maps.body_descs.remove(b).and_then(|d| d.entity)
                && self.maps.entity_bodies.get(&e.to_bits()) == Some(b)
            {
                self.maps.entity_bodies.remove(&e.to_bits());
            }
        }
    }

    /// The colliders of `body`, by the engine's handles.
    pub(super) fn colliders_on(&self, route: BodyRoute) -> Vec<ColliderHandle> {
        let Some(rb) = self
            .region(route.region)
            .state
            .bodies
            .get(raw_body(route.inner))
        else {
            return Vec::new();
        };
        rb.colliders()
            .iter()
            .filter_map(|c| {
                self.maps
                    .handles
                    .collider(route.region, collider_handle(*c))
            })
            .collect()
    }

    pub(super) fn collider(&self, c: ColliderHandle) -> Result<ColliderRoute, PhysicsError> {
        let route = self.maps.colliders.get(c.index(), c.generation());
        route.ok_or(PhysicsError::StaleHandle(c.to_bits()))
    }

    /// Where a loose collider on a static body is.
    fn child(&self, c: ColliderHandle) -> Result<ColliderRoute, PhysicsError> {
        if crate::static_batch::is_batch_index(c.index()) {
            return Err(refuse(format!(
                "collider {:#x} is a static batch's part; replace it first",
                c.to_bits()
            )));
        }
        let route = self.collider(c)?;
        self.region(route.region).check_child(route.inner)?;
        Ok(route)
    }

    /// The bodies by region, each in the region's own handles, in the order given.
    fn by_region(&self, bodies: &[BodyHandle]) -> BTreeMap<RegionId, Vec<BodyHandle>> {
        let mut out: BTreeMap<RegionId, Vec<BodyHandle>> = BTreeMap::new();
        for b in bodies {
            if let Some(r) = self.maps.bodies.get(b.index(), b.generation()) {
                out.entry(r.region).or_default().push(r.inner);
            }
        }
        out
    }
}

impl PhysicsWorld {
    /// [`Self::lent`] for a bulk call, which changes the handle maps: what this world itself
    /// keeps of them, for its query and its rewound views, is let go first, so the call copies
    /// them only if the game holds a query.
    pub(super) fn lent_for_bulk<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.invalidate(false);
        if let Some(buf) = self.rewind.as_mut() {
            buf.set_region_handles(Arc::new(HandleMaps::default()));
        }
        self.lent(f)
    }

    fn g_mut(&mut self) -> &mut Grid {
        self.grid.as_deref_mut().expect("grid world")
    }

    /// Checks a body to come: the region that holds its position, and its pose there.
    fn grid_check_body(&mut self, desc: &BodyDesc) -> Result<(RegionId, Pose), PhysicsError> {
        finite_pos("position", desc.position)?;
        let grid = &self.g_mut().grid;
        let id = grid.region_of(desc.position);
        Ok((id, check_body(desc, grid.origin(id))?))
    }

    /// A region's world, made if it is not in use.
    fn region_for(&mut self, id: RegionId) -> &mut PhysicsWorld {
        let tick = self.state.tick;
        let desc = &self.desc;
        let g = self.grid.as_deref_mut().expect("grid world");
        g.ensure_region(desc, id, tick)
    }

    pub(super) fn grid_replace_statics(
        &mut self,
        swaps: &[(ColliderHandle, &[ColliderDesc])],
    ) -> Result<Vec<Vec<ColliderHandle>>, PhysicsError> {
        // The engine's batches by their home region and its handle, and each home's by the index
        // of the handles its parts have.
        let g = self.g_mut();
        let mut engine: BTreeMap<(RegionId, StaticBatchId), StaticBatchId> = BTreeMap::new();
        let parts = swaps
            .iter()
            .any(|(c, _)| crate::static_batch::is_batch_index(c.index()));
        if parts {
            let homes = g.maps.batches.iter();
            engine.extend(homes.filter_map(|(id, placed)| Some((*placed.first()?, *id))));
        }
        let mut indices = BTreeMap::new();
        let mut plan: Vec<Swap> = Vec::with_capacity(swaps.len());
        for (collider, children) in swaps {
            let g = self.g_mut();
            let stale = PhysicsError::StaleHandle(collider.to_bits());
            let (from, inner) = g.maps.handles.collider_route(*collider).ok_or(stale)?;
            if !crate::static_batch::is_batch_index(collider.index()) {
                g.child(*collider)?;
            }
            let w = g.region_mut(from);
            let here = indices.entry(from).or_insert_with(|| w.batches_by_index());
            let what = w.replaced(inner, here)?;
            let to = w.compound_desc(&what);
            let mut swap = Swap {
                from,
                what,
                batch: None,
                to: None,
                children,
                ready: Vec::new(),
            };
            match (what, to) {
                (Replaced::Part(id, _), Some(desc)) => {
                    swap.batch = engine.get(&(from, id)).copied();
                    if !children.is_empty() {
                        // A part may be past the range of the region its batch is in.
                        let (region, at) = self.grid_check_body(&desc)?;
                        swap.ready = self.region_for(region).ready_all(None, children)?;
                        swap.to = Some((region, desc, at));
                    }
                }
                (Replaced::Loose(body, _), _) => swap.ready = w.ready_all(Some(body), children)?,
                (Replaced::Part(..), None) => {}
            }
            plan.push(swap);
        }
        let tick = self.state.tick;
        let mut owned = Vec::new();
        let mut out = Vec::with_capacity(plan.len());
        let mut parts: BTreeMap<StaticBatchId, Vec<u32>> = BTreeMap::new();
        let g = self.g_mut();
        for ((collider, _), swap) in swaps.iter().zip(plan) {
            let children = swap.children;
            out.push(match (swap.what, swap.to) {
                (Replaced::Loose(inner, old), _) => {
                    let route = g.collider(*collider)?;
                    let w = g.region_mut(swap.from);
                    let made = w.swap_loose(inner, old, children, swap.ready);
                    w.state.seam.unsettled = true;
                    g.seams.statics.insert(route.body);
                    let whole = g.retire_colliders(&[*collider], tick).pop();
                    let descs = children.iter().map(|c| {
                        let mut c = c.clone();
                        if let Some(whole) = &whole {
                            let of = |t: &euc_math::Transform| pose(t.translation, t.rotation);
                            let at = of(&whole.local) * of(&c.local);
                            c.local.translation = m3(at.translation);
                            c.local.rotation = mquat(at.rotation);
                            c.entity = c.entity.or(whole.entity);
                        }
                        c
                    });
                    g.adopt_colliders(swap.from, route.body, &made, descs)
                }
                (Replaced::Part(_, part), to) => {
                    if let Some(batch) = swap.batch {
                        parts.entry(batch).or_default().push(part);
                    }
                    match to {
                        None => Vec::new(),
                        Some((region, desc, at)) => {
                            let w = g.region_mut(region);
                            let inner = w.place_body(&desc, at);
                            let made = w.put_children(inner, children, swap.ready);
                            let body = g.adopt_body(region, inner, &desc);
                            owned.push(body);
                            g.adopt_colliders(region, body, &made, children.iter().cloned())
                        }
                    }
                }
            });
        }
        for (batch, parts) in parts {
            for (region, inner) in g.maps.batches.get(&batch).cloned().unwrap_or_default() {
                let w = g.region_mut(region);
                w.take_batch_parts(inner, &parts);
                w.state.seam.unsettled = true;
            }
        }
        self.state.bulk.owned.extend(owned);
        Ok(out)
    }

    /// Takes engine colliders on static bodies out of their regions, each with the number of its
    /// group. Gives them in the order given, each with its region's origin and what it was made
    /// from, and the bodies they were on.
    #[allow(clippy::type_complexity)]
    fn grid_lift(
        &mut self,
        colliders: &[(usize, ColliderHandle)],
    ) -> (Vec<(WorldPos, Lifted, ColliderDesc)>, BTreeSet<BodyHandle>) {
        let tick = self.state.tick;
        let g = self.g_mut();
        let mut per: BTreeMap<RegionId, Vec<(usize, usize, ColliderHandle)>> = BTreeMap::new();
        let mut bodies = BTreeSet::new();
        for (n, (group, c)) in colliders.iter().enumerate() {
            let Ok(route) = g.collider(*c) else {
                continue;
            };
            bodies.insert(route.body);
            per.entry(route.region)
                .or_default()
                .push((n, *group, route.inner));
        }
        g.seams.statics.extend(bodies.iter().copied());
        let mut out: Vec<Option<(WorldPos, Lifted)>> = Vec::new();
        out.resize_with(colliders.len(), || None);
        for (region, list) in per {
            let origin = g.grid.origin(region);
            let w = g.region_mut(region);
            w.state.seam.unsettled = true;
            let lifted = w.lift(list.iter().map(|(_, group, c)| (*group, *c)));
            for ((n, ..), l) in list.iter().zip(lifted) {
                out[*n] = Some((origin, l));
            }
        }
        let handles: Vec<ColliderHandle> = colliders.iter().map(|c| c.1).collect();
        let descs = g.retire_colliders(&handles, tick);
        let all = out.into_iter().flatten().zip(descs);
        (all.map(|((o, l), d)| (o, l, d)).collect(), bodies)
    }

    /// Removes the bodies made for compounds that have no chunk left, with their joints.
    fn grid_drop_emptied(&mut self, bodies: BTreeSet<BodyHandle>) {
        let bare: Vec<BodyHandle> = bodies
            .into_iter()
            .filter(|b| {
                self.state.bulk.owned.contains(b)
                    && self
                        .g_mut()
                        .body(*b)
                        .is_some_and(|(w, inner)| w.is_bare(inner))
            })
            .collect();
        self.grid_let_go(&bare);
    }

    pub(super) fn grid_detach(
        &mut self,
        groups: &[(&[ColliderHandle], BodyDesc)],
    ) -> Result<Vec<BodyParts>, PhysicsError> {
        for c in groups.iter().flat_map(|g| g.0) {
            self.g_mut().child(*c)?;
        }
        let bodies = self.grid_insert_bodies(groups.iter().map(|g| &g.1))?;
        let numbered: Vec<(usize, ColliderHandle)> = groups
            .iter()
            .enumerate()
            .flat_map(|(n, g)| g.0.iter().map(move |c| (n, *c)))
            .collect();
        let (mut lifted, emptied) = self.grid_lift(&numbered);
        let g = self.g_mut();
        let mut out = Vec::with_capacity(groups.len());
        for ((children, _), body) in groups.iter().zip(bodies) {
            let route = route_of(&g.maps, body).expect("made above");
            let mut descs = Vec::with_capacity(children.len());
            let mine: Vec<(WorldPos, Lifted)> = lifted
                .drain(..children.len())
                .map(|(o, l, d)| {
                    descs.push(d);
                    (o, l)
                })
                .collect();
            let w = g.region_mut(route.region);
            let made = w.set_down(route.inner, mine.into_iter());
            for (d, c) in descs.iter_mut().zip(&made) {
                if let Some(at) = w
                    .state
                    .colliders
                    .get(raw_collider(*c))
                    .and_then(|c| c.position_wrt_parent())
                {
                    d.local.translation = m3(at.translation);
                    d.local.rotation = mquat(at.rotation);
                }
                d.entity = w.state.collider_meta.get(c).and_then(|m| m.entity);
            }
            let colliders = g.adopt_colliders(route.region, body, &made, descs.into_iter());
            out.push(BodyParts { body, colliders });
        }
        self.grid_drop_emptied(emptied);
        Ok(out)
    }

    pub(super) fn grid_remove_children(
        &mut self,
        children: &[ColliderHandle],
    ) -> Result<(), PhysicsError> {
        for c in children {
            self.g_mut().child(*c)?;
        }
        let numbered: Vec<(usize, ColliderHandle)> = children.iter().map(|c| (0, *c)).collect();
        let (_, emptied) = self.grid_lift(&numbered);
        self.grid_drop_emptied(emptied);
        Ok(())
    }

    /// Makes empty bodies, all or none, each in the region that holds its position: every
    /// description is checked before the first is made.
    fn grid_insert_bodies<'a>(
        &mut self,
        descs: impl Iterator<Item = &'a BodyDesc>,
    ) -> Result<Vec<BodyHandle>, PhysicsError> {
        let mut checked = Vec::new();
        for d in descs {
            checked.push((d, self.grid_check_body(d)?));
        }
        let made = checked.into_iter().map(|(d, (id, at))| {
            let inner = self.region_for(id).place_body(d, at);
            self.g_mut().adopt_body(id, inner, d)
        });
        Ok(made.collect())
    }

    pub(super) fn grid_create_bodies(
        &mut self,
        bodies: &[(BodyDesc, &[ColliderDesc])],
    ) -> Result<Vec<BodyParts>, PhysicsError> {
        let mut regions = Vec::with_capacity(bodies.len());
        for (desc, _) in bodies {
            regions.push(self.grid_check_body(desc)?.0);
        }
        let mut ready = Vec::with_capacity(bodies.len());
        for ((_, colliders), region) in bodies.iter().zip(regions) {
            ready.push(self.region_for(region).ready_all(None, colliders)?);
        }
        let made = self.grid_insert_bodies(bodies.iter().map(|b| &b.0))?;
        let g = self.g_mut();
        let mut per: BTreeMap<RegionId, Vec<usize>> = BTreeMap::new();
        for (n, b) in made.iter().enumerate() {
            per.entry(route_of(&g.maps, *b).expect("made above").region)
                .or_default()
                .push(n);
        }
        let mut out: Vec<BodyParts> = made
            .into_iter()
            .map(|body| BodyParts {
                body,
                colliders: Vec::new(),
            })
            .collect();
        for (region, list) in per {
            let inner = g.by_region(&list.iter().map(|n| out[*n].body).collect::<Vec<_>>());
            let mine = list.iter().map(|n| std::mem::take(&mut ready[*n]));
            let mine = mine.collect();
            let filled = g.region_mut(region).fill_bodies(
                inner.into_values().flatten().collect(),
                list.iter().map(|n| bodies[*n].1),
                mine,
            );
            for (n, parts) in list.iter().zip(filled) {
                let descs = bodies[*n].1.iter().cloned();
                out[*n].colliders =
                    g.adopt_colliders(region, out[*n].body, &parts.colliders, descs);
            }
        }
        Ok(out)
    }

    pub(super) fn grid_destroy_bodies(
        &mut self,
        bodies: &[BodyHandle],
    ) -> Result<(), PhysicsError> {
        all_different(bodies.iter().copied(), BodyHandle::to_bits)?;
        let g = self.g_mut();
        for b in bodies {
            route_of(&g.maps, *b)?;
        }
        self.grid_let_go(bodies);
        Ok(())
    }

    /// Removes bodies that are known to exist, with their joints. A joint may be held in another
    /// region than its body is in, so a body with one goes by itself.
    fn grid_let_go(&mut self, bodies: &[BodyHandle]) {
        let g = self.g_mut();
        let (jointed, free): (Vec<BodyHandle>, Vec<BodyHandle>) = bodies
            .iter()
            .partition(|b| g.maps.joints.of_body(**b).next().is_some());
        self.grid_remove_bodies(&free);
        for b in jointed {
            let gone = self.grid_destroy_body(b);
            debug_assert!(gone.is_ok(), "{b:?}: {gone:?}");
        }
    }

    /// Removes bodies that are known to exist and have no joints.
    fn grid_remove_bodies(&mut self, bodies: &[BodyHandle]) {
        let tick = self.state.tick;
        let g = self.g_mut();
        let mut colliders = Vec::new();
        for b in bodies {
            if let Ok(route) = route_of(&g.maps, *b) {
                colliders.extend(g.colliders_on(route));
            }
        }
        for (region, list) in g.by_region(bodies) {
            let w = g.region_mut(region);
            w.remove_bodies(&list);
            w.state.seam.unsettled = true;
        }
        g.retire_colliders(&colliders, tick);
        g.retire_bodies(bodies, tick);
        for b in bodies {
            self.state.bulk.owned.remove(b);
            self.state.bulk.frozen.remove(b);
        }
    }

    pub(super) fn grid_freeze(&mut self, bodies: &[BodyHandle]) {
        self.grid_turn(bodies, BodyKind::Static);
    }

    pub(super) fn grid_unfreeze(&mut self, bodies: &[BodyHandle]) {
        self.grid_turn(bodies, BodyKind::Dynamic);
    }

    /// Turns bodies static or dynamic in their regions, and notes what the regions' copies of
    /// them and the contacts seen so far need.
    fn grid_turn(&mut self, bodies: &[BodyHandle], kind: BodyKind) {
        let g = self.g_mut();
        for (region, list) in g.by_region(bodies) {
            let w = g.region_mut(region);
            match kind {
                BodyKind::Static => w.freeze_here(&list),
                _ => w.unfreeze_here(&list),
            }
            w.state.seam.unsettled = true;
        }
        for b in bodies {
            if let Ok(route) = route_of(&g.maps, *b) {
                let colliders = g.colliders_on(route);
                g.check_pairs_of(&colliders);
            }
            if let Some(d) = g.maps.body_descs.get_mut(b) {
                d.kind = kind;
            }
            if kind == BodyKind::Static {
                g.seams.statics.insert(*b);
            } else {
                g.drop_copies(*b);
            }
        }
    }
}
