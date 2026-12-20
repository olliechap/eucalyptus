# IO-24 ruling

Pin the expected build and serve content at versioned URLs.

Decided by the Decision Maker on Ollie's delegation (he is away), 2026-12-19. To be recorded by the
implementer as `reviews/io24-ruling.md` and summarised in IO-24's **Ruling** paragraph in
`docs/game-engine/build/assets/io-streaming.md`.

Sources read: AGENTS.md; `docs/game-engine/build/README.md` (Rules for every work package); the
module spec `docs/game-engine/modules/assets/io-streaming.md` (Implementation status IO-16, IO-17,
IO-21, IO-22, IO-23, IO-25; Data formats; threat model); the build spec's IO-22, IO-23, IO-24 and
IO-25 entries; `reviews/io25-ruling.md`; `euc_io` (`package.rs` `signed_prefix`, `from_ranged`,
`from_shared`; `signing.rs` `message`; `lib.rs` mounts and `IoError`); `euc_asset_pipeline`
`content.rs` (`Content::open_on`); `euc_client` `content.rs` and `web.rs` (`with_content`,
`fetch_range`, `ranged_package`, `fetch_package`); `euc_package` `web.rs` (`pack_web`,
`hashed_name`, `_headers`); `xtask` `web.rs` and `web_static.rs`; `docs/game-engine/web-play.md`;
`docs/guide/web.md`. The IO-22 ruling (`reviews/io22-plan-ruling.md`) is not in this checkout's
`reviews/`; its C13 (ii) is quoted in the IO-24 entry and that is what is ruled on here.

## Where things stand

- A signed package over HTTP has every block checked against its signed leaf (IO-22, IO-25). The
  signature proves who made a package, not which one this page expects. An older, validly signed
  package served in its place mounts. `Content` has no trusted key, so in a browser today any
  package with self-consistent leaves mounts.
- PKG-24 already gives a web release versioned URLs. `pack_web` names the package
  `content.<16 hex of blake3(file)>.mpak` (and `content-etc2.<hex>.mpak`), names it in
  `<meta name="euc-content">` / `euc-content-variants`, and `_headers` marks hashed files
  `public, max-age=31536000, immutable` and the page `no-cache`. Nothing checks that the bytes
  that arrive are that package: the name's hash covers the whole file, and a ranged reader never
  holds the whole file.
- The reader already computes, at open and from the bytes it parsed, the blake3 the signature
  covers besides the root (`signed_prefix`: the header with `FLAG_SIGNED` set and the signature
  zeroed, which covers the reserved bytes since IO-23, then `HEADER_SIZE..data_off`). Today it
  does so only for signed packages and the signer.

## Rulings

### 1. Milestone, size, dependencies, process

- **P5**, confirmed. **M**, confirmed.
- **Depends on IO-22, IO-23, IO-25.** The digest is built from IO-25's `signed_prefix` and relies
  on IO-23's reserved header bytes. Both are merged on main and in `review`, so work may start
  now. IO-24 is not marked `done` before they are.
- **No separate security plan.** IO-24 changes no package byte and no signed message. It adds a
  domain-separated hash of bytes the reader already hashes, and a client check that only narrows
  what mounts. This ruling plus an adversarial security review of the PR is enough, as for IO-23
  and IO-25. The review lists every route from the page to a mounted package and confirms that
  each checks the pin before any block is read or any chunk past the tables is fetched. The
  routes are: ranged; whole fetch after a 200; whole fetch of a package without range chunks;
  each content variant.

### 2. What is pinned, where it lives, how it is checked, what a mismatch does

**What: the package digest, not `build_id` and not the bare Merkle root.**

- Define in `euc_io::package`:

  `digest = blake3(field("euc.mpak digest v1") || signed_prefix || merkle_root)`

  Here `field` is the content hasher's length-prefixed field, as the Merkle root uses it, and
  `signed_prefix` is IO-25's digest.
- What it covers: every header byte (`build_id`, flags, reserved bytes 198..4096), every table,
  the block hash table, the path table, the dictionaries and the root. With the per-read leaf
  check, it pins every byte that is decoded.
- It leaves out only the signature field and the signed flag's state. So a package has the same
  digest before and after `sign_package`, and the cook's output and the signed release pin
  alike.
- Why not `build_id`: anyone who writes a package can write any `build_id`. It pins nothing
  unless a signature is checked, and `Content` checks none.
- Why not the bare root: it pins the blocks but not the tables that map assets to blocks.
- The digest is integrity, not authenticity. It needs no key, so it protects web content today.
  When a key arrives (IO-37 below), both are checked.
