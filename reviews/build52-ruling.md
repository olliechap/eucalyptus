# BUILD-52: physics tests that run faster in debug

Decision Maker, 2026-12-29, delegated; not the owner's. It read the change and ran nothing; the times are the implementer's. **Approved**, when the whole merge check passes with it, no golden changes and it is shorter.

- *What it does.* Debug builds compile `euc_physics`, `euc_vehicles`, `rapier3d` and `parry3d` at level 2. Debug assertions and overflow checks stay on, and tests say so. `pursuit_box` takes about 6 CPU minutes a step, for about 80.
- *Same results.* The goldens of physics and vehicles hold on both steps, and release builds have always had to match them. `xtask determinism` compares release builds only and is no evidence here. The goldens of the other crates run in the merge check. One that moves is not recorded again: it comes back.
- *Not tested unoptimised any more*, in the merge check and the daily one: accepted. Both engine crates forbid unsafe code. A game's debug build does run them unoptimised, since profiles do not pass to a game, so BUILD-53 adds a run at night.
- *What it costs.* A build after a change to `euc_physics` takes about 140 s of CPU more. `CONTRIBUTING.md` says how to turn it off for one run.
- *Is it faster as a whole?* Measured by the merge check that it goes in with: the Rapier step (73 minutes before) and the part with physics and vehicles (110), with what the builds cost more. If that is not shorter, it does not go in.

No other crate, level or key is added to the profile without a ruling. A person marks it `done`.

## `euc_math` was taken out after the ruling

The change that was ruled on had `euc_math` in it too. One of its tests then failed, `from_euler_keeps_the_old_script_bits_outside_strict_mode`: for a NaN angle the sign bits of the NaNs differ from the old formula's. It fails in release builds in the same way. Without the crate the tests are nearly as fast, so it stays unoptimised, and the test is unchanged.

## Measured

The merge check at 0aaf8d02d, 2026-12-29, from an empty debug folder, 4 programs at once and nothing beside them:

| Part | Before | With BUILD-52 |
|---|---|---|
| Physics and vehicles (19 crates) | 68 minutes, about 3 of them builds from a warm folder | 18 min 18 s, 6 min 16 s of them builds |
| Rapier step (91 programs) | 73 minutes | 22 min 6 s, 4 min 39 s of them builds |

The 110 minutes above had rendering tests in them; 68 is the figure to compare with.
