# VEH-19 Kerbs and landings damage wheels: code review for `done`

Decision Maker (delegated), 2026-12-25, on `1869ecb7c`: **approved with four required fixes**. `done` "without coming back,
once R1 to R4 are in, R1's sweep passes with no miss at 60 Hz, and the affected gate passes on the merged tree. If R1's sweep
needs exceptions, it comes back."

**Answers.**
1. The speed of the blow instead of its impulse: accepted. Health still goes through `hurt`, as for impacts.
2. Full vehicles only: accepted; the scope allowed it.
3. Adding two ticks of a climb: accepted. The phase still decides for slower or lower kerbs (R3).
4. `closing_mps` and `stops_mps` move nothing: true. Neither reaches an impulse or a carried state.
5. The example's figures: accepted as tuning. Optional: a 15 cm kerb can burst a tyre at 6 m/s, which is harsh.

| | Required | What was done |
|---|---|---|
| R1 | The hardest landings were missed when the chassis struck in the same tick: 96 of 360 drops | A wheel was put somewhere only if it went faster, or faster down, than it moved at either end of the step. `the_hardest_landings_burst_every_tyre`: 360 drops, no miss and no exceptions; a car lowered by 0.2 m, standing and at 30 m/s, and a repair take nothing |
| R2 | No test of a `Wheel` component, nor of the scale | `what_a_landing_takes_is_scaled`: both, at 0, 0.5 and 1 |
| R3 | Record the limits by speed and by tick rate, measured after R1 | In the build spec, "Still open" |
| R4 | `progress.md` and the setting's help named only crashes | Both |
