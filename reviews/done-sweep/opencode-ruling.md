# Done-sweep ruling: the opencode WPs BUILD-31, PLAT-25 and PLAT-27

Decision Maker's delegated review, 2026-12-08. The senior reviewer wrote it.

## Scope

- **The WPs.** BUILD-31, PLAT-25 and PLAT-27. `batch45.md`:10 left them out as "opencode commits
  waiting for a retro-review, batch30-ruling".
- **The commits.** Each was built by one direct commit to main with "Harness: opencode", no PR
  and no review at merge:

  | WP | Commit |
  |---|---|
  | BUILD-31 | 6c0e73967 |
  | PLAT-25 | 4f0a6188b |
  | PLAT-27 | 82285123f |

  `reviews/direct-commits.ron` lists all three with `review: None`. At that setting
  `check-provenance` stops a done sweep from marking them (base ci L23395 to L23404).
- **Records.** There is no `reviews/done-sweep/<WP>.md` record for these WPs. The record is
  this ruling together with the three retro-reviews.

## Authority

- Ollie delegated person checks to this review, except his own: photosensitivity and the owner
  signature. None of the checks here is one of his own.
- No Open section is marked Decided.
- No golden, protected path or licence decision is involved.
- This ruling does not edit the repo.

## Result

| # | WP | Verdict |
|---|---|---|
| 1 | BUILD-31 | MARK |
| 2 | PLAT-25 | MARK WITH CARRY (VER-23) |
| 3 | PLAT-27 | MARK WITH CARRY (VER-23) AND FILING (PLAT-34) |

## Method

1. `git fetch origin main`, then read everything at origin/main 6964c53d. The `engine/` tree is
   ca9c0e04 there, the same as at 356e91b5.
2. Each commit's full diff was read against its build spec's Done-when and Review lines, for
   correctness, security, layer rules, licences and tests:
   - `/mnt/project-files/reviews/retro-opencode-BUILD-31.md`
   - `/mnt/project-files/reviews/retro-opencode-PLAT-25.md`
   - `/mnt/project-files/reviews/retro-opencode-PLAT-27.md`
3. Each named test, and each ci step a Done-when names, was found in the full ci with Miri at
   356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`: "ci ok", "CI EXIT: 0", no "(skipped"
   lines).
4. Later commits to the same files were checked. None undoes the built behaviour.
5. Dependencies, from the Depends-on column and the Built paragraphs' "Provisional on":
   - BUILD-30, VER-31 and PLAT-24 are all `done`.

## Retro reads (summary; details in each retro file)

- **BUILD-31.** Clear.
  - Added beside the native checks, which are unchanged.
  - The cfg evaluator matches Cargo, and input it cannot parse counts as holding, so it errs
    toward following an edge.
  - `ring` is not refused.
  - `xtask web` refuses before it builds.
  - No crate, `deny.toml` or `Cargo.lock` change.
  - Test lines: L16573, L16574, L16577, L16580, L16596 and L16623. The browser line is at
    L23378.
  - Notes N1 (RUSTFLAGS cfgs) and N2 (the Windows run) need no action.
- **PLAT-25.** Clear.
  - The SDL, gilrs and headless paths are unchanged.
  - Releases come before `Removed`.
  - Times stay on `now_ns` and never go back.
  - No wait on a promise.
  - Only web-sys features were added.
  - Test lines: L8904 and L8941 to L8946. The wasm32 clippy is at L14 and L24065.
  - Notes N1 to N3 are minor (see "For a later batch").
- **PLAT-27.** Clear.
  - The journal rule (a journal entry is removed only once a transaction as new as its value
    completes) holds in `WebFiles::complete`, not only in the tests.
  - Nothing blocks.
  - `STATE` is never re-entered while borrowed.
  - Native storage is untouched.
  - The promise in `storage.rs` matches the code.
  - Test lines: L8972 to L8977.
  - N1 (opening IndexedDB has no bound), N2 (no `blocked`, `versionchange` or `close`
    handling) and N3 (a crash window can bring back an older journal) are filed as F1. None
    blocks.

## Questions

- **Q1. Does "Marking BUILD-31 done is still a person's step" stop a delegated marking?** No.
  - That line sits under Ollie's 2026-12-01 answer. The answer decided both questions:
    `wasm-bindgen-futures` is not an async runtime, and the `webpki-root-certs` exception
    stands.
  - The line then leaves the marking to a person, and the delegated Decision Maker's marking is
    that person step for every WP outside Ollie's own checks.
  - Nothing is left to decide.
- **Q2. Is the provenance gate met?** Yes, once the marking PR does two things:
  - sets each entry's `review` to its retro file (edit 6);
  - adds the three files under `reviews/`.
  `xtask check-provenance` then routes the three commits as "listed and reviewed".
- **Q3. Protected paths.**
  - The commits touch only `engine/xtask`, `euc_platform`, `euc_client`, docs and
    `progress.md`.
  - None of these is protected: not `engine/ci`, `layers.ron`, `verify/`, `goldens`,
    `euc_rhi*` or `euc_memory`.
  - No sign-off is owed.

## Rulings table

| # | WP | Verdict | Grounds |
|---|---|---|---|
| 1 | BUILD-31 | **MARK** | The retro-review is clear. All three Done-when items are met in the base ci. The person check was answered by Ollie (Q1). Provisional BUILD-30 and VER-31 are `done` |
| 2 | PLAT-25 | **MARK WITH CARRY** | The retro-review is clear. All five Done-when commands are met in the base ci. PLAT-24 is `done`. **Carry:** the real-pad check, to VER-23 (P1) |
| 3 | PLAT-27 | **MARK WITH CARRY AND FILING** | The retro-review is clear. All five Done-when commands are met. PLAT-24 is `done`. **Filing:** F1 (PLAT-34), which does not block. **Carry:** the three-browser check, to VER-23 (P1) |

## Filings

**F1. PLAT-34 (new).** Put it in `docs/game-engine/build/core/platform.md` after PLAT-33 if
batch38-ruling-b F1 has landed, otherwise after PLAT-32 (which ends at :1610, before
`### PLAT-26`). PLAT-34 is free on every origin branch and on the mount at 6964c53d; check again
at the marking head and take the next free id if it has been used. The text:

