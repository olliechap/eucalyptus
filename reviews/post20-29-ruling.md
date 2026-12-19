# POST-20 and POST-29 ruling: a vendor licence and a study with people

Decision Maker for Ollie (delegated while he is away), 2026-12-19.

`reviews/done-sweep/post02-q7-post16-ruling.md` (which filed POST-29) is not in this tree; this
ruling relies only on what the build spec and the accessibility packet say of it.

## 1. The boundary

Agreed. Two things here cannot be done by an agent, and a delegated ruling cannot stand in:

- **Accepting a vendor SDK licence** (NVIDIA's DLSS terms, Intel's XeSS terms) is a legal agreement
  on the owner's behalf. The module spec puts "vendor SDK inclusion" under Human review required.
  Ollie's standing instruction lets me rule on engineering; it does not let me enter a contract.
- **A study with people** of protan, deutan and tritan vision needs real participants and a person
  who recruits them, gets their consent and keeps their data. POST-29 itself says no agent records
  a verdict and a delegated review cannot close it.

Both WPs are blocked on a person and the plan should stop listing them as ready.

## 2. POST-20: what an agent can do now

**No SDK, no crate, no code.** No agent downloads, vendors, links or wraps either SDK, adds a
`-sys` crate for one, or adds a `deny.toml` entry or a `licence_texts/` notice for one.

**No separate brief now.** POST-20's Scope already is the brief: per SDK, the licence as found,
what the RHI and packaging need, and what the person decides. A brief written today would go
stale, since the decision is about the release being adopted and XeSS's licence has changed
between releases. When the owner is ready, an agent may fetch the current licence texts and
release numbers (reading a licence is not accepting it) and put them beside POST-20.

**XeSS and `deny.toml`: not covered.** The repo records no XeSS release, text or commit; only "a
proprietary licence for the binary runtime, with parts later published under MIT" and "verify".
On those facts:
- `deny.toml`'s allow list is checked against Cargo crates' declared licences. A vendor runtime
  (a DLL or shared library) is not a crate and cargo-deny never sees its terms: a `-sys` crate's
  MIT bindings would pass while the binary it needs stays under Intel's proprietary terms.
- Even if some XeSS headers or samples are MIT, the runtime a plugin needs is recorded as
  proprietary.
- The precedent for a binary vendor SDK is DirectStorage ("decide it when it is added",
  AGENTS.md; IO-08 `blocked: decision (DirectStorage SDK licence)`). A person decides XeSS and
  DLSS each, and the outcome goes into AGENTS.md's Licences section, as zstd, Opus and SDL3 did.

**Facts for the person, from the tree (not the web).**
- `r.post.upscaler` already lists `dlss` and `xess` (phase 4); either falls back to TAAU today
  (`unknown_upscalers_fall_back_to_taau`). That is correct and stays.
- `euc_rhi` hands out no native Vulkan or D3D12 handles; either plugin needs that first
  (`unsafe` in `euc_rhi` only).
- PKG-25's notice list (`licence_texts/ported.ron`) is keyed by crate ("a pack does not see
  features"), a second reason each plugin must be its own crate (`euc_post_dlss`,
  `euc_post_xess`): otherwise the vendor notice ships with every game linking `euc_post`.
- RHI-14 (vendor low-latency providers) waits on the same kind of decision.

## 3. POST-29: what an agent can do now

The study waits for a person; the materials need not. The packet *describes* clips 1, 2 and 5
but nothing renders them: `post_capture` draws a floor and two boxes and takes no colour-filter
settings. Making them is small engineering that does not go stale, so it is worth a WP. It is not
part of POST-29 and changes no shift, default, help text or claim. File:

**POST-33 Colour-vision study materials** (P5, S, depends on POST-28, `todo`; take the next free
number if POST-33 is taken by the time this is filed).
- *Goal.* A person can run POST-29 without an engineer: every stimulus exists, with a blank record.
- *Scope.* Generated sRGB PNGs (no game content) of clips 1, 2 and 5 and a HUD-like panel, with
  the filter off and each correction at 0.25, 0.5 and 1, made through `ColorFilter::apply` (POST-28
  holds the GPU to it) or the GPU path; same/different pairs; a trial order from a stated seed. A
  test checks determinism and that strength 0 is the identity. The implementer picks an
  `euc_post` example or colour-filter arguments and a clip scene for `post_capture`.
