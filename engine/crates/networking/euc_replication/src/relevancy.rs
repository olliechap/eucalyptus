//! Interest management (REPL-06): which replicated entities each client holds.
//!
//! In [`RelevancyMode::Spatial`], the default, a client's relevant set is the union of:
//! - entities of a global class ([`NetClassDesc::global`]);
//! - entities it owns whose class is [`NetClassDesc::always_relevant_to_owner`];
//! - entities forced relevant to it ([`crate::ReplicationCommandsExt::force_relevant`]);
//! - placed entities ([`NetOrigin`]) within their class radius of its [`ViewPoint`] that every
//!   [`RelevancyPolicy`] keeps.
//!
//! **Parents (REPL-26).** An entity with a [`NetRelevancyParent`] is never a candidate, and no
//! policy judges it: it is relevant to a client exactly when its root (the parent, followed up
//! to [`MAX_PARENT_DEPTH`] levels) is, with the root's weight, and leaves with it in the same
//! send. The owned and forced paths still add it directly, so an owner always holds its own
//! carried weapon. A parent beats a global class. A parent that is replicated but has no
//! NetEntity yet is pending: the child reaches only its owner and forced clients, for at most
//! the despawn grace. A missing parent, a cycle or a chain deeper than [`MAX_PARENT_DEPTH`]
//! falls back to the ordinary rules and warns once.
//!
//! Nothing else is sent: an entity that is not placed, not global and not owned is withheld,
//! and a client with no view point sees no placed entity. [`RelevancyMode::Everyone`] sends every
//! entity to every client and runs no policy.
//!
//! **Hysteresis and grace.** A placed entity enters at distance `≤ r`, its class radius, and stays
//! while it is `≤ h × r` away (`repl.relevancy_hysteresis`, `h ≥ 1`). Once it is further, it is in
//! grace: still relevant, still sent and still in the oracle's view. It leaves after `grace`
//! ticks (`ceil(repl.despawn_grace_s × tick rate)`) of continuously being further than `h × r`;
//! coming back within `h × r` ends the grace. Only spatial leaves take the grace: a policy
//! `Drop`, a lost view, a removed `NetOrigin`, an expired force or a lost owner of an unplaced
//! entity act at the next send.
//!
//! **Policies.** Each policy judges every new candidate (not relevant last tick) in the tick it
//! enters, and re-judges the rest every `cadence_ticks`, offset per client; at its first send a
//! newly registered policy judges every candidate. `Drop` acts at once. Global, owned and forced
//! entities bypass policies. Each policy keeps its own state per client
//! ([`RelevancyPolicy::ClientState`]).
//!
//! **The grid.** Placed entities sit in 128 m columns over x and z, in a sorted list with no hash.
//! Each send makes one batched [`CellIndex::cell_membership`] call for every client's view
//! (shaped like world-partition's, which replaces the grid at WPART-17) and checks each
//! candidate's exact 3D distance, squared, with `≤` at both boundaries. Candidates are visited in
//! NetEntity order, so the pass is deterministic.

use euc_kernel::{code_pin::Pinned, JobSystem};
use std::any::Any;
use std::collections::BTreeMap;

use euc_ecs::{Component, Entity, Resource, World};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_reflect::Reflect;
use euc_transport::ConnectionId;

use crate::priority;
use crate::server::{bands, recycle};
use crate::{NetClass, NetClassDesc, NetEntity, ReplicationRegistry};

/// The grid's column size, in metres: world-partition's cell size.
pub const CELL_SIZE_M: f64 = 128.0;

/// Where a replicated entity is, on the server; never sent. An entity without one is unplaced:
/// in [`RelevancyMode::Spatial`] it reaches only its owner, clients it is forced to, and every
/// client when its class is global. The game writes it before `NetSend` (gameplay_net copies
/// physics' `WorldTransform`). Registered as `euc_replication::NetOrigin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetOrigin(pub WorldPos);

impl Component for NetOrigin {}

/// Hides an entity with another (REPL-26): a carried weapon, an attachment, a passenger. On the
/// server only, never sent. The entity is never a relevancy candidate itself, so no policy
/// judges it: it is relevant to a client exactly when its parent is (followed to the root, up
/// to [`MAX_PARENT_DEPTH`] levels), and leaves with it. Its owner and the clients it is forced
/// to still hold it. It wins over a global class: a game that wants a carried objective seen
/// by everyone does not parent it, or replicates a global marker beside it. Registered as
/// `euc_replication::NetRelevancyParent`.
///
/// ```
/// # use euc_ecs::{World, WorldDesc};
/// # use euc_replication::NetRelevancyParent;
/// # let mut world = World::new(WorldDesc::default());
/// # let (pawn, weapon) = (world.spawn(), world.spawn());
/// world.insert(weapon, NetRelevancyParent(pawn)).unwrap();
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetRelevancyParent(pub euc_ecs::Entity);

impl Component for NetRelevancyParent {}

/// The most parents followed from an entity to its root ([`NetRelevancyParent`]).
pub const MAX_PARENT_DEPTH: usize = 4;

/// How an entity with a [`NetRelevancyParent`] stands, as the server resolved it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Link {
    /// Relevant exactly when `root` is.
    Root(NetEntity),
    /// A parent is replicated but has no NetEntity yet: withheld but for its owner and forced
    /// clients.
    Pending,
}

/// A team, for `TeamOnly` components: compared for equality and nothing else. Set on entities
/// as a component and on clients with [`crate::ReplicationServer::set_team`]. A missing team
/// (`None`) matches nothing, on either side. Immutable; server-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Reflect)]
pub struct NetTeam(pub u16);

impl Component for NetTeam {
    const MUTABLE: bool = false;
}

/// What [`crate::ReplicationCommandsExt::force_relevant`] and
/// [`crate::ReplicationCommandsExt::wake`] ask for; the server takes them each send.
#[derive(Default)]
pub(crate) struct RelevancyRequests {
    /// `(entity, client, until_tick)`.
    pub force: Vec<(Entity, ConnectionId, u64)>,
    pub wake: Vec<Entity>,
    /// Policies to add after the server's, in this order
    /// ([`crate::ReplicationCommandsExt::add_relevancy_policy`]).
    /// Not pinned while queued: the queue is the world's, and goes with it. The server pins
    /// each one as it takes it ([`Relevancy::add_policy`], SCRIPT-32).
    pub policies: Vec<Box<dyn ErasedPolicy>>,
}

impl std::fmt::Debug for RelevancyRequests {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelevancyRequests")
            .field("force", &self.force)
            .field("wake", &self.wake)
            .field(
                "policies",
                &self.policies.iter().map(|p| p.name()).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Resource for RelevancyRequests {}

/// Where a client looks from, set on the server: the client sends no camera position. For a
/// client with a pawn, the game derives it from the pawn's aim rig; spectators and drones use
/// their camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPoint {
    pub position: WorldPos,
    /// Where the view faces; zero when unknown, which makes every candidate `in_view`.
    pub direction: Vec3,
}

/// Every client's view point and team, for the server plugin: copied into the server core
/// before each send, overwriting what [`crate::ReplicationServer::set_view`] and
/// [`crate::ReplicationServer::set_team`] set, so there is one source. A client missing from it
/// has no view and no team. Systems write it before `NetSend`.
#[derive(Debug, Default)]
pub struct NetViews {
    views: BTreeMap<ConnectionId, ViewPoint>,
    teams: BTreeMap<ConnectionId, NetTeam>,
}

impl Resource for NetViews {}

impl NetViews {
    pub fn set_view(&mut self, client: ConnectionId, view: Option<ViewPoint>) {
        match view {
            Some(v) => {
                self.views.insert(client, v);
            }
            None => {
                self.views.remove(&client);
            }
        }
    }

