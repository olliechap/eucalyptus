# Retro-review: PLAT-27 (opencode commit 82285123f)

Reviewer: senior reviewer for the Decision Maker, 2026-12-08. Verdict and edits:
`reviews/done-sweep/opencode-ruling.md` row 3.

## Scope

- **Commit.** 82285123f "PLAT-27 Saves in IndexedDB". It was a direct commit to main ("Harness:
  opencode") with no PR and no review at merge. It is listed in `reviews/direct-commits.ron`
  (entry at :65 to :70, `review: None`).
- **Files.**
  - `euc_platform/src/storage_web_files.rs` (new, 366 lines, pure Rust)
  - `euc_platform/src/storage_web.rs` (+461)
  - `euc_platform/src/storage.rs` (+20, docs and modules)
  - `euc_platform/src/lib.rs` (+2)
  - `euc_platform/Cargo.toml` (web-sys features only)
  - `euc_client/src/run.rs` (+38)
  - the platform build spec, the platform module spec and `progress.md`
- **Read at.** origin/main 6964c53d. `storage_web.rs` and `storage_web_files.rs` are unchanged
  since the commit. Later changes are the 3-line change to `storage.rs` and changes to `run.rs`: in PRs
  #877, #882 and #908, and in the opencode commit 86e6b3347 (RHI-33, retro-reviewed in
  `retro-RHI-33.md`). Each keeps `open_web_storage` first in the wasm32 `run`.
- **Base ci.** The full ci at 356e91b5 ("ci ok", no skips).
- **Spec.** `platform.md`:1810. Its Done-when lists the same five commands as PLAT-25's.

## Done-when

| Item | Evidence | Met |
|---|---|---|
| `cargo test -p euc_platform` | Base ci L8972 to L8977: all six `storage::web_files::tests`, passed again at L18291 and after | yes |
| clippy `--all-targets` | ci "clippy" step | yes |
| clippy `euc_platform` for wasm32 | ci "clippy browser crates wasm32" (L24020 to L24086), no warning | yes |
| clippy 2D client for wasm32 | ci "clippy 2d client wasm32" | yes |
| `xtask ci` | Base ci, "ci ok" | yes |

