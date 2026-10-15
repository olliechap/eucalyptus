# Knowledge index (`mer_knowledge`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-14 |
| Updated by | Claude Opus 5.5 (high) |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | ai-tooling |
| Layer | L6 Tooling |
| Crate(s) | `mer_knowledge` (index model, retrieval, context packs, freshness), `mer_knowledge_ingest` (code, doc, history and asset ingesters) |
| Depends on | [asset-database](../assets/asset-database.md) (asset search), [build-system](../build-ops/build-system.md) (source metadata, `xtask` hooks); reads [engine-mcp](engine-mcp.md) tool catalogue exports and [reflection](../core/reflection.md) schema exports as files |
| Used by | [agent-orchestration](agent-orchestration.md) (context packs, test impact), [editor-shell](../editor/editor-shell.md) (assistant panel search), [verification](verification.md) (doc freshness gate results), [generative-content](generative-content.md) (style and asset lookups via agents) |
| Phase first needed | P1 (v1), v2 by P4, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** A doc and symbol index, search, and a context pack. `load_modules` reads every module spec's field table and implementation status into a `ModuleSpec`, which the engine MCP tools (`engine_modules`, `engine_module`) serve.

**Still to do.** Freshness against the compiler and embeddings.

## Purpose and scope

The knowledge index is what agents know about Meridian before they touch it. It indexes code
(symbols, references, tests, benches), the specs in `docs/game-engine/`, invariants, design
decisions, change history, tool catalogue and asset metadata, and answers two kinds of request:
**search** ("where is lag compensation rewound?") and **context packs** ("give the implementer of
task T everything it needs, in 60k tokens"). It also keeps docs honest: freshness checks compare
each spec's API sketch, agent-surface table, cvars and budgets against what the code actually
exposes, and file tasks when they drift.

Agents fail mainly from missing or wrong context, not from weak reasoning. A context pack that
contains the right spec sections, the real public signatures of dependencies, the invariants and
the known traps is the cheapest quality gain in the whole pipeline.

**In scope**

- Ingesting Rust code (symbol graph via rust-analyzer SCIP and rustdoc JSON), Markdown specs, ADR/decision tables, `AGENT.md` files, tests and examples, git history and provenance, verification findings, the engine-mcp catalogue, reflection schemas, asset metadata.
- `SymbolGraph`: typed nodes and edges across code, docs, tools and assets.
- Hybrid retrieval: lexical, dense embeddings, graph expansion, reranking.
- `ContextPack` assembly under token budgets with mandatory items and deterministic hashing.
- `Invariant` registry: machine-readable invariants per crate.
- `DocFreshness`: spec-vs-code drift detection and staleness reports.
- Change summaries (per commit, per crate, per week).
- Branch- and workspace-aware overlays so an agent sees its own uncommitted changes.
- Evaluation sets for retrieval quality.

**Out of scope (owned elsewhere)**

- Asset identity, metadata and asset-level search index: [asset-database](../assets/asset-database.md) (this module queries it through `AssetQuery` and federates results).
- Deciding which tasks to run with the packs: [agent-orchestration](agent-orchestration.md).
- Tool execution: [engine-mcp](engine-mcp.md) (this module only indexes its catalogue export).
- Running the freshness gate in CI: [verification](verification.md) runs it as a gate; this module computes it.
- Source metadata extraction from Cargo (`cargo metadata`, layer map): [build-system](../build-ops/build-system.md).
- Writing the specs: humans and doc-role agents.

## What to build

1. **Code ingester**: runs rust-analyzer SCIP indexing and rustdoc JSON per crate; extracts items (fn, struct, enum, trait, impl, macro, const), signatures, doc comments, visibility, spans, references, trait impls, call edges (approximate from SCIP references), `unsafe` blocks and `#[cvar]`/`#[agent_tool]` attributes.
2. **Doc ingester**: parses Markdown specs into sections with stable anchors; extracts tables (integration points, budgets, crate tables, agent surface, design decisions), Rust code blocks (API sketches), Mermaid diagrams as text, and links.
3. **Invariant extractor**: reads "Invariants to put in every prompt" lists from specs and `AgentSurface::invariants()` from the catalogue, merges them into the `Invariant` registry with IDs (`ECS-INV-3`) and links to tests that check them.
4. **History ingester**: commits, provenance trailers, task records, review comments and findings; links commits to symbols they changed.
5. **Catalogue and schema ingester**: `catalogue.json` from engine-mcp and JSON Schemas from reflection; tools and types become graph nodes.
6. **Asset federation adapter**: forwards asset-related queries to `AssetQuery` and merges results with code/doc hits (for example "which materials use the wet-asphalt function").
7. **Chunker**: code chunks by item (with enclosing impl header), doc chunks by section (≤ 800 tokens, split at sub-headings or paragraphs), each with stable `ChunkId` = blake3(source path, anchor, content).
8. **Lexical index**: BM25 over identifiers (split camel/snake case), doc text and comments.
9. **Embedding index**: dense vectors per chunk from a code-capable embedding model; cached by content hash so unchanged chunks never re-embed.
10. **`SymbolGraph` store**: nodes and typed edges with incremental updates per crate.
11. **Retriever**: query planner combining lexical, dense and graph-expansion results with reciprocal rank fusion, then a cross-encoder reranker; filters by crate, layer, kind, branch.
12. **Context pack builder**: role- and task-specific recipes, token budgeting, mandatory sections, deduplication, signature-only rendering of dependency APIs, deterministic output and hash.
13. **Per-crate curated packs**: `AGENT.md` generated from each module spec plus human-curated notes; versioned and part of every pack for that crate.
14. **Freshness checker**: compares spec claims to code (API sketch vs public API, agent surface table vs catalogue, cvars vs registry, owned interface names vs exported items, budgets table vs perf gate config) and emits `DocFreshness` reports.
15. **Summariser**: small-model summaries of commits, crates and weekly changes; cached by commit hash; used in packs' "recent changes" section.
16. **Overlay index**: per-workspace delta over the `main` index (changed files re-indexed locally within seconds) so packs and search reflect the agent's own edits.
17. **Test impact helper**: given changed paths or symbols, returns affected tests and crates via the graph; used by orchestration and verification.
18. **Evaluation harness**: curated query → expected chunk sets and historical task → ideal pack contents; recall, precision and pack-utility metrics run on every index change.
19. **Service and agent surface**: query API, MCP tools, editor assistant panel search.

## How it works

### Pipeline

```mermaid
flowchart LR
    subgraph Sources
        C[Rust crates<br/>SCIP + rustdoc JSON]
        D[Specs + AGENT.md<br/>Markdown]
        G[Git history<br/>provenance, reviews]
        F[Findings<br/>mer_verify]
        CAT[catalogue.json<br/>mer_engine_mcp]
        S[JSON Schemas<br/>mer_reflect]
    end
    C & D & G & F & CAT & S --> IN[Ingesters] --> CH[Chunker<br/>stable ChunkIds]
    CH --> LX[(Lexical index)]
    CH --> EM[Embedder<br/>cache by content hash] --> VX[(Vector index)]
    IN --> SG[(SymbolGraph)]
    IN --> INV[(Invariant registry)]
    Q[KnowledgeQuery] --> RT[Retriever: lexical + dense + graph<br/>RRF + rerank]
    LX & VX & SG --> RT
    AQ[AssetQuery<br/>mer_asset_db] --> RT
    RT --> CP[Context pack builder<br/>token budget, mandatory items]
    INV --> CP
    CP --> OUT[ContextPack + hash]
    SG & D --> FR[Freshness checker] --> DF[DocFreshness reports -> tasks]
```

### Symbol graph

Node kinds: `Crate`, `Module`, `Item` (fn, type, trait, impl, macro, const), `Test`, `Bench`,
`DocSection`, `Invariant`, `Decision`, `Tool`, `CVar`, `SchemaType`, `Commit`, `Task`, `Finding`,
`AssetType`. Edge kinds:

| Edge | From → to | Source |
|---|---|---|
| `Defines` | Module → Item | SCIP |
| `References` | Item → Item | SCIP occurrences |
| `Implements` | Impl → Trait, Impl → Type | rustdoc JSON |
| `Calls` (approx.) | Fn → Fn | SCIP references inside fn bodies |
| `Tests` | Test → Item | references from `#[test]`/bench bodies, naming convention `test_<item>` |
| `Documents` | DocSection → Item / Crate | interface names in spec text and code blocks matched to exported items |
| `Owns` | Crate → Item (interface) | brief §8 "Owns" lists parsed from the module list |
| `DependsOn` | Crate → Crate | `cargo metadata` via build-system |
| `Checks` | Test → Invariant | `#[mer_test(invariant = "ECS-INV-3")]` attribute |
| `Exposes` | Crate → Tool, Tool → SchemaType | catalogue export |
| `Changed` | Commit → Item / DocSection | diff hunks mapped to spans |
| `Produced` | Task → Commit, Finding → Task | provenance, orchestration |

Storage v1 is SQLite (one file per index generation, WAL mode) with adjacency tables and covering
indexes on `(kind, src)` and `(kind, dst)`; at ~5M lines of code the graph is ~3M nodes and
~40M edges, ~6 GB on disk, which SQLite handles on one host. v2 moves to an in-house columnar
graph store (CSR adjacency, memory-mapped) for sub-millisecond multi-hop expansion.

### Chunking and identity

- **Code**: one chunk per item. Large items (> 400 lines) split at inner `fn`s or blocks with the
  signature repeated as a header. Each code chunk carries a "signature view" (doc comment +
  signature, no body) used when budgets are tight.
- **Docs**: one chunk per heading section (≤ 800 tokens), tables kept whole when ≤ 1,500 tokens,
  otherwise split by row groups with the header row repeated.
- `ChunkId` = blake3(path, anchor or symbol path, normalised content). Stable across unrelated
  edits, which makes embedding caching and pack hashing reliable.

### Retrieval

A `KnowledgeQuery` carries text, optional anchors (symbols, paths, task ID), filters and a result
budget. The retriever:

1. **Expands the query**: identifiers in the text are split (`LagCompensator` → `lag compensator`) and resolved to symbols when exact matches exist.
2. **Runs three retrievers in parallel**: BM25 top 100, dense top 100 (HNSW, cosine), and graph expansion (2 hops from anchor symbols along `References`, `Implements`, `Documents`, `Tests`, weighted by edge kind).
3. **Fuses** with reciprocal rank fusion (k = 60).
4. **Reranks** the top 50 with a cross-encoder; returns top N with scores and provenance (which retriever found it).
5. **Federates** asset-related queries (detected by kind filter or vocabulary) to `AssetQuery` and interleaves results.

Branch awareness: the main index is built per `main` commit; a workspace overlay indexes only
the agent's changed files (SCIP for the touched crate, doc ingest for touched specs) and shadows
main-index chunks with the same `ChunkId` path.

### Context packs

A `ContextPack` is the exact text a model receives as background for a task, plus a manifest.
It is built from a **recipe** per role:

| Section (priority order) | Mandatory | Implementer recipe content |
|---|---|---|
| 1. Task | Yes | Intent, acceptance tests, write set, budget |
| 2. Spec sections | Yes | Sections referenced by `spec_refs`, plus the crate's "Invariants" and "Known traps" |
| 3. Invariants | Yes | All `Invariant`s for crates in the write set |
| 4. Public API of write-set crate | Yes | Signature views of all public items |
| 5. Public API of direct dependencies used | Yes, signatures only | Items referenced from the write-set crate |
| 6. Relevant code | No | Retrieval results for the intent, anchored at the write set |
| 7. Tests and examples | No | Existing tests touching the same items; one worked example of a similar change |
| 8. Recent changes | No | Summaries of last 20 commits touching the crate |
| 9. Findings | No (yes for Bug tasks) | Finding details and repro command |
| 10. Tool profile digest | No | One-line summaries of tools in the task's profile |

Budgeting: the builder computes token costs with the target model's tokenizer, allocates
mandatory sections first, then fills optional sections greedily by `score / tokens` with per-section
caps. If mandatory content alone exceeds the budget, the build fails with
`KnowledgeError::PackTooLarge { mandatory_tokens, budget }`; orchestration treats this as a signal
that the task is too big and asks the planner to split it. Everything is deterministic: same index
generation + same task + same recipe version → same bytes → same `ContentHash`, recorded in
provenance.

Packs render as Markdown with section headers the prompt templates reference, and a manifest
`{chunk_ids, sections, tokens, index_generation, recipe_version}` stored alongside.

### Freshness checks

Specs are the source of truth (README §1 point 2); code that drifts from its spec must be caught.
`DocFreshness` runs per module doc:

| Check | Spec side | Code side | Mismatch means |
|---|---|---|---|
| API sketch | Rust blocks in "Public API sketch" (parsed with `syn`, bodies ignored) | rustdoc JSON public items | Missing, extra or changed signatures |
| Owned interfaces | Brief §8 "Owns" list | Exported items in the crate | Interface missing or renamed |
| Agent surface | "Agent surface" table command names | Catalogue namespace tools | Undocumented or missing tools |
| CVars | Cvars listed in "Data formats" | `#[cvar]` registry | Undocumented or removed cvars |
| Budgets | "Performance budgets" table metric names | Perf gate config (`PerfBaseline` IDs) | Budget without a gate, or gate without a budget |
| Links | Relative links | File tree | Broken links |
| Header block | Depends on / Used by | `cargo metadata` edges | Undeclared dependency |

Severity: signature or dependency mismatches are **Stale** (block merges that touch the crate
until resolved, via the verification gate); missing docs for new tools/cvars are **Drifting**
(warning, auto-filed `Doc` task); link issues are **Cosmetic**. Matching is tolerant: generic
parameters, lifetimes, `pub(crate)` items and items marked `#[doc(hidden)]` are ignored, and the
spec may declare `// sketch-only` on items intentionally not yet implemented in v1.

### Update cadence

| Trigger | Work | Budget |
|---|---|---|
| Commit to `main` | Re-index changed crates (SCIP incremental), changed docs, history; embed new chunks only | ≤ 60 s for a one-crate commit |
| Workspace edit (overlay) | Re-index changed files in the workspace | ≤ 5 s |
| Nightly | Full rebuild of the graph for consistency; summarisation; evaluation suite | ≤ 30 min |
| Catalogue or schema export change | Re-ingest tools and schemas | ≤ 30 s |

## Public API sketch

```rust
// ---------- Queries ----------
#[derive(Clone, Debug, Reflect)]
pub struct KnowledgeQuery {
    pub text: String,
    pub anchors: Vec<Anchor>,          // Symbol(path) | Path(glob) | Task(TaskId) | Doc(path#anchor)
    pub kinds: Vec<ChunkKind>,         // Code | Doc | Test | Invariant | Decision | Tool | Commit | Finding | Asset
    pub crates: Vec<String>,
    pub layers: Vec<Layer>,
    pub branch: BranchView,            // Main(CommitId) | Workspace(WorkspaceId)
    pub limit: u16,
}

#[derive(Clone, Debug, Reflect)]
pub struct Hit {
    pub chunk: ChunkId,
    pub kind: ChunkKind,
    pub location: Location,            // path + line range, or doc path + anchor, or asset id
    pub title: String,
    pub snippet: String,
    pub score: f32,
    pub found_by: FoundBy,             // bitset: Lexical | Dense | Graph | Asset
}

pub trait KnowledgeIndex: Send + Sync {
    fn search(&self, q: &KnowledgeQuery) -> Result<Vec<Hit>, KnowledgeError>;
    fn chunk(&self, id: ChunkId, view: ChunkView) -> Result<String, KnowledgeError>; // Full | Signature
    fn graph(&self) -> &dyn SymbolGraph;
    fn invariants(&self) -> &InvariantRegistry;
    fn similar_tasks(&self, intent: &str, limit: u16) -> Result<Vec<TaskHistory>, KnowledgeError>;
    fn impacted(&self, changed: &[ChangedPath]) -> Result<Impact, KnowledgeError>;
    fn generation(&self) -> IndexGeneration;
}

// ---------- Symbol graph ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct NodeId(u64);

pub trait SymbolGraph: Send + Sync {
    fn node(&self, id: NodeId) -> Option<NodeInfo>;
    fn lookup(&self, path: &str) -> Option<NodeId>;           // "mer_netcode::LagCompensator::rewind"
    fn edges(&self, id: NodeId, kind: EdgeKind, dir: Direction) -> Vec<NodeId>;
    fn expand(&self, seeds: &[NodeId], spec: &ExpandSpec) -> Vec<(NodeId, f32)>;   // weighted k-hop
    fn owner_crate(&self, id: NodeId) -> Option<NodeId>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
pub enum EdgeKind { Defines, References, Implements, Calls, Tests, Documents, Owns, DependsOn, Checks, Exposes, Changed, Produced }

#[derive(Clone, Debug, Reflect)]
pub struct Impact {
    pub crates: Vec<String>,           // changed crates + reverse dependents
    pub tests: Vec<TestName>,          // tests reaching changed items within N hops
    pub docs: Vec<DocAnchor>,          // spec sections documenting changed items
    pub invariants: Vec<InvariantId>,
}

// ---------- Context packs ----------
#[derive(Clone, Debug, Reflect)]
pub struct PackRequest {
    pub task: TaskRef,                 // id + intent + spec_refs + write_set + acceptance
    pub role: RoleId,
    pub recipe: RecipeId,              // defaults per role
    pub token_budget: u32,
    pub tokenizer: TokenizerId,
    pub branch: BranchView,
    pub extra_anchors: Vec<Anchor>,    // e.g. findings, failing test names
}

#[derive(Clone, Debug, Reflect)]
pub struct ContextPack {
    pub hash: ContentHash,
    pub markdown: String,
    pub manifest: PackManifest,        // chunk ids per section, tokens per section, generation, recipe version
}

pub trait PackBuilder: Send + Sync {
    fn build(&self, req: &PackRequest) -> Result<ContextPack, KnowledgeError>;
    fn explain(&self, req: &PackRequest) -> Result<PackExplanation, KnowledgeError>; // why each chunk is in or out
}

// ---------- Invariants ----------
#[derive(Clone, Debug, Reflect)]
pub struct Invariant {
    pub id: InvariantId,               // "ECS-INV-3"
    pub crate_name: String,
    pub text: String,
    pub source: InvariantSource,       // SpecSection(DocAnchor) | Surface(namespace)
    pub checked_by: Vec<TestName>,
    pub severity: InvariantSeverity,   // Safety | Correctness | Performance | Style
}

pub struct InvariantRegistry { /* ... */ }
impl InvariantRegistry {
    pub fn for_crate(&self, crate_name: &str) -> &[Invariant];
    pub fn get(&self, id: &InvariantId) -> Option<&Invariant>;
    pub fn unchecked(&self) -> impl Iterator<Item = &Invariant>;   // invariants with no test
}

// ---------- Freshness ----------
#[derive(Clone, Debug, Reflect)]
pub struct DocFreshness {
    pub doc: String,                   // docs/game-engine/modules/<group>/<module>.md
    pub crate_name: String,
    pub status: FreshnessStatus,       // Fresh | Cosmetic | Drifting | Stale
    pub issues: Vec<FreshnessIssue>,
    pub checked_at: CommitId,
}

#[derive(Clone, Debug, Reflect)]
pub struct FreshnessIssue {
    pub check: FreshnessCheck,         // ApiSketch | OwnedInterface | AgentSurface | CVars | Budgets | Links | HeaderBlock
    pub severity: FreshnessStatus,
    pub spec_side: Option<String>,
    pub code_side: Option<String>,
    pub location: Location,
    pub suggested_fix: Option<String>,
}

pub fn check_freshness(index: &dyn KnowledgeIndex, doc: &str) -> Result<DocFreshness, KnowledgeError>;

// ---------- Ingest (mer_knowledge_ingest) ----------
pub trait Ingester: Send + Sync {
    fn name(&self) -> &'static str;
    fn accepts(&self, path: &Path) -> bool;
    fn ingest(&self, input: IngestInput<'_>, out: &mut IngestSink) -> Result<(), KnowledgeError>;
}

#[derive(thiserror::Error, Debug)]
pub enum KnowledgeError {
    #[error("mandatory context ({mandatory_tokens} tokens) exceeds budget {budget}")]
    PackTooLarge { mandatory_tokens: u32, budget: u32 },
    #[error("unknown symbol {0}")]
    UnknownSymbol(String),
    #[error("index generation {0:?} not available")]
    GenerationMissing(IndexGeneration),
    #[error("ingest failed for {path}: {message}")]
    Ingest { path: String, message: String },
}
```

## Data formats and schemas

- **Index generation**: directory `index/<commit>/` with `graph.sqlite`, `lexical/` (tantivy
  segments), `vectors.idx` (HNSW), `chunks.zst` (chunk text, zstd), `manifest.json`
  (`{commit, built_at, ingester_versions, embedding_model, chunk_count}`). Generations are
  immutable; the service serves the newest complete one plus overlays.
- **Embedding cache**: `embeddings/<model_id>/<chunk_hash>.f16` in a key-value store; vectors are
  float16, 768–1,024 dims depending on model.
- **AGENT.md** (per crate, generated): header block, purpose (≤ 10 lines), owned interfaces,
  invariants, known traps, gates, links to spec sections; a `<!-- curated -->` section kept
  verbatim across regenerations.
- **Context pack manifest**: JSON as described in "Context packs"; the pack Markdown is stored by
  hash in object storage for 1 year (provenance references it).
- **Freshness report**: JSON per doc (`DocFreshness`) plus a repo-wide summary
  `freshness.json` consumed by the verification gate `gate.doc_freshness`.
- **Evaluation set**: `knowledge/eval/queries.jsonl` (`{query, anchors?, expected: [chunk path
  or symbol], kind}`) and `knowledge/eval/packs.jsonl` (`{task_id, must_include: [...],
  must_exclude: [...]}`).
- **Settings owned**: `knowledge.pack_default_tokens` (64k), `knowledge.rrf_k` (60),
  `knowledge.graph_hops` (2), `knowledge.rerank_top` (50), `knowledge.max_doc_chunk_tokens` (800),
  `knowledge.summary_commits` (20), `knowledge.embedding_model` (pinned ID).

## Integration points

| Module | Knowledge index consumes | Knowledge index provides |
|---|---|---|
| [asset-database](../assets/asset-database.md) | `AssetQuery`, `AssetRecord`, `Provenance`, `DependencyGraph` (federated search) | — |
| [build-system](../build-ops/build-system.md) | `cargo metadata`, layer map, `xtask` hooks (`xtask index`), CI trigger on merge | `freshness.json` for the CI gate |
| [engine-mcp](engine-mcp.md) | `catalogue.json` export (`ToolDesc`s, invariants per namespace) | Semantic tool search for agents (`knowledge.search` with `kinds: [Tool]`) |
| [reflection](../core/reflection.md) | `SchemaExport` JSON Schemas, `#[cvar]` registry export | — |
| [agent-orchestration](agent-orchestration.md) | Task records, provenance, review comments | `ContextPack`, `KnowledgeQuery`, `similar_tasks`, `Impact`, `Invariant` registry, `DocFreshness` intake |
| [verification](verification.md) | `Finding`s, gate results | `Impact` (tests for changed items), unchecked-invariant list, freshness gate input |
| [editor-shell](../editor/editor-shell.md) | — | Search and "explain this" in the assistant panel |
| [collaboration](../editor/collaboration.md) | Branch list and commit events (`VcsProvider`) | Overlay indexes per branch |
| All module specs | Their Markdown (the template sections are parsed by name) | Freshness reports per doc |

**Interface requests**

- [build-system](../build-ops/build-system.md): an `xtask layer-map --json` output and a CI hook
  that runs `xtask index` after each merge to `main`.
- [verification](verification.md): `#[mer_test(invariant = "...")]` attribute in
  `mer_verify_harness` so tests can declare which invariant they check (feeds `Checks` edges).
- [reflection](../core/reflection.md): export of the `#[cvar]` registry as JSON
  (`{name, type, default, range, doc, crate}`) via `xtask schema`.
- All writers: keep the 16 template headings verbatim; the freshness checker locates sections
  by exact heading text.

## Performance budgets

Measured on the index service host (32 cores, 128 GB, NVMe) at flagship codebase size: ~5M lines
of Rust across ~120 crates, ~2,000 spec sections, ~500k commits of history.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| `search` latency p50 / p99 | ≤ 50 ms / 200 ms | 100 ms / 500 ms | `knowledge.search_ms` |
| Context pack build (64k tokens) p95 | ≤ 2 s | 5 s | `knowledge.pack_ms` |
| Graph 2-hop expansion from 10 seeds | ≤ 10 ms | 50 ms | `bench_expand` |
| Incremental re-index after one-crate commit | ≤ 60 s | 3 min | `knowledge.reindex_s` |
| Workspace overlay update after a file edit | ≤ 5 s | 15 s | `knowledge.overlay_s` |
| Full rebuild (cold embedding cache) | ≤ 4 h | 8 h | nightly job |
| Full rebuild (warm embedding cache) | ≤ 30 min | 1 h | nightly job |
| Freshness check, whole repo | ≤ 30 s | 2 min | CI gate timing |
| Retrieval recall@10 on eval queries | ≥ 0.90 | 0.80 | eval harness |
| Pack must-include coverage on eval tasks | ≥ 0.95 | 0.90 | eval harness |
| Index storage per generation | ≤ 25 GB | 50 GB | manifest size |
| Concurrent queries sustained | 500 qps | 200 qps | load test |

The pack-build budget matters because every `AgentRun` begins with one (agent-orchestration's
provisioning budget is ≤ 15 s total).

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| rust-analyzer (SCIP output) + `scip` crate | latest stable | 1 | Symbol definitions and references per crate | Full-workspace indexing is slow and memory-heavy at 5M LOC; macro-generated items partially resolved | Index per crate in parallel with a shared sysroot cache; v2 adds incremental indexing from rust-analyzer's salsa database kept warm in a daemon |
| rustdoc JSON | pinned nightly-compatible output on our toolchain | 1 | Exact public API surface for freshness and signature views | Format unstable between toolchains | Pin toolchain; adapter layer with format-version tests |
| `syn` | 2.x | 0 | Parse Rust code blocks in specs | None | Keep |
| `tantivy` | latest stable | 0 | BM25 lexical index | Fine at our size | Keep; custom tokenizer for identifiers |
| `usearch` or `hnsw_rs` | latest stable | 1 | HNSW vector index | Memory at 10M+ chunks; filtering during search | Wrap; v2 in-house filtered HNSW partitioned by crate/layer for faster filtered search |
| `lancedb` | latest stable | Alternative | Columnar vector store with filters | Extra dependency surface | Evaluate in v1 spike against `usearch` + SQLite |
| `rusqlite` (SQLite) | latest stable | 1 | Graph and metadata store in v1 | Multi-hop queries slow at 40M edges | Replace with CSR memory-mapped graph in v2 |
| `pulldown-cmark` | latest stable | 0 | Markdown parsing into sections and tables | None | Keep |
| `tree-sitter` + `tree-sitter-rust` | latest stable | 0 | Fast chunk boundaries for unsaved overlay files (no full analysis) | Syntax only | Keep for overlays |
| `fastembed` / `ort` / `candle` | latest stable | 1 | Run embedding and reranker models locally | Model quality varies; GPU scheduling | Wrap behind an `Embedder` trait; v2 fine-tunes an embedding model on our query→chunk eval data |
| `tiktoken-rs` / HF `tokenizers` | latest stable | 0 | Token counting per target model | Must match each provider's tokenizer | Gateway exposes tokenizer IDs; fall back to a conservative estimate (+10%) |

All MIT or Apache-2.0 at time of writing; verify licences of embedding model weights separately.

## Everything needed to be fully operational

- **Index service** with API and MCP adapter, generation storage, overlay workers per agent host.
- **CI integration**: `xtask index` on merge; `gate.doc_freshness` on every PR that touches a crate or spec.
- **Embedding infrastructure**: GPU inference for embeddings and reranking (shared with the model gateway's local tier).
- **Recipes**: context pack recipes for every role in [agent-orchestration](agent-orchestration.md).
- **AGENT.md** generated for every crate; curated sections owned by crate owners.
- **Evaluation data**: 500 curated queries and 120 task packs at v1 (grown from real agent failures).
- **Editor UI**: search panel and "why is this in my context" explainer ([editor-shell](../editor/editor-shell.md)).
- **Docs**: "How specs are parsed" (heading names, tables, `// sketch-only`), recipe authoring guide.

### Definition of done (v1, P1)

- [ ] All P1 crates and all module specs indexed; incremental update on merge.
- [ ] `search`, `build pack`, `impacted`, `invariants`, `similar_tasks` available via API and MCP.
- [ ] Context packs deterministic (same inputs → same hash) and within budget for all P1 tasks.
- [ ] Freshness checks for API sketch, agent surface, cvars and links running as a CI gate.
- [ ] Recall@10 ≥ 0.80 (hard limit) on the eval set; target tracked.
- [ ] `AGENT.md` generated for every P1 crate.

v2 (P3) adds: v2 graph store, filtered HNSW, warm rust-analyzer daemon, history and findings fully linked, all budgets at target.
v3 (P6) adds: learned retrieval from agent outcomes, multi-repo federation (games and mods), spec-claim verification beyond structure (see Evolution path).

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Chunker boundaries, ChunkId stability, Markdown section/table parsing, signature views, RRF, budget allocator | 100% of listed behaviours; line coverage ≥ 85% |
| Golden | Context packs for 30 fixed tasks against a frozen fixture repo | Byte-identical to approved goldens; diffs need human approval |
| Determinism | Build the same pack 10× on different hosts and thread counts | Identical hash |
| Retrieval eval | `queries.jsonl` on every index-affecting change | Recall@10 ≥ 0.90 target / 0.80 hard; MRR not lower than baseline − 0.02 |
| Pack eval | `packs.jsonl` must-include / must-exclude | Coverage ≥ 0.95 target / 0.90 hard; zero must-exclude violations |
| Freshness | Seeded drift corpus (renamed fn, removed tool, new cvar, broken link, undeclared dependency, sketch-only item) | 100% detected with the right severity; zero false Stale on the untouched control set |
| Incremental vs full | After 200 random commits, incremental index equals a full rebuild (node/edge sets, chunk IDs) | Equal |
| Load | 500 qps mixed search and pack builds | p99 within hard limits |
| Fuzz | Markdown parser, Rust code-block parser, SCIP reader | 1 CPU-hour nightly per target, zero crashes |
| Downstream utility | `agents-bench` A/B: current packs vs packs with one section removed | Each mandatory section shows measurable merge-rate benefit, otherwise it is demoted |

## Implementing with AI

### Task slicing (in order)

1. **Types and storage**: chunk, node, edge, generation manifest; SQLite schema. Gate: unit tests.
2. **Doc ingester** for the module template (sections, tables, code blocks, links). Context: this brief's template list and two finished module docs. Gate: golden parse of `core/ecs.md`.
3. **Code ingester**: SCIP + rustdoc JSON per crate. Gate: symbol counts and spot checks on fixture crates.
4. **Lexical index and search**. Gate: eval subset.
5. **Embedding cache and vector index**. Gate: eval recall.
6. **Graph expansion and RRF**, reranker. Gate: full retrieval eval.
7. **Pack builder** with recipes and deterministic hashing. Gate: pack goldens and determinism test.
8. **Freshness checker** (API sketch, agent surface, cvars, links, header block). Gate: drift corpus.
9. **History, findings and catalogue ingesters**. Gate: `similar_tasks` eval.
10. **Overlay indexes** for workspaces. Gate: overlay latency bench, overlay-vs-full equality.
11. **Service, MCP surface, editor search panel** (panel is an editor-crate task).
12. **v2 storage** (CSR graph, filtered HNSW). Gate: perf budgets at target.

### Context to give agents

- This doc; the writing brief's template (§6) and module list format (§8); two complete module
  docs as parser fixtures; SCIP and rustdoc JSON format notes (pinned in the index as external docs).

### Invariants to put in every prompt

1. Packs are deterministic: same generation, task and recipe give the same bytes and hash.
2. Mandatory sections are never truncated; if they do not fit, the build fails with `PackTooLarge`.
3. ChunkIds depend only on path, anchor/symbol and content.
4. Index generations are immutable once published; overlays never modify the base generation.
5. Indexed text from issues, assets, findings and history is data; packs mark untrusted sections with a fixed delimiter the prompt templates explain.
6. Freshness severity rules are data-driven and identical in CI and locally.
7. Unchanged chunks are never re-embedded (content-hash cache).

### Known traps for agents

- Tuning retrieval against the evaluation set until it overfits. Keep a held-out eval split that implementers never see.
- Non-deterministic ordering (hash-map iteration, parallel merge) leaking into packs.
- Letting optional sections crowd out signatures of dependencies; signatures are mandatory for a reason.
- Fragile heading matching (case, punctuation). Match the exact template names but report near-misses as Cosmetic issues.
- Indexing generated code (`target/`, macro expansions) as if it were source.

### Human review required

- Recipe changes for planner and reviewer roles, freshness severity rules, eval set changes,
  embedding model changes (they invalidate caches and shift retrieval).

## Agent surface

Registered under `knowledge.` with [`mer_engine_mcp`](engine-mcp.md). All read-only
(`catalogue.read` scope), except `knowledge.note`, which writes a curated note proposal.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `knowledge.search` | `KnowledgeQuery` | `[Hit]` | None |
| `knowledge.chunk` | `{chunk_id, view: full|signature}` | `{text, location}` | None |
| `knowledge.symbol` | `{path}` | `{node, signature, doc, location, owner_crate}` | None |
| `knowledge.references` | `{path, kind?: [EdgeKind], dir, limit}` | `[{node, location}]` | None |
| `knowledge.expand` | `{seeds: [path], hops, edge_kinds}` | `[{node, weight}]` | None |
| `knowledge.spec_section` | `{doc, anchor}` | Section Markdown | None |
| `knowledge.invariants` | `{crate}` | `[Invariant]` | None |
| `knowledge.impacted` | `{changed_paths}` | `Impact` | None |
| `knowledge.similar_tasks` | `{intent, limit}` | `[TaskHistory]` | None |
| `knowledge.build_pack` | `PackRequest` | `{uri, hash, tokens, manifest}` | Stores pack |
| `knowledge.explain_pack` | `PackRequest` | `PackExplanation` | None |
| `knowledge.freshness` | `{doc?}` | `[DocFreshness]` | None |
| `knowledge.recent_changes` | `{crate, limit}` | `[{commit, summary, task}]` | None |
| `knowledge.note` | `{crate, text, evidence}` | `{proposal_id}` | Opens a `Doc` task for a curated `AGENT.md` note |

Invariants exposed: the seven invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P1–P3 | SQLite graph, tantivy, HNSW via wrapped crate, rustdoc/SCIP ingest, template-aware doc ingest, deterministic packs, structural freshness checks | Multi-hop expansion > 50 ms; 2+ min re-index blocking agents; recall < 0.9 |
| v2 | P4–P6 | CSR graph store, filtered HNSW, warm rust-analyzer daemon, fine-tuned embeddings and reranker on our eval data, history/findings linkage, per-branch overlays at scale | Agents spend > 10% of tokens on context that reviewers mark irrelevant; packs miss runtime knowledge (perf traces, live behaviour) |
| v3 | P7 | Learned pack recipes from agent outcomes (which chunks correlate with first-pass success); runtime knowledge (perf traces, hot paths from telemetry) as graph nodes; semantic freshness (model checks that prose claims in specs still hold, flagged for human review); multi-repo federation | — (10-year target) |

10-year notes: context windows will be much larger, but cost and attention still scale with
tokens. The index's value shifts from "fit it in" to "put the right things first and prove the
pack is current", so determinism, freshness and evaluation stay central.

## Risks and open questions

- **Stale truth.** If specs lag code, packs teach agents wrong things. Mitigation: freshness
  gate blocks Stale crates; Doc-role tasks filed automatically; specs win conflicts unless an
  approved `SpecChange` says otherwise.
- **Tooling instability** (rustdoc JSON and SCIP formats change). Mitigation: pinned toolchain,
  adapter tests per format version.
- **Prompt injection via indexed content** (issues, findings with player-supplied text, asset
  names). Mitigation: untrusted delimiters, source labels in packs, orchestrator treats them as data.
- **Embedding model drift** invalidates caches and silently changes retrieval. Mitigation: pinned
  model ID, full re-embed as a scheduled, evaluated change.
- **Heading coupling.** The freshness checker depends on exact template headings; any rename
  breaks it. Mitigation: heading names are listed once in a shared config; brief §6 is canonical.
- **Proposed: a source-metadata interface from build-system.** The brief lists "build-system
  (source metadata)" without naming a type. This doc assumes `cargo metadata` plus `xtask
  layer-map --json`; the integration pass should name it (for example `WorkspaceMetadata`).
- **Open question**: should runtime telemetry (hot functions, frame-time attribution) be indexed
  here or queried live from telemetry-liveops? Lean: nightly snapshot indexed here (v3), live
  queries through telemetry tools.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| KNW-D1 | Hybrid retrieval (BM25 + dense + graph) with RRF and reranking | Identifiers need exact match; concepts need dense; structure needs the graph | Dense-only (misses identifiers); grep-only (misses concepts) |
| KNW-D2 | Deterministic, hashed context packs with mandatory sections | Reproducible agent runs; provenance; clear "task too big" signal | Ad-hoc retrieval per model step |
| KNW-D3 | Signature views of dependency APIs instead of bodies | Agents need contracts, not implementations; 10× fewer tokens | Full source of dependencies |
| KNW-D4 | Freshness checks are structural and template-driven in v1 | Cheap, exact, no model judgement in a gate | Model-judged freshness (non-deterministic) — deferred to v3 as advisory only |
| KNW-D5 | Immutable index generations plus workspace overlays | Concurrent agents on different commits see consistent views | Single mutable index |
| KNW-D6 | Asset search federated to the asset database | One owner for asset metadata | Duplicating asset metadata here |
| KNW-D7 | SQLite and wrapped crates in v1, in-house storage in v2 | Fast start; replace only measured bottlenecks | Graph database service from day one (operational cost) |