- `build_id` appears in error and log text so a person can read which build arrived.

**API (binding names):**

- `euc_io::package::PackageDigest([u8; 32])`:
  - `to_hex` gives 64 lowercase hex characters.
  - `from_hex` refuses anything else: other lengths, uppercase, or a prefix.
  - `Display` writes the hex.
- `PackageReader::digest(&self) -> Result<PackageDigest, IoError>`:
  - Built at open from the bytes the reader parsed, never a re-read (the IO-25 rule).
  - `signed_prefix` is now computed for every package that carries `FLAG_BLOCK_LEAVES`, not
    only signed ones.
  - A package without leaves is refused with `IoError::Package("<name> has no block hash table,
    so it cannot be pinned: re-cook it")`. Without leaves the root is not checked block by block
    on every read, so a pin would not pin the blocks.
- `PackageReader::check_pin(&self, expected: &PackageDigest) -> Result<(), IoError>`.
- New `IoError::WrongPackage { package: String, expected: String, found: String, build_id: u128 }`.
  Its message: "`<package>` is not the package this build expects: it has digest `<found>`
  (build `<build_id:032x>`), the page pins `<expected>`; the server is serving another release
  of it (a rollback, or a deploy in progress)".
- `RangedBytes::with_pin(self, PackageDigest) -> Self` and `RangedBytes::pin()`.
  `PackageReader::from_ranged` checks a stored pin after it checks the leaves against the root
  and before it returns. Every reader made from those bytes is therefore pinned, including the
  one `ranged_package` opens for `fetch_start` and the one the game's `Content` opens, and the
  check runs before any chunk past the tables is fetched.
- Memory route: `euc_client::content::pinned_memory(url, bytes: Arc<[u8]>, pin:
  Option<PackageDigest>) -> Result<ContentSource, String>`. It opens
  `PackageReader::from_shared` on the same `Arc` and checks the pin before it returns
  `ContentSource::Memory`. The bytes are immutable, so the bytes checked are the bytes mounted.
  It is a plain function so that it is tested natively.
- No `Vfs` or `Content` signature changes in this WP.

