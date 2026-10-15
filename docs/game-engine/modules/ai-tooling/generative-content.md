# Generative content (`mer_genai`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-14 |
| Updated by | Grok 4.7 Extra High |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | ai-tooling |
| Layer | L6 Tooling |
| Crate(s) | `mer_genai` (requests, pipelines, conformance, review queue, provenance), `mer_genai_backends` (model backend adapters: local inference, hosted APIs, procedural fallbacks) |
| Depends on | [asset-pipeline](../assets/asset-pipeline.md), [asset-database](../assets/asset-database.md), [procedural-generation](../world/procedural-generation.md) (implements `ProcNode` for bake-time nodes), [agent-orchestration](agent-orchestration.md); uses [engine-mcp](engine-mcp.md) headless sessions for previews |
| Used by | Content agents (via [agent-orchestration](agent-orchestration.md)), [editor-shell](../editor/editor-shell.md) (generate and review panels), [graph-tools](../editor/graph-tools.md) ("generate graph from description"), [procedural-generation](../world/procedural-generation.md) bake graphs |
| Phase first needed | P2 (spike), v1 by P4, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** A review queue that approves or rejects a label.

**Still to do.** Generating meshes, textures, or audio. Nothing is generated here.

## Purpose and scope

Generative content is the pipeline that turns a text or image prompt into source assets the rest
of the engine can cook, stream and ship. It runs models, then forces every output through the
same conformance, provenance and review path a human import uses. It is a tools crate. The
shipping game does not link it.

**In scope**

- `GenerationRequest`s for meshes, PBR textures and materials, animation clips, sound effects, music stems, consented voice, layout suggestions and dialogue drafts.
- `GenModel` backends: local ONNX, hosted HTTP, and a procedural fallback that does not call a model.
- Post-process to engine limits: triangle and material budgets, UVs, LOD-ready source meshes, skeleton retarget, loudness, licence and consent checks (`ConformanceCheck`).
- Writing results into the asset pipeline as ordinary source files, with `Provenance` set to `Origin::Generated`.
- `ReviewItem` queue: nothing generated is shippable until the owning human group approves it.
- `ProcNode` implementations registered into procedural-generation for offline bake graphs (façade from a description, prop scatter from a style). Procgen never depends on this crate.
- Preview captures through an engine-mcp headless session.
- Cost, latency and licence ledger per request.

**Out of scope (owned elsewhere)**

- Import, cook, meshlet build, texture compression, animation compression: [asset-pipeline](../assets/asset-pipeline.md). This module writes source files and stops.
- Asset identity, search and the `Provenance` type: [asset-database](../assets/asset-database.md).
- Graph evaluation, seeds and tile caching: [procedural-generation](../world/procedural-generation.md). We only implement `ProcNode`.
- Material graph compiler and BSDF: [materials-shaders](../rendering/materials-shaders.md). We emit texture sets and a material-instance description their importer accepts.
- Animation runtime, motion matching and IK: [simulation/animation](../simulation/animation.md). We emit clips.
- Mixer, voice chat and acoustics: [audio-engine](../audio/audio-engine.md).
- Dialogue runtime and quest logic: [narrative-cinematics](../gameplay/narrative-cinematics.md). Drafts must validate against their dialogue schema.
- Who is allowed to run a job and how it is planned: [agent-orchestration](../ai-tooling/agent-orchestration.md).
- Node-graph drawing and "generate graph" UI: [graph-tools](../editor/graph-tools.md). We return a graph document their model can open.
- Training foundation models and hosting a GPU cluster: not a module. Backends are adapters. A training farm, if it ever exists, is infrastructure.

## What to build

