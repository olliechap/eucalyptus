# New crates for the held Phase 5 batch: ruling (Decision Maker, 2026-12-23)

This is a delegated ruling, made under the `new:` form of `reviews/build48-ruling.md` (addendum of
2026-12-22). It is the Decision Maker's approval. It is not the owner's approval, and it is not an audit.
**Nobody audited these crates.** An exemption records exactly that.

It covers the third-party crates that pull request 1143 adds: the WASM sandbox (SCRIPT-07) and Linux
screen readers (UI-28). It also covers `sys-locale` (UI-36), which comes from pull request 1142.
It replaces the crate list in `reviews/p5/held-batch-questions-ruling.md`, which named versions that
section 2 changes.

**Where this file goes.** It is `reviews/p5-held-batch-crates-ruling.md`, not a file in `reviews/p5/`.
`xtask check-supply-chain` accepts only `reviews/<file>.md` and refuses a subfolder.

## 1. Verdict

- **Admitted: 62 crate versions, all as exemptions with the note
  `new: reviews/p5-held-batch-crates-ruling.md`.** The tables in section 6 name each one: 54 are
  `safe-to-deploy`, and 8 that only tests reach are `safe-to-run`.
- **Three versions go down before merging**, which also removes two crates (section 2).
- **`engine/deny.toml` needs four lines**, because the gate passes or fails today depending on which
  cargo-deny is installed (section 3).
- No `line:` exemption is needed once section 2 is done.
- Nothing here needs the owner. Every licence is one `deny.toml` already allows.

## 2. Versions to change

| Crate | From | To | Why |
|---|---|---|---|
| `async-io` | 2.7.0 | 2.6.0 | It was published on 18 December, 5 days ago. Its only changes are a newer minimum Rust version and a newer `windows-sys`. |
| `async-signal` | 0.2.15 | 0.2.14 | Its only change is the newer `windows-sys`. |
| `ordered-stream` | 0.2.1 | 0.2.0 | It was published on 20 December, 3 days ago, after the project moved to a new home. It fixes one ordering hint; zbus 5.19 was released against the older version. |
| `windows-sys`, `windows-link` | 0.101.0 | removed | Only the first two crates above asked for them. They would be a fourth copy of `windows-sys` in the lock, for crates the engine builds only on Linux. |

The 7-day rule is written for patch bumps. I apply it to new crates too, because the reason is the same:
a bad release is often found within days. After the change the youngest version admitted is 12 days old.
I read the source changes between both versions of all three crates and saw nothing hostile. The
downgrades are about age and size, not a known fault.

**Coming back up.**

- `ordered-stream` may take its next patch as a `patch:` bump once that version is 7 days old
  (from 27 December).
- `async-io`'s next minor version, and anything that brings back the newer `windows-sys`, needs a `line:`
  ruling.

**How to change the lock.** `cargo update --precise` works but also moves eight unrelated crates to an older
`windows-sys`. This method does not. From `engine/`:

1. Add this to the end of `crates/core/euc_platform/Cargo.toml` for a moment:

   ```toml
   [target."cfg(any())".dependencies]
   async-io = "=2.6.0"
   async-signal = "=0.2.14"
   ordered-stream = "=0.2.0"
   ```

2. Run `cargo metadata --format-version 1 > /dev/null`.
3. Take those lines out again, and run the same command once more.
4. Check that `git diff` shows only `Cargo.lock`, and that the only package changes are the ones in the
   table above.

I ran this on a scratch copy. It gave exactly those changes, and `cargo metadata --locked` accepted the
result. I did not build it.

**Do it again whenever the lock is rebuilt.** The way CONTRIBUTING.md solves a lock conflict (take `main`'s
lock, then run `cargo metadata`) picks the newest versions again. Then compare the new crates with section
6: a version that is not there is not admitted.

## 3. Three advisories the gate hides or reports, depending on the tool

RustSec lists three of these crates as unmaintained since 16 October 2026: RUSTSEC-2026-0370 (`zvariant`),
RUSTSEC-2026-0371 (`zbus_names`) and RUSTSEC-2026-0372 (`zvariant_derive`). They were merged into zbus 6
and get no more releases of their own. This is not a report of a fault in them.