    pub fn view(&self, client: ConnectionId) -> Option<ViewPoint> {
        self.views.get(&client).copied()
    }

    pub fn set_team(&mut self, client: ConnectionId, team: Option<NetTeam>) {
        match team {
            Some(t) => {
                self.teams.insert(client, t);
            }
            None => {
                self.teams.remove(&client);
            }
        }
    }

    pub fn team(&self, client: ConnectionId) -> Option<NetTeam> {
        self.teams.get(&client).copied()
    }
}

/// How the server picks each client's entities.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RelevancyMode {
    /// Every entity to every client, no policies: REPL-03's behaviour, for tests and tools.
    Everyone,
    /// Interest management (the module doc).
    #[default]
    Spatial,
}

/// One candidate a policy judges.
///
/// Fields may be added: outside this crate, build one with [`RelevancyCandidate::new`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RelevancyCandidate {
    pub entity: NetEntity,
    pub class: NetClass,
    pub distance_m: f32,
    /// In front of the view: `direction · (entity − view) ≥ 0`, or the view has no direction.
    pub in_view: bool,
    /// The server entity, so a policy can read the candidate's components (ACHT-03).
    pub source: Entity,
    /// Where replication places it: its `NetOrigin` this pass.
    pub origin: WorldPos,
}

impl RelevancyCandidate {
    /// A candidate, for policies' tests and tools; replication builds its own.
    pub fn new(
        entity: NetEntity,
        class: NetClass,
        source: Entity,
        origin: WorldPos,
        view: Option<WorldPos>,
    ) -> Self {
        let distance_m = view.map_or(0.0, |v| origin.distance(v) as f32);
        Self {
            entity,
            class,
            distance_m,
            in_view: true,
            source,
            origin,
        }
    }
}

/// A policy's verdict on one candidate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum RelevancyVerdict {
    #[default]
    Keep,
    /// Not sent: a relevant entity is despawned at the next send, with no grace.
    Drop,
    /// Kept, with its priority scaled (REPL-07 reads it).
    Scale(f32),
}

/// The last verdict a policy gave one entity for one client, for tools (REPL-37).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LastVerdict {
    /// The policy that gave it.
    pub policy: &'static str,
    pub verdict: RelevancyVerdict,
    /// The tick of the pass that judged it.
    pub tick: u64,
}

/// A policy's verdicts, one per candidate in the order it was given; each starts as `Keep`.
#[derive(Debug, Default)]
pub struct RelevancyVerdicts {
    verdicts: Vec<RelevancyVerdict>,
}

impl RelevancyVerdicts {
    /// `len` verdicts, each `Keep`, for policies' tests and tools.
    pub fn new(len: usize) -> Self {
        let mut v = Self::default();
        v.reset(len);
        v
    }

    fn reset(&mut self, len: usize) {
        self.verdicts.clear();
        self.verdicts.resize(len, RelevancyVerdict::Keep);
    }

    pub fn len(&self) -> usize {
        self.verdicts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.verdicts.is_empty()
    }

    /// Sets candidate `i`'s verdict; out of range does nothing.
    pub fn set(&mut self, i: usize, verdict: RelevancyVerdict) {
        if let Some(v) = self.verdicts.get_mut(i) {
            *v = verdict;
        }
    }

    pub fn get(&self, i: usize) -> Option<RelevancyVerdict> {
        self.verdicts.get(i).copied()
    }
}

/// Vetoes or scales candidates for a client, after the spatial pass and before priority.
/// Registered in order with [`crate::ReplicationServer::add_policy`] or, from a plugin without
/// the server's handle, [`crate::ReplicationCommandsExt::add_relevancy_policy`]; anti-cheat's
/// visibility rule is one (REPL-14, ACHT-03).
///
/// A policy reads the world only. What it keeps between sends for a client (a hysteresis timer per
/// target, say) lives in its [`Self::ClientState`]: replication holds one per client and policy,
/// made with `Default` on the client's first pass, handed only to that client's `filter`, started
/// over when a new connection takes the id and dropped when the client goes. The policy itself
/// stays `&self`, so clients can be judged in parallel later (REPL-12).
///
/// Order: the spatial pass, then each policy in registration order, then priority (REPL-07). A
/// candidate a policy drops never reaches priority or any send path.
pub trait RelevancyPolicy: Send + Sync + 'static {
    /// The policy's state for one client.
    type ClientState: Default + Send + 'static;

    fn name(&self) -> &'static str;
    /// Judges `candidates` for `client`, reading `world` only. Each candidate's verdict goes at
    /// its index in `out`; the slice may be reordered, since verdicts are matched by entity.
    fn filter(
        &self,
        client: &ClientView<'_>,
        world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        state: &mut Self::ClientState,
    );
    /// How often, in ticks, entities already relevant are judged again. New candidates are
    /// judged in the tick they enter whatever this says, and a newly registered policy judges
    /// every candidate at its first send.
    fn cadence_ticks(&self) -> u32 {
        4
    }
}

/// A client's state for one policy, with its type erased.
pub(crate) type PolicySlot = Box<dyn Any + Send>;

/// [`RelevancyPolicy`] with its state type erased, so the chain is one list.
pub(crate) trait ErasedPolicy: Send + Sync {
    euc_kernel::code_pin_method!();
    fn name(&self) -> &'static str;
    fn cadence_ticks(&self) -> u32;
    fn new_state(&self) -> PolicySlot;
    fn filter(
        &self,
        client: &ClientView<'_>,
        world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        state: &mut PolicySlot,
    );
}

pub(crate) struct Erased<P>(pub P);

impl<P: RelevancyPolicy> ErasedPolicy for Erased<P> {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn cadence_ticks(&self) -> u32 {
        self.0.cadence_ticks()
    }

    fn new_state(&self) -> PolicySlot {
        Box::new(P::ClientState::default())
    }

    fn filter(
        &self,
        client: &ClientView<'_>,
        world: &World,
        candidates: &mut [RelevancyCandidate],
        out: &mut RelevancyVerdicts,
        state: &mut PolicySlot,
    ) {
        if !state.is::<P::ClientState>() {
            *state = self.new_state();
        }
        if let Some(state) = state.downcast_mut::<P::ClientState>() {
            self.0.filter(client, world, candidates, out, state);
        }
    }
}

/// A registered policy and the send at which it judges every candidate.
struct PolicyEntry {
    /// With the pin on the game's policy type (SCRIPT-32), dropped after the policy.
    policy: Pinned<Box<dyn ErasedPolicy>>,
    /// `None` until its first send, then that send's tick.
    first_send: Option<u64>,
}

/// A read-only view of one client's relevancy, for policies and tools.
#[derive(Clone, Copy, Debug)]
pub struct ClientView<'a> {
    connection: ConnectionId,
    view: Option<ViewPoint>,
    team: Option<NetTeam>,
    relevant: &'a [NetEntity],
}

impl<'a> ClientView<'a> {
    /// A client's view, for policies' tests and tools; replication builds its own.
    pub fn new(
        connection: ConnectionId,
        view: Option<ViewPoint>,
        team: Option<NetTeam>,
        relevant: &'a [NetEntity],
    ) -> Self {
        Self {
            connection,
            view,
            team,
            relevant,
        }
    }

    pub fn connection(&self) -> ConnectionId {
        self.connection
    }

