# IO-37 ruling: `Content` mounts with a trusted key on every route

Decision Maker for Ollie (delegated), 2026-12-23. **Model:** I ran as Claude Opus 5.6 (`claude-opus-5-6`). Ollie's instruction names Opus 5.5 at high effort; this session could not select that model, and I cannot confirm the effort level it ran at.

The implementer checks this in as `reviews/io37-ruling.md`.

**Read at `8e78c65`:** AGENTS.md; "Rules for every work package"; IO-22, IO-24, IO-25 and IO-37 in the build spec; `reviews/io24-ruling.md`, `reviews/io25-ruling.md`; the io-streaming spec (mount stack, Data formats, threat model, invariants); `web-play.md`; `docs/guide/web.md`; `euc_io` (`lib.rs`, `signing.rs`, `ranged.rs`, `package.rs`); `euc_asset_pipeline/src/content.rs`; `euc_client` (`content.rs`, `web.rs`, `client.rs`); `euc_package` (`sign.rs`, `pack.rs`, `web.rs`, `verify.rs`, `release_build.rs`, the CLI and agent surface); `xtask/src/web.rs`; the new-game scaffold. `reviews/io22-plan-ruling.md` is not in the checkout, so C6 is taken from the text that quotes it.

## What I found

- The verified mounts exist on `Vfs` (file, memory, ranged), but only `euc_package`'s tests and `verify.rs` use the checks. `Content::open_on` mounts every package itself, unverified.
- `ranged_package` opens a `Content` of its own to fetch the start set, before the game opens another. Both must verify.
- A desktop pack signs every `.mpak` with the manifest's key. **A web release signs nothing**: neither `xtask web` nor `pack_web` takes a key. IO-37 must add that, or there is nothing to verify in a browser.
- Packs are often signed with throwaway keys: playtest builds, and the MCP server's `package_pack` key, made in memory. A release key written in a game's source would make those packs refuse their own content, and so would every unsigned dev cook.
- `Vfs` picks the first mount that has an asset or a path, so today any unverified mount above `BASE`, or a newer one at `BASE`, shadows a verified package. `mount_mod` answers only for its allow-list, by id and never by path. Nothing in the engine calls it yet.
- **Probe** (`/tmp/probe37`: Rust 1.99, fat LTO, `opt-level = "z"`, stripped, native Linux and wasm32). A string taken with `option_env!` through a macro in the game crate stays whole in the binary, exactly once. Changing or unsetting the variable rebuilds. A malformed value fails the compile through a `const` check. `wasm-opt` was not installed, so its output is not covered by the probe.

## Rulings

### 1. Status, size, process

- **P5, buildable now.** Size **L**, not M: it changes `euc_io`, `euc_asset_pipeline`, `euc_client`, `euc_package` and `xtask`.
- **Depends on** IO-22, IO-24, IO-25, PKG-24. All are on main. It is not marked `done` before they are.
- **No separate security plan.** No package byte and no signed message changes. This ruling plus an adversarial security review of the PR is enough, as for IO-24 and IO-25. The review lists every route from a source to a mounted package and confirms C1 to C6 below. It may be delegated.
- **No new third-party crate** in the workspace. `xtask` takes the existing workspace dependency `ed25519-dalek`, to sign its own fixture (point 6).

### 2. How a game ships its key: the build puts it in the binary

**The public key is compiled into the game's binary or wasm by the tool that will sign the package.** It is not in the page, a setting, a file beside the game, or the game's source.

- The build variable is `EUC_CONTENT_KEY`. Its value is the marker `euc-content-key:` and then the ed25519 public key as 64 lowercase hex digits.
- The game takes it with one line, which the new-game scaffold and the web fixture write:

  `desc.content_key = euc_client::content_key!();`

- Unset gives `None`. A malformed value is a compile error. A value that is not a valid curve point is a load error. It is never treated as "no key".
- **A key is named by its key id**: the first 16 hex digits of the key's blake3, as `PublicKey::key_id` already gives. Every message uses that name.

Why not the alternatives:

- *In the page beside the pin*: the pin already does all the page can do. A key there would only repeat the page's own trust.
- *A `.pub` file included by the game's source*: it breaks throwaway-key packs and unsigned dev cooks, and it needs a second switch to turn it off.
- *A file beside the binary, or "only when installed"*: deleting that file would turn checking off.

One binary trusts one key. Rotating a key means a new build whose content is signed with the new key.

### 3. No key

| Build | Key | Behaviour |
|---|---|---|
| `cargo run`, studio Play, `xtask web` without `--key` | none | As today. Folders and unsigned packages load; the page's pin is still checked. |
| Any build from before this WP, or a game without the macro line | none | As today. |
| A web release without `--key` | none | Allowed. The pin still holds. The report says `content signature: not checked (built without --key)`, and the page logs `euc: content signature not checked: this build carries no content key` once, as information. |
| A desktop or store pack | the signing key | Checked. Packs without `--shipping` whose binary has no key are allowed, with one report line. |
| A `--shipping` pack that holds a `.mpak` | the signing key | **Refused when the binary carries no key.** |

There is no setting, `ClientDesc` flag, page meta or cargo feature that makes a build with a key accept unsigned content.

### 4. Verification on each route

With a key, `Content` mounts only a package that is signed with that key and carries block leaves.

| Route | Order of checks |
|---|---|
| Ranged fetch | Tables in; pin (`from_ranged`); signature, in the `Content` that `ranged_package` opens; only then the start set is fetched. The game's own `Content` checks both again. |
| Whole fetch after a 200, and whole fetch of a package without range chunks | `pinned_memory` checks the pin, then the signature, on the immutable bytes; `Content` checks the signature again on the same `Arc`. |
| Each content variant | As its route. The pin is looked up by URL; the key is the same for all. |
| Package file (native) | Signature at open. The leaf check runs on every read, whatever `io.verify_blocks` says. |
| Folder | **Refused** with a key: a folder has no signature. This includes `EUC_..._CONTENT` naming a folder, and a folder found beside the executable. |

- The pin and the signature are both required when both exist. The pin comes first, so an older release signed with the right key still says `WrongPackage`.
- `io.*` settings cannot weaken any of this.
- The `.mreg` beside a native package stays unsigned. It holds no content bytes, its build id must match, and the signed manifest covers it. Closing that is IO-40.
- Dedicated servers and tools do not use `ClientDesc` and do not change.

### 5. Errors

- New `IoError::Untrusted { package: String, key: String, why: SignatureFault }`. Its text is "`` `<package>` is not signed with this game's content key <key id>: <why>``".
- `SignatureFault` and its text:
  - `NotSigned`: "the package is not signed"
  - `NoBlockHashes`: "the package has no block hash table: re-cook it"
  - `Mismatch`: "its signature does not match: it was signed with another key, or its header or tables changed"
  - `Folder`: "it is a content folder, and this build loads only its signed package"
- Every existing verified mount and `verify_package_signature` return it. Tests that match the old strings are updated only where the words changed.
- **A refusal is a load error and ends there.** There is no unverified mount and no other route, URL, variant or folder. Native: `Client::new` returns the error. Browser: `fail` writes it to the loading line and the console.
- A block changed after the mount is `IoError::Corrupt` at every read, as today.

### 6. Building, signing and packing

**Environment and scan.** `euc_package` gains `content_key.rs`:

- `CONTENT_KEY_ENV`, `CONTENT_KEY_PREFIX`, `content_key_value(&PublicKey) -> String` and `parse_content_key(&str) -> Result<euc_io::VerifyingKey, PackageError>`, in the base crate;
- under `tools`, `find_content_keys(binary: &[u8]) -> BTreeSet<[u8; 32]>`, which finds each prefix followed by exactly 64 lowercase hex digits. The bare prefix in the parser is not a key.

**`euc-package`:**

- `package --game` (its own build) sets `EUC_CONTENT_KEY` from `--key` when `--content` holds a `.mpak`, and removes the variable otherwise.
- New `content-key --key <secret key or .pub>` prints the variable's value, for a binary built elsewhere and passed with `--binary`.
- New `sign-content --key <file> --project <dir> <package>...` signs packages in place with `euc_io::sign_package`. It refuses a key inside `--project`, as `SigningKey::load` does.