> ### PLAT-34 A browser's IndexedDB that never answers, is upgraded or is closed does not stop the game
>
> | Milestone | Size | Depends on | Status |
> |---|---|---|---|
> | P4w | S | PLAT-27 | todo |
>
> **Goal.** Filed by `reviews/done-sweep/opencode-ruling.md` F1, from PLAT-27's retro-review
> (`reviews/retro-opencode-PLAT-27.md` N1, N2, N3 and N5). A browser build always starts its
> game, and keeps its saves, whatever the page's IndexedDB does.
>
> **Work.**
> - `open_web_storage` waits on `indexedDB.open` with no bound, and the game starts only from
>   `done`. Add a bounded wait, set with a timer and not a loop. When it runs out, call
>   `done(LocalStorage { reason })`. A late `success` closes the database and changes nothing.
> - Handle `blocked` on the open request as an error, with its reason. Close the database on
>   `versionchange`. On the database's `close` event, send the remaining writes to local storage
>   with one warning, not one warning per write.
> - At start, warn once and name the local-storage `euc:` entries that do not decode. Leave them
>   in place.
> - Decide in the plan, then build: when a journal entry is older than a later transaction that
>   committed just before a crash, either store a generation with each value and journal entry
>   so that the start reads the newer one, or state this window in `storage.rs`'s promise.
>
> **Done when.** `cargo test -p euc_platform`; `cargo clippy -p euc_platform --target
> wasm32-unknown-unknown -- -D warnings`; `cargo run -p xtask -- ci`. A test for each item where
> the logic can be pure Rust; for the glue, a wasm test if ci's `wasm tests` runner has
> IndexedDB, otherwise a person check carried to VER-23.
>
> **Spec.** [platform.md](../../modules/core/platform.md) (storage).

## Conditions

- Mark all three in one docs-only done-sweep PR, after or with the `direct-commits.ron` edit
  (edit 6), so `check-provenance` passes on the marking head.
- If any `engine/` file named in the retro-reviews changes before the marking, re-read the change
  first. Docs-only changes need no re-read.

## Exact edits (on 6964c53d; check line numbers at the marking head)

