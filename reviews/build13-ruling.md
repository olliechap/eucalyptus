# BUILD-13 release matrix as pipeline data: ruling (Decision Maker, 2026-12-18)

Delegated ruling while the owner is away. Check it in as `reviews/build13-ruling.md`; the WP text
and the new file's approval line cite that path.

## What I checked

- BUILD-13's outline joins two unrelated things: target rows as data, and checks on vet imports.
- Nothing release-shaped exists. `cross_build.rs` is VER-14's determinism comparison, not
  cross-compilation. Triples are hard-coded in `PlatformTarget::triple` (euc_package),
  `server.rs`'s `WEB_TARGET` and `web.rs`'s `TARGET`; no profile sets `target`, and `xtask build`
  has no target flag. Every triple below resolves offline (`rustc --print target-list`;
  `cargo metadata --offline --filter-platform x86_64-pc-windows-msvc` with no Windows std), and the
  gate already runs a Windows `cargo tree` (`the_feature_check_reads_the_profiles_target`).
- cargo-vet was never set up: no `supply-chain/`, no vet step, not installed here; only
  `euc_build`'s `tool_missing`/`install_hint` tests know the name. No imports exist to check.
  BUILD-D6 and the module spec ("an empty cargo-vet store with the first-party policy recorded by a
  human") reserve the vet policy to a person. `engine/ci` is protected (qa-lead).
- PKG-10 (console export) is P6, `blocked: decision (console SDK access)`. BUILD-46 is the highest
  BUILD number in use.

## Ruling: split

BUILD-13 keeps its title, P5, M, BUILD-08 and `todo`. Its scope becomes the release matrix for PC,
dedicated server and web, with no console rows. The vet work becomes BUILD-47 and BUILD-48, and
console rows become BUILD-49.

### 1. BUILD-13: the release matrix

**Data.** A new file, `engine/ci/release-matrix.ron`, protected under `engine/ci`. This ruling is
the qa-lead sign-off (delegated) for these six rows only. The file carries
`// Approved: reviews/build13-ruling.md, qa-lead (delegated, 2026-12-18)`. A later row change needs
a person.

| name | kind | profile | target |
|---|---|---|---|
| `windows-x86_64` | Client | `client-ship` | `x86_64-pc-windows-msvc` |
| `linux-x86_64` | Client | `client-ship` | `x86_64-unknown-linux-gnu` |
| `macos-aarch64` | Client | `client-ship` | `aarch64-apple-darwin` |
| `server-linux-x86_64` | Server | `server-ship` | `x86_64-unknown-linux-gnu` |
| `server-linux-aarch64` | Server | `server-ship` | `aarch64-unknown-linux-gnu` |
| `web-wasm32` | Web | none | `wasm32-unknown-unknown` |

A native row's name is its `PlatformTarget::tag()`. There is no x86_64 macOS row and no aarch64
Windows or Linux client row; a person adds one if it is wanted. The web row is there because PKG-24
ships a web package. `xtask web` builds it, not a profile.

**Reader.** A new module, `euc_build::release` (`src/release.rs`), re-exported at the crate root,
with the same derives and `String` errors as `profile.rs`:

```rust
pub const RELEASE_MATRIX: &str = "ci/release-matrix.ron";
pub enum ReleaseKind { Client, Server, Web }            // serde; no Console variant
pub struct ReleaseRow { pub name: String, pub kind: ReleaseKind, pub target: String,
                        #[serde(default)] pub profile: Option<String> }
pub struct ReleaseMatrix { pub rows: Vec<ReleaseRow> }
impl ReleaseMatrix {
    pub fn load(workspace: &Path) -> Result<Self, String>;
    pub fn parse(text: &str) -> Result<Self, String>;
    pub fn check(&self, profiles: &[BuildProfile], known_targets: &[&str]) -> Result<(), String>;
    pub fn row(&self, name: &str) -> Option<&ReleaseRow>;
    pub fn triples(&self, kinds: &[ReleaseKind]) -> Vec<&str>; // sorted, deduplicated
}
```

`check` lists every problem, one per line. It refuses an empty matrix, a duplicate name, a target
not in `known_targets`, a Client or Server row whose profile is missing, does not ship, is on
another side or pins another `target`, a Web row with a profile or a non-`wasm32-*` target, and a
second Web row. `euc_build` still runs nothing: xtask passes in `rustc --print target-list`.

**Consumers.**

1. `cargo run -p xtask -- release-matrix [--json]` (`xtask/src/release.rs`) loads and checks the
   matrix against the profiles and rustc's list, then prints it.
2. `xtask build --row <name>` puts the row's profile and target into the plan, so the existing
   closure, feature-tree and graph checks run for that triple, and `--dry-run` shows
   `--target <triple>`. It refuses `--profile` naming another profile, and a Web row ("built by
   `xtask web`"). A real cross build needs the target's std and C toolchain, which is the caller's
   business.
3. `triples(&[Client, Server])` is the API BUILD-18 calls; BUILD-13 does not do BUILD-18. Web is
   already covered by BUILD-31's wasm32 check.

**What does not change.** No new pre-merge step: the checks are tests in the existing `test` step,
so `ci/pre-merge.ron` is untouched. `deny.toml` is untouched: `[graph] targets = []` checks every
platform, which is stricter. No settings: rows are data in a protected ci file, not `build.*` keys.

**Tests** (names binding). If a row fails its shipping checks, stop and report it. Do not drop the
row or weaken the check.

- `euc_build`: `the_engine_release_matrix_loads` (the real file: six rows, four distinct native
  triples), `a_row_must_name_a_shipping_profile_of_its_side`,
  `a_web_row_names_no_profile_and_a_wasm_target`, `duplicate_row_names_are_refused`,
  `a_profile_pinned_to_another_triple_is_refused`, `an_unknown_target_is_refused`,
  `a_console_row_is_refused_until_it_has_a_wp` (`kind: Console` fails to parse, naming it), and
  `every_native_row_is_a_packaging_target` (through the existing `euc_package` dev-dependency:
  name and target equal a `PlatformTarget`'s `tag()` and `triple()`).
- `xtask`: `the_engine_release_matrix_passes_its_check`,
  `every_release_row_passes_its_shipping_checks` (`plan` with `--row` for every Client and Server
  row, offline), `the_web_row_is_the_browser_target` (equal to `server::WEB_TARGET` and `web.rs`'s
  `TARGET`, made `pub(crate)` if needed), and `build_row_arguments_parse`.

**Docs in the same PR.** Expand BUILD-13 from this ruling (Goal, Read first, API, Tests, Done
when) and file BUILD-47 to BUILD-49. In the module spec, add an Implementation status paragraph
"(release matrix, BUILD-13, review)", a Data formats line for the file, and BUILD-47 for cargo-vet in
"Still to do". Update `progress.md` row 50. If BUILD-46 has landed, add the file → `euc_build`,
`xtask` to its reader table. If `docs/games.md` lists `xtask build`'s flags, add `--row`.

**Done when.** `cargo test -p euc_build -p xtask`; `release-matrix` prints six rows;
`build --row windows-x86_64 --dry-run` passes and shows `--target x86_64-pc-windows-msvc`;
`build --row web-wasm32` is refused; `check-plan` and `check-settings` pass; and
`cargo run -p xtask -- ci` ends `ci ok`, with any `--allow-missing` named in the PR.

### 2. cargo vet: not in this WP; split into two WPs

**BUILD-47 The cargo-vet store and the vet step.** P5, M, no dependencies.
`blocked: decision (vet policy, BUILD-D6: version bumps and who records audits)`.

Not taken under delegation: the spec reserves the policy to a person. Decided now, so the WP is
ready when a person answers: the store is `engine/supply-chain/`, started by `cargo vet init`, which
makes each of the lock's 572 registry crates an exemption (a record that nothing was audited, not
an audit); no imports and no `[[trusted]]` entries; a step `(name: "cargo vet", step:
Cargo(["vet", "--locked", "--frozen"]), requires: Some("vet"))` after cargo deny, with a qa-lead
sign-off on `pre-merge.ron`, which must run offline (check the flags against the installed
cargo-vet; stop and ask if it cannot); a missing tool fails as cargo-deny does (BUILD-19) unless
`--allow-missing vet`, and `tool_floor("vet")` becomes the version installed then, with its
existing test changed to match; `engine/supply-chain` added to `agents/protected-areas.ron`
(owners `security`, `architect`; that file needs the architect); `xtask check-supply-chain`
refusing any import or trusted entry, and any audit or post-baseline exemption whose `notes` do not
name an existing `reviews/` file; and CONTRIBUTING.md and AGENTS.md saying agents never run
`cargo vet certify`, `trust`, `import` or `regenerate`.

For a person to decide (my recommendation in brackets):

- (a) Does a new version of a crate already in the tree need a person? [Yes for a new major or
  minor line. For a patch bump, the person decides whether an agent may add an exemption citing
  the PR.]
- (b) Who records audits while `agents/people.ron` holds no roles? [Any named person, under their
  own name in `who`. Never an agent or a delegated ruling (BUILD-D6).]
- (c) Which criteria? [cargo-vet's default, safe-to-deploy, for everything at first.]

**BUILD-48 Signature checks on vet imports.** P7, S, depends on BUILD-47.
`blocked: decision (which audit sets to import; upstream publishes no signed audit format)`.
Outline: imports pinned in `imports.lock`, with each import's source and digest checked against an
allow list a person keeps. This is the module spec's v3 row.

### 3. Console rows

**BUILD-49 Console rows in the release matrix.** P6, XS, depends on BUILD-13 and PKG-10.
`blocked: decision (console SDK access)`. Outline: a `Console` kind, and triples from the vendor
SDK, kept out of the repository if its licence requires it.

Numbering: check main when filing. If a number is taken, use the next free one and say so, as
BUILD-44 did.

### 4. The implementer must not

Set BUILD-13 past `review`, or mark any Open section or decision Decided (the Evolution path table
stays as it is). Change the matrix beyond the six rows. Touch `pre-merge.ron`, `profiles.ron`,
`deny.toml`, `agents/` or `Cargo.lock`, or add a crate. Add console rows, placeholder triples or
vendor names. Introduce cargo-vet, `supply-chain/`, or any audit, exemption or import. Add a
`build.*` setting or an MCP tool. Do BUILD-18.

## Notes, not changes

- The module spec puts the release matrix at v3/P7, but the plan has BUILD-13 at P5. This ruling
  builds the PC and web part at P5 and leaves consoles to P6 and later.
- `deny.toml`'s `webpki-root-certs` exception calls wasm32 "a target the engine does not ship". The
  web row makes that wording stale. The exception still holds, since browser builds link no TLS
  (BUILD-31). Rewording it is the licence owner's change.
