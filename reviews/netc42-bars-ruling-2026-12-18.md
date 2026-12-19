# PR #1098 (NETC-42): led remote proxies against the 2026-12-15 bars

Decision Maker, acting for the owner under his standing delegation, 2026-12-18.
PR head `20d84e49`, base `main` at `894bac6b`. The PR does not merge cleanly: `progress.md` row 40
conflicts. The full gate has not been run on this head.

## Ruling: MERGE WITH CHANGES

The owner has already ruled. On 2026-12-16, Ollie chose **"Ship (a) as built"** on the decision
card in the P4 thread (`cmsg_01Kt3dtgnBRTShQ7WAzorLrEWjLEy1XCSsbZHxGriZ4SUG`, option 0). That
choice keeps the led proxies on, with the stop at the client's own characters. The other options
were "Ship statics-only lead" and "Hold, ask the Architect". The PR branch records the choice
(commit `02c72795`). The 2026-12-18 merge session held the PR because it asked for a person's or
a Decision Maker's ruling and did not see that card. This file is that ruling. It confirms the
owner's choice and does not reopen it. It also sets the changes listed below, which the PR needs
before it merges.

The bars of the 2026-12-15 ruling (`reviews/p4-architect-questions-2026-12-15-ruling.md`) are
not lowered or waived. The bars (a) misses become a new WP, NETC-58, with the real-socket soak
that NETC-42's Done-when asks for. Shipping (a) is safe now for these reasons:

- It meets four of the six bars: parity (0.5 mm against 1 cm), total corrections (−35% against
  at most +10%), none over 2.0 m, and anti-cheat movement findings unchanged at 0.
- It is the only mode that also holds the head-on test (0.066 m, against 0.803 m statics-only).
- It changes no wire format, setting, drawn pose or hit registration, so it can be backed out.
  The comparator modes already exist behind `faults::set_proxy_lead`, so moving the default is
  a one-line change.

## Q1. Merge as is, merge with changes, or hold? Merge with changes.

The changes are listed under "Changes before merge". None of them touches code. They resolve the
conflict, record this ruling where the WP and the module spec still say a ruling is open, file
NETC-58, and run the full gate.

## Q2. Is the stop at the client's own characters accepted? Yes.

The 2026-12-15 ruling says "sweep it against statics". It does not forbid stopping a proxy at the
client's own pawn, and the owner's card chose "as built" over "statics-only" with this
difference spelled out. The stop has a good reason:

- A proxy run on by up to 200 ms walks into the predicted pawn and pushes it back by 0.80 m
  head-on.
- The server never does this. It steps pawns in order, and each one stops at the others.

The stop stays inside what the ruling allows. It changes only the collision proxy in the
predicted step and in re-simulation, never the drawn pose or hit-reg, and it is not soft
contact: the proxy is stopped short by the skin, which the controller already keeps.

The cost: on the one soak seed, statics-only did slightly better on the class (−47%, largest
1.287 m, against −39% and 1.375 m). NETC-58 measures both forms on every seed. The stop stays
unless the stopped form is worse on the class over three seeds and statics-only also passes the
head-on test.

## Q3. The `pending_max` raise, 195 → 197. Approved.

The two new rows, `Prediction.lead_stops` and `Prediction::lead_stops_at`, are exactly the kind
of hook already listed under `pending: SCRIPT-32b` (`Prediction.samplers`, `add_system` and the
others). Main has exactly 195 pending rows, and the PR adds exactly two. The allow file's header
asks for a raise in review, and this ruling is that review. `ProxyLead::forward` as `call-only`
is also approved. When the merging agent brings in main, it sets `pending_max` to main's pending
count + 2, not to a figure above that.

## Q4. Status and follow-up

**NETC-42 stays at `review`.** It does not go back to in progress, and it must not be marked
`done`, which a person does. Its Done-when asks for "the gate soak and the real-socket soak with
the largest correction from this cause measured before and after". Only the gate soak has been
run. The real-socket soak moves to NETC-58, so NETC-42 can be marked done on what it built.

A person reviewing NETC-42 should know about one point the decision card's "not a regression"
did not cover. In (a), corrections of 0.25 m or more *outside* the class rise from 1,012 to 2,466,
and the total of 0.25 m or more rises 47% (2,155 to 3,160). The largest correction overall is
1.538 m against main's 1.496 m. The total correction count falls by more, and the median falls,
but the larger corrections that players notice rise on this seed. NETC-58 looks into this first.

**File NETC-58** in `docs/game-engine/build/networking/prediction-lag-compensation.md`, after
NETC-57, with this text:

