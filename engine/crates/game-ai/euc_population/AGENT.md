# euc_population

Population for the living city: profiles, districts and the density field (POP-01), streamed
district and capacity payloads (POP-10), the virtual agent store and its coarse simulation
(POP-03), tiers and the plugin (POP-04), and later traffic, density spawning, pedestrians
and dispatch. Spec:
`docs/game-engine/modules/game-ai/population.md`. Build spec:
`docs/game-engine/build/game-ai/population.md`.

- L3, shared, ships: a dedicated server links it (`xtask check-server`). It depends on
  `euc_world` (leaf cells, the grid) and `euc_weather` (`WorldClock`, `WeatherKind`, `Curve24h`)
  and `euc_nav` (the lane graph virtual agents route on) through peer edges in
  `engine/layers.ron`, and never on rendering, audio or navigation's bake. It does not
  pathfind: routes come from navigation through a `CoarseRouter`.
- Fidelity tiers, distances from the nearest streaming source (P7 counts, pedestrians / vehicles):

  | Tier | Distance | Representation | P7 counts |
  |---|---|---|---|
  | Active | 0–50 m | entity, full brain | ~300 / 150 |
  | Reduced | 50–150 m | entity, reduced brain | ~700 / 300 |
  | Minimal | 150–400 m | entity, scripted motion | ~1,000 / 350 |
  | Virtual (near) | 400 m–1.5 km | record, 1 Hz | ~20k |
  | Virtual (far) | beyond | record, 0.1 Hz | ~100k+ |

- Virtual agents never replicate and never get a `Brain`. The `VirtualSim` steps only
  `PopTier::Virtual` records; per-agent randomness is an `Rng` stream from the agent's seed and
  errand cursor, writes happen in id order, so the result does not depend on worker count
  (`tests/virtual_sim.rs`, the gate). Spawned members replicate like any
  entity; their tier is a relevancy hint.
- Deterministic from seed and clock: `BTreeMap` and sorted vectors only, no wall clock, no
  unseeded RNG. The per-tick density path does not allocate once warm
  (`tests/density_alloc.rs`), nor does a warm virtual step (`tests/virtual_alloc.rs`).
- Live members carry `PopulationMember` and `MemberPose`; a game gives them a body through
  `MemberHooks`. Promotion happens only out of every source's view and demotion never in view
  (`tests/tiers.rs`); a member keeps its `AgentId` and seed for life.
- Settings stay in `population.settings.ron`; the plugin reads nine of them (POP-04).
- Tests: `cargo test -p euc_population` (the density gate is `tests/density.rs`).