The builder notes that `clippy --target wasm32 --tests` fails on native-only test code that
PLAT-24 left. That is not in the Done-when. Since then, BUILD-33 (#877) made ci run the
wasm-only tests.

## Correctness

### `WebFiles`, the rules

- **Each transaction writes each of its keys as the copy holds them when it is issued.**
  Readwrite transactions on one store complete in the order they were made, which is the
  IndexedDB rule for readwrite transactions whose scopes overlap. Applied in order, they leave
  IndexedDB equal to the copy.
- **`pending` holds each key's newest transaction.** `complete(seq)` clears a key only when
  `seq` is still that key's newest transaction.
- **A journal entry goes only when a transaction at least as new completes.** That is the check
  `journaled[key] <= seq`, and it holds in the code, not only in the tests, as the Review line
  asks. Since a later transaction's completion means IndexedDB holds a value at least as new,
  an older journal is removed before it could shadow that value.
- **`fail(seq)`** leaves the keys pending, so the next journal writes them.
- **`page_hide`** journals each pending key with its current bytes. It sets `Remove` for a
  pending delete, so an old entry cannot bring a quarantined path back from local storage.
- **`load`** lays local storage over IndexedDB and returns the move transaction. Its entries
  stay journaled until that transaction, or a later one for the same key, completes.

### `storage_web.rs`, the browser glue

- **No blocking.** Every step runs in a browser event:
  - `open`, with `upgradeneeded` creating the store;
  - one readonly transaction with `getAllKeys` and `getAll`, which return in the same order
    because they run on the same store in the same transaction;
  - then `start`.
  `done` is called exactly once: it sits in an `Rc<RefCell<Option<_>>>`, shared by `finish` and
  `fail`.
- **No re-entry into `STATE` while it is borrowed.** `with_indexed` holds `STATE` mutably only
  around synchronous calls:
  - IndexedDB's `put`, `delete`, `commit` and `abort` queue their events and fire none
    synchronously, so no callback re-enters while the borrow is held;
  - `load_or_quarantine` copies the bytes out before it calls the game's `parse`, so a `parse`
    that writes cannot panic on the borrow.
- **Durable writes.** Each write is one readwrite transaction:
  - It asks for `durability: "strict"` through `Reflect`; a browser without that option ignores
    it.
  - Its sequence number is set as a property, so one shared `complete` callback and one shared
    `abort` callback serve every transaction.
  - It is committed with an explicit `commit()`.
  - A transaction that cannot start or cannot be filled is aborted, and its keys are journaled
    at once. Its abort event finds no keys in flight and journals again, which does no harm (see
    N4).
- **Quarantine** is one transaction: `.bad` is written and the path deleted, together.
- **The save cap.** The size cap is checked before the bytes are copied.
- **Fallback.** An error at any step of opening calls `done(LocalStorage { reason })`, and
  PLAT-24's local-storage path stays unchanged.
- **The client.** `run` checks `offscreen` first, then opens storage, then fetches the content,
  then starts the event loop. It still returns at once, and any later error goes to the
  console.
- **The docs.** The promise stated in `storage.rs` matches the code:
  - a write is atomic;
  - it survives a reload once its transaction completes;
  - a write still in flight when the page is hidden goes to local storage synchronously, as far
    as there is room;
  - a crash before the transaction completes keeps the previous save.
  The code is in fact stronger than the docs say: an abort journals at once, not only at
  `pagehide`.
- **Native storage** is untouched: the new modules are gated on wasm32, or on test for the pure
  half.

## Security

- No unsafe code, no network access and no secrets.
- IndexedDB and local storage are scoped to the page's origin. The keys are the engine's own
  paths, the same ones PLAT-24 used.
- Saves are still loaded through `load_or_quarantine` with its cap, so a damaged save is set
  aside rather than parsed again.

## Layers and licences

- No new crate. Only web-sys features were added: the `Idb*` types, `Event`, `EventTarget`,
  `DomException`, `DomStringList` and `console`.
- `Cargo.lock` and `deny.toml` are unchanged.
- No layer edge was added; `euc_client` → `euc_platform` already exists.
- No protected path was touched.

## Tests

- **Native.** The six tests the spec names exist and pass. Their `Page` model applies each
  transaction with the values it was issued with, so the tests exercise the journal rule
  end to end: reload, abort, the earlier build's move, and quarantine.
- **Browser glue.** This is covered only by wasm32 clippy and by a one-off headless Chrome run
  that the builder did on Windows, recorded in the Built paragraph. That run used a throwaway
  page outside the repository:
  - six saves, each followed at once by a reload, all read back;
  - an earlier build's local-storage entries were moved in;
  - a quarantine and a `pagehide` journal behaved as specified.
- **Person check.** Chrome, Firefox and Safari; carried to VER-23.

## Findings

None blocks marking. N1 and N2 are filed together as PLAT-34 (opencode-ruling.md F1).

- **N1 (filed). Opening IndexedDB has no bound.** `open_web_storage` waits on
  `indexedDB.open(...)` for `success` or `error`, with no timeout, and the game starts only from
  `done`. If the request never settles, the page shows no game and no message. WebKit has
  shipped bugs where an open never settled on a page's first load. A bounded wait, set by a
  timer and not a loop, should fall back to local storage with a reason, and a late answer
  should close the database and change nothing.
- **N2 (filed). No `blocked`, `versionchange` or `close` handling.**
  - With version 1 fixed, `blocked` cannot fire today. The first schema bump, though, would wait
    on any open tab of an older build.
  - A database the browser closes (for example when site data is cleared) makes every later
    write fail to start. Each failure warns and journals, so saves still land in local storage,
    but with one warning per write.
  - What to do: handle `blocked` as an error, close on `versionchange`, and on `close` switch to
    local storage with one warning.
- **N3 (folded into F1 as a decision). A crash window can bring back an older save.** Take a key
  journaled at transaction s, after an abort or a `pagehide` from which the page came back. If a
  later transaction s+1 commits to disk and the tab dies before its `complete` event runs, the
  next start reads the journal's older value over IndexedDB's newer one. The window is narrow
  (between the commit and the event's dispatch). The fix is either a generation stored with
  each value and each journal entry, or a sentence in `storage.rs` saying so. F1 asks the plan
  to pick one.
- **N4 (note).** When `try_issue` fails after setting the handlers, the save warns twice: once in
  `issue`, then again from the abort event. It does no harm.
- **N5 (note).** Local-storage `euc:` entries that do not decode are skipped at start without a
  word and stay in place. Under PLAT-24, `read_file` named them as damaged. F1 asks for one
  warning that names them.
- **N6 (as built, recorded).** Two tabs of one game each keep their own copy, and the last
  writer wins. The Built paragraph says so. An abort journal in one tab can also shadow a later
  save made in another tab, which is the same single-writer limit.

## Result

Clear to mark. The journal rule holds in the code, nothing blocks, native storage is untouched,
and the stated promise matches the code. N1 to N3 are filed as PLAT-34, which does not block.
The three-browser person check is carried to VER-23.