1. **Request model**: `GenerationRequest` with kind, prompt, optional image or video inputs, seed, style kit, budget profile, target skeleton or material domain, and the calling task ID.
2. **Policy gate**: before any model runs, check licence allow-list, consent for voice or likeness, output budget profile, and whether the caller may spend the estimated cost. Fail closed.
3. **`GenModel` trait and registry**: `id`, version, kind, input schema, cost estimate, `generate`. Backends register at tools startup. The editor and agents see one registry.
4. **Backend process**: each model runs in a `mer_genai_backends` subprocess so its thread pool is not an engine thread. The parent speaks a small length-prefixed JSON protocol. GPU use stays inside the child.
5. **Procedural fallback**: for every kind, a no-model implementation (box and plane meshes, flat colour textures, a silent clip, a placeholder bark). Used when the model is unconfigured, over budget, or failing conformance repeatedly. P2 placeholders are this path.
6. **Mesh path**: raw mesh in, quadric-error simplification (Garland–Heckbert) to the budget, UV unwrap (xatlas-class), LOD source chain (not meshlets; the geometry processor builds those at cook), convex collision proxy, glTF write.
7. **Texture and material path**: albedo, normal and ORM maps at the profile's resolution, plus a material-instance document (parameters and texture `AssetId`s) the materials importer cooks. No shader codegen here.
8. **Animation path**: text-to-motion or video-to-mocap returns a clip in a source skeleton; retarget onto the requested `Skeleton`; write glTF or the source clip format the animation importer accepts. Root motion is explicit, not baked into the hips by accident.
9. **Audio path**: SFX and music stems as 48 kHz float WAV (the audio cook encodes). Voice requests without a `ConsentRecordId` are rejected before the model runs. Outputs are loudness-checked (EBU R128 integrated loudness within the profile).
10. **Layout suggestions**: a list of placements (`CellId`, transform, prop `AssetId` or a generated prop request). They do not spawn entities. A human or a procgen bake applies them.
11. **Dialogue drafts**: lines with localisation keys left blank (narrative assigns keys), speaker, conditions as data. Schema-validated. Not shipped text until review.
12. **`ConformanceCheck`**: pure functions over the artefact and the budget profile. Errors name the metric, the limit and the actual value.
13. **Import hand-off**: on conformance pass, write the source and a `.meta` sidecar whose `Provenance` entry is `Origin::Generated { model, model_version, prompt_hash, backend }`, then let the asset pipeline import as it would a human file.
14. **`ReviewItem`**: one per artefact, status `Pending | Approved | Rejected`, reviewer group, side-by-side preview URI. Approval is a human action. Agents can request review and read the result.
15. **Procgen nodes**: `ProcNode`s whose `runtime_allowed()` is false, registered into `NodeRegistry` from this crate's tools plugin. Outputs are cached by procgen's `(node version, inputs hash, seed, model id)` key. This crate does not evaluate graphs.
16. **Preview**: headless session loads the imported asset and captures a turntable frame for the review item. Uses `HeadlessSession`, not a private renderer.
17. **Ledger**: every call records model, version, token or GPU-seconds, estimated USD, prompt hash, output hash, pass or fail. Prompts are stored as hashes plus a 90-day encrypted blob, matching orchestration's prompt retention.
18. **Agent surface**: submit, status, conformance report, review decision (human-scoped), list models.

## How it works

### Pipeline

```mermaid
flowchart LR
    REQ[GenerationRequest] --> POL{Policy<br/>licence, consent, cost}
    POL -->|deny| DEN[Finding-shaped denial]
    POL -->|allow| ROUTE[GenModel route<br/>local, hosted, or fallback]
    ROUTE --> RAW[Raw artefact<br/>in the scratch store]
    RAW --> CONF[ConformanceCheck]
    CONF -->|fail| FIX[One automatic repair<br/>decimate, resize, normalise]
    FIX --> CONF
    CONF -->|still fail| REJ[ReviewItem Rejected<br/>or fallback]
    CONF -->|pass| IMP[Source + .meta<br/>asset-pipeline import]
    IMP --> PREV[Headless preview]
    PREV --> REV[ReviewItem Pending]
    REV -->|human approves| SHIP[Validation state: shippable]
```

Repair runs at most once (decimate to the triangle cap, resize textures, loudness-normalise).
A second failure does not loop. The procedural fallback is used only when the request set
`allow_fallback: true` or the model backend is down. Fallback outputs are still reviewed and
are tagged so a later model run can replace them.

### Determinism and cache