- cargo-deny 0.20.2, the version CONTRIBUTING.md installs, **fails** on them.
- cargo-deny 0.22.3 **passes** without a word. Since 0.22 it reports unmaintained crates only when the
  workspace depends on them directly.

**Ruling: accept the three until 2027-03-23, in the open.** AccessKit's newest Linux adapter still uses
zbus 5, so there is nothing to upgrade to. The code runs only in Linux clients, never in a server, and
speaks to the player's own D-Bus session. The risk is that a fault found in zbus 5 may never be fixed there.

In `engine/deny.toml`:

- Under `[advisories]`, add `unmaintained = "all"`. Every cargo-deny version then checks the same thing.
- In `ignore`, add:

  ```toml
  # The D-Bus crates below were merged into zbus 6 (2026-10-16) and get no more releases of their own.
  { id = "RUSTSEC-2026-0370", reason = "zvariant via zbus 5 <- accesskit_unix; no upgrade until AccessKit moves to zbus 6 (AccessKit#881) (delegated review 2026-12-23, reviews/p5-held-batch-crates-ruling.md; review by 2027-03-23)" },
  { id = "RUSTSEC-2026-0371", reason = "zbus_names, as RUSTSEC-2026-0370" },
  { id = "RUSTSEC-2026-0372", reason = "zvariant_derive, as RUSTSEC-2026-0370" },
  ```

With these lines and the lock from section 2, both cargo-deny versions pass all four checks.

**Come back to this** at the review date, or sooner if AccessKit moves to zbus 6 or an advisory reports a
fault in zbus 5 or one of its parts. zbus 6 has its own async runtime (`zruntime`), so that move needs the
owner's answer, as `reviews/ui28-ruling.md` says. If a serious fault has no fix, turn the Linux adapter off
until there is one.

## 4. What was looked at, and what was not

**Checked for every crate the pull request adds:**

- The list itself, worked out again from the two lock files.
- The licence field in each manifest. Each is MIT or Apache-2.0, or offers one of them.
- RustSec, using the database of 23 December. Apart from section 3, every advisory for these crates is
  about older versions, except one for `spin` from 2019 that RustSec has since marked as affecting no
  version.
- Which dependencies reach it, on Linux, Windows, macOS and the browser. That gives the criteria.
- A text search of the source for code that starts processes, opens network connections, reads or writes
  files, reads the environment, or carries embedded data or binaries. `scanned` in section 6 means this
  search and nothing more. The crates below matched for a reason worth recording.

Publish dates, checksums and yanked state came from data collected from the crates.io index. I checked them
again only for some crates.

**Worth knowing:**

- **Build scripts.** Five of the crates have one. I read all of them except `wasmi_ir`'s code generator.
  They ask for the compiler version, set build flags or write generated code to the build folder.
- **Proc macros.** There are eight. Seven matched nothing that touches files, the network or processes.
  `zbus-lockstep-macros` reads XML files from the crate being built, or from a folder named by the
  `LOCKSTEP_XML_PATH` environment variable.
- **Starting processes.** `zbus`, through `async-process`, can start a program if the D-Bus address says
  so (`unixexec:`). That address comes from the player's own environment, so it gives an attacker nothing
  they did not already have.
- **Binaries.** `wit-component` carries `libdl32.so` and `libdl64.so`. Both are WebAssembly modules, used
  when linking guest modules. I did not take them apart. Only tests reach that crate.
- **Publishers.** Several `async-*` crates have a different publisher from their last release. That account
  also published `async-io` in 2024, and these crates are owned by the same `smol-rs` team. The newest
  `ordered-stream` came from an existing owner.

**Not done:**

- No crate was read in full.
- Most `unsafe` code was not read. The largest unread parts are `wasmi` and its parts, `zbus`, `zvariant`,
  `spin`, `string-interner`, `async-io` and `uds_windows`.