    /// `None` until the game sets a view point for the client.
    pub fn view_position(&self) -> Option<WorldPos> {
        self.view.map(|v| v.position)
    }

    pub fn view_direction(&self) -> Option<Vec3> {
        self.view.map(|v| v.direction)
    }

    pub fn team(&self) -> Option<NetTeam> {
        self.team
    }

    /// The entities relevant to the client as of the last send (in grace included), sorted.
    pub fn relevant(&self) -> &[NetEntity] {
        self.relevant
    }

    /// Relevant to the client as of the last send (in grace included).
    pub fn is_relevant(&self, e: NetEntity) -> bool {
        self.relevant.binary_search(&e).is_ok()
    }
}

/// A grid column, x and z.
pub(crate) type CellKey = (i32, i32);

/// The column holding `p`.
pub(crate) fn cell_of(p: DVec3) -> CellKey {
    (
        (p.x / CELL_SIZE_M).floor() as i32,
        (p.z / CELL_SIZE_M).floor() as i32,
    )
}

/// One view's query: the cells within `radius` of `origin` (over x and z).
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellQuery {
    pub origin: DVec3,
    pub radius: f64,
}

/// What [`CellIndex::cell_membership`] answers: each cell any query reached, listed once with its
/// members, and per query the cells it reached.
#[derive(Debug, Default)]
pub(crate) struct CellMembership {
    /// `(cell, start, len)` into `members`.
    pub cells: Vec<(CellKey, u32, u32)>,
    pub members: Vec<NetEntity>,
    /// Per query, `(start, len)` into `hits`.
    pub queries: Vec<(u32, u32)>,
    /// Indices into `cells`.
    pub hits: Vec<u32>,
}

impl CellMembership {
    /// The members of every cell query `q` reached.
    pub fn of(&self, q: usize) -> impl Iterator<Item = NetEntity> + '_ {
        let (start, len) = self.queries[q];
        self.hits[start as usize..(start + len) as usize]
            .iter()
            .flat_map(move |&c| {
                let (_, s, l) = self.cells[c as usize];
                self.members[s as usize..(s + l) as usize].iter().copied()
            })
    }
}

/// The seam world-partition's `SpatialQuery::cell_membership` replaces (WPART-17): one call for
/// every view, answering with cells and their members. Distances still come from [`NetOrigin`].
pub(crate) trait CellIndex {
    fn cell_membership(&mut self, queries: &[CellQuery], out: &mut CellMembership);
}

#[derive(Debug)]
struct Column {
    key: CellKey,
    members: Vec<NetEntity>,
    /// The call that last listed it.
    listed: u64,
    /// Its index in that call's `cells`.
    at: u32,
}

/// Placed entities in 128 m columns, sorted by key. Empty columns stay, so a steady world does
/// not allocate.
#[derive(Debug, Default)]
pub(crate) struct Grid {
    columns: Vec<Column>,
    calls: u64,
}

impl Grid {
    fn find(&self, key: CellKey) -> Result<usize, usize> {
        self.columns.binary_search_by(|c| c.key.cmp(&key))
    }

    pub fn insert(&mut self, key: CellKey, net: NetEntity) {
        let i = match self.find(key) {
            Ok(i) => i,
            Err(i) => {
                self.columns.insert(
                    i,
                    Column {
                        key,
                        members: Vec::new(),
                        listed: 0,
                        at: 0,
                    },
                );
                i
            }
        };
        self.columns[i].members.push(net);
    }