The cache key is blake3 over `(model_id, model_version, kind, canonical prompt, seed, budget profile, input content hashes)`. A hit returns the previous source `AssetId` and does not call the model. Hosted models that are not seed-stable must say so in `GenModel::deterministic`; their results are never reused across machines without a stored artefact. Procgen nodes that are not deterministic are refused registration, because bake caching assumes the key is sufficient (procedural-generation's contract).

### What "budget profile" means

Profiles are data, not prompts. A foliage profile might allow 2,000 triangles, one material, 512² textures and no skeleton. A hero prop might allow 20,000 triangles, three materials and 2048² textures. Character variation (v2) allows a retarget onto a named skeleton and forbids new bones. Numbers live in `genai/profiles/*.ron` and are the conformance limits, so a prompt cannot ask for "ultra high poly" and bypass them.

### Threading

The editor process only schedules requests and runs conformance on kernel jobs (CPU, bounded). Model backends are child processes. This crate does not spawn OS threads and does not appear on the unsafe allow-list (`#![forbid(unsafe_code)]`). A child that exceeds `genai.subprocess_timeout_s` (default 120 for props, 600 for video mocap) is killed and the request fails.

### Phase scope

P2 ships the fallback and a single hosted or local mesh-and-texture spike used as greybox, with a human approving anything that lands in the game. P4 (v1 in the roadmap) turns props, rocks, vegetation and tiling textures into a budgeted pipeline. P5 (v2) adds production volume: ambient character variation, motion clips, dialogue drafts, review queues with groups. P7 (v3) makes generated variation the default dressing path, still behind review for anything player-visible. The header matches that table: P2 is a spike, v1 is P4.


## Public API sketch

Tools only. `#![forbid(unsafe_code)]`. Bodies omitted.

```rust
#[derive(Clone, Debug, PartialEq, Eq, Hash, Reflect)]
pub struct GenerationRequestId(pub u128);

#[derive(Clone, Debug, Reflect)]
pub struct GenerationRequest {
    pub id: GenerationRequestId,
    pub kind: GenKind,
    pub prompt: String,
    pub images: Vec<ContentHash>,         // optional conditioning, already ingested
    pub seed: u64,
    pub profile: String,                  // key into genai/profiles
    pub style_kit: Option<AssetId>,
    pub skeleton: Option<AssetId>,        // required for animation retarget
    pub consent: Option<ConsentRecordId>, // required when kind is Voice
    pub allow_fallback: bool,
    pub task_id: Option<String>,          // orchestration Task id, opaque here
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum GenKind {
    Mesh, TextureSet, MaterialInstance, AnimationClip,
    Sfx, MusicStem, Voice, LayoutSuggestion, DialogueDraft,
}

pub trait GenModel: Send + Sync {
    fn id(&self) -> &str;
    fn version(&self) -> &str;
    fn kinds(&self) -> &[GenKind];
    fn deterministic(&self) -> bool;
    fn estimate(&self, req: &GenerationRequest) -> CostEstimate; // usd, gpu_seconds
    fn generate(&self, req: &GenerationRequest) -> Result<RawArtefact, GenError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct GenResult {
    pub request: GenerationRequestId,
    pub asset: AssetId,                   // source asset after import
    pub content: ContentHash,
    pub model_id: String,
    pub model_version: String,
    pub fallback: bool,
    pub conformance: ConformanceReport,
    pub review: ReviewId,
}

#[derive(Clone, Debug, Reflect)]
pub struct ConformanceCheck {
    pub metric: String,                   // "triangles", "texture_px", "lufs", "bones"
    pub actual: f64,
    pub limit: f64,
    pub passed: bool,
}

#[derive(Clone, Debug, Reflect)]
pub struct ReviewItem {
    pub id: ReviewId,
    pub asset: AssetId,
    pub status: ReviewStatus,             // Pending | Approved | Rejected
    pub group: String,                    // human owner group
    pub preview: Option<ContentHash>,
    pub reason: Option<String>,
}

pub struct GenService { /* registry, store, db, sessions */ }

impl GenService {
    pub fn register(&mut self, model: Box<dyn GenModel>);
    pub fn submit(&self, req: GenerationRequest) -> Result<GenerationRequestId, GenError>;
    pub fn poll(&self, id: GenerationRequestId) -> Result<GenStatus, GenError>; // Queued | Running{stage} | Done(GenResult) | Failed
    /// Builds a ProcNode that calls `submit` and blocks the bake worker until Done.
    /// runtime_allowed is false. procgen owns ProcNode; this returns a type that implements it.
    pub fn proc_node(&self, model: &str, kind: GenKind) -> Box<dyn ProcNode>;
}

#[derive(thiserror::Error, Debug)]
pub enum GenError {
    #[error("voice request missing consent")]
    ConsentRequired,
    #[error("licence {0} is not shippable")]
    LicenceDenied(String),
    #[error("estimated cost {estimate} exceeds cap {cap}")]
    OverBudget { estimate: f32, cap: f32 },
    #[error("conformance failed: {0}")]
    Conformance(String),
    #[error("backend {0} timed out")]
    Timeout(String),
    #[error("model {0} is not deterministic; refused as a ProcNode")]
    NondeterministicNode(String),
}
```

`AssetId`, `ContentHash`, `Provenance` and `ConsentRecordId` stay in `mer_asset_db`. `ProcNode`
stays in `mer_procgen`. This crate depends on both and implements the trait.

## Data formats and schemas

- **Profiles** (`genai/profiles/<name>.ron`): `{triangles, materials, texture_px, bones, lufs_min, lufs_max, true_peak_db, lod_levels}`. Protected. A prompt cannot override a number.
- **Requests**: `GenerationRequest` as JSON on the agent surface and as RON in batch files (`genai/batches/*.ron`).
- **Scratch store**: content-addressed raw artefacts, deleted 14 days after a successful import. Failures kept 90 days for the ledger.
- **Sidecar**: the asset database `.meta` file. The generated entry uses `Origin::Generated { model, model_version, prompt_hash, backend }` exactly as asset-database defines it. `prompt_hash` is blake3 of the canonical prompt plus seed and profile name.
- **Material hand-off**: a small RON the materials importer already understands (texture paths, scalar parameters, domain). This module does not define `MaterialGraph`. If the importer needs a graph, graph-tools' document is the interchange and we fill nodes from a template.
- **Layout suggestion** (JSON): `{cell: CellId, items: [{prop: AssetId, transform, yaw_deg}]}`. Transforms are `f64` world positions (D11).
- **Dialogue draft**: the narrative line schema, with `loc_key` empty and `status: draft`.
- **Ledger** (`genai/ledger.jsonl`): `{request, model, version, prompt_hash, output_hash, usd, gpu_seconds, pass, fallback, at_unix_ms}`.
- **Subprocess protocol**: one JSON document per line, `{op: "generate", request}`, reply `{ok, artefact_hash}` or `{err}`. Not a public API.
- **Settings**: `genai.subprocess_timeout_s` (120), `genai.mocap_timeout_s` (600), `genai.daily_usd_cap` (set per project), `genai.allow_hosted` (true in studio, false in offline CI), `genai.prompt_retention_days` (90).

## Integration points

| Module | Generative content consumes | Generative content provides |
|---|---|---|
| [asset-database](../assets/asset-database.md) | `AssetId`, `ContentHash`, `Provenance`, `Origin::Generated`, `ConsentRecordId`, `ValidationRule` | `.meta` sidecars and source files; review status written back as validation state |
| [asset-pipeline](../assets/asset-pipeline.md) | `Importer` path used like any drop on disk, `AssetChanged` | Source meshes, textures, clips, WAVs that pass conformance |
| [procedural-generation](../world/procedural-generation.md) | `ProcNode`, `NodeRegistry`, `GenContext`, `GenOutput` | Offline-only nodes (`runtime_allowed() == false`) |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | `Task` id and run context for content tasks | `ReviewItem` outcomes and pipeline status |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `HeadlessSession` for previews | `genai.*` tools |
| [materials-shaders](../rendering/materials-shaders.md) | Importer for texture sets and instances | PBR texture sets and instance documents, not shaders |
| [animation](../simulation/animation.md) | `Skeleton` used as a retarget destination (asset, not the runtime) | Source clips |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) | Dialogue schema | Draft lines |
| [graph-tools](../editor/graph-tools.md) | `GraphModel` document shape when a request asks for a graph | A graph file the editor opens; no UI |
| [editor-shell](../editor/editor-shell.md) | Panel host | Review and generate panels (implemented in the editor crate, calling this API) |
| [verification](../ai-tooling/verification.md) | Golden and budget gates on imported results | Conformance reports as evidence |