1. **Add the retro-reviews to the repo.**
   - Copy `/mnt/project-files/reviews/retro-opencode-BUILD-31.md`,
     `/mnt/project-files/reviews/retro-opencode-PLAT-25.md` and
     `/mnt/project-files/reviews/retro-opencode-PLAT-27.md` to the repo's `reviews/` folder
     under the same names.
   - Copy this ruling to `reviews/done-sweep/opencode-ruling.md`.

2. **Build-spec status edits.**

   | WP | Build spec | Heading | Status row | Built line |
   |---|---|---|---|---|
   | BUILD-31 | `build/build-ops/build-system.md` | :1330 | :1334 `review` → `done` | :1440 `**Built (review).**` → `**Built.**` |
   | PLAT-25 | `build/core/platform.md` | :1350 | :1354 `review` → `done` | :1453 `**Built (review).**` → `**Built.**` |
   | PLAT-27 | `build/core/platform.md` | :1810 | :1814 `review` → `done` | :1929 `**Built (review).**` → `**Built.**` |

3. **Done paragraphs.** Add one at the end of each entry:
   - BUILD-31: after :1481, before `### BUILD-32`;
   - PLAT-25: after :1476, before `### PLAT-18`;
   - PLAT-27: after :1960, before `### PLAT-28`.

   The template:

   > **Done.** Marked done by delegated review (Decision Maker, 2026-12-08):
   > `reviews/done-sweep/opencode-ruling.md` row <n>, on the retro-review
   > `reviews/retro-opencode-<WP>.md` of the opencode commit <sha> (no PR; listed in
   > `reviews/direct-commits.ron`); on the full ci with Miri at main 356e91b5
   > (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d).
   > Every dependency is `done`.

   Per WP:
   - **BUILD-31:** n = 1, sha 6c0e73967. Add: "Provisional BUILD-30 and VER-31 are `done`."
   - **PLAT-25:** n = 2, sha 4f0a6188b. End with: "Carried to VER-23: see its Person-check
     lines."
   - **PLAT-27:** n = 3, sha 82285123f. Add: "Filed PLAT-34 (F1)." End with: "Carried to
     VER-23: see its Person-check lines."

4. **Person-check lines.**
   - **BUILD-31** (build-system.md:1471):
     - Prefix the bullet with "Person check (delegated, Decision Maker, 2026-12-08): decided
       by Ollie (the Answered line below), reviews/done-sweep/opencode-ruling.md Q1."
     - At the end of :1478 ("… is still a person's step."), add " (Done by delegated review,
       opencode-ruling.md row 1.)"
   - **PLAT-25** (platform.md:1473): prefix with "Person check (delegated, Decision Maker,
     2026-12-08): carried, reviews/done-sweep/opencode-ruling.md P1." and end with "(Carried
     to VER-23, opencode-ruling.md P1.)"
   - **PLAT-27** (platform.md:1957): the same prefix and ending. After it, add a bullet: "-
     Filed PLAT-34 (opencode-ruling.md F1): an IndexedDB that never answers, is upgraded or
     is closed does not stop the game."
   - Leave every other Still-open line alone.

5. **Module specs.**
   - `modules/core/platform.md`:66: "(gamepads in a browser, PLAT-25, review)" → "(…, PLAT-25,
     done)".
   - `modules/core/platform.md`:70: "(saves in IndexedDB, PLAT-27, review)" → "(…, PLAT-27,
     done)". At the end of that paragraph, add: "Hardening of the open path is PLAT-34."
   - `modules/build-ops/build-system.md`:63: "(browser builds link no TLS and no async runtime,
     BUILD-31, review)" → "(…, BUILD-31, done)".

6. **`reviews/direct-commits.ron`.** Change three `review` lines:
   - :38 (BUILD-31): `review: None,` → `review: Some("reviews/retro-opencode-BUILD-31.md"),`
   - :68 (PLAT-27): `review: None,` → `review: Some("reviews/retro-opencode-PLAT-27.md"),`
   - :74 (PLAT-25): `review: None,` → `review: Some("reviews/retro-opencode-PLAT-25.md"),`

   For each, add to its `note` string: " Retro-reviewed in opencode-ruling.md." A done-sweep
   commit may change `reviews/`.

