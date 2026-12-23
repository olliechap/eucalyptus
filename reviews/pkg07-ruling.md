# PKG-07 ruling: the certification checklist report

Decision Maker for Ollie (delegated), 2026-12-23. **Model:** I ran as Claude Opus 5.6 (`claude-opus-5-6`). Ollie's instruction names Opus 5.5 at high effort; this session could not select that model, and I cannot confirm the effort level it ran at.

The implementer checks this in as `reviews/pkg07-ruling.md`.

**Read at `8e78c65`:** AGENTS.md; "Rules for every work package"; PKG-05, PKG-07, PKG-10, PKG-33 and PKG-34; BUILD-13, BUILD-50 and `reviews/build13-ruling.md`; the packaging spec (What to build 11 and 15, "Server images and certification", the `CertItem` sketch, Data formats, tests, task slicing 8, invariant 6, traps, PKG-D5); the verification spec; `euc_package` (`manifest.rs`, `verify.rs`, `archive.rs`, `sign.rs`, `server_image.rs`, `web.rs`, `target.rs`, the CLI); `euc_verify` (`gate.rs`, `report.rs`, `suite.rs`, the CLI); `euc_build` (`ci.rs`); `verify/gates/engine.ron`; `agents/protected-areas.ron`, `agents/people.ron`; `engine/layers.ron`.

## What I found

- **The repository is public** (the GitHub API says `private: false`). Anything in a checklist file is published.
- Nothing for certification exists in code.
- Gates are data: 18 ids in `verify/gates/engine.ron`. 16 run at the `Release` trigger; `gate.cargo_fuzz` and `gate.mutation` are nightly only.
- `euc-verify` writes `report.json` (`euc_verify.gate_report.v1`): the commit, whether the tree was dirty, whether the whole workspace was in play, and an outcome for each gate. Its hash is not a signature; runner keys do not exist yet.
- There is no gate for first-launch hitches, the web release smoke or the server closure check. The last two are `xtask ci` steps, not gates.
- `euc_verify` is L6 and a tool. `euc_package` is L5 and is linked by the client, so packaging cannot depend on `euc_verify`.
- A package manifest records a `build_id` but **not the engine commit** it was built from.
- `agents/people.ron` gives nobody a role.
- **Probe** (`/tmp/probe07`, ron 0.12.3, the version in the lock): a struct with only an `id` field reads every gate in `engine.ron`, so packaging can read the registry's ids without `euc_verify`'s types.

## Rulings

### 1. Status and dependencies

- **P5, M, depends on BUILD-13. Buildable now.** BUILD-13 is on main; PKG-07 is not marked `done` before it is.
- No console SDK, vendor programme or vendor document is needed. No new third-party crate. No setting.

### 2. Which checklists exist

Three, for what the engine ships today, in a new top-level folder `cert/` (the place the spec names):

- `cert/pc.ron`
- `cert/dedicated-server.ron`
- `cert/web.ron`

**There is no console checklist, console platform variant or placeholder row, and no vendor is named.** Consoles come with PKG-10, as BUILD-13 ruled for its matrix.

These are the engine's own release requirements. The report says so in its header: "Engine release checklist. Not a platform holder's certification."

### 3. What is safe to publish

This is stricter than the spec, because the repository is public:

- A checklist in the repository has only **the engine's own ids** (`EUC-PC-01`, `EUC-SRV-01`, `EUC-WEB-01`) and the engine's own words.
- **No vendor clause id, title, number or paraphrase is checked in.** Platform holders give these documents out under agreement. An id list or a paraphrase can itself be covered, and nobody here has read an agreement that says otherwise.
- `CertItem::clause` exists for a vendor's clause id, and is allowed only in a checklist file **outside the project**. Reading a file inside the project that sets `clause` is an error naming the row, as a signing key inside the project is.
- A report that used any outside checklist is marked `confidential: true`, says so in its first line, and is refused an `--out` inside the project.
- Nobody pastes vendor text into a prompt, an issue or a PR.

Invariant 6 and PKG-D5 are amended to this (point 11).

### 4. Data

RON, `deny_unknown_fields`:

```ron
// Approved: reviews/pkg07-ruling.md, qa-lead (delegated, 2026-12-23)
(
    platform: Pc,
    items: [
        (id: "EUC-PC-01", owner: "security", kind: Auto(gate: "gate.unit"),
         text: "...", evidence: "euc_package tests/end_to_end.rs", waivable: false),
        (id: "EUC-PC-20", owner: "qa-lead", kind: Manual, text: "..."),
    ],
)
```

- `kind` is `Auto(gate: "<gate id>")` or `Manual`. This replaces the sketch's `kind` plus optional `gate_id`, so an `Auto` row without a gate cannot be written.
- `text` is one sentence saying what must be true. `evidence` says what the gate checks for this row, and is required on an `Auto` row.
- `waivable` defaults to true. `clause` defaults to none.
- `owner` is a role or a person's name, as in `protected-areas.ron`.

### 5. How a row binds to a gate

- The gate id is matched exactly against the ids in `verify/gates/*.ron` at the project root. There are no wildcards and no aliases.
- The result comes from one or more `euc-verify` report files given with `--gates`. A report counts only when all of these hold; otherwise the command refuses it, saying which failed:
  - its schema is `euc_verify.gate_report.v1`;
  - its `build.commit` is the commit being reported on;
  - `build.dirty` is false;
  - `suite.whole_workspace` is true.
- When two reports hold the same gate, **the worse result counts**.
- The report records each gate file's name, `run_id` and the blake3 of its bytes. It also says they are unsigned.

### 6. "A missing gate fails the report", exactly

| Case | Result |
|---|---|
| The gate id is not in the registry | The checklist is invalid. The command fails naming every such row, and writes no report. It cannot be waived. |
| The gate exists, but no given report has a result for it | `Fail`: "gate.x did not run". **Cannot be waived.** |
| `skipped` (including an `External` gate) | `Fail`, with the reason. **Cannot be waived.** |
| `fail`, `timed_out` | `Fail`, with the detail. Can be waived if the row allows it. |
| `flaky` | `Pass`, noted "passed on a retry", as `euc-verify` itself counts it. |
| `pass` | `Pass`. A gate under quarantine is noted. |
| A `Manual` row without a sign-off for this build | `ManualPending`. |
| No rows at all, or two rows with one id | The checklist is invalid. |

**The verdict is `Ready` only when every row is `Pass`, `SignedOff` or `Waived`; otherwise it is `Blocked`.** The header always gives the number of waivers.

### 7. Sign-offs and waivers

A sign-off file (`--signoffs <file>`, RON) is a list of:

`(item: "EUC-PC-20", build: "<build key>", by: "<name>", date: "2027-01-31", decision: Done, note: "...")`

`decision` is `Done` or `Waived`. A person writes the file; the tool never does. Rules, each an error when broken:

- `build` is the exact build key (point 8). **A sign-off or a waiver never carries over to another build.**
- `Done` is only for `Manual` rows. An `Auto` row passes by its gate and nothing else.
- `Waived` needs a non-empty `note` with the reason. It applies to a `ManualPending` row or a gate that ran and failed. It is refused on a row with `waivable: false`. **A result can be waived; the absence of one cannot.**
- `by` is required. When `agents/people.ron` gives people the row's owner role, `by` must be one of them. While nobody holds it, any named person may sign.
- The item must exist, and an item has at most one entry.

**An agent never signs off or waives a row, and no delegated ruling does, this one included.** The tool cannot check that, so the docs and the file's header comment say it. The engine repository holds no sign-off file; a game keeps its own.

### 8. What "this build" is

`--package` is required, and is checked before any row:

| Platform | `--package` | Check | Build key |
|---|---|---|---|
| `Pc` | install folder or `.zip` | `verify_install` or `verify_archive` with `--trust <key.pub>` and `VerifyPolicy::STRICT`; the manifest must say `shipping` and be a PC target | the manifest's `build_id` |
| `DedicatedServer` | OCI layout folder | `images/server.json` reads; its `digest` and `oci_digest` match the manifest blob; every flag in `features_proof` is off; `accepted_unsigned` and `accepted_dev` are false; `needs_base` is false | its `build_id` |
| `Web` | release folder | `index.html` reads and, if it names a package, pins it (IO-24), with each pin matching its file | the first 32 hex digits of `index.html`'s blake3. The page names every other file by hash. |

