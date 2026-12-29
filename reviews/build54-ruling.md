# BUILD-54: traffic tests that run faster in debug (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `833e6798` and `9bda0cc0` on `congestion` in `wpart45`,
`reviews/build52-ruling.md`, `xtask/src/affected.rs`, `xtask/src/physics_step.rs`. Nothing was built or run. The figures
are the coordinator's.

**Ruling: approved, for `euc_population` and `euc_nav`, both at level 2, on the terms of BUILD-52: the whole merge check
passes with it, no golden or hash changes, and the traffic part is shorter. One figure in three texts must be put right
first (below). The six packages may go into one PR after 1216, as one merge commit.**

## Why, and why both

- *Same terms as physics.* Both crates forbid unsafe code. Only `opt-level` is set, so debug assertions and overflow
  checks stay on; `what_debug_builds_optimise_keeps_its_checks` holds that for every crate in the list, and each crate
  has its own test. The unoptimised run at night is in BUILD-53's text now. Until that is built, nobody runs these tests
  unoptimised: accepted, as for physics.
- *`euc_population`* gives the most: 366 s to 85 s in the one test.
- *`euc_nav`* gives a fifth more, 85 s to 68 s, and its own tests gain too. It is no crate that everybody waits for:
  nine others name it, none of them low in the tree. The build of 60 s in place of 13 is measured with both; how much
  of it is `euc_nav`'s share is not measured. It is paid once a check and won back by one test.
- *Not further.* `euc_math`, `euc_ecs` and `euc_kernel` stay out. No other crate, level or key without a ruling.
- *If a golden or hash moves*, or a test fails as `from_euler` did for `euc_math`: do not record it again and do not
  change the test. Take the crate it lies in out of the list, and tell me.

## To put right first

`engine/Cargo.toml` says "twelve times" and the module spec "a thirteenth of the time". That sets 27 minutes in a
merge check, beside other programs, against 2 minutes with the machine to itself. The one like-for-like measurement is
366 s to 68 s, and 633 s of CPU to 120: **about a fifth**. Write that in both. In the build spec, say beside "`trips`
2 min 4 s, `traffic` 48 s" that these ran alone and the 27 and 20 minutes did not. After the merge check, add its
times for the same two programs: that is the comparison that counts.

## One PR for POP-25, PROC-32, POP-31, NAV-28, POP-20 and BUILD-54

**Yes.** This replaces "NAV-28, a PR of its own" in `reviews/pop20-nav28-ruling.md`.
- They stand on each other in this order, so one check of the last tree looks at what will be on main. I wanted NAV-28
  apart so that a fault in routes could be found and taken back by itself; commits of its own do that.
- BUILD-54 changes `[profile]`, and for that `--affected` picks every crate. The check is then a full one whatever else
  is in the PR, so parting it saves nothing.

Terms:
1. A merge commit, not a squash. Each package keeps its commits, with its id in the title, none mixed with another's.
2. Wait for 1216 and take `origin/main` in before the check. Leave 1216 alone while it is being checked.
3. The check runs on the tree that is merged. If something fails, the fix is a commit under that package's id, and
   what the fix can reach is run again.
4. If one package cannot be mended within the day, it and those on top of it wait, and the ones below go in.
5. The PR's text lists the six with their reviews. Each stays at `review`; a person sets `done`.

This says how the work is parcelled. Who may merge, and when, stays as it is for you now.

## POP-20, R1 to R3

Right as done. 30 s fails in two seeds (0.69 and 0.68), 20 s passes in all three, and the shares and trips are over the
bounds. `what_a_lane_costs`, the limit of 151 and the texts agree with it. "Off" is within 5 % in the three benches, and
quicker in the first. Nothing more from me.

## Not checked

That the hashes and goldens are the same in the optimised debug build: the merge check shows it. How long the check
takes as a whole with this.