    pub fn remove(&mut self, key: CellKey, net: NetEntity) {
        if let Ok(i) = self.find(key) {
            let members = &mut self.columns[i].members;
            if let Some(k) = members.iter().position(|&m| m == net) {
                members.swap_remove(k);
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.columns.iter().map(|c| c.members.len()).sum()
    }
}

impl CellIndex for Grid {
    fn cell_membership(&mut self, queries: &[CellQuery], out: &mut CellMembership) {
        self.calls += 1;
        let call = self.calls;
        out.cells.clear();
        out.members.clear();
        out.queries.clear();
        out.hits.clear();
        for q in queries {
            let start = out.hits.len() as u32;
            let r = q.radius.max(0.0);
            let lo = cell_of(DVec3::new(q.origin.x - r, 0.0, q.origin.z - r));
            let hi = cell_of(DVec3::new(q.origin.x + r, 0.0, q.origin.z + r));
            for cx in lo.0..=hi.0 {
                // The column's nearest x to the origin, then the same for z.
                let x0 = f64::from(cx) * CELL_SIZE_M;
                let dx = (x0 - q.origin.x)
                    .max(q.origin.x - (x0 + CELL_SIZE_M))
                    .max(0.0);
                if dx > r {
                    continue;
                }
                let first = self.columns.partition_point(|c| c.key < (cx, lo.1));
                for i in first..self.columns.len() {
                    let col = &mut self.columns[i];
                    if col.key.0 != cx || col.key.1 > hi.1 {
                        break;
                    }
                    if col.members.is_empty() {
                        continue;
                    }
                    let z0 = f64::from(col.key.1) * CELL_SIZE_M;
                    let dz = (z0 - q.origin.z)
                        .max(q.origin.z - (z0 + CELL_SIZE_M))
                        .max(0.0);
                    if dx * dx + dz * dz > r * r {
                        continue;
                    }
                    if col.listed != call {
                        col.listed = call;
                        col.at = out.cells.len() as u32;
                        let s = out.members.len() as u32;
                        out.members.extend_from_slice(&col.members);
                        out.cells.push((col.key, s, col.members.len() as u32));
                    }
                    out.hits.push(col.at);
                }
            }
            out.queries.push((start, out.hits.len() as u32 - start));
        }
    }
}

/// A class's relevancy numbers, in squared metres and ticks.
#[derive(Clone, Copy, Debug, Default)]
struct ClassRel {
    r2: f64,
    radius: f64,
    /// `base_priority`, quantised (REPL-07).
    base_q: u8,
    /// `(h × r)²`.
    stay2: f64,
    global: bool,
    owner_always: bool,
    dormancy_s: f64,
    dormancy_ticks: u64,
}

/// An entity's relevancy record, by NetEntity index.
#[derive(Clone, Copy, Debug)]
struct Placement {
    net: NetEntity,
    /// The server entity.
    entity: Entity,
    class: u16,
    origin: Option<DVec3>,
    owner: Option<ConnectionId>,
    last_change: u64,
    /// Its parent link (REPL-26); `None` follows the ordinary rules.
    link: Option<Link>,
}

impl Placement {
    fn cell(&self) -> Option<CellKey> {
        self.origin.map(cell_of)
    }
}

/// One client's relevancy, kept in the server's per-client state.
#[derive(Debug, Default)]
pub(crate) struct ClientRelevancy {
    pub view: Option<ViewPoint>,
    pub team: Option<NetTeam>,
    /// The team changed since the last send: every spawned entity's facts may have.
    pub team_changed: bool,
    /// Relevant as of the last pass, in grace included, sorted.
    pub relevant: Vec<NetEntity>,
    /// Entities in grace and the tick they leave at, sorted.
    grace: Vec<(NetEntity, u64)>,
    /// The last pass's changes, sorted.
    pub entered: Vec<NetEntity>,
    pub left: Vec<NetEntity>,
    /// Ticks without a view while placed entities exist, and whether that was warned about.
    no_view_ticks: u64,
    warned_no_view: bool,
    /// The `Everyone` set's version this client last took.
    everyone_seen: u64,
    /// Scratch: the next set.
    next: Vec<NetEntity>,
    /// Each relevant entity's quantised weight (class, distance, view and policy scale) and
    /// its last policy scale, in step with `relevant` (REPL-07); `next_*` in step with `next`.
    pub weights: Vec<u8>,
    scales: Vec<u8>,
    next_w: Vec<u8>,
    next_s: Vec<u8>,
    max_weight: u8,
    /// Counts passes that changed the relevant set or a weight; never a multiple of 256 once
    /// one is added ([`Self::epoch`]).
    epoch: u32,
    /// Scratch: `(entity, source, weight, scale)` while the next set is built.
    building: Vec<(NetEntity, u8, u8, u8)>,
    /// Each policy's state for this client, by registration index, made on first use.
    policy_states: Vec<Option<PolicySlot>>,
    /// The last verdict per entity, sorted by entity, for tools (REPL-37). An entity's entry
    /// goes at the first pass after relevancy forgets it.
    #[cfg(feature = "tools")]
    last_verdicts: Vec<(NetEntity, LastVerdict)>,
}

impl ClientRelevancy {
    /// The last verdict a policy gave `net` for this client.
    #[cfg(feature = "tools")]
    pub fn last_verdict(&self, net: NetEntity) -> Option<LastVerdict> {
        let i = self
            .last_verdicts
            .binary_search_by_key(&net, |(n, _)| *n)
            .ok()?;
        Some(self.last_verdicts[i].1)
    }

    #[cfg(feature = "tools")]
    fn keep_verdict(&mut self, net: NetEntity, verdict: LastVerdict) {
        match self.last_verdicts.binary_search_by_key(&net, |(n, _)| *n) {
            Ok(i) => self.last_verdicts[i].1 = verdict,
            Err(i) => self.last_verdicts.insert(i, (net, verdict)),
        }
    }

    pub fn is_relevant(&self, net: NetEntity) -> bool {
        self.relevant.binary_search(&net).is_ok()
    }

    /// The entity's quantised weight when it is relevant (REPL-07).
    pub fn weight(&self, net: NetEntity) -> Option<u8> {
        let i = self.relevant.binary_search(&net).ok()?;
        Some(self.weights.get(i).copied().unwrap_or(priority::UNIT))
    }

    /// Changes whenever a pass changes the relevant set or a weight, so a cached weight is
    /// good while it stays the same. Its low byte is never 0.
    pub fn epoch(&self) -> u32 {
        self.epoch + 1
    }

    /// The largest weight of any relevant entity.
    pub fn max_weight(&self) -> u8 {
        self.max_weight
    }

    /// The scale a policy last gave `net`, or 1.
    fn scale_of(&self, net: NetEntity) -> u8 {
        self.relevant
            .binary_search(&net)
            .ok()
            .and_then(|i| self.scales.get(i).copied())
            .unwrap_or(priority::UNIT)
    }
}

/// One spatial or in-grace candidate during a pass.
#[derive(Clone, Copy, Debug)]
struct Cand {
    net: NetEntity,
    source: Entity,
    origin: DVec3,
    class: u16,
    d2: f64,
    in_view: bool,
    new: bool,
    /// The policy scale, quantised: the last one given, or this pass's.
    scale: u8,
    /// This pass's scale from the policies that judged it, and whether any did.
    fresh: u8,
    judged: bool,
    /// In grace, leaving at this tick.
    grace: Option<u64>,
    dropped: bool,
}

/// What one pass did, for the send report.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PassReport {
    pub enters: u32,
    pub leaves: u32,
    pub relevant: u32,
    pub visits: u32,
    pub no_view: u32,
    pub dropped: u32,
}

impl PassReport {
    fn add(&mut self, part: &PassReport) {
        let PassReport {
            enters,
            leaves,
            relevant,
            visits,
            no_view,
            dropped,
        } = *part;
        self.enters += enters;
        self.leaves += leaves;
        self.relevant += relevant;
        self.visits += visits;
        self.no_view += no_view;
        self.dropped += dropped;
    }
}

/// The server's relevancy state.
pub(crate) struct Relevancy {
    pub mode: RelevancyMode,
    classes: Vec<ClassRel>,
    class_names: Vec<String>,
    grace_s: f64,
    grace_ticks: u64,
    tick_rate: u16,
    places: Vec<Option<Placement>>,
    grid: Grid,
    /// Every entity, sorted, and a version bumped when it changes (`Everyone`).
    all: Vec<NetEntity>,
    all_version: u64,
    /// Entities of global classes, sorted.
    globals: Vec<NetEntity>,
    /// `(owner, entity)` for owned entities whose class is always relevant to its owner, sorted.
    owned: Vec<(ConnectionId, NetEntity)>,
    /// `(root, child)` for every entity linked to a root (REPL-26), sorted.
    children: Vec<(NetEntity, NetEntity)>,
    /// `(client, entity, until)` forced this tick, sorted.
    pub forced: Vec<(ConnectionId, NetEntity, u64)>,
    /// Unplaced entities of classes that are not global, sorted.
    unplaced: Vec<NetEntity>,
    /// Classes an unplaced entity was warned about.
    warned_unplaced: Vec<u16>,
    placed: usize,
    policies: Vec<PolicyEntry>,
    // Scratch.
    queries: Vec<CellQuery>,
    membership: CellMembership,
}

/// A pass's working lists, kept for their room. Beside [`Relevancy`] and not in it, so that the
/// pass's jobs can share that.
#[derive(Default)]
pub(crate) struct PassScratch {
    /// A pass uses [`bands`] of them (REPL-12).
    bands: Vec<PassBand>,
    /// Empty between passes.
    clients: Vec<PassClient<'static>>,
    work: Vec<PassWork<'static, 'static>>,
}

/// What one job of a pass keeps to itself.
#[derive(Default)]
struct PassBand {
    cands: Vec<Cand>,
    always: Vec<NetEntity>,
    policy_in: Vec<RelevancyCandidate>,
    policy_idx: Vec<u32>,
    verdicts: RelevancyVerdicts,
    /// This client's verdicts in this pass, for tools (REPL-37).
    #[cfg(feature = "tools")]
    judged: Vec<(NetEntity, LastVerdict)>,
    report: PassReport,
}

/// A client of a pass, and its query in `membership`.
struct PassClient<'a> {
    conn: ConnectionId,
    st: &'a mut ClientRelevancy,
    query: Option<u32>,
}

/// A band and the clients it computes.
struct PassWork<'a, 'b> {
    band: &'a mut PassBand,
    clients: &'a mut [PassClient<'b>],
}

impl std::fmt::Debug for Relevancy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relevancy")
            .field("mode", &self.mode)
            .field("placed", &self.placed)
            .field("policies", &self.policies.len())
            .finish_non_exhaustive()
    }
}

fn dist2(a: DVec3, b: DVec3) -> f64 {
    let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
    dx * dx + dy * dy + dz * dz
}

fn seconds_to_ticks(s: f64, hz: u16) -> u64 {
    (s * f64::from(hz)).ceil().max(0.0) as u64
}

fn insert_sorted<T: Ord + Copy>(v: &mut Vec<T>, x: T) {
    if let Err(i) = v.binary_search(&x) {
        v.insert(i, x);
    }
}

fn remove_sorted<T: Ord>(v: &mut Vec<T>, x: &T) {
    if let Ok(i) = v.binary_search(x) {
        v.remove(i);
    }
}