7. **`progress.md`.**
   - :114 (Platform row): "(PLAT-27, review)" → "(PLAT-27, done)" and "(PLAT-25, review)" →
     "(PLAT-25, done)".
   - :168 (Build system row): "(BUILD-31, review)" → "(BUILD-31, done)".
   - :370: "(PLAT-27, review)" → "(PLAT-27, done)".
   - :371: "(PLAT-25, review)" → "(PLAT-25, done)".
   - The status icons do not change.

8. **The carries.** Make P1's edits to VER-23 word for word.

9. **File F1** with the next free PLAT id.

## Person checks

**P1. VER-23** (`docs/game-engine/build/ai-tooling/verification.md`; at 6964c53d its list runs
:2300 to :2398). Append these two lines at the end of the list, after any lines that other
rulings append:

- "- Person check: PLAT-25: in desktop Chrome and Firefox, a standard pad (Xbox or DualSense) in
  a game's web build appears after its first button press, moves and presses as on desktop
  (sticks up is up, triggers 0 to 1), rumbles in Chrome, and unplugging it while a button is held
  releases the button before the pad is removed. (opencode-ruling.md P1)"
- "- Person check: PLAT-27: in desktop Chrome, Firefox and Safari, a game's web build saves,
  reloads straight after (F5) and keeps the save; a build from before PLAT-27 that left saves in
  local storage keeps them after the update (DevTools shows them in IndexedDB `euc`/`files` and
  gone from local storage); with site data blocked, the console warns and saves fall back to
  local storage. (opencode-ruling.md P1)"

**P2. VER-20.** No line.

## Record defects

- **R1.** There is no done-sweep record for any of the three. That is expected for opencode WPs
  held by batch30: this ruling and the retro files are the record.
- **R2.** BUILD-31's Built paragraph says the full ci was not run. That held when the commit was
  made; the base ci at 356e91b5 now covers it.

## For a later batch

- **PLAT-25 retro N1 to N3.** Fold these into the next web-input WP that touches `pad_web*.rs`:
  - map a NaN trigger value to 0;
  - comment on, or reset, a pad that connected but could not be described;
  - note slot reuse.
  None is worth a WP of its own.
- **BUILD-31 retro N1.** If a browser build ever adds `RUSTFLAGS` target features, pass the same
  flags to `web_resolve`'s `rustc --print cfg`.
- **MCP-34 (1744ce626).** It changes `xtask/src/web.rs` after BUILD-31 and still waits for its
  own retro-review (base ci provenance L23396). Ruled in the addendum below, row 4.

## Addendum, 2026-12-08: MCP-34 (row 4)

The coordinator added MCP-34 (opencode commit 1744ce626) with the same method. The
retro-review is `/mnt/project-files/reviews/retro-opencode-MCP-34.md`. Main is still 6964c53d,
and `starter.rs` is unchanged since the commit.

### Ruling