**Interface requests**

- [asset-database](../assets/asset-database.md): `Origin::Generated` as already specified there is enough. Confirm `ConsentRecordId` is required by a `ValidationRule` for voice assets, so a sidecar that omits it fails pre-ship even if this crate is bypassed.
- [procedural-generation](../world/procedural-generation.md): `ProcNode::runtime_allowed` and registration via `NodeRegistry` are assumed, as their doc states. No change requested. Their richer `Provenance::Procedural` variant is theirs; generated nodes still write `Origin::Generated` because a model ran.
- [materials-shaders](../rendering/materials-shaders.md): a documented on-disk instance format (textures + scalars + domain) that an importer accepts without a graph. If the only ingest path is `MaterialGraph`, say so and this module will emit a template graph instead of a parallel format.
- [narrative-cinematics](../gameplay/narrative-cinematics.md): a draft status on `DialogueLine` that excludes the line from cooked dialogue until approved.
- [animation](../simulation/animation.md): the source clip format and a retarget entry point usable from tools (skeleton asset in, clip out) without running the runtime graph.


## Performance budgets

Times are tools-process wall times on a workstation with one studio GPU, excluding human review.
Conformance numbers are the shipping limits for that profile, measured on the imported source
before cook. Cook budgets stay with the asset pipeline.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Policy decision (no model) | ≤ 20 ms | 100 ms | `bench_policy` |
| Fallback prop (no model), including import | ≤ 2 s | 5 s | `bench_fallback_prop` |
| v1 prop, local or hosted mesh + textures, p50 | ≤ 60 s | 120 s (`genai.subprocess_timeout_s`) | ledger, 100-prop batch |
| Conformance suite on one prop | ≤ 1 s | 3 s | `bench_conform` |
| Triangle count, foliage / scatter profile | ≤ 2,000 | 2,000 (equal; no headroom) | conformance |
| Triangle count, hero prop profile | ≤ 20,000 | 20,000 | conformance |
| Texture edge, foliage | 512 | 512 | conformance |
| Texture edge, hero | 2,048 | 2,048 | conformance |
| Materials per generated prop | ≤ 1 foliage, ≤ 3 hero | same | conformance |
| Voice request without consent | rejected | zero model calls | policy test |
| Audio integrated loudness | −16 to −14 LUFS for VO, −18 to −14 for SFX | outside that band fails | EBU R128 meter |
| Preview capture after import | ≤ 5 s | 15 s | headless session |
| Cache hit (same key) | no model call | a second model call fails the test | ledger |
| Daily spend | ≤ project cap | requests over the cap fail | ledger sum |
| Review queue age, P5 production, p90 | ≤ 2 working days | items older than 5 days raise a task | queue metric |

