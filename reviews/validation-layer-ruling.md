# Validation layer ruling: agents use the packaged layer

Decision Maker (delegated), 2026-12-23.

1. **RHI-40 Scope 7 stands as a standing rule.** No agent downloads, unpacks or builds a validation
   layer. The recorded reason is a permission refusal, which this ruling cannot lift.
   - Agents use Ubuntu's `vulkan-validationlayers` (1.3.275 on 24.04). The 1.4.304 `.deb` route is not
     approved: fetched by hand, it skips apt's signature check.
   - An agent may use a newer layer that a person or their environment setup installed.
   - If a permission check refuses a step, stop, report it, and don't try another route.
2. **`--test-jobs` is barred on 1.4.304 or later** until one full `xtask ci --test-jobs 4` there ends
   `ci ok` with the usual test counts, no SIGSEGV, and the newer `.so` shown in a test's
   `/proc/<pid>/maps`. Merges run `ci --affected --test-jobs 4` on 1.3.275. A `--test-jobs` run on
   1.4.304 is not merge evidence.
3. **Past checks stand; rerun nothing because of the layer.** How a layer arrived doesn't change what
   the tests showed.
   - 1.4.304 reports errors 1.3.275 misses (it found POST-32), so using 1.3.275 loses some coverage.
   - PR 1147's results stand for the commits they ran on. Its new head needs the normal merge check.
   - The merge thread records how its layer was installed and which `.so` loaded. If it was the old
     one, correct the version claims, including PR 1141's; the passes stand.
4. **The daily full check uses 1.3.275 with `--test-jobs 4`.** `tests serial` on its last line is a
   pass.
5. **The Miri fix (KERN-55) is accepted at `review`.** 64 KiB is 512 jobs, two arena chunks, so growth
   past one chunk is still covered, and native tests keep 16 MiB. Conditions: the whole Miri step and
   the native `euc_kernel` tests pass, and the WP records both times.

**Verified**

- `rhi40-fix-ruling.md` is not on main or any branch.
- PR 1070 says a setup script installed 1.4.304 for fresh sessions, with its manifest in `/etc` and its
  library in `/opt/vulkan`.
- The merge gate's logs of 2026-12-23 show 1.4.304 in `/usr/share` with a bare library name, a
  different layout. They contain no SIGSEGV or VUID, and end `ci ok`.
- PR 1145's log shows 1.3.275.

**Not established**

- How the later containers, including PR 1147's, got 1.4.304, and whether a permission check allowed it.
- Which `.so` the merge gate loaded.
- What exactly the original refusal covered.