- Published packages were not compared with their source repositories.
- Nothing was built or run, and cargo-vet was not run. `xtask check-supply-chain` was not run either. I
  compiled its two functions that read a review file by themselves, and they accept this file for all 62.

## 5. `sys-locale`

`sys-locale 0.3.2` was chosen in `reviews/p5/parallel-batching-ruling.md`, but the check cannot use that
file: it is in a subfolder and does not give the full version. This ruling admits it.

- Pull request 1142 brings the crate in, so it should carry the exemption. It needs a file directly in
  `reviews/` that contains the name and version. An exact copy of this file will do.
- If 1142 has already recorded it under its own ruling, keep that entry and do not add a second one.
- If it has not, 1143 records it with this file.

## 6. Admitted versions

Every entry has the note `new: reviews/p5-held-batch-crates-ruling.md`. "The release before it" means the
previous version on crates.io. Where a comparison is named, I read the source changes, not the whole crate.

### Linux screen readers, UI-28 (45)

Reached only through `accesskit_unix`, in Linux clients, with one exception. `futures-macro` is a proc
macro of `futures-util`, which other crates already use. zbus turns it on, so a build of the whole
workspace can use it elsewhere too.

| Crate and version | Published | Criteria | What was looked at |
|---|---|---|---|
| `accesskit_atspi_common 0.21.2` | 2026-12-06 | `safe-to-deploy` | AT-SPI logic; scanned |
| `accesskit_unix 0.24.2` | 2026-12-06 | `safe-to-deploy` | compared with 0.24.1: no source change; scanned |
| `async-broadcast 0.7.2` | 2024-12-23 | `safe-to-deploy` | scanned |
| `async-channel 2.5.0` | 2025-07-06 | `safe-to-deploy` | scanned |
| `async-executor 1.14.1` | 2026-11-02 | `safe-to-deploy` | compared with 1.14.0, which is yanked; the change removes a borrowed lifetime from the task scheduler |
| `async-io 2.6.0` | 2025-09-14 | `safe-to-deploy` | **changed version**, see section 2; build script read; `unsafe` counted, not read |
| `async-lock 3.5.0` | 2026-11-02 | `safe-to-deploy` | compared with the release before it: two small additions |
| `async-process 2.6.0` | 2026-12-05 | `safe-to-deploy` | compared with the release before it: only user-id types changed; it can start processes, see section 4 |
| `async-recursion 1.2.0` | 2026-10-03 | `safe-to-deploy` | proc macro; scanned, and part of its change skimmed |
| `async-signal 0.2.14` | 2026-04-07 | `safe-to-deploy` | **changed version**, see section 2 |
| `async-task 4.8.0` | 2026-12-03 | `safe-to-deploy` | compared with the release before it; a large change to `unsafe` code that fixes a use-after-free and two soundness bugs, so an older version is worse |
| `atspi 0.29.0` | 2025-09-18 | `safe-to-deploy` | scanned |
| `atspi-common 0.13.0` | 2025-09-18 | `safe-to-deploy` | scanned; its proc macro checks a type against XML in the crate |
| `atspi-proxies 0.13.0` | 2025-09-18 | `safe-to-deploy` | scanned |
| `blocking 1.7.0` | 2026-08-23 | `safe-to-deploy` | compared with the release before it: a thread-limit setter |
| `endi 1.1.1` | 2025-11-26 | `safe-to-deploy` | scanned |
| `enumflags2 0.7.12` | 2025-06-09 | `safe-to-deploy` | past the fix for RUSTSEC-2023-0035; scanned |
| `enumflags2_derive 0.7.12` | 2025-06-09 | `safe-to-deploy` | proc macro; scanned |
| `event-listener 5.4.2` | 2026-07-27 | `safe-to-deploy` | this version is the fix for RUSTSEC-2026-0221; never go lower; its change was read in part |
| `event-listener-strategy 0.5.4` | 2025-03-27 | `safe-to-deploy` | scanned |
| `futures-io 0.3.34` | 2026-08-11 | `safe-to-deploy` | scanned |
| `futures-lite 2.7.0` | 2026-12-02 | `safe-to-deploy` | compared with the release before it: it now forbids `unsafe` |
| `futures-macro 0.3.34` | 2026-08-11 | `safe-to-deploy` | proc macro; scanned |
| `hex 0.4.3` | 2021-03-03 | `safe-to-deploy` | scanned; last release 2021, no advisory |
| `memoffset 0.9.1` | 2024-03-26 | `safe-to-deploy` | in the lock for Windows only, not built; build script read; past its two old advisories |
| `ordered-stream 0.2.0` | 2023-02-11 | `safe-to-deploy` | **changed version**, see section 2; no `unsafe` |
| `parking 2.2.1` | 2024-09-07 | `safe-to-deploy` | scanned |
| `phf 0.14.0` | 2026-06-21 | `safe-to-deploy` | scanned |
| `phf_generator 0.14.0` | 2026-06-21 | `safe-to-deploy` | scanned |
| `phf_macros 0.14.0` | 2026-06-21 | `safe-to-deploy` | proc macro; scanned |
| `phf_shared 0.14.0` | 2026-06-21 | `safe-to-deploy` | scanned |
| `piper 0.2.5` | 2026-02-28 | `safe-to-deploy` | scanned; `unsafe` not read |
| `serde_repr 0.1.21` | 2026-07-18 | `safe-to-deploy` | proc macro; scanned |
| `siphasher 1.0.5` | 2026-12-10 | `safe-to-deploy` | compared with the release before it: only comments changed |
| `uds_windows 1.2.1` | 2026-03-14 | `safe-to-deploy` | in the lock for Windows only, not built; `unsafe` not read |
| `zbus 5.19.0` | 2026-08-09 | `safe-to-deploy` | last release of zbus 5; it can start processes, see section 4; `unsafe` not read |
| `zbus-lockstep 0.5.2` | 2025-11-29 | `safe-to-deploy` | scanned; reads XML files when a crate is built |
| `zbus-lockstep-macros 0.5.2` | 2025-11-29 | `safe-to-deploy` | proc macro, first half read; reads XML files when a crate is built |
| `zbus_macros 5.19.0` | 2026-08-09 | `safe-to-deploy` | proc macro; scanned |
| `zbus_names 4.3.5` | 2026-10-16 | `safe-to-deploy` | RUSTSEC-2026-0371, see section 3; scanned |
| `zbus_xml 5.2.1` | 2026-07-17 | `safe-to-deploy` | scanned |
| `zcheapstr 1.4.0` | 2026-11-20 | `safe-to-deploy` | first released in August 2026; all of its `unsafe` read and found sound as written |
| `zvariant 5.15.1` | 2026-10-16 | `safe-to-deploy` | RUSTSEC-2026-0370, see section 3; `unsafe` not read |
| `zvariant_derive 5.15.1` | 2026-10-16 | `safe-to-deploy` | proc macro; RUSTSEC-2026-0372, see section 3; scanned |
| `zvariant_utils 4.2.0` | 2026-08-18 | `safe-to-deploy` | scanned |