A package that fails its check gives no report. `--commit <sha>` is the engine commit whose gates count, 40 hex digits, required. The package does not record its engine commit yet, so the report says: "The package's engine commit is stated by the caller, not proven (PKG-35)."

### 9. Command, outputs, API

```text
euc-package cert check
    [--checklist <file>]... [--project <dir>]
euc-package cert report --platform pc|dedicated-server|web --package <path> --commit <sha>
    --gates <report.json>... --out <dir>
    [--trust <key.pub>]... [--signoffs <file>] [--checklist <file>]... [--project <dir>]
```

Run it with `cargo run -p euc_package --bin euc-package -- cert ...`.

- `check` reads `cert/*.ron` and any `--checklist`, checks them against the gate registry, and prints the counts. It needs no build.
- `report` uses the platform's file in `cert/`, plus each `--checklist` of the same platform. An outside file can add rows, never replace one.
- It writes `cert-report.json` and `cert-report.md` through a temporary file and a rename. The last line on the console is, for example, `cert: blocked: 2 fail, 11 pending, 0 waived, 5 pass (build <key>)`.
- **Exit codes:** 0 `Ready`; 1 `Blocked`, or anything refused; 2 usage.
- JSON is the record: schema `euc_package.cert_report.v1`, fields in a fixed order, rows sorted by id. Markdown is for people: header, verdict, open rows first, then the rest. There is no PDF, HTML or spreadsheet.
- The report contains no time of its own, so the same inputs give the same bytes.

`euc_package::cert` (`src/cert.rs`), behind `tools`:

```rust
pub const CERT_DIR: &str = "cert";
pub const CERT_REPORT_SCHEMA: &str = "euc_package.cert_report.v1";
#[non_exhaustive] pub enum CertPlatform { Pc, DedicatedServer, Web }
pub enum CertKind { Auto { gate: String }, Manual }
pub struct CertItem { pub id: String, pub text: String, pub kind: CertKind, pub owner: String,
                      pub evidence: Option<String>, pub waivable: bool, pub clause: Option<String> }
pub struct Checklist { pub platform: CertPlatform, pub items: Vec<CertItem> }
impl Checklist {
    pub fn parse(text: &str) -> Result<Self, PackageError>;
    /// Refuses `clause` in a file inside `project`. The bool: the file is outside it.
    pub fn load(path: &Path, project: &Path) -> Result<(Self, bool), PackageError>;
    pub fn check(&self, gates: &BTreeSet<String>) -> Result<(), PackageError>;  // every problem, a line each
}
pub fn gate_ids(project: &Path) -> Result<BTreeSet<String>, PackageError>;
pub struct GateEvidence { /* file name, run_id, blake3, results, quarantined */ }
impl GateEvidence { pub fn read(name: &str, json: &[u8], commit: &str) -> Result<Self, PackageError>; }
pub enum Decision { Done, Waived }
pub struct SignOff { pub item: String, pub build: String, pub by: String, pub date: String,
                     pub decision: Decision, pub note: String }
pub struct CertBuild { pub platform: CertPlatform, pub key: String, pub engine_commit: String }
impl CertBuild { pub fn open(platform: CertPlatform, package: &Path, trusted: &[PublicKey], commit: &str)
    -> Result<Self, PackageError>; }
pub enum CertStatus { Pass, Fail, ManualPending, SignedOff, Waived }
pub struct CertItemStatus { pub item: CertItem, pub status: CertStatus, pub detail: String }
pub enum CertVerdict { Ready, Blocked }
pub struct CertReport { /* schema, build, confidential, evidence, items, verdict */ }
impl CertReport {
    pub fn evaluate(build: CertBuild, checklists: &[Checklist], confidential: bool,
        gates: &BTreeSet<String>, evidence: &[GateEvidence], signoffs: &[SignOff],
        people: &BTreeMap<String, Vec<String>>) -> Result<Self, PackageError>;   // pure: no files, no clock
    pub fn open_items(&self) -> usize;
    pub fn to_json(&self) -> String;
    pub fn to_markdown(&self) -> String;
}
// PackageError::CertBlocked(u32): "certification incomplete: {0} open items"
```

