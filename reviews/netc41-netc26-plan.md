# NETC-41 and NETC-26: one teleport stamp for owners and for remote entities (plan)

| | |
|---|---|
| WPs | NETC-41 (server teleports a client accepts), NETC-26 (a discontinuity on an interpolated remote entity) |
| Status | Plan for a person's ruling. Both WPs require one before code: NETC-41 "a plan ruling first (a replicated-state change)", NETC-26 "a plan goes to expansion review first". No code for either is in the PR that carries this plan. |
| Checked against | `main` at 22d5082 |

Both WPs need the same thing on the wire: a mark, on an entity's replicated state, that the server
moved it by something other than its own step. NETC-41 reads it in the owner's reconcile; NETC-26
reads it in snapshot interpolation and the camera. One plan, two PRs (NETC-41 first, NETC-26 on
top), so the wire changes once.

## What exists

- The server already knows: `gameplay_net.record_motion` stamps `ServerMotion::discontinuity_tick`
  (`euc_gameplay_net/src/record.rs`) on a respawn (feet changed across `gameplay.respawn`), on
  `mark_discontinuity` (an authored warp, a placement), and also on moves that are not teleports:
  `MovementMode::External`, a damage impulse, being carried by a kinematic body, a mover's push.
  `ServerMotion` is server-only and never replicated.
- The owner's reconcile (`euc_netcode/src/reconcile.rs`) cannot tell a teleport from a
  misprediction: it rolls back, re-simulates, smooths the correction through `NetVisualOffset`,
  and a move past `netcode.snap_distance_m` is drawn as a snap and judged by the soaks.
- Remote entities carry `NoTickInterpolation` and are drawn by `interp.rs` between buffered states,
  which blend across a respawn; GAME-28's camera cut reads `PreviousTransform::teleport`, which a
  remote entity never has.

## Proposal

### P1. The stamp: `NetTeleport`, a netcode-owned replicated component

```rust
/// euc_netcode: on any networked entity the server may teleport.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[replicated(stream = snapshot, condition = All)]
pub struct NetTeleport {
    /// Teleports so far, wrapping. A change between two states is a teleport between them.
    pub seq: u8,
    /// The server tick of the newest teleport, low 16 bits (NETC-26 places the cut with it).
    pub tick: u16,
}
```

- A sequence, not a flag or an event: a lost packet cannot hide it, since every later state carries
  the changed `seq` (the WP's own reason for preferring a stamp). It rides the snapshot stream, so it
  arrives with the state of the tick it applies to, and the delta is 0 bits while unchanged (TRAN-22).
- Owned by `euc_netcode`, not a `NetPawn` field: reconcile and interpolation are generic over
  components, and vehicles and props can teleport too. Registered by `NetcodePlugin`'s registry
  helper beside the timing report's schema; the replication schema hash moves once.
- Not predicted: it is server-authored only. Reconcile reads it; prediction never writes it.

**Option to rule (O1):** which moves bump `seq`. Recommended: a respawn and an explicit
`mark_teleport` (a new call; `mark_discontinuity` keeps its anti-cheat-only meaning), not the
carried, pushed, impulse or `External` cases, which are continuous motion the client predicts or
smooths today. Alternative: bump it on every `discontinuity_tick` stamp, which would excuse
corrections the soak must keep judging (R108 ruled out excusing corrections by time window; this
would be the same by cause).

### P2. NETC-41: the owner accepts a teleport

- In `reconcile`, per predicted entity with `NetTeleport`: when the server state's `seq` differs from
  the `seq` the client last accepted, the state is a teleport. The client restores that tick,
  writes the server values and re-simulates to the newest tick as for any mismatch, but:
  - it counts no correction, no rollback and no snap (`PredictionStats::teleports` counts it
    instead, and `ReconcileReport::teleported`);
  - it clears the entity's `NetVisualOffset` and snaps its tick interpolation
    (`PreviousTransform::snap`), so the drawn pose cuts (O2);
  - the first compare after it, at the next state, is judged as usual, so the next misprediction is
    still counted (the WP's done-when).
- A teleport state older than the ring or ahead of the newest tick snaps as today, counted as a
  teleport, not a snap.
- The soaks (`euc_verify_bots`) count teleports apart from snaps; their snap row is unchanged.

**Option to rule (O2):** the drawn pose on a teleport. Recommended: snap (cut), as the physics
spec's discontinuity rule and GAME-28's camera do for a local teleport. Alternative: a fade
(a short `NetVisualOffset` blend), which would sweep the pawn across the map, the bug NETC-26
exists to remove for remote entities.

**Test (done-when):** the loopback soak's scenario with the server respawning and teleporting a
predicted pawn under 1% loss: no correction or snap counted for either, `teleports == 2`, and a
scripted misprediction right after still counted. Mutation: the stamp ignored, and the respawn
counts a snap.

### P3. NETC-26: remote entities cut

- `InterpolationBuffer` keeps each state's `NetTeleport::seq` beside its tick (an entity without
  the component reads 0). Sampling between two states whose `seq` differ draws the older state
  until the teleport tick (`tick`, widened against the newer state's tick) and the newer from it,
  never a blend; extrapolation past the older state stops at that tick.
- On the frame the drawn state crosses a teleport, netcode marks the entity: it sets a new
  physics-level `DrawnCut` marker (L2 `euc_physics`, beside `PreviousTransform`), which
  `gameplay.camera` reads beside `PreviousTransform::teleport` (`euc_gameplay/src/plugin.rs:604`),
  so a rig following a remote entity cuts on the same frame. No new crate edge: both already
  depend on `euc_physics`.
- Tests: a remote pawn respawns 30 m away on a lossy link (`tests/interp_followups.rs`): no drawn
  frame lies between the two places, and a lagged rig following it counts one cut on that frame.
  Mutation: `seq` ignored, and a drawn frame lies between.

## Cost

- Wire: 24 bits at spawn per entity with `NetTeleport`, 0 bits a tick when unchanged, one delta on a
  teleport. Schema hash changes once (replication's registry golden is re-pinned).
- CPU and memory: one `u8` compare per reconciled entity and per buffered state.

## Not in scope

- Excusing corrections by cause other than a teleport (O1's alternative).
- `MovementMode::External` hand-offs (vehicles, cinematics): a later WP if they need it.
