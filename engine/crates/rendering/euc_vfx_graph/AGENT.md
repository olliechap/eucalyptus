# euc_vfx_graph

The VFX graph model (VFX-03): emitters with stages (Spawn, Init, Update, Render), modules as typed
nodes, user parameters, and the `.mvfx` formats (version 1 module lists, version 2 graphs). Spec:
`docs/game-engine/modules/rendering/vfx.md` (Crate(s), What to build item 1, Implementation
status). Build spec: `docs/game-engine/build/rendering/vfx.md`. Review:
`/mnt/project-files/reviews/p3a-layer-map-vfx-geom.md` (VFX-03).

- L3, shared, ships, GPU-free. Normal dependencies stay L0 and L1 engine crates plus `serde`,
  `ron` and `thiserror`: never `euc_rhi`, `euc_renderer`, `euc_materials` or `euc_vfx`. `euc_vfx`
  depends on this crate as a peer, never the reverse.
- The graph emits data and, from VFX-04, shader source only. Compiling source to bytecode stays in
  `euc_vfx` or a cook processor; an edge to materials or the shader compiler needs its own review.
- Determinism lints are on: output must be byte-identical run to run (`compile_is_deterministic`).
- Settings stay in `vfx.settings.ron`.
- Tests: `cargo test -p euc_vfx_graph` (`tests/graph.rs`) and `cargo test -p euc_vfx`.