P2 does not claim the 60 s model row; the fallback row is the P2 gate. The 60 s row is v1 (P4).

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `meshopt` (meshoptimizer) | latest stable (verify at implementation time) | 0 | Quadric-error simplification, LOD chain, vertex cache order | No quad remesh, no UVs | Keep. Quad-only remeshers we looked at (instant-meshes) are GPL and are not linked |
| `xatlas` via a C API wrapper crate, or `xo` if maintained | latest stable | 1 | UV unwrap | C library, quality varies on thin geometry; the wrapper is the only place that touches FFI | Wrap. If the wrapper needs `unsafe`, it lives in a tiny `mer_genai_mesh` crate that must be added to the README unsafe allow-list first (interface request). Until that approval, call the CLI as a subprocess |
| `gltf` | latest stable | 0 | Write source meshes and clips | Not a runtime loader | Keep |
| ONNX Runtime (`ort`) | 2.x (verify at implementation time) | 1 | Local model inference in the backend process | GPU execution providers are platform specific; models are large | Subprocess only. Swap models without engine changes. Hosted HTTP is the other backend |
| `ebur128` | latest stable | 0 | Loudness conformance | None | Keep |
| `image` | latest stable | 0 | Texture resize and PNG/EXR write | Not a compressor (cook does BC7/ASTC) | Keep |
| Hosted model APIs | vendor current | 0, network | Mesh, image, motion, audio when the studio allows hosted | Cost, privacy, non-determinism, terms that may forbid training-on or require attribution | Adapter per vendor. Terms reviewed by a human before the adapter ships. No vendor SDK in the game binary |

Procedural fallback uses `mer_math` noise and primitives, not a third-party modeller. Blender as
a batch tool was rejected for the engine graph: GPL, and it would become a hidden dependency of
every content agent.

## Everything needed to be fully operational

- **Model files or API keys**, stored outside the repo. CI uses fallback only, unless a job is marked `genai-live` and has secrets.
- **Budget profiles** checked in for foliage, rock, hero prop, tiling texture, SFX, VO.
- **Consent records** in the asset database before any voice work. A missing record is a failed request, not a warning.
- **Review groups** named per kind (environment art, audio, narrative), mapped to humans. Agents are not reviewers of record.
- **Style kits**: approved material and prop sets referenced by `AssetId`, so generations match the game.
- **Skeletons** published for retarget (one humanoid at P5).
- **Headless preview scene**: one lighting rig, turntable camera, registered as a scenario.
- **Importer coverage** in the asset pipeline for the source formats this module writes.
- **Ledger store** and a spend alert into orchestration when the daily cap is crossed.
- **Docs**: `AGENT.md` with the invariants, especially consent and "no ship without review".
- **Editor panels**: generate form and review queue, in the editor crate.

