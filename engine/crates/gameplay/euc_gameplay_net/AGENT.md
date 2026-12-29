# euc_gameplay_net

Gameplay's networked declarations: wire mirrors of pawn and aim state (GAME-13) and of weapons'
fire state (GAME-38), and one registration that runs movement's and the weapons' steps on the
server and in each client's prediction, with prediction keys for a client's cosmetic fire. Spec:
`docs/game-engine/modules/gameplay/gameplay-framework.md` (Crate(s), Implementation status).
Build spec: `docs/game-engine/build/gameplay/gameplay-framework.md` (GAME-13, GAME-38, GAME-39).
Ruling: `reviews/game13-expansion-review.md` in the project files.

- L4, shared, ships. It depends on `euc_gameplay` and `euc_gameplay_weapons` as peers and down on netcode, replication,
  transport, physics and input. `euc_gameplay`, `euc_gameplay_weapons` and `euc_gameplay_camera`
  never depend on it, and it never depends on the camera crate.
- On a networked pawn the mirrors are the state; gameplay's components are caches. A field that
  gates a branch is lossless; only pose and speed are quantised, for clients that do not own the
  pawn. Quantised mirrors are `owner_exact` and store exact values (REPL-25).
- No world-local handle or `Entity` goes on the wire.
- A client never applies damage, reserve or inventory changes; its fire effects play only on a
  tick's first prediction and are confirmed or cancelled by key (`PredictedEffects`).
- Weather (WTHR-06, `src/weather.rs`): the server sends chains, never looks, so a client's grid takes
  the server's own decisions. Whatever changes a chain other than time must mark its region touched in
  `euc_weather`. Numbers a chain depends on go as raw bits. Ruling: `reviews/next2-ruling.md`.
- Recording without a network (GAME-79, `src/session_record.rs`): it reads the game and writes only components
  that no system of the game reads. A new mirror goes there only if the viewer shows it.
- Tests: `cargo test -p euc_gameplay_net` (`tests/pawn.rs` and `tests/fire.rs` run a server and
  clients on the kernel plugins over the loopback link, with the scene in `tests/common`).
