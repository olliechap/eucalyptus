# Environment build spec (`euc_env_render`)

| | |
|---|---|
| Module spec | [rendering/environment.md](../../modules/rendering/environment.md) |
| Crates | `euc_env_render` (L3); `euc_env_water` and `euc_env_render_cook` are specified, not built |
| Level now | P2 stub: analytic sky, height fog, wind volume |
| Next level | settings (M1), v1 sky, clouds, fog and water queries (P4), v2 water and rain (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `EnvironmentFeature` draws the analytic sky and height fog in `env.sky_fog`, matched to lighting's
  sky light (`SkyBrightness`, `Hemispheres`); CPU references `sky_radiance`, `fog_amount_ray`,
  `composite`; `WindVolume` on the CPU from `euc_weather` and on the GPU as `WindTexture`; the
  feature reads `r.env.fog_far_m`, `r.env.competitive_max_extinction` and the fog views of
  `r.env.debug_view` (ENV-01).
- **Missing:** Hillaire sky LUTs, aerial perspective, moon and stars, sky capture, volumetric clouds
  and fog, water and `WaterQuery`, weather surface effects, `env_wind()` in shaders, the rest
  of the `r.env.*` surface. Settings: 14 keys, 2 live.

## Work packages

### ENV-01 Read the sky and fog settings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | review |

**Goal.** The `r.env.*` keys that the analytic sky and height fog can honour are read and live, and
the wind volume uploads as a GPU texture for VFX and foliage.

**Tests.** Settings tests; `wind_volume_texture_matches_cpu`.

**Done when.** `cargo test -p euc_env_render`; `cargo run -p xtask -- check-settings`; `cargo run -p xtask -- ci`.

**Review.** Keys for unbuilt features stay without `live`.

### ENV-02 Water surface queries

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | MATH-05 | todo |

**Scope.** `euc_env_water` (server-safe, no renderer): `WaterQuery` with flat lakes, Gerstner swell,
then a CPU FFT cascade. First, because vehicles' boats depend on it. Gate: determinism and perf.

**Spec.** Task slicing step 1.

### ENV-03 Atmosphere LUTs, sky and aerial perspective

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | WTHR-02 | todo |

**Scope.** Hillaire sky with transmittance and multi-scattering LUTs, aerial perspective, moon and
stars from time and weather. Gate: sky goldens.

**Spec.** Task slicing step 2.

### ENV-04 Sky light capture

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | ENV-03 | todo |

**Scope.** Sky SH and cubemap capture feeding lighting's `SkyLight`. Gate: integration test.

**Spec.** Task slicing step 3.

### ENV-05 Volumetric fog and dust

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ENV-03 | todo |

**Scope.** Froxel fog on lighting's clusters, dust from weather. Gate: leaking test, budgets.

**Spec.** Task slicing step 4.

### ENV-06 Clouds v1 and cloud shadows

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | ENV-03, WTHR-04 | todo |

**Scope.** One or two cloud layers with coverage from weather, then cloud shadows. Gate: goldens,
temporal stability.

**Spec.** Task slicing step 5.

### ENV-07 Ocean

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-02 | todo |

**Scope.** GPU FFT ocean on a projected grid, with shading. Gate: GPU and CPU agree.

**Spec.** Task slicing step 6.

### ENV-08 Rivers and lakes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | ENV-07 | todo |

**Scope.** Flow maps (cook processor and runtime). Gate: goldens, boat drift test.

**Spec.** Task slicing step 7.

### ENV-09 Wetness, puddles and snow

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | WTHR-09, MAT-10 | todo |

**Scope.** Surface shader functions with materials. Gate: the city rain golden.

**Spec.** Task slicing step 8.

### ENV-10 Deterministic FFT, ripples, underwater and caustics

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | L | ENV-08 | todo |

**Scope.** In-house deterministic CPU FFT for networked boats; wakes, underwater, caustics, a third
cloud layer.

**Spec.** Task slicing step 9; Evolution path v2.

### ENV-11 v3: spectral sky and storm systems

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | ENV-10 | todo |

**Scope.** Spectral sky, storm-scale clouds, shoreline waves, rivers at gameplay level.

**Spec.** Evolution path v3.

## Module rules for implementers

1. `euc_env_water` builds for servers: no renderer or GPU dependency.
2. Water queries are deterministic; boats agree on client and server.
3. Every GPU environment pass has a CPU reference.