**Where it is baked in: the release page, not the wasm.** This amends the WP text ("baked into
its wasm"), for these reasons:

1. **Same trust.** The threat model (module spec, Data formats) already treats the page and the
   wasm it loads as the root of trust: "trust in the wasm and the page that carry the key" is
   out of scope. The page chooses which wasm loads (by hashed name), so a pin inside the wasm is
   not stronger than one in the page. Whoever can change the page can point it at another wasm.
2. **No coupling.** A wasm pin would make every content-only release rebuild the wasm, change
   its hash and make every player download it again. It would also force the cook to run before
   the wasm is compiled. `pack_web` today packs a wasm that is already built.
3. **Precedent.** The WebTransport certificate hashes (`--gateway-cert-hash`) are pinned in the
   page in the same way.
4. **Variants.** A page with BC and ETC2 variants pins each package without any build-time
   plumbing.

**Format.** `pack_web` writes one more meta:

`<meta name="euc-content-digests" content="<url> <64 hex>; <url> <64 hex>">`

- It has one entry for every package URL the page names, from `euc-content` and from every
  `euc-content-variants` entry.
- The constant is `euc_package::web::CONTENT_DIGESTS_META`. The client uses the same literal, as
  it does for `euc-content`.
- The URL is matched as the exact string the page names, after trimming. A versioned scheme
  later uses a new meta name; the digest's own version is its domain tag.

**How the client checks it.** `euc_client::content` gets three helpers. Each is native-testable.

- `parse_content_digests(&str) -> Result<BTreeMap<String, PackageDigest>, String>`. A malformed
  meta is an error, not ignored: bad hex, a missing digest, or one URL given two different
  digests.
- `content_pin(digests: Option<&BTreeMap<..>>, url) -> Result<Option<PackageDigest>, String>`:
  - Meta absent: `Ok(None)`.
  - Meta present but no entry for the URL: `Err("the page pins its packages but not <url>")`.
  - Otherwise: `Ok(Some(digest))`.
- `web::with_content` looks up the pin for the URL that `chosen_package` picked, then:
  - passes it to `RangedBytes::with_pin` on the ranged route;
  - passes it to `pinned_memory` on both whole-fetch routes (a 200 to a `Range`, and a package
    without range chunks).
- On success, one console line: `euc: content pinned <first 16 hex> (build <build_id>)`.

**On mismatch, in any build (no release or dev switch in the wasm):**

- Loading stops, and the error goes to the loading line and the console through `fail`.
- There is no fallback of any kind:
  - no unpinned mount;
  - no retry from `content.mpak` beside the page;
  - no other variant (a pinned BC failure does not try ETC2);
  - no retry by whole fetch after a failed ranged pin.

  `ranged_package` returning `Err` already ends `with_content`; keep it so.
- A malformed digests meta, and a pinned package without leaves, stop loading in the same way.

**When the page carries no digests meta:**

- The client loads unpinned and logs one console warning: `euc: content not pinned: the page
  names no euc-content-digests (a release from euc-package pins it)`.
- This is the only unpinned web route. Every engine-written release page pins, so no release
  route can fall back to unpinned.
- A pin switch compiled into the wasm is rejected:
  - Whoever strips the meta controls the page, and the threat model already concedes that.
  - The wasm cannot tell a release page from a dev one, because the packer packs an
    already-built wasm.

**Dev and editor builds:**

- `xtask web` (the dev site) also writes the digests meta for each `--content` and
  `--content-etc2` package it copies, when that package has leaves (every `web-client` cook does
  since IO-25). It keys them `content.mpak` and `content-etc2.mpak`. So the dev smoke runs the
  pinned path too.
- For a package without leaves, `xtask web` writes no meta and prints one line saying the
  content is not pinned and why. The 2D fixture packages (`fixture_package`,
  `fixture_ranged_package`) are written with `set_block_leaves(true)`, so the smoke covers the
  pinned whole-fetch and ranged routes.
- Native dev runs, the studio, the editor and dedicated servers read `Folder` or `Package` from
  disk: unchanged and unpinned (see 4).
- A game's own page (`--page`, VER-57) may carry the meta. `xtask web --smoke --no-browser`'s
  `check_page` checks it when present:
  - every package the page names has an entry;
  - each digest matches the file in the folder.

  A page that names packages without the meta gets one warning line, not a failure. Pinning a
  hand-written page is the game's choice, and the guide says how (6).

### 3. Versioned URLs, what packaging emits, cache headers, mixed builds

**URL scheme: keep PKG-24's content-hashed names. No `content/<build_id>/` folders.**

- `content.<16 hex>.mpak` is already a URL that names one file for ever. A folder per build
  adds nothing, and it would make two copies of the same package under two URLs.
- The 64-bit name hash is a cache key, not a security property. The full 256-bit digest in the
  page is the security property.

**`pack_web` (euc_package) changes:**

- For each package it ships, it opens the package with `PackageReader::from_shared`, runs
  `verify_all`, and computes `digest()`. It refuses a package that:
  - does not open;
  - has no leaves ("re-cook it for web-client");
  - fails `verify_all`.

  A release never pins broken content.
- It writes `euc-content-digests` beside `euc-content` and `euc-content-variants`, with one
  entry for each distinct package URL.
- `WebRelease` gains, for each package, its release path, `digest` and `build_id`, and
  `report()` prints them, so the release log records what it pins.
- The same site still gives the same release bytes (`a_web_release_is_the_same_bytes_twice`
  keeps passing).
- `_headers` is unchanged. Hashed files stay `public, max-age=31536000, immutable`, and the page
  stays `no-cache`, so a stale page is revalidated on every load.
- `If-Range` is rejected. It is not a CORS-safelisted header, so a package on another origin
  would need a preflight and host configuration. The length check, the pin and the leaves below
  already catch what it would catch.

**How mixed-build chunks are rejected.** There are four layers. Each is tested (5).

1. **Immutable URLs.** A correct host never serves two builds under one URL. A deploy adds new
   names and never rewrites old ones.
2. **The pin.** Another build's header or tables at the pinned URL fail `check_pin` at open,
   before any chunk past `data_off` is fetched.
3. **Length.** Every later 206 must give the same total length in `Content-Range` that the
   tables' response gave. Today `WebFetcher` drops it (`Ok(Some((bytes, _)))`). A different
   length fails that fetch with "`<url>` changed under its URL (its length was A, now B): the
   server is serving another build". Put the check in a native-testable helper in
   `euc_client::content` (`check_range_answer`), beside `parse_content_range`, and have
   `fetch_range` and `WebFetcher` use it. `WebFetcher` keeps the expected length.
4. **Leaves.** Any block whose bytes are not the pinned build's fails its pinned leaf before
   decode, with `IoError::Corrupt` as today. Its chunk is dropped and fetched again, and it is
   never decoded.

**Out of scope, recorded:**

- **Rollback of a whole release** (an origin serving an old page, wasm and package together).
  The client is the old one, so it cannot detect this. That is page integrity, which the threat
  model leaves out.
- **A stateful "never go below build N" in `localStorage`.** Rejected: a hostile page clears it,
  and it bricks honest rollbacks.

### 4. Native and desktop: web only in this WP

- **No pinning of native installs in IO-24.**
  - A native install's packages are local files. The installer or patcher placed them from a
    signed manifest that already records each `.mpak`'s Merkle root and whether it is signed
    (PKG-01), and `verify_install` checks them.
  - The local disk is the player's own, and a player rolling back their own install is not a
    threat this module defends.
- The real native rollback hole is the patcher accepting an older, validly signed manifest.
  `apply.rs` has no version order today. That is packaging's, filed as PKG-33 below.
- `PackageDigest`, `digest()` and `check_pin` are platform-neutral, so a later native use needs
  no new format.
- Dedicated servers: unchanged.

### 5. Settings, tests, the gate, docs

**Settings: none.**

- A pin is data a release writes for each package, not a tunable.
- A switch that turns pinning off would be a downgrade lever.
- Nothing is added to `io-streaming.settings.ron` or `package.settings.ron`, and no
  `live: true` changes. `xtask check-settings` must still pass.

**Tests (each named in the PR). Every key is generated in the test; nothing looks real.**

`euc_io` (`tests/ranged.rs`, `package.rs`, `tests/signing.rs`):

- `the_digest_is_the_same_before_and_after_signing`. Also, a cook-shaped package's digest
  equals the one `pack_web` writes.
- `every_header_and_table_byte_changes_the_digest`: a sweep over the header (including
  `build_id` and reserved bytes 198 and 4095), the TOC, the block table, a leaf, the path table
  and a dictionary byte. Each changes the digest, or the package no longer opens. The signature
  bytes and the signed flag do not change it.
- `a_package_without_leaves_cannot_be_pinned`: the `digest()` refusal, and the pinned ranged
  open refusal.
- **Rollback.** Two packages, v1 and v2, both validly signed with the same test key and both
  with leaves. The pin is v2's.
  - Serving v1 is refused with `WrongPackage` naming both digests and v1's `build_id`:
    - over HTTP, with zero range fetches past the tables (count the fetcher's calls);
    - from memory;
    - through `mount_package_ranged_verified` with the right key (a valid signature is not
      enough when pinned).
  - Without a pin, v1 mounts. That test documents the threat the pin closes.
- **Mixed build.** One `RangedBytes` whose fetcher serves v2's tables and, for chosen chunks,
  v1's bytes of the same length (both builds laid out so that their lengths match).
  - Every read touching a v1 chunk fails `Corrupt`, at every read, and is never decoded (a
    decode counter or the IO-22 pattern).
  - Reads of v2 chunks succeed.
- Mutants, each of which fails a test:
  - drop the pin check in `from_ranged`;
  - compute the digest without the header;
  - compute it without the tables or leaves;
  - accept a package without leaves.

`euc_client` (native unit tests in `content.rs`):

- `parse_content_digests`: good entries, bad hex, uppercase, a missing digest, a duplicate URL
  with conflicting digests (refused), and a duplicate URL with the same digest (accepted; the BC
  fallback is listed twice).
- `content_pin`: meta absent gives `None`; meta present without the URL is an error; a match
  gives the digest.
- `pinned_memory`: refuses a wrong package and a package without leaves, and accepts the right
  one.
- `check_range_answer`: a changed total length, a missing length after one was given, and the
  wrong range.
- A mutant that returns `Ok(None)` from `content_pin` when the meta is present fails a test.

`euc_package` (`web.rs`):

- The page carries `euc-content-digests` with each shipped package's digest, which equals
  `PackageReader::digest()` of the released file. Test it with one package, and with BC plus
  ETC2.
- A package without leaves, and one with a corrupt block, are refused before anything is
  written.
- The report lists the digest and `build_id`.
- The release is still the same bytes twice.

`xtask`:

- `check_page`: a page whose digest does not match its file is a miss, and a page naming
  packages without the meta gets a warning line.
- `xtask web --smoke` (browser) plays the fixture pinned, whole and ranged, in both dev and
  `--package`.
- One new negative case for each route, like the existing "a page without its package says so":
  the page pins a wrong digest, the loading line shows the `WrongPackage` text, and nothing
  else loads.

**Gate.**

- `cargo test -p euc_io -p euc_asset_pipeline -p euc_client -p euc_package -p xtask`.
- `cargo run -p xtask -- web --smoke --package` where Chromium is installed. Otherwise
  `--smoke --no-browser`, with the PR saying the browser smoke was not run and why.
- Last, `cargo run -p xtask -- ci` green (deny run, not skipped). The log goes under `ci-logs/`
  as usual.
- Status `review`. A person, or the delegated review, marks it `done`.

**Docs in the same PR:**

- Module spec `docs/game-engine/modules/assets/io-streaming.md`:
  - A new Implementation status paragraph "Done (pinned packages over HTTP, IO-24)".
  - Remove "Over HTTP: rollback pinning and versioned URLs (IO-24)" from Still to do.
  - Data formats: add a "Package digest" bullet with the formula.
  - Threat model: rollback of a package under a pinned page is now in scope and met. Rollback
    of a whole release by the origin that serves the page stays out.
- Build spec IO-24: a **Ruling** paragraph summarising this, **Built**, status `review`, and the
  dependency row IO-22, IO-23, IO-25. File IO-37 there.
- `progress.md` row 9 (IO and streaming): "provisionally, rollback pinning (IO-24)" becomes
  "packages over HTTP pinned by the page's digest (IO-24, review)".
- Packaging: `docs/game-engine/modules/build-ops/packaging-deployment.md` Implementation status
  (PKG-24's paragraph: the page pins each package, and `pack_web` refuses packages without
  leaves or with corrupt blocks), and its `progress.md` row. File PKG-33 and PKG-34 in
  `docs/game-engine/build/build-ops/packaging-deployment.md`.
- `docs/game-engine/web-play.md`, Content section: content integrity over HTTP is now met by the
  page's pin. "The package's signature check runs either way" is still not met (no trusted key,
  IO-37). No section is marked Decided.
- `docs/guide/web.md`, "Package a release": the release pins its packages, and what a "not the
  package this build expects" error means and how to fix it (purge the page from the CDN; never
  re-upload under a hashed name). Deploy guidance:
  - upload every file but `index.html` first, then `index.html` and `_headers`;
  - keep the previous release's hashed files at least until the next release has been live
    longer than a play session (a day at minimum, a week is safer);
  - never put different bytes under a hashed name;
  - the host must answer `Range` on the package's own bytes, with the full length in
    `Content-Range`;
  - how a game's own `--page` pins (copy the meta `xtask web` writes).
