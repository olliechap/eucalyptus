# SCRIPT-07, IO-37, PKG-07, UI-28, UI-31, UI-34 batch ruling: builder questions (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6` (Opus 5.6), as Ollie now names; I cannot see my own effort level. Read at
`b1a0b3163`. The repository was not edited or built. Probes for 1 and 4 ran in release on a copy in
/tmp. The full gate, cargo-deny and the browser runs were not run by me.

Before the merge gate: fixes 1, 2 (text only), 4, 5a and 5b, each a follow-up commit named for its WP,
plus one wording fix for 6. Filed: nothing new; 2 adds to SCRIPT-34 and SCRIPT-36.

1. **SCRIPT-07, compiled code never freed: fix in this batch, one `Engine` per loaded version.** The
   finding is right: wasmi's code map only grows until its engine drops. With a 58 KB module:

   | Kept in memory | One engine (now) | Engine per version |
   |---|---|---|
   | Each refused load | 282,780 B | 0 B |
   | Each reload | 283,435 B | 0 B |
   | Each load, tick, unload | 262,524 B | 60 B (noise) |
   | One small loaded module | 78,991 B | 85,159 B, plus 1,576 B after its first tick |

   - `WasmHost::version` calls `load::engine()` and the host's `engine` field goes. The version's
     `Module`, `Linker` and `Store`s keep the engine alive. Say why in a comment and in the spec.
   - Nothing else moves: the `Linker` is already made per load, and the config is the same, so fuel,
     traps and the golden are unchanged. The crate's release suite passed with the change. Load and
     tick times did not get slower. An engine can also keep up to two value stacks after deep
     recursion (about 1 MiB each at most), and a module holds at most three versions.
   - This amends point 6 of `script07-ruling.md` ("one wasmi engine").
   - Tests: `refused_loads_keep_no_memory` and `reloads_and_unloads_keep_no_memory`, in their own test
     binary with `CountingAllocator` and nothing running beside them, live bytes flat after a warm-up.
     `results_match_the_golden` and `two_hosts_agree_for_10k_ticks` pass unchanged, debug and release.
2. **SCRIPT-07, flat 500 fuel: write the rule now, no new WP.** A system call can make about 2,000 host
   calls on the default fuel, so a costly function would escape the limit. Every function bound today
   does constant work, so nothing is wrong yet. Add to "Module rules for implementers" in the scripting
   build spec, and to the docs of `HOST_CALL_FUEL` and `WasmBindings::add_registry`: *a function bound
   for guests does small, bounded work, never work that grows with the world or with an argument.*
   SCRIPT-34 gains a fuel cost per function; SCRIPT-36's `bench_host_call` times each one. Both come
   before mods from strangers.
3. **UI-28 with UI-31, Orca and narration: leave.** `is_active` is not a sound signal on Linux. AT-SPI's
   `IsEnabled` turns on when any program registers a listener, so an on-screen keyboard, a magnifier or
   a test tool sets it too. Trusting it would silence narration for someone who needs it, which is worse
   than hearing it twice. The guide and the `ui.narration` help already say to turn narration off with a
   screen reader. Add the case to UI-28's Orca person check.
4. **UI-34, duplicate variants: fix in this batch.** Confirmed: 9,454 variants in one 64 KiB message take
   95 ms, so a 64 MiB file takes about 97 s. A `BTreeSet` of the keys takes about 3 ms and 3 s; `Key` is
   already `Ord`, and the `loc` and `cooked` tests pass with it. Test that a 64 KiB message full of
   variants parses, and that a duplicate at its end is still `DuplicateVariant`; assert no times. The
   input and selector lookups stay (7 to 10 s for the worst 64 MiB file).
5. **PKG-07: fix both in this batch.** Each lets a release be signed that should not be.
   - **5a. Role case.** The lookup is exact while names are compared without case, and `people.ron` says
     case does not matter. Match roles trimmed and without case, and join the people of two spellings.
     Extend `only_the_role_s_people_sign_once_it_has_any`.
   - **5b. Web key.** Snippets are code the page runs, yet changing one leaves the key and its sign-offs
     valid. Make the key the first 32 hex digits of a blake3 over every release file's path and blake3,
     in path order. Leave out `.br` and `.gz` copies, which are checked against their originals. Test
     that changing a snippet, and changing a notice, each changes the key, and that a sign-off for the
     old key is refused. Update the `web_key` comment, the packaging spec, PKG-07's Built paragraph and
     the test that expects the page's hash. This amends point 8 of `pkg07-ruling.md`.
6. **IO-37, keyed pack without `content.mpak`: accept.** It is the desktop packer, not the web one, which
   already refuses it. The game fails closed with a clear reason, and a game may open a package of
   another name through `ContentSource::at`, so refusing would break valid games. Correct the wording
   of finding 3 in `reviews/io37-security-review.md` to say desktop.
7. **UI-28, names for static text: accept in this batch.** AccessKit names static text by its value, so
   UI-12's labels had no name on any platform, and a test now covers it. The pull request says that it
   changes Windows and macOS too. UI-12's NVDA and VoiceOver person checks run on a head that has it.