/// Why an entity is or is not relevant to a client, as of the last send, for tools (REPL-11).
/// A policy's verdict is not kept per entity: an entity in range that is not relevant was
/// dropped by one of `policies`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RelevancyExplanation {
    pub relevant: bool,
    pub mode: RelevancyMode,
    /// Its class's name.
    pub class: String,
    /// Its class is global: relevant to every client in spatial mode.
    pub global: bool,
    pub owner: Option<ConnectionId>,
    /// Owned by this client, of a class always relevant to its owner.
    pub owned_by_client: bool,
    /// Forced relevant to this client.
    pub forced: bool,
    pub origin: Option<WorldPos>,
    /// The client's view point, if it has one.
    pub view: Option<WorldPos>,
    /// From the view to the origin, when both are known.
    pub distance_m: Option<f64>,
    /// The class radius it enters at, and the hysteresis radius it stays to.
    pub enter_radius_m: f64,
    pub stay_radius_m: f64,
    /// In grace: still sent until this tick, though out of range.
    pub grace_until_tick: Option<u64>,
    /// Its quantised weight for this client when relevant (REPL-07).
    pub weight: Option<u8>,
    /// The policies that judge it, in order.
    pub policies: Vec<&'static str>,
    /// Its parent link (REPL-26): the root it follows, relevant exactly when that is.
    pub root: Option<NetEntity>,
    /// It has a parent that has no NetEntity yet: withheld but for its owner and forced clients.
    pub parent_pending: bool,
}

impl Relevancy {
    /// Why `net` is or is not relevant to `client` (whose state is `rel`); `None` for an entity
    /// relevancy does not know.
    pub(crate) fn explain(
        &self,
        client: ConnectionId,
        rel: &ClientRelevancy,
        net: NetEntity,
    ) -> Option<RelevancyExplanation> {
        let place = (*self.places.get(net.index() as usize)?)?;
        if place.net != net {
            return None;
        }
        let class = self
            .classes
            .get(usize::from(place.class))
            .copied()
            .unwrap_or_default();
        let view = rel.view.map(|v| v.position);
        let distance_m = match (view, place.origin) {
            (Some(v), Some(o)) => Some(dist2(v.0, o).sqrt()),
            _ => None,
        };
        Some(RelevancyExplanation {
            relevant: rel.is_relevant(net),
            mode: self.mode,
            class: self
                .class_names
                .get(usize::from(place.class))
                .cloned()
                .unwrap_or_default(),
            global: class.global,
            owner: place.owner,
            owned_by_client: class.owner_always && place.owner == Some(client),
            forced: self
                .forced
                .iter()
                .any(|(c, e, _)| *c == client && *e == net),
            origin: place.origin.map(WorldPos),
            view,
            distance_m,
            enter_radius_m: class.radius,
            stay_radius_m: class.stay2.sqrt(),
            grace_until_tick: rel
                .grace
                .binary_search_by_key(&net, |(e, _)| *e)
                .ok()
                .map(|i| rel.grace[i].1),
            weight: rel.weight(net),
            policies: if place.link.is_some() {
                Vec::new()
            } else {
                self.policies.iter().map(|p| p.policy.name()).collect()
            },
            root: match place.link {
                Some(Link::Root(r)) => Some(r),
                _ => None,
            },
            parent_pending: place.link == Some(Link::Pending),
        })
    }

    pub fn new(
        registry: &ReplicationRegistry,
        mode: RelevancyMode,
        hysteresis: f32,
        grace_s: f32,
        tick_rate: u16,
    ) -> Self {
        let hysteresis = if hysteresis.is_finite() {
            f64::from(hysteresis).max(1.0)
        } else {
            1.0
        };
        let grace_s = if grace_s.is_finite() {
            f64::from(grace_s).max(0.0)
        } else {
            0.0
        };
        let mut classes = Vec::new();
        let mut class_names = Vec::new();
        for i in 0..=u16::MAX {
            let Some(d) = registry.class_desc(NetClass::new(i)) else {
                break;
            };
            classes.push(Self::class_rel(d, hysteresis, tick_rate));
            class_names.push(d.name.clone());
        }
        Self {
            mode,
            classes,
            class_names,
            grace_s,
            grace_ticks: seconds_to_ticks(grace_s, tick_rate),
            tick_rate,
            places: Vec::new(),
            grid: Grid::default(),
            all: Vec::new(),
            all_version: 1,
            globals: Vec::new(),
            owned: Vec::new(),
            children: Vec::new(),
            forced: Vec::new(),
            unplaced: Vec::new(),
            warned_unplaced: Vec::new(),
            placed: 0,
            policies: Vec::new(),
            queries: Vec::new(),
            membership: CellMembership::default(),
        }
    }

    fn class_rel(d: &NetClassDesc, hysteresis: f64, tick_rate: u16) -> ClassRel {
        let radius = f64::from(d.relevancy_radius_m);
        let dormancy_s = f64::from(d.dormancy_after_s);
        ClassRel {
            r2: radius * radius,
            radius,
            base_q: priority::quantise(f64::from(d.base_priority)),
            stay2: (hysteresis * radius) * (hysteresis * radius),
            global: d.global,
            owner_always: d.always_relevant_to_owner,
            dormancy_s,
            dormancy_ticks: seconds_to_ticks(dormancy_s, tick_rate),
        }
    }

    /// The despawn grace in ticks: also how long a parent may stay pending (REPL-26).
    pub fn grace_ticks(&self) -> u64 {
        self.grace_ticks
    }

    pub fn set_tick_rate(&mut self, hz: u16) {
        if hz == self.tick_rate || hz == 0 {
            return;
        }
        self.tick_rate = hz;
        self.grace_ticks = seconds_to_ticks(self.grace_s, hz);
        for c in &mut self.classes {
            c.dormancy_ticks = seconds_to_ticks(c.dormancy_s, hz);
        }
    }

    /// Adds a policy after the others; it judges every candidate at its first send.
    /// The policy's code is pinned while it is held (SCRIPT-32), through
    /// [`ErasedPolicy::code_pin`]: `Erased<P>`'s vtable, and so the pin's address, is compiled
    /// with `P` in the crate that boxed the policy.
    pub fn add_policy(&mut self, policy: Box<dyn ErasedPolicy>) {
        let pin =
            ErasedPolicy::code_pin(&*policy, &format!("`{}` relevancy policy", policy.name()));
        self.policies.push(PolicyEntry {
            policy: Pinned::new(policy, pin),
            first_send: None,
        });
    }