### WASM sandbox, SCRIPT-07 (16)

| Crate and version | Published | Criteria | What was looked at |
|---|---|---|---|
| `id-arena 2.3.0` | 2026-01-14 | `safe-to-run` | tests only; scanned |
| `leb128fmt 0.1.0` | 2023-10-02 | `safe-to-run` | tests only; scanned; its only release |
| `spin 0.9.9` | 2026-07-13 | `safe-to-deploy` | past the fix for RUSTSEC-2023-0031; `unsafe` not read |
| `string-interner 0.19.0` | 2025-02-11 | `safe-to-deploy` | in the lock, not built on the targets I listed; `unsafe` not read |
| `wasm-encoder 0.264.0` | 2026-12-02 | `safe-to-run` | tests only; scanned |
| `wasm-metadata 0.264.0` | 2026-12-02 | `safe-to-run` | tests only; scanned |
| `wasmi 2.0.6` | 2026-12-11 | `safe-to-deploy` | build script read; part of its change from the patch before it read: resumable calls, which the engine does not use; most of its `unsafe` was not read |
| `wasmi_collections 2.0.6` | 2026-12-11 | `safe-to-deploy` | `unsafe` not read |
| `wasmi_core 2.0.6` | 2026-12-11 | `safe-to-deploy` | `unsafe` not read |
| `wasmi_ir 2.0.6` | 2026-12-11 | `safe-to-deploy` | build script entry points read (they write generated code to the build folder); its 3,000-line generator was not |
| `wasmparser 0.228.0` | 2025-04-01 | `safe-to-deploy` | the copy `wasmi` uses; build script read (it asks the compiler for its version) |
| `wasmparser 0.264.0` | 2026-12-02 | `safe-to-deploy` | the copy that checks a module first; scanned |
| `wast 264.0.0` | 2026-12-02 | `safe-to-run` | tests only; scanned |
| `wat 1.264.0` | 2026-12-02 | `safe-to-run` | tests only; scanned |
| `wit-component 0.264.0` | 2026-12-02 | `safe-to-run` | tests only; ships two prebuilt WebAssembly files, see section 4 |
| `wit-parser 0.264.0` | 2026-12-02 | `safe-to-run` | tests only; scanned |