### Definition of done

P2 spike: fallback meshes and flat textures import, preview, and sit in the review queue. A hosted or local model may be tried; its outputs use the same queue. No generated asset in the P2 game without an approval record.

v1 (P4, roadmap): props, rocks, vegetation and tiling textures hit the conformance table on a 40-asset batch, provenance round-trips, cache hits do not call the model, and the driving-sandbox content pass can request them.

v2 (P5): character variations retarget onto the humanoid skeleton, motion clips and dialogue drafts validate, review groups and the 5-day queue alarm exist, procgen nodes run offline and are absent from runtime graphs.

v3 (P7): generated dressing is the default for variation across a region, spend caps hold for a week-long content run, and every player-visible asset in that run has an approval and a licence.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Policy: voice without consent, banned licence, over cap | Denied, and the backend mock records zero calls |
| Unit | Conformance: triangle, texture, material, LUFS limits | Fail exactly on the limit plus one unit; pass on the limit |
| Unit | Cache key stable for canonicalised prompts (whitespace, key order) | Same hash |
| Unit | Nondeterministic model refused as `ProcNode` | `NondeterministicNode` |
| Integration | Fallback prop writes a `.meta` whose origin is `Generated` and imports | Asset id returned; validation rules run |
| Integration | Repair-once: a 100k-triangle raw mesh is simplified to the hero cap or rejected after one attempt | No third attempt |
| Golden | Preview frame of the fallback prop under the rig | FLIP thresholds from verification's image defaults |
| Contract | Subprocess protocol: malformed reply | `GenError`, no partial asset |
| Soak | 40-prop batch at v1 with the live model, nightly `genai-live` | p50 ≤ 60 s, 100% conformance or explicit reject, spend ≤ cap |
| Security | Prompt and key files | Keys not in the repo; ledger contains hashes, not raw prompts, after the retention window |


## Implementing with AI

### Task slicing (in order)

1. **Types and policy gate** with a mock backend. Gate: consent, licence and cap tests.
2. **Fallback mesh and texture**, glTF and PNG write, `.meta` provenance. Gate: import integration.
3. **Conformance and one-shot repair** using `meshopt`. Gate: limit tests.
4. **Review queue** state machine. Approval API refuses `CallerId`s that are agents.
5. **Subprocess protocol** and one ONNX backend that returns a canned mesh in CI and a real model when weights are present. Gate: timeout and malformed-reply tests.
6. **Preview** via headless session. Gate: golden frame of the fallback.
7. **Audio loudness and voice consent** wired to the same policy. Gate: zero calls without consent.
8. **Animation retarget** once a skeleton asset exists (P5). Gate: bone count and bind-pose conformance.
9. **Procgen node** wrapper, offline only. Gate: registration rejected when `deterministic()` is false; runtime graph load rejects the node.
10. **Dialogue drafts** against the narrative schema when that schema exists.

### Context to give agents

This doc, the budget profile being implemented, asset-database `Origin::Generated`, and
procedural-generation's `ProcNode` signature. Do not include model weights, API keys, or real
voice recordings.

### Invariants to put in every prompt

1. No model call if policy fails. Voice requires `ConsentRecordId`.
2. Every output that becomes an asset has `Origin::Generated` and a `ReviewItem`. Unapproved assets are not shippable.
3. Conformance limits come from the profile file, not the prompt.
4. Repair runs at most once.
5. `ProcNode`s from this crate return `runtime_allowed() == false` and require a deterministic model.
6. Backends run in a subprocess. This crate does not spawn OS threads and has no `unsafe`.
7. Cache hits must not call the model.
8. Prompts in long-term storage are hashes. Raw prompt text expires with the retention setting.

### Known traps for agents

- Calling a hosted API from a unit test. Tests use the mock or the fallback.
- Marking an agent caller as a valid approver.
- Raising a triangle cap inside a profile to make a fixture pass.
- Emitting meshlets or cooked BC7 instead of source, which skips the pipeline.
- Using a GPL remesher or shelling out to Blender.
- Writing `runtime_allowed: true` so a bake "works in game" and then stalls a tick on inference.

