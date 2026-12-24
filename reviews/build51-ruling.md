# BUILD-51 ruling: `--test-jobs 4` and the smaller check per merge

Decision Maker (delegated), 2026-12-23. The policy itself is Ollie's choice of the same day: "Daily
full, smaller check per merge". This ruling covers how it is done.

1. **`--test-jobs 4` is approved for merges and the daily run.**
   - Two test programs that build `script_fixture_plugin` into one folder must take turns first.
   - Evidence: a whole-suite run at four at once with no failed program, then one full
     `xtask ci --test-jobs 4` on the final commit that ends `ci ok`, with the counts of a run one at
     a time.
   - It covers the serial mode of validation layers older than 1.4.304. It is barred
     on 1.4.304 or later until the evidence in `reviews/validation-layer-ruling.md` item 2 is on file.
   - A test that fails keeps the run failed. Rerun its program alone at the same commit. If it fails
     alone, it is a real failure. If it passes alone, file it, then fix the test or make it run alone.
     Never widen a limit, ignore the test or retry silently. Until then, merge only on a run without
     `--test-jobs`.
   - Never record baselines from these runs.
2. **The affected rules are sound enough** once a path reaches every member whose folder holds it, and
   the crates whose tests build the fixture plugin are listed. The daily run may catch the rest: files
   read at run time through another crate's library, paths built from constants or macros, features
   that differ between `-p` and whole-workspace builds, and merges that break only together. The daily
   run must exist before the per-merge rule takes effect.
3. **Full check before merging** for the toolchain, `engine/.cargo`, the workspace manifest beyond its
   dependencies and members, and the files that decide what is checked. `affected.rs` does this.
4. **Sign-off:** none beyond Ollie's choice and this ruling, since `engine/ci` does not change. A later
   edit there needs the qa-lead. A person marks BUILD-51 `done`.