    /// The policies' names, in order.
    pub fn policy_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.policies.iter().map(|p| p.policy.name())
    }

    fn class(&self, class: u16) -> ClassRel {
        self.classes
            .get(usize::from(class))
            .copied()
            .unwrap_or_default()
    }

    pub fn has(&self, net: NetEntity) -> bool {
        self.place(net).is_some()
    }

    fn place(&self, net: NetEntity) -> Option<&Placement> {
        self.places
            .get(net.index() as usize)
            .and_then(Option::as_ref)
            .filter(|p| p.net == net)
    }

    /// A new entity, with its class, origin and owner.
    pub fn add(
        &mut self,
        net: NetEntity,
        entity: Entity,
        class: NetClass,
        origin: Option<DVec3>,
        owner: Option<ConnectionId>,
        tick: u64,
    ) {
        let i = net.index() as usize;
        if self.places.len() <= i {
            self.places.resize(i + 1, None);
        }
        if let Some(old) = self.places[i] {
            self.remove(old.net);
        }
        let p = Placement {
            net,
            entity,
            class: class.index(),
            origin: None,
            owner: None,
            last_change: tick,
            link: None,
        };
        self.places[i] = Some(p);
        insert_sorted(&mut self.all, net);
        self.all_version += 1;
        let c = self.class(p.class);
        if c.global {
            insert_sorted(&mut self.globals, net);
        }
        self.set_origin(net, origin);
        self.set_owner(net, owner);
    }

    /// A retired entity.
    pub fn remove(&mut self, net: NetEntity) {
        let Some(p) = self.place(net).copied() else {
            return;
        };
        self.set_origin(net, None);
        self.set_owner(net, None);
        self.set_link(net, None);
        remove_sorted(&mut self.globals, &net);
        remove_sorted(&mut self.unplaced, &net);
        remove_sorted(&mut self.all, &net);
        self.all_version += 1;
        self.places[p.net.index() as usize] = None;
    }

    pub fn set_origin(&mut self, net: NetEntity, origin: Option<DVec3>) {
        let Some(p) = self.place(net).copied() else {
            return;
        };
        let (old, new) = (p.cell(), origin.map(cell_of));
        if old != new {
            if let Some(k) = old {
                self.grid.remove(k, net);
            }
            if let Some(k) = new {
                self.grid.insert(k, net);
            }
        }
        match (p.origin.is_some(), origin.is_some()) {
            (false, true) => self.placed += 1,
            (true, false) => self.placed -= 1,
            _ => {}
        }
        let global = self.class(p.class).global;
        if origin.is_none() && !global {
            if self.unplaced.binary_search(&net).is_err() {
                insert_sorted(&mut self.unplaced, net);
                if self.warned_unplaced.binary_search(&p.class).is_err() {
                    insert_sorted(&mut self.warned_unplaced, p.class);
                    if self.mode == RelevancyMode::Spatial {
                        tracing::warn!(
                            class = self.class_names.get(usize::from(p.class)).map(String::as_str),
                            "a replicated entity of a class that is not global has no `NetOrigin`: \
                             it reaches only its owner and clients it is forced to"
                        );
                    }
                }
            }
        } else {
            remove_sorted(&mut self.unplaced, &net);
        }
        if let Some(slot) = self.places[net.index() as usize].as_mut() {
            slot.origin = origin;
        }
    }

    pub fn set_owner(&mut self, net: NetEntity, owner: Option<ConnectionId>) {
        let Some(p) = self.place(net).copied() else {
            return;
        };
        if p.owner == owner {
            return;
        }
        if self.class(p.class).owner_always {
            if let Some(o) = p.owner {
                remove_sorted(&mut self.owned, &(o, net));
            }
            if let Some(o) = owner {
                insert_sorted(&mut self.owned, (o, net));
            }
        }
        if let Some(slot) = self.places[net.index() as usize].as_mut() {
            slot.owner = owner;
        }
    }

    /// `net`'s parent link (REPL-26): `None` follows the ordinary rules.
    pub fn set_link(&mut self, net: NetEntity, link: Option<Link>) {
        let Some(p) = self.place(net).copied() else {
            return;
        };
        if p.link == link {
            return;
        }
        if let Some(Link::Root(root)) = p.link {
            remove_sorted(&mut self.children, &(root, net));
        }
        if let Some(Link::Root(root)) = link {
            insert_sorted(&mut self.children, (root, net));
        }
        if let Some(slot) = self.places[net.index() as usize].as_mut() {
            slot.link = link;
        }
    }

    /// The entity changed this tick (state, facts, or a wake).
    pub fn touch(&mut self, net: NetEntity, tick: u64) {
        if let Some(Some(p)) = self.places.get_mut(net.index() as usize)
            && p.net == net
        {
            p.last_change = tick;
        }
    }

    /// Unchanged for its class's dormancy delay.
    pub fn quiet(&self, net: NetEntity, tick: u64) -> bool {
        self.place(net).is_some_and(|p| {
            tick.saturating_sub(p.last_change) >= self.class(p.class).dormancy_ticks
        })
    }

    /// How many entities are quiet.
    pub fn quiet_count(&self, tick: u64) -> u32 {
        let mut n = 0u32;
        for p in self.places.iter().flatten() {
            if tick.saturating_sub(p.last_change) >= self.class(p.class).dormancy_ticks {
                n += 1;
            }
        }
        n
    }

    pub fn withheld_unplaced(&self) -> u32 {
        if self.mode == RelevancyMode::Spatial {
            u32::try_from(self.unplaced.len()).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    /// Recomputes every client's relevant set for `tick`, filling each one's `entered` and
    /// `left`.
    pub fn pass<S>(
        &mut self,
        tick: u64,
        world: &World,
        jobs: Option<&JobSystem>,
        scratch: &mut PassScratch,
        clients: &mut std::collections::BTreeMap<ConnectionId, S>,
        rel: impl Fn(&mut S) -> &mut ClientRelevancy,
    ) -> PassReport {
        let mut report = PassReport::default();
        for p in &mut self.policies {
            p.first_send.get_or_insert(tick);
        }
        if self.mode == RelevancyMode::Everyone {
            for st in clients.values_mut() {
                let st = rel(st);
                st.grace.clear();
                if st.everyone_seen == self.all_version {
                    st.entered.clear();
                    st.left.clear();
                } else {
                    st.everyone_seen = self.all_version;
                    st.next.clear();
                    st.next.extend_from_slice(&self.all);
                    st.next_w.clear();
                    st.next_s.clear();
                    for &net in &self.all {
                        let class = self.place(net).map_or(0, |p| p.class);
                        st.next_w.push(self.class(class).base_q);
                        st.next_s.push(priority::UNIT);
                    }
                    finish(st, &mut report);
                }
                report.relevant += st.relevant.len() as u32;
            }
            return report;
        }
        // One batched query for every view, at the largest stay radius.
        let max_stay = self
            .classes
            .iter()
            .filter(|c| !c.global)
            .map(|c| c.stay2.sqrt())
            .fold(0.0, f64::max);
        self.queries.clear();
        let mut list: Vec<PassClient<'_>> = recycle(std::mem::take(&mut scratch.clients));
        for (&conn, st) in clients.iter_mut() {
            let st = rel(st);
            let query = match st.view {
                Some(v) if self.placed > 0 => {
                    self.queries.push(CellQuery {
                        origin: v.position.0,
                        radius: max_stay,
                    });
                    Some(self.queries.len() as u32 - 1)
                }
                _ => None,
            };
            list.push(PassClient { conn, st, query });
        }
        self.grid
            .cell_membership(&self.queries, &mut self.membership);
        // Each client's set depends on the entities and its own state alone, so the clients are
        // computed in bands, one job each (REPL-12). A policy reads the world, which one thread
        // at a time may do, so with policies this thread computes them all (REPL-49).
        let jobs = jobs.filter(|_| self.policies.is_empty());
        let count = bands(jobs, list.len());
        let pool = &mut scratch.bands;
        if pool.len() < count {
            pool.resize_with(count, PassBand::default);
        }
        let mut work: Vec<PassWork<'_, '_>> = recycle(std::mem::take(&mut scratch.work));
        let this = &*self;
        let run = |world: Option<&World>, band: &mut PassBand, clients: &mut [PassClient<'_>]| {
            band.report = PassReport::default();
            for c in clients {
                this.pass_client(tick, world, c.conn, c.st, c.query, band);
            }
        };
        match jobs {
            Some(jobs) if count > 1 => {
                let each = list.len().div_ceil(count);
                work.extend(
                    (pool.iter_mut().zip(list.chunks_mut(each)))
                        .map(|(band, clients)| PassWork { band, clients }),
                );
                jobs.parallel_chunks_mut(&mut work, 1, |_, work| {
                    for w in work {
                        run(None, w.band, w.clients);
                    }
                });
            }
            _ => run(Some(world), &mut pool[0], &mut list),
        }
        scratch.work = recycle(work);
        scratch.clients = recycle(list);
        for band in &pool[..count] {
            report.add(&band.report);
        }
        report
    }

    fn pass_client(
        &self,
        tick: u64,
        world: Option<&World>,
        conn: ConnectionId,
        st: &mut ClientRelevancy,
        query: Option<u32>,
        band: &mut PassBand,
    ) {
        let PassBand {
            cands,
            always,
            policy_in,
            policy_idx,
            verdicts,
            #[cfg(feature = "tools")]
            judged,
            report,
        } = band;
        // Global, owned and forced entities.
        always.clear();
        for &net in &self.globals {
            if self.place(net).is_none_or(|p| p.link.is_none()) {
                always.push(net);
            }
        }
        let from = self.owned.partition_point(|(o, _)| *o < conn);
        always.extend(
            self.owned[from..]
                .iter()
                .take_while(|(o, _)| *o == conn)
                .map(|(_, n)| *n),
        );
        let from = self.forced.partition_point(|(c, _, _)| *c < conn);
        always.extend(
            self.forced[from..]
                .iter()
                .take_while(|(c, _, _)| *c == conn)
                .filter(|(_, _, until)| *until >= tick)
                .map(|(_, n, _)| *n),
        );
        always.sort_unstable();
        always.dedup();

        // Spatial candidates: within `r`, or within `h × r` and relevant last tick. With no
        // policy, every scale is 1.
        let no_policies = self.policies.is_empty();
        cands.clear();
        match (st.view, query) {
            (Some(view), Some(q)) => {
                let at = view.position.0;
                let dir = view.direction;
                for net in self.membership.of(q as usize) {
                    report.visits += 1;
                    let Some(p) = self.place(net) else {
                        continue;
                    };
                    let (Some(origin), c) = (p.origin, self.class(p.class)) else {
                        continue;
                    };
                    if c.global || p.link.is_some() {
                        continue;
                    }
                    let d2 = dist2(origin, at);
                    let was = st.relevant.binary_search(&net).is_ok();
                    if d2 <= c.r2 || (was && d2 <= c.stay2) {
                        cands.push(Cand {
                            net,
                            source: p.entity,
                            origin,
                            class: p.class,
                            d2,
                            in_view: in_view(dir, at, origin),
                            new: !was,
                            scale: if no_policies {
                                priority::UNIT
                            } else {
                                st.scale_of(net)
                            },
                            fresh: priority::UNIT,
                            judged: false,
                            grace: None,
                            dropped: false,
                        });
                    }
                }
            }
            (None, _) if self.placed > 0 => {
                report.no_view += 1;
                st.no_view_ticks += 1;
                if st.no_view_ticks >= u64::from(self.tick_rate.max(1)) && !st.warned_no_view {
                    st.warned_no_view = true;
                    tracing::warn!(
                        client = conn.0,
                        "a client has had no view point for a second while placed entities \
                             exist: it sees none of them until `set_view`"
                    );
                }
            }
            _ => {}
        }
        if st.view.is_some() {
            st.no_view_ticks = 0;
        }
        cands.sort_unstable_by_key(|c| c.net);
        cands.dedup_by_key(|c| c.net);

        // Grace: relevant last tick, placed, now beyond `h × r`, with a view.
        let spatial = cands.len();
        if let Some(view) = st.view {
            for &net in &st.relevant {
                if always.binary_search(&net).is_ok()
                    || cands[..spatial]
                        .binary_search_by_key(&net, |c| c.net)
                        .is_ok()
                {
                    continue;
                }
                let Some(p) = self.place(net) else {
                    continue;
                };
                let Some(origin) = p.origin else {
                    continue;
                };
                if self.class(p.class).global || p.link.is_some() {
                    continue;
                }
                let leaves = match st.grace.binary_search_by_key(&net, |g| g.0) {
                    Ok(i) => st.grace[i].1,
                    Err(_) => tick + self.grace_ticks,
                };
                if tick >= leaves {
                    continue;
                }
                cands.push(Cand {
                    net,
                    source: p.entity,
                    origin,
                    class: p.class,
                    d2: dist2(origin, view.position.0),
                    in_view: in_view(view.direction, view.position.0, origin),
                    new: false,
                    scale: if no_policies {
                        priority::UNIT
                    } else {
                        st.scale_of(net)
                    },
                    fresh: priority::UNIT,
                    judged: false,
                    grace: Some(leaves),
                    dropped: false,
                });
            }
        }
        cands.sort_unstable_by_key(|c| c.net);

        // Policies: new candidates every tick, the rest on the policy's cadence.
        if let Some(world) = world.filter(|_| !self.policies.is_empty() && !cands.is_empty()) {
            if st.policy_states.len() < self.policies.len() {
                st.policy_states.resize_with(self.policies.len(), || None);
            }
            let client = ClientView {
                connection: conn,
                view: st.view,
                team: st.team,
                relevant: &st.relevant,
            };
            for (p, entry) in self.policies.iter().enumerate() {
                let policy = &entry.policy;
                let cadence = u64::from(policy.cadence_ticks().max(1));
                let due = (tick + u64::from(conn.0)).is_multiple_of(cadence)
                    || entry.first_send == Some(tick);
                policy_in.clear();
                policy_idx.clear();
                for (i, c) in cands.iter().enumerate() {
                    if c.dropped || always.binary_search(&c.net).is_ok() {
                        continue;
                    }
                    if c.new || due {
                        policy_in.push(RelevancyCandidate {
                            entity: c.net,
                            class: NetClass::new(c.class),
                            distance_m: c.d2.sqrt() as f32,
                            in_view: c.in_view,
                            source: c.source,
                            origin: WorldPos(c.origin),
                        });
                        policy_idx.push(i as u32);
                    }
                }
                if policy_in.is_empty() {
                    continue;
                }
                verdicts.reset(policy_in.len());
                let state = st.policy_states[p].get_or_insert_with(|| policy.new_state());
                policy.filter(&client, world, policy_in, verdicts, state);
                for (j, cand) in policy_in.iter().enumerate() {
                    #[cfg(feature = "tools")]
                    if let Some(verdict) = verdicts.get(j) {
                        judged.push((
                            cand.entity,
                            LastVerdict {
                                policy: policy.name(),
                                verdict,
                                tick,
                            },
                        ));
                    }
                    let Ok(i) = cands.binary_search_by_key(&cand.entity, |c| c.net) else {
                        continue;
                    };
                    match verdicts.get(j) {
                        Some(RelevancyVerdict::Drop) => {
                            if !cands[i].dropped {
                                cands[i].dropped = true;
                                report.dropped += 1;
                            }
                        }
                        verdict => {
                            let c = &mut cands[i];
                            c.judged = true;
                            if let Some(RelevancyVerdict::Scale(f)) = verdict {
                                c.fresh =
                                    priority::combine(c.fresh, priority::quantise(f64::from(f)));
                            }
                        }
                    }
                }
            }
            // Tools keep the last verdicts of entities relevancy still knows only; a later
            // policy's verdict on an entity replaces an earlier one's.
            #[cfg(feature = "tools")]
            {
                for (net, verdict) in judged.drain(..) {
                    st.keep_verdict(net, verdict);
                }
                let places = &self.places;
                st.last_verdicts.retain(|(n, _)| {
                    places
                        .get(n.index() as usize)
                        .copied()
                        .flatten()
                        .is_some_and(|p| p.net == *n)
                });
            }
        }

        // The next set with each entity's weight (REPL-07), and the grace list. An always
        // relevant entity (global, owned or forced) has no distance or view factor; one in
        // grace gets the distance floor.
        st.building.clear();
        for &net in &*always {
            let class = self.place(net).map_or(0, |p| p.class);
            st.building
                .push((net, 0, self.class(class).base_q, priority::UNIT));
        }
        st.grace.clear();
        for c in &*cands {
            if c.dropped {
                continue;
            }
            let class = self.class(c.class);
            let scale = if c.judged { c.fresh } else { c.scale };
            let distance = if c.grace.is_some() {
                priority::distance_factor(class.radius, class.radius)
            } else {
                priority::distance_factor(c.d2.sqrt(), class.radius)
            };
            let w = priority::combine(
                priority::combine(
                    class.base_q,
                    priority::quantise(distance * priority::view_factor(c.in_view)),
                ),
                scale,
            );
            st.building.push((c.net, 1, w, scale));
            if let Some(leaves) = c.grace
                && always.binary_search(&c.net).is_err()
            {
                st.grace.push((c.net, leaves));
            }
        }
        // Children follow their roots (REPL-26), with the root's weight.
        if !self.children.is_empty() {
            let members = st.building.len();
            for k in 0..members {
                let (root, _, w, sc) = st.building[k];
                let from = self.children.partition_point(|(r, _)| *r < root);
                for &(_, child) in self.children[from..].iter().take_while(|(r, _)| *r == root) {
                    st.building.push((child, 1, w, sc));
                }
            }
        }
        st.building.sort_unstable_by_key(|b| (b.0, b.1));
        st.building.dedup_by_key(|b| b.0);
        st.next.clear();
        st.next_w.clear();
        st.next_s.clear();
        for &(net, _, w, sc) in &st.building {
            st.next.push(net);
            st.next_w.push(w);
            st.next_s.push(sc);
        }
        finish(st, report);
        report.relevant += st.relevant.len() as u32;
    }

    /// A read-only view of `st` for tools.
    pub fn client_view<'a>(conn: ConnectionId, st: &'a ClientRelevancy) -> ClientView<'a> {
        ClientView {
            connection: conn,
            view: st.view,
            team: st.team,
            relevant: &st.relevant,
        }
    }
}