- `make-a-game` skill: no change to the order of work. Touch it only if it describes uploading
  a release; it does not today.

### 6. Follow-up WPs to file

Highest numbers on origin/main: IO-36 and PKG-32.

- **IO-37 `Content` mounts with a trusted key on every route.**
  - P5, M. Depends on IO-22, IO-25, IO-24.
  - The module spec's "Still to do" item, which has no WP today, including IO-22 ruling C6:
    can an unverified higher-priority mount shadow a verified package?
  - A game ships a public key, and every route mounts verified with the pin checked as well; a
    refusal is a load error.
  - This is what makes web-play.md's "the signature check runs either way" true.
- **PKG-33 The patcher refuses a build older than the install.**
  - P6, M. Depends on PKG-06, PKG-14.
  - The signed manifest carries a release sequence number. `Patcher::apply` refuses a manifest
    whose sequence is not above the installed one, unless a signed rollback marker allows it.
  - Tests: an older, validly signed manifest is refused before anything is written.
- **PKG-34 The release page pins its module and wasm.**
  - P6, S. Depends on PKG-24, IO-24.
  - `pack_web` writes Subresource Integrity (`integrity="sha384-..."`) on the hashed module
    script, and the page hands `init` a `Request` for the wasm with its `integrity`.
  - This matters once the module and wasm are served from an origin other than the page's.
  - Tests: the page check sees the attributes, and a changed wasm fails to start in the smoke.

### 7. Third-party crates

- None. `blake3` is already a dependency of `euc_io` and `euc_package`, and its
  `Hash::to_hex`/`from_hex` cover the hex.
- The web code keeps `wasm-bindgen-futures` and `web-sys` as it uses them today.
- No async runtime is added to any client crate; `xtask check-server` stays green.
- `deny.toml` is unchanged.

## Conditions on the PR

- C1. The digest is computed only from bytes the reader parsed at open. No route reads,
  fetches or receives the header or tables again between the pin check and the mount.
- C2. Every route listed in 1 checks the pin before any block is read and before any chunk
  past `data_off` is fetched. A test counts fetches for the ranged route.
- C3. A pinned failure never falls back: no unpinned mount, no other URL, no other variant, no
  other route. The adversarial review confirms this by reading `with_content`, `ranged_package`
  and `fetch_package`.
- C4. No setting, no compile-time switch and no `ClientDesc` field turns pinning off for a page
  that pins.
- C5. Packages without leaves are never pinned: refused by `digest()`, by `pack_web` and by a
  pinned open.
- C6. The tests and docs in 5. The three follow-ups are filed in 6. Status `review`.
