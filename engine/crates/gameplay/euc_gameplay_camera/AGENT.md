# euc_gameplay_camera

Camera rigs for the gameplay module (GAME-12): third person with an over-the-shoulder aiming rig,
and first person. Spec: `docs/game-engine/modules/gameplay/gameplay-framework.md` (Crate(s),
Implementation status, item 25). Build spec: `docs/game-engine/build/gameplay/gameplay-framework.md`.

- L4, shared, ships. It depends on `euc_ecs`, `euc_math` and `euc_physics`, and never on
  `euc_gameplay`: rigs take plain inputs (feet, look, crouch, aim), so spectator, replay and photo
  cameras work without pawns. `euc_gameplay` runs the rigs on its pawns in `gameplay.camera` and
  re-exports the types.
- The view is presentation only. Nothing authoritative reads `CameraView`; weapons aim from the
  pawn's look (`aim_of`).
- Settings stay in `gameplay-framework.settings.ron`.
- Tests: `cargo test -p euc_gameplay_camera` (goldens per mode in `tests/rig.rs`) and the camera
  tests in `euc_gameplay/tests/framework.rs`.
- The active view (GAME-23) is `src/view.rs`: the choice on the tick is deterministic (candidates
  and `dt` only); the blend is evaluated at the drawn time. Cuts are counts, after REND-28.
  Tests: `tests/view.rs` here and `euc_gameplay/tests/view.rs`.
- The camera that flies (GAME-75) is `src/free.rs`, tests in `tests/free.rs`. Every move is a sweep;
  only the way out of a contact is not, in pieces of a quarter of its radius behind a ray. Photo
  mode itself is `euc_gameplay/src/photo.rs`.