### System language, UI-36 (1)

| Crate and version | Published | Criteria | What was looked at |
|---|---|---|---|
| `sys-locale 0.3.2` | 2024-11-01 | `safe-to-deploy` | its `unsafe` on Windows, macOS and Android read; see section 5 |

## 7. Conditions

1. Pull request 1135 lands first. Then merge `main`, change the lock (section 2) and add the exemptions.
2. The set of new versions must match section 6 exactly. Any other name or version needs a new ruling.
3. The existing limits stay: the wrappers and feature lists in `deny.toml`, the `=` pin on `wasmi`, the
   `check-server` exception for clients only, and the ruling that the sandbox is not cleared for mods from
   strangers.
4. `event-listener` never goes below 5.4.2, and `async-task` never below 4.8. Older versions have known
   soundness faults.
5. RustSec does not list `wasmi`'s fixes, so its changelog is still read at each release.
6. This file stays in the repository while the store names it.

## 8. What the implementer does

From `engine/`, after pull request 1135 is merged in:

1. Check this file in as `reviews/p5-held-batch-crates-ruling.md`. In
   `reviews/p5/held-batch-questions-ruling.md`, add one line under "New crates" that points here.
2. Change the lock (section 2) and `deny.toml` (section 3).
3. For each row in section 6, with that row's criteria:

   ```bash
   cargo vet add-exemption <crate> <version> --criteria <criteria> --notes "new: reviews/p5-held-batch-crates-ruling.md"
   ```

   Do not run `certify`, `trust`, `import` or `regenerate`, and do not touch `baseline.txt` or `audits.toml`.
4. Run `cargo vet prune`. If it removes one of these, put it back.
5. Run `cargo run -p xtask -- check-supply-chain`, `cargo vet --locked --frozen`,
   `cargo deny check advisories licenses sources bans` and `cargo run -p xtask -- check-server`. If cargo-vet
   asks for stronger criteria than section 6 gives, stop and ask for a ruling.
6. Run the `a11y_linux` test by hand under `dbus-run-session`, because the downgrades are in the code it
   uses. Then run the full `cargo run -p xtask -- ci`.
7. In the pull request, say that these crates are unaudited, and link this file.

## 9. Follow-up, not part of this batch

- `heapless` 0.8.0 is already on `main`, through `parry3d`. RustSec lists nine soundness advisories for it
  (RUSTSEC-2026-0574 to RUSTSEC-2026-0582). cargo-deny does not show them, because by default it reports
  unsound crates only when the workspace depends on them directly. Someone should check whether the engine
  reaches the affected parts, then decide on `unsound = "all"`.
- `pin-project-lite`, `serde`, `serde_core` and `serde_derive` are locked at versions that have since been
  yanked. cargo-deny only warns. A normal patch bump fixes that.