| # | WP | Verdict | Grounds |
|---|---|---|---|
| 4 | MCP-34 | **HOLD** (stays `review`) | The code is clear (no engine change, no prompts, the check's target folder, no layer or licence issue). Tests pass at L16622 to L16691 and L16654, and `check-plan` at L23393. The dependencies VER-31 and IO-16 are `done`. **Missing:** the Done-when's "`cargo run -p xtask -- starter-check 2d_top_down --web`, logged, ending `starter-check 2d_top_down: ok`". No log is on the mount, ci does not run the command, and it could not be run here (1.8 GB of disk free, a cold release wasm32 build, the starter fetched). See retro H1 |

### Questions

- **Q4. Can the Windows run in the Built paragraph stand in for the log?** No. The Done-when
  says "logged", and the Built paragraph names no log.
- **Q5. Is publishing the README section a gate?** No. The Goal says the text "is written here
  for a person to publish", and the starter repository is outside the engine repository. Its
  owner publishes it with a starter bump, by `docs/starters.md`'s procedure. The line stays
  open as a hand-off.

### Release condition (H1)

1. On Linux, at the marking head, from `engine/`, run:

   ```
   cargo run -p xtask -- starter-check 2d_top_down --web 2>&1 | tee ci-logs/sweep2/extra-mcp34.log
   ```

   The machine needs Chromium, the wasm32 target, clang, the pinned `wasm-bindgen-cli`, access
   to the starter repository, and room for a release wasm32 build.
2. The log must end `starter-check 2d_top_down: ok` and show the `cook` and `web` steps and the
   "played in the browser" line.
3. If it does, mark MCP-34 on this ruling with no new read, provided `engine/xtask/src/starter.rs`
   and the `cargo_command`/`Args::cargo_env` part of `web.rs` are unchanged.
4. If it fails, file the failure against MCP-34. It stays `review`.

### Edits now (in the same done-sweep PR as rows 1 to 3)

- **Repo file.** Copy `/mnt/project-files/reviews/retro-opencode-MCP-34.md` to
  `reviews/retro-opencode-MCP-34.md`.
- **`reviews/direct-commits.ron`:110 (MCP-34, sha 1744ce62…):** `review: None,` →
  `review: Some("reviews/retro-opencode-MCP-34.md"),`. Add to its `note` string: "
  Retro-reviewed in opencode-ruling.md row 4; the marking waits for its logged run."
  `check-provenance` then routes it as "listed and reviewed". Its status stays `review`.
- **MCP-34's Still-open lines** (`build/ai-tooling/engine-mcp.md`):
  - **:1629 (publish the README).** Prefix with "Person check (delegated, Decision Maker,
    2026-12-08): not a gate for marking, reviews/done-sweep/opencode-ruling.md Q5; the
    starter's owner publishes it with a bump."
  - **:1635 (`ci/nightly.ron` `--web`).** Prefix with "Person check (delegated, Decision
    Maker, 2026-12-08): decided, opencode-ruling.md P4: no change for now." P4 explains why: the
    nightly entry stays `--skip-offline` without `--web` until the nightly machine has
    Chromium, the wasm32 target, clang and `wasm-bindgen-cli`. Adding `--web` then is a change
    to a protected path, with the qa-lead's sign-off.
  - **:1638 (carried from VER-31).** Add: "(Moot: the `browser smoke` step was approved in
    batch30-ruling.md P3; the fixture's golden is VER-36.)"
  - **:1633 (follow the README in Chrome).** Its carry is part of the edits at release (below).
    Leave it as it is until then.

### Edits at release (only after the release condition is met)

- **Build spec** (`build/ai-tooling/engine-mcp.md`):
  - :1429, status `review` → `done`;
  - :1587, `**Built (review).**` → `**Built.**`;
  - after :1638, before `### MCP-35`, add:

    > **Done.** Marked done by delegated review (Decision Maker, <date>):
    > `reviews/done-sweep/opencode-ruling.md` row 4, on the retro-review
    > `reviews/retro-opencode-MCP-34.md` of the opencode commit 1744ce626 (no PR; listed in
    > `reviews/direct-commits.ron`); on the full ci with Miri at main 356e91b5
    > (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips) and the logged starter run
    > `ci-logs/sweep2/extra-mcp34.log` at <sha>. Every dependency is `done`. Carried to VER-23:
    > see its Person-check lines.

- **:1633.** Prefix with "Person check (delegated, Decision Maker, <date>): carried,
  opencode-ruling.md P5." and end with "(Carried to VER-23, opencode-ruling.md P5.)"
- **P5, VER-23** (`build/ai-tooling/verification.md`:2353). Replace the start of the line:
  - Before: "Person check: BUILD-30, IO-16, APIPE-37 (carried from PLAT-24): build the
    `2d_top_down` starter with"
  - After: "Person check: BUILD-30, IO-16, APIPE-37, MCP-34 (carried from PLAT-24): following
    the starter README's "Play it in a browser" section once it is published (MCP-34), build the
    `2d_top_down` starter with"
  - Leave the rest of the line as it is.
- **Module spec** (`modules/ai-tooling/engine-mcp.md`:35): "(the starter in a browser, MCP-34,
  review)" → "(…, MCP-34, done)".
- **`progress.md`:**
  - :165, "MCP-34, review)" → "MCP-34, done)";
  - :1508, "(MCP-34, review)" → "(MCP-34, done)".

### For a later batch

Retro N1: give `the_template_settings_go_into_the_check_folders_config` a template made inside
the test for its "no settings" case. Fold it into the next WP that touches `starter.rs`.
