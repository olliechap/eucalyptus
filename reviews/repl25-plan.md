# REPL-25: owner precision profile (plan)

| | |
|---|---|
| WP | REPL-25 (owner precision profile) |
| Status | Plan for a person's review before code. The WP has no plan gate, but it is sized S and the code it needs is not: it changes the state history, the send path, the client's decode and gameplay's mirrors, and re-pins every wire digest. |
| Checked against | `main` at 22d5082 |

## What exists

- `StateHistory` (`euc_replication/src/history.rs`) keeps each entity's encoded states once for
  every client, and `send_deltas` encodes a delta against whichever tick a client acknowledged.
  There is one encoding per component and tick.
- Owned entities go to their owner every tick (REPL-24).
- Predicted fields are quantised by their `#[net(range, bits)]` attributes. `euc_gameplay_net`
  stores its pawn mirrors on that grid (`on_grid`, GAME-13's interim fix), and the server's motion
  record reads feet from the gridded mirror (ACHT-11's note).

## Proposal

1. **Which components.** A component opts in with a replication key, `#[replicated(owner_exact)]`,
   which `derive(PredictedComponent)` requires for a component with quantised fields (so every
   predicted, quantised component takes it; `NetPawn` and `NetAimStance` today). It is a
   `ReplicatedDesc` field, so it enters the schema hash. (A `profile` string was the other choice;
   profiles are meant to be per distance and per class, and this is per client by ownership, so a
   key of its own keeps the two apart.)
2. **The exact codec.** `derive(NetCodec)` also writes `encode_exact` and `decode_exact`: every
   quantised float as its 32 raw bits (an `f64` as 64), everything else as today. A component
   without quantised fields has the same bytes either way and keeps one encoding.
3. **The history.** For an `owner_exact` component on an entity with an owner, the server records a
   second encoding per tick, the exact one, in a second `StateHistory` used only by that entity's
   owner. Memory: one extra history for owned entities only (16 to 150 pawns). An owner change
   starts the new owner from full exact state (no exact baseline in its ring).
4. **The send path.** `send_deltas` and the full-state path pick the exact history for the owner
   and the shared one for everyone else; serialise-once is kept for the shared encoding.
5. **The client.** The owned bit already rides each entry (REPL-24): for an `owner_exact`
   component on an owned entity the client decodes with `decode_exact`. A predicted entity the
   client does not own yet still gets quantised values, and NETC-12's tolerance rules still apply
   to it (the WP's note); owned, the derive's per-field tolerances may go below the codec step.
6. **Gameplay.** `on_grid`, `keep_outside` and the range constants go from `mirror.rs`;
   `NetPawn::capture` stores exact values. GAME-13's tests still show no rollbacks on a clean link.
   `record_motion` keeps reading the mirror, now exact (the ACHT-11 note's condition).

## Review condition

No exact value reaches a client that does not own the entity: a test with two clients checks the
non-owner's bytes match the quantised codec bit for bit, every tick, through an owner change.

## Tests

- An owned `NetPawn` round-trips bit-exact to its owner and quantised to the other client.
- An owner change: the new owner's first state is full and exact; the old owner gets quantised values.
- Wire digests (REPL-21's byte pin, the delta-bits test, the registry golden) re-pinned on purpose,
  old values in comments.
- `tests/alloc.rs` still counts 0 on the steady send.

## Cost

Owner bandwidth: a moving pawn's owner gets 3 × 32 position bits for 3 × 21 (about 4 bytes a tick
more for `NetPawn` deltas while moving). Other clients unchanged.
