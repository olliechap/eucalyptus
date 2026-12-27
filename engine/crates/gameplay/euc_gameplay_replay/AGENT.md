# euc_gameplay_replay

The replay viewer (GAME-77): a camera and a time line over a file that `euc_replication`'s
`ReplayPlayer` plays. Spec: `docs/game-engine/modules/gameplay/gameplay-framework.md` (item 25).
Build spec: `docs/game-engine/build/gameplay/gameplay-framework.md`. Guide: `docs/guide/replays.md`.

- L4, client, ships. It depends on `euc_gameplay` (with the camera) and `euc_replication`, never on
  `euc_gameplay_net`, which only its tests use. Neither gameplay crate depends on it.
- `ReplayViewer::ticks` says how many ticks the world runs a frame. That is what a pause, a step and
  a seek are: a still world runs none, and a seek runs `LANDING_TICKS`, since a rider's body and
  seat take a tick more than its vehicle's.
- A seek remakes every entity, so what is followed is kept as a `NetEntity`, never as an `Entity`.
- Each switch between following and flying makes a new camera entity: nothing of the old rig's
  easing is left, and the arbiter counts the one cut.
- Tests: `cargo test -p euc_gameplay_replay`.
