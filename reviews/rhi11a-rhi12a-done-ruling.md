# RHI-11a and RHI-12a: may they be marked `done`? (delegated)

| WP | Ruling | Mark `done` now? | Carried to VER-23 | Must be fixed in code | Another read? |
|---|---|---|---|---|---|
| RHI-11a | **APPROVE** | **Yes, with carry**, in the change that marks RHI-10b, 10c and 10d, and only with C1 to C3 | The discrete-GPU run | Nothing | No |
| RHI-12a | **APPROVE** | **Yes, with carry**, in the same change (it depends on RHI-11a) | The discrete-GPU run | Nothing | No |

C1 to C3, below, are documentation only.

**Reviewer.** Decision Maker, delegated, 2026-12-24. Read by **Opus 5.6 (`claude-opus-5-6`)**. The
delegation names Opus 5.5; this session is not that model. The two safety reads were also by Opus 5.6.
This is not a person's review.

**Read at** `main` `142ea5fe1`. The code came in with PR 1159 (`f4447bdf5`); `euc_rhi`,
`euc_rhi_vulkan` and `xtask` have not changed since. That PR changed no `xtask` code, only three
code-pin rows, which already have their own approval.

## Conditions, in the marking change

- **C1. Move an obligation out of RHI-11a.** Its Still open says the engine imports textures that keep
  their contents as `Undefined`, which this backend discards. `reviews/rhi11a-safety-ruling.md` accepted
  that Choice only because RHI-12g stays blocked until every such import is checked. RHI-12g's own text
  does not say so. Add it to RHI-12g's "Before the engine runs on Vulkan" list, with the files:
  `euc_lighting/src/feature.rs`, `euc_env_render/src/feature.rs`, `euc_renderer/src/renderer.rs`.
- **C2. Complete the VER-23 lines.** Both exist, but leave out checks the safety reads asked for:
  - RHI-11a, add: images with compression; a copy from an array into a volume (T1); event reuse; two
    queues of the graphics family once RHI-11b is done (T4); record the GPU, driver and layer version.
  - RHI-12a, add: loads past an edge and at a missing mip; `bindless` and the descriptor pool limit as
    that adapter reports them (S7, S8); and the split-barrier case (T6) on layer 1.4.304 or newer.
- **C3. Status text.** Set both packages to `done`, citing this file, and update their `Provisional on:`
  lines, the summary list at the top of the build spec, the module spec's two "Built" paragraphs and
  `progress.md`.

## Done when

| Asked by both packages | Found |
|---|---|
| `cargo test -p euc_rhi_vulkan -p euc_rhi`, Khronos layer installed and clean | **Met.** In the gate log: Vulkan CTS 300, unit 107, `compute` 21, `vulkan` 21; `euc_rhi` CTS 474, unit 99. None failed or was ignored |
| `xtask ci` | **Met.** The full run passed on `0acf5ab3b`, whose tree (`08375a092`) is `142ea5fe1`'s, with `EUC_REQUIRE_GPU=1` and layer 1.3.275, one test at a time |

This also meets the condition both safety rulings set (the full gate at the merged head, layer clean).
The Vulkan crate's four suites passed again here with the same counts. The build spec gives `euc_rhi`'s
unit tests as 98; they are 99 now.

## RHI-11a

**Goal and scope: met.**

| Step | Where |
|---|---|
| 1. Mapping table as data, with a test of every row | `access_rows`, `state_row`; `every_access_scope_and_state_has_a_row_vulkan_allows` |
| 2. First and last state per list; moves put in front at submit | `plan_moves`, `commit` |
| 3. Precise barriers; splits as events, or one barrier at the end | `issue`, `set_event`, `end_split`; halves in two lists are logged and still right |
| 4. Copies ask only for what they need | `before_uses`; pending uploads and reads keep barriers at their ends |
| 5. A placed texture moves with its aliasing barrier | `aliasing_barrier` |

**Every named test exists and tests what it says**: the CTS's `barriers.rs`; every pair of states with
contents kept; a list recorded before another; a refused submit; an aliasing barrier while the memory
is still read. Synchronisation validation is on in all of them.

**Findings.** T1, T2 and T3 are fixed in the words of the ruling, each with the test it asked for. T4's
`SAFETY` text, Still open line and RHI-11b step are in. T5 and T7 are fixed with tests. T6 is ruled and
is in RHI-12g. T8's notes are in RHI-12a and RHI-12b; its RHI-12g part is C1. T10 was not recorded: see
the follow-ups.

**The mapping table.** The package reserves the row-by-row check for a person. The safety read did it
as a delegated read. I read the table again and agree with every row. A person may still take it back.

## RHI-12a

**Goal and scope: met** for compute, which is all it claims. Views, samplers, shared layouts, pooled
groups, `bind_transient`, background compiles, passes and both dispatches are built. Robust buffer and
image access are required of the adapter and turned on. `naga` is the version already locked.

**Every named test exists**: the four CTS files less their render-pass tests; an in-place write after a
dispatch that reads the buffer; a group destroyed before its submit; many threads asking for one
pipeline.

**Findings.** S1 to S7 are fixed as written, each with its test. S8 is in RHI-12e, S9 and S10 in
RHI-12b, and `robustImageAccess2`, zeroed memory, the indirect limit and T6 in RHI-12g.

**Step 5 differs from its text**: a pass does not clear `ready`. The Choice says why, and the safety
read accepted it.

**One gap, not blocking.** No test in the repository samples a depth texture on this backend, though a
Choice rests on the layout used for it. The CTS tests that do need a render pass. A throwaway test
(`Depth16Unorm`, sampled after barriers to `ShaderRead`, `DepthRead` and `DepthWrite`) gave the right
values with the layer clean.

## Do the tests catch a broken fix?

Each fix was undone in turn in a throwaway worktree.

| Undone | Result |
|---|---|
| T1, T2, T3, T7 | The test written for each fails |
| S1 | Segfault in `tests/compute.rs`, as first reported |
| S2, S6 | The test written for each fails |
| `commit` skipped after a submit | Five tests fail |

S3, S4, S5 and S7 were checked by reading. S5's race has no test, as its ruling allowed. One of these
runs, with tests in parallel, crashed in another way; it did not when run one at a time. `CONTRIBUTING.md`
records that fault in layer 1.3.275.

## Why the hardware checks may be carried

Lavapipe ignores image layouts and has one queue, so it cannot show these faults. No agent can run the
checks. Nothing but tests uses this backend, and `wgpu` stays the default. RHI-10a to RHI-10d were
ruled the same way. The runs must be recorded before `rhi.backend` lets a game use this backend.

## Follow-ups

No new package is needed. Add these to existing ones, in the marking change or later:

- **RHI-11b**: a test of a waiting *read* of a destroyed texture (only a waiting write is covered).
- **RHI-12b**: name `views_samplers.rs` and `pipelines.rs` in its tests, and check that the depth
  sampling tests run on Vulkan.
- **RHI-12c**: name `lifetime.rs`, whose double-destroy tests wait for a timestamp pool.
- **RHI-12g**: measure `bench_barriers` on this backend (target 30 ns a barrier), with a list that
  touches thousands of resources, since `Uses::settle` walks all of them at each conflict (T10).

## Not checked

Any real GPU, a newer layer, Windows, two real queues or families, and a real device loss. The counts of
deliberate breakages the packages claim (nineteen and sixteen) were not redone. The commit RHI-12a's
safety read names (`3c81cf9`) is not in the repository, so I could not compare it with what was merged;
I read S1 to S7 in the merged code instead.