In RON, `CertKind::Auto` is a struct variant, so a row reads `Auto(gate: "gate.unit")`. **Crate placement:** `euc_package` only. It reads the gate files and reports as data, through small structs of its own. There is no dependency on `euc_verify` or `euc_agents`, and no change to `layers.ron`. `euc_verify` takes `euc_package` as a dev-dependency (L6 on L5), so that its test holds the two formats together.

### 10. The rows

Approved, delegated, as the qa-lead sign-off for these rows only. Each file carries the approval line. A later change to a row needs a person. The implementer may tighten the wording but not the meaning, and confirms that the named evidence exists; **if it does not, the row becomes `Manual` and the PR says so.**

**`cert/pc.ron`**

| Id | Kind | Owner | What must be true | Waivable |
|---|---|---|---|---|
| EUC-PC-01 | `gate.unit` | security | The install and each content package are signed, and a changed byte or another key is refused. | no |
| EUC-PC-02 | `gate.unit` | security | A dev key cannot sign or pass a shipping package. | no |
| EUC-PC-03 | `gate.unit` | architect | The package carries licence notices for its code and content; a missing text fails the pack. | no |
| EUC-PC-04 | `gate.unit` | architect | An interrupted patch resumes or rolls back, and the old build stays playable. | yes |
| EUC-PC-05 | `gate.fuzz` | security | Damaged files and packets are refused without a crash. | yes |
| EUC-PC-06 | `gate.perf` | qa-lead | Benchmarks stay within their hard limits. | yes |
| EUC-PC-20 | Manual | qa-lead | The first launch on the reference GPU has no pipeline hitch in its first 60 seconds (VER-20). | yes |
| EUC-PC-21 | Manual | security | Operating system code signing, and notarisation on macOS, check out on a clean machine. | no |
| EUC-PC-22 | Manual | qa-lead | The build installs, updates, starts and uninstalls from the channel players will use. | no |
| EUC-PC-23 | Manual | qa-lead | The game is playable from start to finish with keyboard and mouse and with a gamepad, and handles a gamepad unplugged and reconnected. | yes |
| EUC-PC-24 | Manual | qa-lead | Window modes, resolution changes, switching away, and sleep and resume keep the game running. | yes |
| EUC-PC-25 | Manual | qa-lead | Saves survive an update and the game being killed while saving. | no |
| EUC-PC-26 | Manual | qa-lead | Text size, subtitles, control remapping and screen reader menus work where the game offers them, and the store page claims no more than that. | yes |
| EUC-PC-27 | Manual | security | Telemetry waits for the player's choice, and the privacy policy is reachable in the game. | no |
| EUC-PC-28 | Manual | qa-lead | A crash report from this build shows function names. | yes |
| EUC-PC-29 | Manual | qa-lead | Every shipped language has been read in the game by someone who reads it. | yes |
| EUC-PC-30 | Manual | release-manager | Age ratings, credits, trademarks and store text are settled. | no |

**`cert/dedicated-server.ron`**

| Id | Kind | Owner | What must be true | Waivable |
|---|---|---|---|---|
| EUC-SRV-01 | `gate.unit` | security | The image runs as a non-root user and holds no client crate, editor or tools feature. | no |
| EUC-SRV-02 | `gate.determinism` | architect | The simulation gives the same state on one worker and on many. | no |
| EUC-SRV-03 | `gate.net_soak_udp` | network-lead | Sixteen clients over real sockets, with delay and loss, stay in sync for ten minutes. | yes |
| EUC-SRV-04 | `gate.fuzz` | security | Damaged and hostile input is refused without a crash. | no |
| EUC-SRV-20 | Manual | security | The server accepts exactly the client builds being released. | no |
| EUC-SRV-21 | Manual | network-lead | Hosts have the socket buffer limits the packaging spec asks for. | yes |
| EUC-SRV-22 | Manual | network-lead | The server holds its tick at the game's full player count for a full session. | yes |
| EUC-SRV-23 | Manual | network-lead | Draining, restarting and rolling back a server have been rehearsed. | yes |
| EUC-SRV-24 | Manual | security | Secrets come from the host's secret store, and none is in the image or its logs. | no |