### Human review required

New model adapters and their licences, any profile limit change, consent-rule changes, hosted
endpoint allow-list, and approval of player-visible assets (the review queue itself).

## Agent surface

Registered under `genai.` with [`mer_engine_mcp`](../ai-tooling/engine-mcp.md). `genai.submit`
requires `genai.generate`. `genai.review` requires a human `CallerId` in the item's group.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `genai.models` | `{kind?}` | `[{id, version, kinds, deterministic, estimate_schema}]` | None |
| `genai.profiles` | — | `[{name, limits}]` | None |
| `genai.submit` | `GenerationRequest` | `{id}` | Queues work; may spend budget and write a scratch artefact |
| `genai.status` | `{id}` | `GenStatus` | None |
| `genai.conformance` | `{id}` | `[ConformanceCheck]` | None |
| `genai.review_queue` | `{status?, group?}` | `[ReviewItem]` | None |
| `genai.review` | `{review_id, decision, reason}` | `{status}` | Sets approval; rejected for agent callers |
| `genai.ledger` | `{day}` | `{usd, requests, failures}` | None |

Invariants exposed as `genai.invariants`: the eight items above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| Spike | P2 | Fallback props and flat textures, review queue, optional single model behind the same gate. Roadmap cell S, not v1 | A driving sandbox that needs many conforming prop and foliage variants |
| v1 | P4 | Budgeted props, rocks, vegetation, tiling textures; cache; ledger; conformance as a gate | Production volume: characters, motion, dialogue, named review groups |
| v2 | P5 | Ambient character variation, motion clips, dialogue drafts, offline procgen nodes, queue age alarm | Generated variation is the default for a whole region, with spend and licence still holding |
| v3 | P7 | Region-scale dressing, local and hosted backends as peers, audio with consent in the same pipeline, previews on the flagship lighting rig | — (10-year target) |

P1 has no generative pipeline (roadmap cell "—"). P3 keeps the P2 spike and does not add kinds.

## Risks and open questions

- **Header vs roadmap.** Resolved: the header now matches the roadmap (P1 is "—", P2 is a spike, v1 is P4, v2 is P5, v3 is P7).
- **Hosted models are not seed-stable.** Mitigation: `deterministic()` false, no procgen registration, cache only the stored artefact.
- **Training-data licences.** A model can emit something we cannot ship. Mitigation: vendor terms reviewed by a human; output licence field required; ship validation rejects unknown SPDX expressions.
- **Likeness and voice.** Mitigation: consent id required, and the asset-database rule is the backstop if a file is dropped in by hand.
- **UV and simplification quality** on thin or non-manifold model output. Mitigation: conformance rejects non-manifold and zero-area UV islands; review sees the preview.
- **FFI for xatlas.** Mitigation: subprocess until the unsafe allow-list is explicitly extended. Interface request recorded below in Design decisions as a question, not a silent exception.
- **Proposed: no new module.** A model-training service is out of scope. If the studio trains models, weights still enter through `GenModel`.
- **Open question**: material ingest as an instance document versus a template `MaterialGraph`. Waiting on materials-shaders.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| GEN-D1 | Models run in a subprocess | Keeps their threads out of the engine process and matches the "only kernel, platform, io, audio spawn threads" rule | In-process ORT with a private thread pool |
| GEN-D2 | Conformance limits live in profiles, not prompts | Agents otherwise raise the cap in the prompt | Free-form "make it game-ready" |
| GEN-D3 | Unapproved output is not shippable | README: humans stay in control of what ships | Auto-approve when conformance passes |
| GEN-D4 | Voice without consent never calls a model | A late check would still have sent the script to a vendor | Warn and continue |
| GEN-D5 | Procgen nodes are offline and deterministic only | A tick cannot wait on a GPU model; bake caches assume the key is enough | Runtime generative nodes |
| GEN-D6 | One repair attempt | Unbounded decimation loops hide a bad model and burn GPU time | Retry until conformance passes |
| GEN-D7 | GPL remeshers and Blender are not dependencies | Workspace licence policy | Shelling out to Blender on artist machines as a required step |
| GEN-D8 | Roadmap phases set the version numbers | The header matches the maturity table: P2 is a spike, v1 is P4 | Treating P2 as v1 |

