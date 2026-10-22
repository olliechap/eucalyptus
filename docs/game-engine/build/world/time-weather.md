# Time and weather build spec (`euc_weather`)

| | |
|---|---|
| Module spec | [world/time-weather.md](../../modules/world/time-weather.md) |
| Crates | `euc_weather` (L3) |
| Level now | S (the P2 wind field stub) |
| Next level | v1 (P4), shelter and seasons (P5), strikes and competitive lock (P6), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `WindField`: base direction and speed, a height profile, deterministic gusts and turbulence;
  `sample` and `sample_batch` are pure functions of position, altitude and game time;
  `WindProfile` from versioned RON; `set_gust_boost`.
- **Missing:** the clock and calendar, sun and moon, weather states and fronts, wetness, snow,
  replication, the agent surface. Settings: 15 keys, none live (there are no wind settings).

All WPs are outlines, to be expanded before P4.

## Work packages

### WTHR-01 Clock, calendar and plugin

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | todo |

**Scope.** Game clock with time scale, calendar and the plugin skeleton. Gate: the wall-time test and
`advance` unit test.

**Spec.** Task slicing step 1.

### WTHR-02 Sun and moon

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | todo |

**Scope.** Celestial positions from date, time and latitude against a NOAA golden table (0.1° sun,
0.5° moon), feeding environment's sky and lighting.

**Spec.** Task slicing step 2.

### WTHR-03 Weather grid and Markov states

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-01 | todo |

**Scope.** `WeatherGrid` regions with Markov transitions and one climate fixture. Gate: dwell time and
bilinear sampling tests.

**Spec.** Task slicing step 3.

### WTHR-04 Fronts and overrides

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | WTHR-03 | todo |

**Scope.** Fronts that move across the grid and the override stack for scripts and missions. Gate:
the rank test; a front leaves the map and despawns.

**Spec.** Task slicing step 4.

### WTHR-05 Wind from the weather state

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04 | todo |

**Scope.** `WindField` driven by regions and fronts, still pure; no clipmap yet. Gate: the purity test.

**Spec.** Task slicing step 5.

### WTHR-06 Snapshot and replication

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04, REPL-02 | todo |

**Scope.** A 1 Hz snapshot encode and decode under its size cap, registered with replication.

**Spec.** Task slicing step 6.

### WTHR-07 Coarse wetness

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-04 | todo |

**Scope.** Per-region wetness that accumulates and dries. Gate: unit tests.

**Spec.** Task slicing step 7.

### WTHR-08 Agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | WTHR-07 | todo |

**Scope.** `env.*` tools including `env.fast_forward`. Gate: fast-forward matches a live run's
`game_seconds`.

**Spec.** Task slicing step 8.

### WTHR-09 Clipmap, shelter, seasons and data layers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | WTHR-08, WPART-10 | todo |

**Scope.** Wetness clipmap, `ShelterMask` so roofs stay dry, seasons, and night and season ids sent
to world partition's data layers.

**Spec.** Task slicing step 9.

### WTHR-10 Lightning strikes and the competitive lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | WTHR-09 | todo |

**Scope.** Replicated `LightningStrike`, `env.competitive_lock` so clients cannot set weather in
competitive sessions, snapshot cost inside the 12 ms tick. Gate: the client-set test.

**Spec.** Task slicing step 10.

### WTHR-11 v3: altitude wind and local sources

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | WTHR-10 | todo |

**Scope.** 10,240-region cap, altitude wind for clouds, local wind sources and channelling.

**Spec.** Evolution path v3.

## Module rules for implementers

1. Weather state is a pure function of seed, clock and overrides; servers own it.
2. Wind sampling stays pure (no hidden state), so every reader agrees.