**`cert/web.ron`**

| Id | Kind | Owner | What must be true | Waivable |
|---|---|---|---|---|
| EUC-WEB-01 | `gate.unit` | security | The page pins every content package, and another package is refused. | no |
| EUC-WEB-02 | `gate.unit` | architect | The release carries licence notices for its code and content. | no |
| EUC-WEB-20 | Manual | qa-lead | `xtask web --smoke --package` passed on this commit (a gate later: VER-71). | no |
| EUC-WEB-21 | Manual | qa-lead | The live host answers range requests, sends the release's cache headers and serves over HTTPS. | no |
| EUC-WEB-22 | Manual | qa-lead | The game plays in each browser and on each phone the store page names, including touch and rotation. | yes |
| EUC-WEB-23 | Manual | qa-lead | A browser the game cannot run on gets a clear message. | yes |
| EUC-WEB-24 | Manual | qa-lead | Hiding the tab, losing the network and reloading do not lose progress the game promised to keep. | yes |
| EUC-WEB-25 | Manual | security | Storage and telemetry wait for consent where the law asks for it, and the privacy policy is linked. | no |

A row about the compiled-in content key belongs to IO-37's result. It is left out here so that neither WP waits for the other; PKG-36 adds it.

**Protected area.** Add to `agents/protected-areas.ron`: path `cert`, owners `["qa-lead"]`, why "Release checklists: what must be true before a build ships." This ruling is the architect sign-off (delegated) for that one entry.

### 11. Docs in the same PR

- **Packaging spec:**
  - an Implementation status paragraph, and "certification reports" removed from Still to do;
  - What to build 11, the `CertItem` sketch, "Server images and certification" and the `cert/<platform>.ron` line brought in line with points 3 to 9;
  - invariant 6 becomes: "Certification files in this repository hold the engine's own ids and words. A vendor's clause ids, text or paraphrases live outside it.";
  - PKG-D5 gets a dated note pointing here;
  - the P5 Definition of done line keeps its console half for PKG-10.
- **Verification spec:** the integration row says packaging reads `report.json` as data.
- **`docs/agents.md`:** agents never write a sign-off or a waiver.
- **Build spec:** PKG-07 as below, and the follow-ups. **`progress.md`:** the packaging row.
- This ruling, as `reviews/pkg07-ruling.md`.
- No guide page yet: no game is near a release.

### 12. Tests (names binding)

`euc_package` (`src/cert.rs`, `tests/cert.rs`):
- `the_committed_checklists_check_against_the_real_gates` (all three files, the real registry)
- `the_committed_checklists_name_no_vendor_clause` (no `clause`; ids match `EUC-(PC|SRV|WEB)-[0-9]{2}`)
- `an_unknown_gate_fails_the_checklist`
- `a_gate_that_did_not_run_fails_the_report`
- `a_skipped_gate_fails_the_report`
- `the_worse_of_two_results_counts`
- `evidence_from_another_commit_a_dirty_tree_or_part_of_the_workspace_is_refused`
- `a_manual_row_waits_for_its_sign_off`
- `a_sign_off_for_another_build_is_refused`
- `an_auto_row_cannot_be_signed_off`
- `a_waiver_needs_a_reason_a_result_and_a_waivable_row`
- `only_the_role_s_people_sign_once_it_has_any`
- `a_clause_inside_the_project_is_refused`
- `a_report_with_an_outside_checklist_is_confidential_and_stays_outside`
- `an_outside_checklist_cannot_replace_a_row`
- `the_same_inputs_give_the_same_report` (JSON and Markdown, twice)
- `an_unverified_or_dev_package_gives_no_report` (PC, server and web fixtures)
- `cert_exit_codes` (the binary: ready 0, blocked 1, usage 2)

