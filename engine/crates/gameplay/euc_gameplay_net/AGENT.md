# euc_gameplay_net

Gameplay's networked declarations (GAME-13): wire mirrors of pawn and aim state, and one
registration that runs movement's step on the server and in each client's prediction. Spec:
`docs/game-engine/modules/gameplay/gameplay-framework.md` (Crate(s), Implementation status).
Build spec: `docs/game-engine/build/gameplay/gameplay-framework.md` (GAME-13, GAME-38, GAME-39).
Ruling: `reviews/game13-expansion-review.md` in the project files.

- L4, shared, ships. It depends on `euc_gameplay` as a peer and down on netcode, replication,
  transport, physics and input. `euc_gameplay`, `euc_gameplay_weapons` and `euc_gameplay_camera`
  never depend on it, and it never depends on the camera crate.
- On a networked pawn the mirrors are the state; gameplay's components are caches. A field that
  gates a branch is lossless; only pose and speed are quantised, and quantised mirrors are stored
  on their codec grid (`on_grid`).
- No world-local handle or `Entity` goes on the wire.
- Tests: `cargo test -p euc_gameplay_net` (`tests/pawn.rs` runs a server and clients on the
  kernel plugins over the loopback link).