fn in_view(dir: Vec3, at: DVec3, origin: DVec3) -> bool {
    let (x, y, z) = (origin.x - at.x, origin.y - at.y, origin.z - at.z);
    let dot = f64::from(dir.x) * x + f64::from(dir.y) * y + f64::from(dir.z) * z;
    (dir.x == 0.0 && dir.y == 0.0 && dir.z == 0.0) || dot >= 0.0
}

/// Diffs `st.next` against `st.relevant` into `entered` and `left`, then swaps them in.
fn finish(st: &mut ClientRelevancy, report: &mut PassReport) {
    st.entered.clear();
    st.left.clear();
    let (old, new) = (&st.relevant, &st.next);
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) if a == b => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) if a < b => {
                st.left.push(*a);
                i += 1;
            }
            (Some(_), Some(b)) => {
                st.entered.push(*b);
                j += 1;
            }
            (Some(a), None) => {
                st.left.push(*a);
                i += 1;
            }
            (None, Some(b)) => {
                st.entered.push(*b);
                j += 1;
            }
            (None, None) => break,
        }
    }
    report.enters += st.entered.len() as u32;
    report.leaves += st.left.len() as u32;
    if !st.entered.is_empty() || !st.left.is_empty() || st.weights != st.next_w {
        st.epoch += 1;
        if (st.epoch + 1) as u8 == 0 {
            st.epoch += 1;
        }
    }
    std::mem::swap(&mut st.relevant, &mut st.next);
    std::mem::swap(&mut st.weights, &mut st.next_w);
    st.max_weight = st.weights.iter().copied().max().unwrap_or(0);
    std::mem::swap(&mut st.scales, &mut st.next_s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(i: u32) -> NetEntity {
        NetEntity::new(i, 0).unwrap()
    }

    /// xorshift64*.
    struct Lcg(u64);
    impl Lcg {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    #[test]
    fn cells_floor_negative_coordinates() {
        assert_eq!(cell_of(DVec3::new(0.0, 5.0, 0.0)), (0, 0));
        assert_eq!(cell_of(DVec3::new(127.9, 0.0, 128.0)), (0, 1));
        assert_eq!(cell_of(DVec3::new(-0.1, 0.0, -128.0)), (-1, -1));
        assert_eq!(cell_of(DVec3::new(-128.1, -900.0, 255.0)), (-2, 1));
    }

    /// Every entity within a query's radius (over x and z) is in a cell the query reached, each
    /// cell is listed once, and moves and removals keep the grid exact.
    #[test]
    fn membership_covers_every_entity_in_range() {
        let mut rng = Lcg(0x9e37_79b9_7f4a_7c15);
        let mut grid = Grid::default();
        let mut pos: Vec<Option<DVec3>> = vec![None; 400];
        let mut out = CellMembership::default();
        for round in 0..200 {
            // Insert, move or remove a few.
            for _ in 0..20 {
                let i = (rng.unit() * 400.0) as usize % 400;
                let next = (rng.unit() > 0.2).then(|| {
                    DVec3::new(
                        rng.unit() * 2000.0 - 1000.0,
                        rng.unit() * 50.0,
                        rng.unit() * 2000.0 - 1000.0,
                    )
                });
                if let Some(old) = pos[i] {
                    grid.remove(cell_of(old), net(i as u32));
                }
                if let Some(new) = next {
                    grid.insert(cell_of(new), net(i as u32));
                }
                pos[i] = next;
            }
            assert_eq!(grid.len(), pos.iter().flatten().count(), "round {round}");
            let queries: Vec<CellQuery> = (0..4)
                .map(|_| CellQuery {
                    origin: DVec3::new(
                        rng.unit() * 2400.0 - 1200.0,
                        0.0,
                        rng.unit() * 2400.0 - 1200.0,
                    ),
                    radius: rng.unit() * 400.0,
                })
                .collect();
            grid.cell_membership(&queries, &mut out);
            let mut keys: Vec<CellKey> = out.cells.iter().map(|c| c.0).collect();
            let listed = keys.len();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), listed, "each cell once");
            for (q, query) in queries.iter().enumerate() {
                let got: Vec<NetEntity> = out.of(q).collect();
                for (i, p) in pos.iter().enumerate() {
                    let Some(p) = p else { continue };
                    let (dx, dz) = (p.x - query.origin.x, p.z - query.origin.z);
                    if dx * dx + dz * dz <= query.radius * query.radius {
                        assert!(got.contains(&net(i as u32)), "round {round}, query {q}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_query_reaches_the_cell_at_its_exact_radius() {
        let mut grid = Grid::default();
        grid.insert(cell_of(DVec3::new(256.0, 0.0, 0.0)), net(1));
        let mut out = CellMembership::default();
        let q = |r| CellQuery {
            origin: DVec3::new(100.0, 0.0, 10.0),
            radius: r,
        };
        grid.cell_membership(&[q(156.0), q(155.9)], &mut out);
        assert_eq!(out.of(0).collect::<Vec<_>>(), [net(1)]);
        assert!(out.of(1).next().is_none());
    }
}