`euc_verify` (`tests/cert_report.rs`):
- `packaging_reads_a_real_gate_report`: a sealed `GateReport` with every `GateOutcome`, read by `GateEvidence::read`.
- `packaging_and_verification_agree_on_the_gate_ids`

Reports and packages are generated in the tests. The outside-checklist fixture uses an invented clause such as `EXAMPLE-1`.

**Mutants, each failing a test:** a gate that did not run counted as a pass; `Skipped` counted as a pass; the commit check dropped; a waiver accepted for a gate that did not run; a sign-off's build ignored.

### 13. Done when (from `engine/`)

- `cargo test -p euc_package -p euc_verify`
- `cargo run -p euc_package --bin euc-package -- cert check` prints three checklists, 34 rows (12 `Auto`, 22 `Manual`) and no problem
- `cargo run -p xtask -- check-deps`, `check-plan`, `check-settings`
- last, `cargo run -p xtask -- ci`, with cargo-deny run.

No `ci/pre-merge.ron` change: the committed files are checked by the `test` step.

**Review.** Each `Auto` row's evidence really tests its sentence; no vendor's name, id or wording anywhere in the diff; no path makes an absent result anything but a failure; the evaluator is pure.

**Person check.** A person reads the three checklists before the first real release. It does not block `review` or `done`.

### 14. Must-nots

- No console platform, row, triple or vendor name.
- No sign-off or waiver file in the repository.
- No upload, network call or signing.
- No change to `verify/gates`, `ci/`, `layers.ron` or `deny.toml`.
- No Open section marked Decided. Status goes to `review` only.

## Replacement text for PKG-07 (build spec)

> | P5 | M | BUILD-13 | todo |
> **Goal.** `euc-package cert report` says whether one built package is ready to release, from a checklist whose automatic rows name verification gates and whose manual rows need a person's sign-off for that build. A gate that is unknown, skipped or did not run fails it, and cannot be waived. The engine's own checklists for PC, dedicated servers and the web are in `cert/`; nothing from a platform holder is in the repository. Ruling: `reviews/pkg07-ruling.md` (points 2 to 12 are the data, API, rows and tests). **Read first.** That ruling; `euc_verify` `report.rs` and `gate.rs`; `euc_package` `verify.rs`, `server_image.rs` and `web.rs`; `verify/gates/engine.ron`. **Tests, Done when, Review.** Ruling points 12 and 13.

## Follow-ups to file

PKG-34 and VER-70 are the highest numbers on main and on every branch in this checkout. Check again when filing.

- **PKG-35 A package records its engine commit.** P5, S, PKG-07. The manifest, the server descriptor and the web release's report gain the commit of the `euc_*` crates the build used, from `cargo metadata` (a git dependency's revision, or a path dependency's `HEAD`, with a dirty tree marked). It is left out when unknown, so older manifests hash as before. `cert report` then takes the commit from the package and refuses a dirty one.
- **PKG-36 Release needs a ready report.** P6, M, PKG-07, PKG-35, IO-37. `--upload` refuses a build without a `Ready` report for its build key; `package_cert_report`, a read-only tool, lists a checklist's gaps; and rows for the compiled-in content key are added. This is the spec's v2 line "Certification report blocks release".
- **VER-71 Gates for what only ci steps prove.** P5, S, PKG-07. `gate.web_release` (`xtask web --smoke --package`), `gate.server_closure` (`xtask check-server`) and `gate.licences` (cargo-deny) in `verify/gates`, which needs the qa-lead; then EUC-WEB-20 becomes `Auto`.
- **PKG-10** (existing): add to its scope a console `CertPlatform`, with its checklist kept outside the repository.

## For Ollie

Nothing here blocks PKG-07. It is built entirely without a vendor. Two questions wait for PKG-10:

1. **Do you want to apply to a console maker's developer programme, and to which one first?** It means an account and a signed agreement, and may cost money, so it is yours alone. PKG-10 and BUILD-50 stay blocked until then.
2. **Once you hold such an agreement, does it allow that vendor's clause ids, without any text, to appear in a public repository?** Until you say yes, they stay outside it. That is my default, and it costs nothing: the tool reads the file from wherever you keep it.