- *Packet.* A "Running POST-29" section: the materials, POST-29's conditions unchanged, and a
  blank table (participant code, never a name; type and how it was found; display; POST-29's
  measures).
- *Not in scope.* Recruitment, consent, data protection and classifying participants: the person
  running the study owns them. No agent drafts a verdict or fills in the table.
- *Review.* The renderer owner (a delegated review may approve it, since it is tooling).

## 4. Exact changes to `docs/game-engine/build/rendering/post-upscaling.md`

**POST-20.** Status `todo` becomes:

`blocked: decision (vendor SDK licences, a person)`

Add after the table, before **Scope**:

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/post20-29-ruling.md`).** Blocked until
a person decides, per SDK, whether the engine may ship the plugin. Accepting a vendor licence is a
legal agreement on the owner's behalf, so no agent and no delegated ruling can make this decision.
Until then no agent downloads, links or wraps either SDK, or adds a `deny.toml` entry or notice
for one. `deny.toml` does not cover a binary vendor runtime, so XeSS needs this decision even if
parts of it are MIT.

**POST-29.** Status `todo` becomes:

`blocked: needs a person to run a study with protan, deutan and tritan participants`

Add after the table, before **Goal**:

**Ruling (delegated, Decision Maker, 2026-12-19, `reviews/post20-29-ruling.md`).** Blocked until
a person runs the study; an agent cannot. The stimuli and a blank record are POST-33, which does
not unblock this WP.

**Must not change:** milestone, size and Depends on of both WPs; the Scope, Goal, Done when,
Review and Spec text of both; the module spec's Human review required list and known traps;
AGENTS.md's Licences section; `deny.toml`; `licence_texts/` and `ported.ron`; the `dlss` and `xess`
choices in `post-upscaling.settings.ron` (no `live` change) and their fallback test; the
accessibility packet's reviewer's record (this ruling is not a review of the filters).
`progress.md` and the module spec's Implementation status stay as they are: nothing built
changes, and both already name POST-20 and POST-29 as waiting. Any non-empty `blocked:` reason
passes the plan check; confirm with `cargo run -p xtask -- check-plan`.

## 5. For the next agent: POST-10, POST-11 and POST-19 (notes, not rulings)

- **POST-10 ML upscaler (XL).** Split before starting. Inference must go through `euc_inference`
  (POST-D7, README D13), which is not built: it is BEH-15's, `blocked: decision (a person approves
  on-device inference and the runtime's licence)`. The plan's Depends on (POST-06 only) misses
  this. D13 also needs a person to approve the ML upscaler as a feature, off in deterministic and
  competitive modes. Shipped weights need their training-data licence recorded in the asset
  database: only engine-rendered content (rule 3, and the spec's risk). Training is outside the
  engine and needs someone with compute. An agent can start on the dataset tool and the
  evaluation (FLIP, as POST-03); bring the split for a ruling first.
- **POST-11 Frame generation (L).** Vendor frame generators (DLSS FG through Streamline, XeSS FG)
  fall under POST-20's gate. FSR 3 frame generation (MIT for open versions, per the spec's table) is open to an agent, with
  the exact release's licence confirmed and a `ported.ron` notice. The in-house interpolator is
  P7. Latency markers are on Human review required, input-to-photon on a real display is a
  person's run, and competitive stays forbidden (POST-D3). RHI-07's vendor-neutral low-latency
  fallback is done; vendor providers (RHI-14) are blocked.
- **POST-19 Temporal FSR (XL).** MIT, so an agent may port it: record the FidelityFX release and
  commit and add its `ported.ron` notice (PKG-25). Split before starting. Its first step ("does it
  earn its place beside TAAU?") is a scope call: measure TAAU against the spec's bounds on
  lavapipe and bring the numbers to a ruling before porting. The real-GPU comparison and any
  golden re-baseline are a person's (VER-23; Human review required).