```markdown
### NETC-58 Led proxies: the bars NETC-42 missed

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | NETC-42 | todo |

**Goal.** Filed by `reviews/netc42-bars-ruling-2026-12-18.md`. NETC-42 shipped option (a) of
the 2026-12-15 ruling on one gate-soak seed that missed two of its bars: the largest NETC-42
class correction was 1.375 m against at most 0.75 m, and class corrections of 0.25 m or more
fell 39% where the bar is halved. Corrections of 0.25 m or more outside the class rose from
1,012 to 2,466. This WP measures (a) properly, finds where those corrections come from, and
tunes (a) until it meets the bars or comes back with figures for a ruling.

**Scope.**
- Gate soak (600 s, 16 clients, 100 ms, 1% loss, release) on seeds 1, 2 and 3 for main
  (`Newest`), (a) `Led`, (c) `Out` and `LedStaticsOnly`. Logs go in `ci-logs/netc58/`.
- The real-socket (UDP) soak, carried from NETC-42's Done-when: 600 s on a build of main from
  before NETC-42, and on (a), on the same host. It needs no `test-net` comparator.
- Trace the largest class correction (seed 1: client 14, frame 106, in both the smoke run and
  the full run), and sort the corrections of 0.25 m or more outside the class by cause.
- Tune within the ruling. Options: the lead cap (try 100 ms and 150 ms against 200 ms), leading
  only proxies within reach of an owned pawn, or a change to the class's 5 cm and 10 cm
  thresholds if the trace shows they misclassify. A constant changed here stays a named
  constant, not a setting.
- No client-only soft contact: that belongs to PHYS-37, with parity.

**Done when.** On all three seeds and on the UDP soak, (a) as tuned meets every 2026-12-15 bar:
- the largest class correction is at most 0.75 m;
- class corrections of 0.25 m or more are halved against main;
- total corrections rise by at most 10%;
- no correction is over 2.0 m;
- movement findings are unchanged;
- parity is under 1 cm.

Corrections of 0.25 m or more overall must also not rise against main. If no tuning meets
these, the WP goes to review with the three-seed table for a ruling between (a) as built,
statics-only, a default of `Newest`, or PHYS-37. If (a) has more corrections of 0.25 m or more
overall than main on two seeds or more, the WP says so first. `cargo run -p xtask -- ci`.

**Review.** A prediction change: networking code gets a person's review.
```

## Changes before merge (for the merging agent, on `claude/netc-42`)

1. Merge `origin/main` into the branch. Resolve the `progress.md` row 40 conflict by keeping
   main's text and putting back the PR's one change to that row.
2. Count the `pending: SCRIPT-32b` rows in `engine/ci/code-pins/allow.ron` after the merge.
   Set `pending_max` to that count. It is 197 if main is still at 195.
3. In the NETC-42 entry of `docs/game-engine/build/networking/prediction-lag-compensation.md`:
   - Replace the paragraph that starts `**Ruling (Ollie, 2026-12-16).**` with:
     `**Ruling (Ollie, 2026-12-16; recorded in reviews/netc42-bars-ruling-2026-12-18.md).** Ship (a) as built, with the stop at the client's own characters, on the figures above. The class-largest and halving bars are not met and move to NETC-58, with the real-socket soak.`
   - Replace the `**For a person.**` paragraph with:
     `**For a person.** A prediction change: networking code gets a person's review. The Decision Maker approved the code pins' pending_max raise (195 to 197) in the same ruling. Corrections of 0.25 m or more outside the class rise on seed 1 (1,012 to 2,466); NETC-58 looks into this first.`
   - Leave the status at `review`.
4. Add NETC-58 (the text above) after NETC-57 in the same build spec.
5. In `docs/game-engine/modules/networking/prediction-lag-compensation.md`, in the
   `**Led remote proxies (NETC-42, review).**` paragraph, replace `The figures and the question
   are in the build spec's NETC-42.` with `Shipped on these figures by the 2026-12-16 ruling
   (reviews/netc42-bars-ruling-2026-12-18.md); the unmet bars and the real-socket soak are
   NETC-58.`
6. Add this file, `reviews/netc42-bars-ruling-2026-12-18.md`, to the branch.
7. Update the PR description: remove "Ruling needed" and link this file.
8. Run `cargo run -p xtask -- check-plan`, `check-code-pins`, then the full
   `cargo run -p xtask -- ci` on the merged head. Merge only if it is green. Record any step
   that cannot run here (for example deny, or the GPU and browser steps) in the PR, as other
   PRs have.