8. **Batching: yes, one pull request.** One commit per WP, then the follow-ups named for their WPs, and a
   merge commit. It stacks on `claude/project-thread-xs291f`, which merges first; then retarget to
   `main`. If that batch drops or changes a WP, merge it again and repeat the checks below. Open it as
   "full gate not run". The merge thread's full `xtask ci`, with cargo-deny, on the final head after
   merging `main`, is the only full run. A later fix needs a new one.

   **This session runs first, on the integrated head after the fixes:**
   - fmt; workspace clippy `--all-targets -D warnings`; clippy for wasm32 on the browser crates; UI-31's
     cross-checks for Windows, macOS and wasm32.
   - Tests of every touched crate and its direct dependents; `euc_script_wasm` in debug and release; the
     `euc_script_wasm` and `euc_ui_core` fuzz targets for 60 s each; `determinism`;
     `euc_engine_mcp --test contract`.
   - `budgets-sync --check`; `check-lockfile`, `-deps`, `-server`, `-settings`, `-plan`, `-code-pins`,
     `-det-math` and `-feature-tests`; `loc-keys`, `loc-check` and `loc-cook`; `euc-package cert check`.
   - `cargo deny check`, because the batch adds crates. I read their licence fields: all are MIT or
     Apache-2.0, or offer one of them, so there is no new licence. If it cannot run here, say so.
   - The `a11y_linux` ignored test under `dbus-run-session`; `cargo tree -p euc_client -i async-executor`
     (only AccessKit's path); `web --smoke` and `web --smoke --package` in Chromium.
   - List every skipped check in the pull request.

   **Protected files: they do not wait for Ollie, for these exact diffs only.** The other batch's rule 9
   is the default. Here each change was approved in its WP's ruling, Ollie sent all decisions to the
   Decision Maker (2026-12-11, 12-17, 12-18), and delegated sign-offs for these files are long practice
   (`pr947-keycopy-layers-review.md`, `build13-ruling.md`). I read the diffs at `b1a0b3163` and sign:
   - **architect:** in `engine/layers.ron`, `euc_loc_tools: 4`, `euc_script_wasm: 4` and the peers
     `("euc_script_wasm", "euc_script")` and `("euc_loc_tools", "euc_ui_core")`; in
     `agents/protected-areas.ron`, the `cert` entry.
   - **qa-lead:** four `euc_script_wasm` rows in `allow.ron`: `HostFunction.info` as `pinned`, and three
     `call-only` rows no ruling had named: `AbiType::of`, `panic_text` and `WasmSettings::from_settings`.
     I read all three; each returns owned data and keeps no reference to module code. `pending_max` stays 197.
   - `engine/deny.toml` is not a protected path. Its bans match the SCRIPT-07 and UI-28 rulings.

   Any other change to a protected path, `engine/ci/pre-merge.ron`, `verify/baselines` or `verify/gates`
   goes to a person. Ollie can reverse this. SCRIPT-07's person checks stay due before `done`.

   (The crate list below is replaced by `reviews/p5-held-batch-crates-ruling.md`, 2026-12-23.)
   **New crates**, approved unaudited (BUILD-48 addendum), for `new:` and `line:` notes if PR 1135 lands
   first. I read names, versions and licence fields, not their code. The split is by name, not by tree.
   - UI-28: accesskit_atspi_common 0.21.2, accesskit_unix 0.24.2, async-broadcast 0.7.2, async-channel 2.5.0,
     async-executor 1.14.1, async-io 2.7.0, async-lock 3.5.0, async-process 2.6.0, async-recursion 1.2.0,
     async-signal 0.2.15, async-task 4.8.0, atspi 0.29.0, atspi-common 0.13.0, atspi-proxies 0.13.0, blocking 1.7.0,
     endi 1.1.1, enumflags2 0.7.12, enumflags2_derive 0.7.12, event-listener 5.4.2, event-listener-strategy 0.5.4,
     futures-io 0.3.34, futures-lite 2.7.0, futures-macro 0.3.34, hex 0.4.3, memoffset 0.9.1, ordered-stream 0.2.1,
     parking 2.2.1, phf 0.14.0, phf_generator 0.14.0, phf_macros 0.14.0, phf_shared 0.14.0, piper 0.2.5,
     serde_repr 0.1.21, siphasher 1.0.5, uds_windows 1.2.1, zbus 5.19.0, zbus-lockstep 0.5.2, zbus-lockstep-macros 0.5.2,
     zbus_macros 5.19.0, zbus_names 4.3.5, zbus_xml 5.2.1, zcheapstr 1.4.0, zvariant 5.15.1, zvariant_derive 5.15.1,
     zvariant_utils 4.2.0. New lines: windows-link 0.101.0, windows-sys 0.101.0.
   - SCRIPT-07: wasmi 2.0.6, wasmi_collections 2.0.6, wasmi_core 2.0.6, wasmi_ir 2.0.6, wasmparser 0.228.0,
     wasmparser 0.264.0, spin 0.9.9, string-interner 0.19.0, wasm-encoder 0.264.0, wasm-metadata 0.264.0, wast 264.0.0,
     wat 1.264.0, wit-component 0.264.0, wit-parser 0.264.0, id-arena 2.3.0, leb128fmt 0.1.0.
   - `sys-locale 0.3.2` belongs to the other batch, which must name it.

For Ollie: nothing blocks. All six WPs stay at `review`. Existing person checks stand.