**`Packager::pack`** scans the staged executable:

| Keys found | Result |
|---|---|
| none | Allowed, unless `--shipping` with a `.mpak` (point 3). |
| exactly the signing key, and the image holds a `.mpak` | Allowed. |
| the signing key, but no `.mpak` | Refused: the game would refuse its content folder. |
| any other key, or more than one | Refused, naming the key ids. |

**`xtask web --key <file>`:**

- It builds the wasm with the variable set, signs the copies it puts in the site (never the cook's output), then pins them. The digest is the same before and after signing.
- It fails when the built wasm does not carry that key: "the game does not take its content key: add `desc.content_key = euc_client::content_key!();`".
- Without `--key` it removes the variable from the build's environment, so a stray export cannot decide.
- It runs `euc-package` for the key work, as it already does for `--package`.

**`pack_web`** takes no secret key. After `wasm-opt` it scans the final wasm:

- one key: every package it ships must verify with that key, or the release is refused before anything is written;
- more than one key: refused;
- no key: today's behaviour, with the report line from point 3.

`WebRelease` gains `content_key: Option<String>` (the key id), and `report()` prints it. Because the scan reads the final wasm, a `wasm-opt` that split the string would show as "no key". `xtask web --key --package` therefore also fails when the release reports no key.

**The fixture** (`xtask web --smoke`) is always signed. Its key is derived at run time from the label `euc web smoke fixture`, as the existing test keys are, through a small `PackageSigner` in `xtask`. Its value is constant, so the fixture does not relink on every run. No key text is checked in anywhere.

### 7. C6: may an unverified mount shadow a verified package?

**No.** For every asset and path a verified mount holds, only a verified mount answers, whatever the priorities. **The one exception is `mount_mod`, only for the asset ids in its allow-list, and never by path.**

- `Vfs` records trust itself, from which call made the mount. A `MountSource` cannot claim it.
- **By id:** take the first mount in priority order, as today. If it is unverified and any verified mount holds the id, take instead the first mount in priority order that is verified or a mod mount.
- **By path:** the verified mounts answer first, in priority order, then the rest.
- With no verified mount in the stack, resolution is exactly as today, so dev overlays and tests do not change.
- An unverified mount may still **add** assets and paths no verified mount holds.
- A verified patch or DLC package shadows a verified base package by priority, as the mount stack says.
- The result is cached per id, and every mount or unmount clears the cache, as today.

Why mods are allowed: replacing listed assets is what the P7 mod mount is for, and the loader checks the mod's own signature. The allow-list is the consent, so it must be **the ids the mod asks for that the game also permits**, never the mod's list alone. That rule goes in `mount_mod`'s documentation and in SCRIPT-09's scope. A game that wants no mods mounts none.

### 8. API (binding)

```rust
// euc_io
pub enum SignatureFault { NotSigned, NoBlockHashes, Mismatch, Folder }       // Display as in point 5
// IoError::Untrusted { package: String, key: String, why: SignatureFault }
impl VerifyingKey { pub fn id(&self) -> String }                             // equals euc_package's key_id
impl Vfs {
    /// Checks signed, leaves and signature, then mounts as verified.
    pub fn mount_verified(&self, mount: PackageMount, key: &VerifyingKey, priority: i32)
        -> Result<MountId, IoError>;
}
pub struct MountInfo { /* as today */ pub verified: bool }

// euc_asset_pipeline
impl Content {
    pub fn open_trusted(source: ContentSource, settings: &IoSettings,
        jobs: Option<Arc<JobSystem>>, key: &VerifyingKey) -> Result<Self, AssetError>;
}

// euc_client
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentKey(/* private &'static str */);
impl ContentKey {
    pub const fn from_build(value: Option<&'static str>) -> Option<Self>;    // panics at compile time
    pub fn verifying_key(&self) -> Result<euc_io::VerifyingKey, String>;     // reads through black_box
}
macro_rules! content_key { () => { /* const from_build(option_env!("EUC_CONTENT_KEY")) */ } }
// ClientDesc gains: pub content_key: Option<ContentKey>   (None in ClientDesc::new)
pub fn pinned_memory(url: &str, bytes: Arc<[u8]>, pin: Option<PackageDigest>,
    key: Option<&VerifyingKey>) -> Result<ContentSource, String>;
```

- The three `mount_package_*verified` functions keep their signatures and go through `mount_verified` at `priority::BASE`.
- `Content::open`, `open_with` and `open_with_jobs` keep their signatures and stay unverified. Their docs say so and point to `open_trusted`.
- `euc_io` depends on nothing new. `EUC_CONTENT_KEY` and its prefix are defined once, in `euc_package`, which `euc_client` already links. The macro needs a literal, so a test holds the two equal.
- `io_mounts` lists `verified` for each mount. The tool's version rises by a minor step, and its catalogue golden is updated.
- On success a browser logs `euc: content signed by <key id> (build <build id>)`.

### 9. Settings

**None.** A key is not a tunable, and a switch would be a downgrade lever.

### 10. Tests (names binding)

All keys are generated or derived in the test.

`euc_io`:
- `an_unverified_mount_never_shadows_a_verified_package`: by id and by path, at a higher priority and at the same priority when newer, through `read`, `read_prefix`, `read_asset`, `read_asset_range`, `read_stored`, `stored_sizes`, `asset_levels` and `resolve`, with the unverified mount added before and after.
- `an_unverified_mount_may_add_what_the_package_lacks`
- `a_mod_shadows_a_verified_package_only_for_its_allowed_ids`
- `a_verified_patch_shadows_a_verified_base`
- `without_a_verified_mount_priorities_are_unchanged`
- `each_refusal_names_its_fault_and_the_key` (file, memory, ranged)

`euc_asset_pipeline`:
- `trusted_content_opens_only_its_signed_package`: file, memory and ranged, each against unsigned, another key, no leaves and changed tables.
- `trusted_content_refuses_a_folder`
- `a_trusted_ranged_package_fetches_nothing_before_its_signature_checks` (counts fetches)

`euc_client` (native):
- `a_content_key_reads_or_is_an_error`
- `the_key_variable_is_packagings`
- `pinned_memory_wants_the_pin_and_the_signature`: an old release signed with the right key gives `WrongPackage`; the pinned digest signed with another key gives `Untrusted`.
- `a_client_with_a_key_refuses_unsigned_content` (offscreen, no fallback)

`euc_package`:
- `content_keys_are_found_whole_in_a_binary`
- `a_pack_refuses_a_binary_that_trusts_another_key`
- `a_shipping_pack_with_packages_needs_a_content_key`
- `a_keyed_binary_without_a_package_is_refused`
- `the_pack_build_sets_the_content_key`
- `a_web_release_ships_only_packages_its_wasm_trusts`
- `signing_content_refuses_a_key_in_the_project`
- the existing `a_web_release_is_the_same_bytes_twice`

Existing shipping fixtures may add the marker to their stand-in binary. That is not weakening a test.

`xtask`:
- `web_key_arguments_parse`
- `a_wasm_without_the_key_is_refused`
- `a_wrong_signature_must_stop_the_page_and_say_so`
- The browser smoke, dev and `--package`, plays the signed fixture. It requires the signed line, then serves the fixture unsigned and signed with another key, **each with a matching pin**, whole and ranged. Each must stop with the `Untrusted` text and load nothing. The digest leaves the signature out, so a matching pin proves the signature check stands by itself.

**Mutants, each failing a test:** the key ignored in `open_trusted`; in `ranged_package`'s first open; in `pinned_memory`; the shadow rule dropped for ids; for paths; the mod exception widened to every mod asset; the packer's key comparison dropped.

### 11. Done when (from `engine/`)

- `cargo test -p euc_io -p euc_asset_pipeline -p euc_client -p euc_package -p xtask`
- `cargo test -p euc_engine_mcp --test contract`
- `cargo clippy -p euc_client --no-default-features --target wasm32-unknown-unknown -- -D warnings`
- `cargo run -p xtask -- web --smoke`, then `cargo run -p xtask -- web --smoke --package`, in Chromium. Without Chromium the WP does not go to `review`.
- One smoke with binaryen 110 or newer installed, since the key must survive `wasm-opt`. If none can be installed, the PR says so.
- `cargo run -p xtask -- check-settings`, `check-plan`, `check-server`
- last, `cargo run -p xtask -- ci`, with cargo-deny run.

The PR records the fixture's wasm size before and after: signature checking becomes reachable in a browser.

**Conditions.**

- **C1.** Every route in point 4 checks the signature before any block is read and before any chunk past the tables is fetched.
- **C2.** The check uses the header and tables the reader parsed. Nothing is read or fetched again for it.
- **C3.** A refusal never falls back.
- **C4.** Nothing but the absence of a compiled-in key turns checking off.
- **C5.** Trust is set only by `Vfs`.
- **C6.** The secret key is read only by `euc-package`, from outside the project, and never printed.

### 12. Docs in the same PR

- **io-streaming spec:** an Implementation status paragraph; "Still to do" loses IO-37; the VFS section gets point 7's rule; the threat model puts a package signed with another key, or unsigned, in scope and met, and keeps the page's and wasm's own integrity, key custody and the player's own disk out; `mount_mod`'s sketch comment.
- **web-play.md, Content:** "The package's signature check runs either way" becomes true for a release built with `--key`; drop "Not yet met over HTTP". No section is marked Decided.
- **packaging spec:** Implementation status, and the two new commands.
- **`docs/guide/web.md`:** `keygen`, `--key`, what "is not signed with this game's content key" means, and keep the key outside the repository and backed up.
- **`docs/guide/start.md` and `docs/games.md`:** the one `content_key!()` line for an existing game. The `make-a-game` skill's release step names `--key`.
- **`docs/agents.md`**, if it describes `io_mounts`.
- **Build spec:** IO-37 as below, the follow-up filed, one line in SCRIPT-09 (point 7's allow-list rule) and one in PKG-09 (patch and DLC packages mount through `mount_verified`).
- **`progress.md`:** the io-streaming and packaging rows.
- This ruling, as `reviews/io37-ruling.md`.

### 13. Person checks

- The adversarial security review (point 1). It may be delegated.
- Nothing else blocks `review`. Making and keeping the real release key is a person's job before the first signed release; agents never hold it.

### 14. Must-nots

- No key, public or secret, and nothing that looks like one, in the repository.
- No change to the package format, the signed message or the page's digests meta.
- No setting, feature or environment variable read at run time that loosens the check.
- No mod loader, DLC mount or `.mreg` signing.
- Status goes to `review` only.

## Replacement text for IO-37 (build spec)

> | P5 | L | IO-22, IO-24, IO-25, PKG-24 | todo |
> **Goal.** A release carries its content key, compiled in by the tool that signs its package, and `Content` mounts only the package signed with it on every route, the page's pin checked as well; a refusal is a load error. An unverified mount never shadows a verified package, except a mod's allowed ids. Ruling: `reviews/io37-ruling.md` (points 2 to 10 are the design, API and tests). **Read first.** That ruling; `reviews/io24-ruling.md`; the module spec's threat model and mount stack; `euc_io` `lib.rs` and `signing.rs`; `Content::open_on`; `euc_client` `web.rs`; `euc_package` `pack.rs` and `web.rs`; `xtask/src/web.rs`. **Tests, Done when, Review.** Ruling points 10 and 11.

## Follow-up to file

IO-38 is the highest IO number on main and on every branch in this checkout. Check again when filing.

- **IO-40 The registry beside a package is checked with it.** P6, S, depends on IO-37. A `.mreg` beside a package can redirect one asset id to another and is trusted by its build id alone. Bind it to the signed package (its digest in a signed asset, or a signature of its own), and refuse a mismatch when the build carries a key.

## For Ollie

Nothing blocks this. For information: before the first signed release, someone must run `euc-package keygen --release` and keep that file safe and backed up. If it is lost, a fresh install signed with a new key works, but a launcher that trusts only the old key refuses patches signed with the new one.
