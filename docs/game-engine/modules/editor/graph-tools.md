# Graph tools (`mer_editor_graph`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-16 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | editor |
| Layer | L6 Tooling |
| Crate(s) | `mer_editor_graph` (framework, widget, diff/merge, layout), `mer_editor_graph_domains` (one adapter module per graph domain) |
| Depends on | [editor-shell](editor-shell.md), [reflection](../core/reflection.md); graph models from [materials-shaders](../rendering/materials-shaders.md), [animation](../simulation/animation.md), [vfx](../rendering/vfx.md), [procedural-generation](../world/procedural-generation.md), [scripting](../gameplay/scripting.md), [narrative-cinematics](../gameplay/narrative-cinematics.md), [audio-engine](../audio/audio-engine.md), [behavior](../game-ai/behavior.md). AI explain and generate file a task through the studio, so there is no agent-orchestration edge |
| Used by | Technical artists, animators, designers, sound designers, agents; [collaboration](collaboration.md) (graph merges); [world-editor](world-editor.md) (procgen graph links) |
| Phase first needed | P2 (v1: material, animation and visual-script graphs), v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** v1 is built. `mer_editor_graph` holds one graph document (`GraphDoc`) for every domain, the `GraphModel` trait over a `GraphDomainAdapter`, typed pins whose compatibility, conversions and refusal reasons are cached per document, stable `u64` node ids that are never reused, comments, reroutes, subgraphs, and edits as `mer_reflect` patches. Every edit is a `graph.*` command (`graph.edit` runs a batch), so it is one shell transaction that `Ctrl Z` and `Ctrl Y` undo and redo in that graph's document. `diff` and `apply` compare graphs by node id, with the property tests `diff(a, apply(a, d)) == d` and undo-all back to the original bytes. Copy and paste carries nodes as text and gives them new ids. Auto-layout (`layout`) is layered for dataflow graphs (back links turned around, longest-path layers, a dummy point for each layer a long link crosses, barycentric sweeps that keep the order with the fewest crossings, then least-squares heights against each node's neighbours) and stress layout with overlap removal for state machines. A file with no positions opens laid out. The layout golden is `mer_editor_graph/tests/golden/layout.txt`.

`mer_editor_graph_domains` holds the adapters. Materials work over `mer_materials`: the palette comes from its `NodeOp` templates, its type rules and diagnostics show on the nodes, and the preview renders a sphere, plane or cube on the engine renderer, redrawing a parameter-only edit without a recompile. Animation works over `mer_animation`: a blend tree with each state machine as a subgraph and transitions as link settings, played on a test biped drawn as bone lines, with the graph's parameters to drive it. Visual scripts work over `mer_script`: the palette comes from `CORE_NODE_KINDS`, pins from `node_signature`, and checks from the graph compiler, with neutral tier-gate and wind fixtures. The editor does not have a game's host API, so a game's host items show the pins their links name and are warnings, checked when the game loads the script.

Saving a material, animation or script graph keeps every comment in its file. `ron_comments` ties each one to the item it was written by (a node by its id or name, a link by its two pins, a parameter, variable, group or state machine by its name), to a field, or to the file's top or end, and puts it back there when the file is written. A comment inside a state machine goes before that machine. A deleted item's comment moves to the end of its list.

The studio's Graphs page opens these files from the Content page as tabs. It has the canvas (pan, zoom, marquee, minimap, simple nodes below `graph.lod_zoom_threshold`), a palette ranked by title, keywords and the person's own use (kept in `.eucalyptus/graph_usage.ron`), problems, the changes since the file was saved, Lay out, and a detail panel with the preview and the selected node's values.

Agents reach `graph.open`, `describe`, `catalogue`, `domains`, `add_node`, `remove`, `link`, `unlink`, `set_value`, `move`, `comment`, `paste`, `edit`, `validate`, `diff`, `layout`, `explain` and `apply_changes` as `editor_cmd_graph_*` tools on the shell's `EditorSurface`, with contract tests. Their edits are staged for a person. Explain and Generate on the Graphs page call no model: they file a task with the graph attached in `.eucalyptus/graph-requests/`. A graph the agent writes back opens as a proposal tab drawn as changes, and nothing changes until a person presses Apply (one undo step that keeps edits made since) or Discard.

Small additive changes outside the editor: `NodeOp::summary` in `mer_materials`, `GraphNode::{templates, kind, summary}` in `mer_animation`, `NodeSignature`, `node_signature` and `default_params` in `mer_script`, and the graph formats in `mer_asset_pipeline`.

**Still to do.** Network-simplex layering and Brandes and Köpf coordinates (the layout uses longest-path layers and least-squares heights), a selection layout that keeps clear of the nodes around it, a skinned test character and real clips in the animation preview (it plays stand-in leg cycles), stepping through a running script, `graph.merge3`, `graph.preview.capture`, `graph.debug.values`, serving the tools from the running studio, the generate benchmark (8 of 10 prompts), the usability study, the golden graph corpus, the benchmarks in the budget table, and everything in v2 and v3.

## Purpose and scope

Meridian has at least eight kinds of node graph: materials, animation graphs and state machines,
VFX, procedural generation, visual scripts, quests and dialogue, audio DSP, and NPC behaviour
(behaviour trees, state machines, utility sets, GOAP actions, EQS queries). Users should learn
one graph editor, not eight. This module is that single editor: one widget, one interaction
model, one diff/merge engine and one "explain/generate" path that files a task for the person's
agent harness, with thin
per-domain adapters that map each module's graph data into a common `GraphModel`.

The runtime modules own their graph *data and semantics* (what a node does, how the graph
compiles or executes). This module owns the *editing experience*: drawing, connecting,
type-checking connections as you drag, previewing, searching, commenting, diffing and merging.

**In scope**

- `GraphModel` trait and the per-domain adapters that implement it over each module's graph asset.
- `GraphEditorWidget`: canvas, nodes, pins, wires, groups/comments, reroutes, minimap, search, breadcrumbs for subgraphs.
- Node palette with search, favourites, context-sensitive suggestions (drag a wire into empty space).
- Type-checked connections using `PinType` with implicit conversion nodes where the domain allows.
- Live preview hosting: material preview sphere, animation preview character, VFX preview, procgen preview, audio preview, script debugger.
- Live debugging: value inspection on wires, execution highlighting, breakpoints for scripts and quests.
- Auto-layout, alignment tools, collapse-to-subgraph, templates and snippets.
- `GraphDiff`: structural diff, three-way merge, conflict UI; used by [collaboration](collaboration.md).
- AI features: "explain this graph/selection", "generate graph from description", "fix this error", "optimise". Each files a task with the graph context for the person's harness, which works through the `graph.*` tools; results come back as staged diffs or task notes.

**Out of scope (owned elsewhere)**

- Graph compilation and execution: [materials-shaders](../rendering/materials-shaders.md) (`MaterialGraph` → shaders), [animation](../simulation/animation.md) (`AnimGraph` runtime), [vfx](../rendering/vfx.md) (`VfxSystem`), [procedural-generation](../world/procedural-generation.md) (`ProcGraph`), [scripting](../gameplay/scripting.md) (`GraphProgram`), [narrative-cinematics](../gameplay/narrative-cinematics.md) (`QuestGraph`, `DialogueGraph`), [audio-engine](../audio/audio-engine.md) (`DspNode` graphs), [behavior](../game-ai/behavior.md) (`BrainAsset`, `EqsQueryAsset`).
- Timeline/sequencer editing (tracks, keyframes): [narrative-cinematics](../gameplay/narrative-cinematics.md) panels; not a node graph.
- Undo/redo, documents, selection: [editor-shell](editor-shell.md).
- Model calls for AI features: the person's harness (README D13). The task board: [agent-orchestration](../ai-tooling/agent-orchestration.md); the studio ([editor-shell](editor-shell.md)) files the task.

## What to build

1. **`GraphModel` trait**: domain-neutral view of a graph (nodes, pins, links, subgraphs, metadata) with read access, edit operations as reflected patches, and validation.
2. **Domain adapters** (`mer_editor_graph_domains`): material, animation blend tree, animation state machine, VFX, procgen, visual script, quest, dialogue, audio DSP, and behaviour (behaviour tree, HSM, utility set, GOAP action set, EQS query). Each maps the domain asset to `GraphModel` and declares node catalogue, pin types and preview kind.
3. **Node catalogue**: `NodeDesc` per node kind (category, title, pins, parameters, docs, icon, colour, keywords), generated from `mer_reflect` metadata on the domain's node types where possible.
4. **Pin type system (`PinType`)**: scalar/vector/colour/texture/bool/enum/struct/exec/event/pose/asset-ref/any-of; per-domain compatibility rules and implicit conversions (e.g. `f32` → `Vec3` splat in materials).
5. **`GraphEditorWidget`**: zoomable/pannable canvas, node rendering with inline parameter widgets (from the shell inspector generator), wires with type colours, reroute points, comments/groups, minimap, frame-selected, breadcrumbs for subgraphs.
6. **Connection UX**: drag from pin shows only compatible targets highlighted; drop on empty canvas opens the palette filtered to compatible nodes; invalid drops show the reason; `Alt`-click to break links; `Ctrl`-drag to move links.
7. **Node palette**: fuzzy search on title, keywords and docs, category tree, favourites and recents, "suggested next node" ranked by usage statistics within the project and domain.
8. **Live preview panels**: material preview (shape, lighting environment, UV checker), animation preview (character, ground, root motion trail, playback controls), VFX preview (loop, scrub, bounds, cost), procgen preview (ghost output, seed), audio preview (play, meters, spectrum), each running in its own preview world.
9. **Live debugging**: attach to a PIE world; wire values shown as tooltips or inline bubbles; active state/branch highlighting for state machines, quests and scripts; breakpoints and step for scripts and quests; per-node cost (GPU ms for materials/VFX, µs for anim/script).
10. **Validation display**: domain validators report errors and warnings per node/pin; errors show on the node with a "fix" action and in the shell problems panel.
11. **Layout tools**: auto-layout (layered Sugiyama-style), straighten wires, align/distribute, collapse selection to subgraph/function, expand subgraph inline.
12. **Templates and snippets**: save a selection as a snippet asset; per-domain starter templates (PBR material, locomotion state machine, muzzle flash, simple quest).
13. **Commenting and documentation**: comment boxes, sticky notes, per-node notes; "documentation mode" renders the graph with descriptions for reviewers.
14. **`GraphDiff`**: structural diff (added/removed/changed nodes, links, parameters) with stable node IDs; side-by-side and overlay visualisation; three-way merge with per-node conflict resolution.
15. **AI features**: explain selection, generate graph from description, fix validation errors, optimise for cost. Each files a task with the graph context for the person's harness; each result is a task note or a staged, reviewable diff, never an in-place edit.
16. **Copy/paste across documents**: as text (RON) with ID remapping; pasting between compatible domains (e.g. a math subgraph from material to VFX) when node kinds exist in both.
17. **Agent surface**: `graph.*` tools for read, edit, validate, layout, diff, merge, preview capture.

## How it works

### Layering: who owns what

Runtime modules (L3–L4) cannot depend on this L6 crate. So adapters live here and depend
downward on the domain crates; domain crates only describe their nodes through `mer_reflect`.

```mermaid
flowchart TB
    subgraph L6[L6 mer_editor_graph]
        W[GraphEditorWidget] --> GM[GraphModel trait]
        DIFF[GraphDiff engine] --> GM
        AI[Explain / generate<br/>files a task] --> GM
        GM --> AD1[MaterialAdapter]
        GM --> AD2[AnimGraphAdapter]
        GM --> AD3[VfxAdapter]
        GM --> AD4[ProcGraphAdapter]
        GM --> AD5[ScriptAdapter]
        GM --> AD6[QuestDialogueAdapter]
        GM --> AD7[DspAdapter]
        GM --> AD8[BehaviorAdapters]
    end
    AD1 --> MG[MaterialGraph<br/>mer_materials]
    AD2 --> AG[AnimGraph<br/>mer_animation]
    AD3 --> VS[VfxSystem<br/>mer_vfx]
    AD4 --> PG[ProcGraph<br/>mer_procgen]
    AD5 --> GP[GraphProgram<br/>mer_script]
    AD6 --> QG[QuestGraph / DialogueGraph<br/>mer_narrative]
    AD7 --> DSP[DspNode graphs<br/>mer_audio]
    AD8 --> BH[BT / HSM / utility / GOAP / EQS<br/>mer_behavior]
    MG & AG & VS & PG & GP & QG & DSP & BH --> R[mer_reflect metadata<br/>node + pin attributes]
```

- **Most of an adapter is generated**: node kinds derive `Reflect` with node attributes
  (`#[reflect(node(category = "Math", title = "Lerp"))]`, `#[reflect(pin(input, type = "f32"))]`),
  so the adapter mainly supplies domain rules (compatibility, implicit conversions), preview kind
  and the compile/validate hook. Target: ≤ 600 lines per adapter.
- **Edits are reflected patches on the domain asset**, wrapped in the shell's `Transaction`. The
  widget never keeps a separate copy of the graph as source of truth.

### Edit and preview loop

```mermaid
sequenceDiagram
    participant U as User
    participant W as GraphEditorWidget
    participant M as GraphModel (adapter)
    participant T as Shell Transaction
    participant D as Domain crate
    participant P as Preview world
    U->>W: connect pin A.out -> B.in
    W->>M: can_connect(A.out, B.in)?
    M-->>W: Ok / Convert(node) / Err(reason)
    W->>T: begin("Connect"), push patch from M.connect()
    T->>D: apply patch to asset
    D->>D: validate + incremental compile (job)
    D-->>W: diagnostics per node
    D-->>P: hot-reload compiled artefact
    P-->>W: preview frame / values
```

- **Compatibility checks while dragging** run against a cached per-pin compatible-set (computed
  once per graph change), so highlighting targets is O(visible pins) per frame.
- **Incremental compile** is the domain's job (e.g. material graph → shader permutation compile
  in [materials-shaders](../rendering/materials-shaders.md)); the widget shows a spinner on the
  preview and keeps the last good result until the new one is ready. Target latencies are in
  Performance budgets.
- **Live debugging** reads values through the domain's debug hook: scripts and quests expose
  per-node last values and execution counts from PIE; animation exposes active states and blend
  weights; materials expose a "preview this node" mode that renders the subgraph output.

### Canvas rendering

- The canvas is drawn by the editor UI renderer (shell `PanelCtx`), with wires as GPU-tessellated
  cubic Béziers. Nodes outside the visible rect are culled; at low zoom levels nodes render as
  coloured blocks with titles only (level-of-detail), so 10k-node graphs stay interactive.
- Spatial index (uniform grid over node rects) for hit-testing and marquee selection.

### Layout algorithm

Auto-layout uses a layered (Sugiyama) pipeline: cycle removal (DFS back-edge reversal),
layer assignment (longest path, then network simplex for compactness), crossing minimisation
(barycentric heuristic, 24 sweeps), and coordinate assignment (Brandes–Köpf). State machines use a
force-directed layout instead (stress majorisation), since they are not DAGs. Layout of a
selection keeps unselected nodes fixed.

### Diff and merge

- Every node has a stable `u64` ID assigned at creation (random, per graph); links are identified
  by `(from_node, from_pin, to_node, to_pin)`.
- `GraphDiff` compares two graph states by ID: added/removed nodes, moved nodes (position only;
  shown faintly), parameter changes (as reflected field diffs), added/removed links.
- **Three-way merge**: base, ours, theirs. Non-overlapping changes merge automatically.
  Conflicts are per node parameter or per link endpoint; position-only conflicts auto-resolve to
  "ours". The merge result is validated by the domain before it can be committed.
- The conflict UI shows the three graphs with the conflicting nodes highlighted and per-conflict
  "take ours / take theirs / edit" buttons.

```text
 Overlay diff view
 +--------------------------------------------------------------+
 |  [Base] [Ours] [Theirs] [Result]    3 conflicts  (< prev next >)|
 |                                                              |
 |   [Texture]--->[Multiply]===>[Lerp]--->[Output.BaseColor]     |
 |                  (green: added in ours)                      |
 |   [Noise] ----x (red: link removed in theirs)                |
 |   [Lerp.alpha]  ours 0.3 | theirs 0.6  [take ours][take theirs]|
 +--------------------------------------------------------------+
```

### AI explain and generate

- **Explain**: the selection is serialised to a compact text form (node titles, parameters,
  links, domain docs) and attached to a task the studio files on the board. The person's harness
  picks it up (Run), writes the answer as a task note, and may propose comment boxes as a staged
  edit. The studio shows the note in a panel.
- **Generate**: the user describes the goal ("wet asphalt with puddles driven by surface
  wetness") and the studio files a task. The agent in the harness receives the domain catalogue (`NodeDesc` list as JSON Schema), templates
  and validation rules, builds the graph through `graph.*` tools in a scratch document, iterates
  until the domain validator passes and the preview renders, then proposes it as a staged
  transaction with a diff and preview captures.
- **Fix / optimise**: validator diagnostics or per-node cost data are provided as context;
  results are diffs only.

### Default graph editor layout

A graph opens as a page of the [studio](../../gui/README.md): the palette and canvas fill the
page, and the preview and details are the detail panel on the right. The sidebar stays up. This
is not a second window.

```text
+---------------+-------------------------------------------------+----------------+
| [leaf] game   | M_WetAsphalt                         [Validate] | Preview        |
| + New task    | Staged by task 9 · not applied yet              |  sphere        |
| ⌕ Search      +----------+--------------------------------------+  Night rain    |
| Home          | Palette  | M_WetAsphalt > Puddles               |                |
| Tasks       1 | Inputs   | [Albedo]--\                          | Details        |
| Graphs        | Math     |          [Lerp]-->Out                | alpha 0.30     |
| World         | Texture  | [Puddle]--/  wetness                 |                |
| Content       | Problems | minimap · Fix on node                |                |
| ● Claude Code |          |                                      |                |
+---------------+----------+--------------------------------------+----------------+
```

## Public API sketch

```rust
// ---------- Identity ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct NodeId(pub u64);

#[derive(Clone, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct PinRef { pub node: NodeId, pub pin: PinName, pub dir: PinDir }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum PinDir { In, Out }

#[derive(Clone, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct Link { pub from: PinRef, pub to: PinRef }

// ---------- Node and pin descriptions ----------
#[derive(Clone, Debug, Reflect)]
pub struct NodeDesc {
    pub kind: NodeKindId,                // stable string, e.g. "material.lerp"
    pub title: LocKey,
    pub category: Vec<LocKey>,           // palette path
    pub keywords: Vec<String>,
    pub inputs: Vec<PinDesc>,
    pub outputs: Vec<PinDesc>,
    pub params: TypeId,                  // reflected parameter struct, edited inline
    pub docs: LocKey,
    pub colour: [u8; 3],
    pub flags: NodeFlags,                // Pure, HasSideEffects, Latent, Deprecated
}

#[derive(Clone, Debug, Reflect)]
pub struct PinDesc { pub name: PinName, pub ty: PinType, pub optional: bool, pub default: Option<Patch> }

#[derive(Clone, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum PinType {
    Bool, Int, Float, Vec2, Vec3, Vec4, Colour,
    Texture(TextureKind), Pose, Exec, Event(String),
    Enum(TypeId), Struct(TypeId), Asset(TypeId),
    AnyOf(Vec<PinType>),                 // resolved on connect
    Domain(String),                      // domain-specific, e.g. "procgen.points"
}

pub enum Compat { Ok, Convert(NodeKindId), Incompatible(LocKey) }

// ---------- The model ----------
/// Domain-neutral graph view implemented by each adapter.
pub trait GraphModel: Send + Sync {
    fn domain(&self) -> GraphDomain;      // Material, AnimBlend, AnimStateMachine, Vfx, Procgen, Script, Quest, Dialogue, AudioDsp
    fn asset(&self) -> AssetId;
    fn catalogue(&self) -> &[NodeDesc];

    fn nodes(&self) -> Box<dyn Iterator<Item = NodeView<'_>> + '_>;
    fn links(&self) -> Box<dyn Iterator<Item = Link> + '_>;
    fn subgraphs(&self) -> Vec<SubgraphRef>;

    fn can_connect(&self, from: &PinRef, to: &PinRef) -> Compat;

    /// Edits return patches against the domain asset; the caller wraps them in a Transaction.
    fn add_node(&self, kind: &NodeKindId, pos: [f32; 2]) -> Result<(NodeId, Patch), GraphError>;
    fn remove_nodes(&self, ids: &[NodeId]) -> Result<Patch, GraphError>;
    fn connect(&self, link: &Link) -> Result<Patch, GraphError>;
    fn disconnect(&self, link: &Link) -> Result<Patch, GraphError>;
    fn set_param(&self, node: NodeId, patch: &Patch) -> Result<Patch, GraphError>;
    fn move_nodes(&self, moves: &[(NodeId, [f32; 2])]) -> Patch;

    fn validate(&self) -> Vec<GraphDiagnostic>;
    fn preview(&self) -> PreviewKind;     // MaterialSphere, AnimCharacter, VfxLoop, ProcgenGhost, AudioPlay, ScriptDebug, None
    fn debug_values(&self, world: WorldId) -> Option<Vec<(PinRef, DebugValue)>>;
    fn to_text(&self, ids: Option<&[NodeId]>) -> String;   // compact form for AI explain and copy/paste
}

pub struct NodeView<'a> { pub id: NodeId, pub kind: &'a NodeKindId, pub pos: [f32; 2], pub params: &'a dyn Reflect, pub comment: Option<&'a str> }

pub struct GraphDiagnostic { pub severity: Severity, pub node: Option<NodeId>, pub pin: Option<PinName>, pub message: LocKey, pub fix: Option<Box<dyn DynEditorCommand>> }

/// Registered by each adapter.
pub trait GraphDomainAdapter: Send + Sync + 'static {
    fn domain(&self) -> GraphDomain;
    fn handles(&self, asset_type: TypeId) -> bool;
    fn open(&self, asset: AssetId, ctx: &AdapterCtx<'_>) -> Result<Box<dyn GraphModel>, GraphError>;
}

// ---------- Widget ----------
pub struct GraphEditorWidget { /* model, view transform, selection, interaction state, culling grid */ }

impl GraphEditorWidget {
    pub fn new(model: Box<dyn GraphModel>, settings: GraphViewSettings) -> GraphEditorWidget;
    /// Draws and handles input; edits are emitted as commands through ctx.
    pub fn ui(&mut self, ctx: &mut PanelCtx<'_>);
    pub fn frame_selection(&mut self);
    pub fn auto_layout(&mut self, scope: LayoutScope) -> Patch;
    pub fn set_debug_target(&mut self, world: Option<WorldId>);
    pub fn show_diff(&mut self, diff: Option<GraphDiff>);
}

// ---------- Diff and merge ----------
#[derive(Clone, Debug, Reflect)]
pub struct GraphDiff {
    pub added_nodes: Vec<NodeId>,
    pub removed_nodes: Vec<NodeId>,
    pub moved_nodes: Vec<NodeId>,
    pub param_changes: Vec<(NodeId, Patch)>,
    pub added_links: Vec<Link>,
    pub removed_links: Vec<Link>,
}

pub struct MergeResult { pub merged: Patch, pub conflicts: Vec<GraphConflict> }

pub enum GraphConflict {
    Param { node: NodeId, field: String, ours: Patch, theirs: Patch },
    Link { pin: PinRef, ours: Option<Link>, theirs: Option<Link> },
    NodeRemovedAndEdited { node: NodeId, removed_by: Side },
}

pub fn diff(a: &dyn GraphModel, b: &dyn GraphModel) -> GraphDiff;
pub fn merge3(base: &dyn GraphModel, ours: &dyn GraphModel, theirs: &dyn GraphModel) -> MergeResult;

#[derive(thiserror::Error, Debug)]
pub enum GraphError {
    #[error("unknown node kind {0}")]
    UnknownKind(String),
    #[error("cannot connect {from:?} to {to:?}: {reason}")]
    Incompatible { from: PinRef, to: PinRef, reason: String },
    #[error("connection would create a cycle in a domain that forbids cycles")]
    Cycle,
    #[error("domain adapter error: {0}")]
    Domain(String),
}
```

## Data formats and schemas

- **Graph assets** are owned and stored by the domain modules (e.g. `.mmat`, `.manim`, `.mvfx`,
  `.mproc`, `.mscript`, `.mquest`); all are RON source files with a common header section
  `{ graph_version, nodes: [{id, kind, pos, params, comment}], links: [...], groups: [...] }`
  so diff/merge and text tools work uniformly. Domains add their own sections (outputs,
  blackboard, parameters).
- **Editor-only layout data** (node positions, groups, comments, colours) lives in the same file
  under an `editor` section, stripped at cook time; it is part of source control so layouts merge.
- **Snippets**: `.mgsnip` RON: `{ domain, nodes, links, external_pins }`.
- **Catalogue export**: JSON per domain `[NodeDesc]` with JSON Schema for each `params` type, served
  to agents via `graph.catalogue` and used by "generate graph".
- **Usage statistics** for suggestions: per-project `.meridian/graph_usage.ron` (node-kind pair
  counts), local only.
- **CVars owned**: `graph.lod_zoom_threshold` (0.35), `graph.max_visible_wires` (20000),
  `graph.autolayout_sweeps` (24), `graph.preview_debounce_ms` (150).

## Integration points

| Module | Graph tools consume | Graph tools provide |
|---|---|---|
| [editor-shell](editor-shell.md) | `Panel`, `PanelCtx`, `EditorCommand`, `Transaction`, `Selection` (`GraphNode` items), `InspectorWidget`, diff review component, task filing for explain and generate | Graph document panels, graph commands, graph context for a task |
| [reflection](../core/reflection.md) | `Reflect`, `TypeInfo`, `FieldAttr` (node/pin attributes), `Patch`, `SchemaExport` | — |
| [materials-shaders](../rendering/materials-shaders.md) | `MaterialGraph`, `Material`, `ShaderCompiler` (incremental), per-node preview | Material adapter, preview panel |
| [animation](../simulation/animation.md) | `AnimGraph`, `AnimGraphInstance` (debug state), `Skeleton`, `AnimClip` | Blend tree and state machine adapters, preview character |
| [vfx](../rendering/vfx.md) | `VfxSystem`, `Emitter`, `VfxModule` | VFX adapter, preview loop |
| [procedural-generation](../world/procedural-generation.md) | `ProcGraph`, `ProcNode`, `GenContext`, `GenOutput` | Procgen adapter; ghost preview via [world-editor](world-editor.md) |
| [scripting](../gameplay/scripting.md) | `GraphProgram`, `ScriptApi` (node catalogue from bindings), debug hooks | Visual script adapter, debugger UI |
| [narrative-cinematics](../gameplay/narrative-cinematics.md) | `QuestGraph`, `DialogueGraph`, `Mission`, `Objective` | Quest and dialogue adapters |
| [audio-engine](../audio/audio-engine.md) | `DspNode`, `SoundEvent`, `Bus` | DSP graph adapter, audio preview |
| [behavior](../game-ai/behavior.md) | `BrainAsset` (BT, HSM, utility, GOAP), `EqsQueryAsset`, node types through `mer_reflect`, brain debug state | Behaviour adapters (tree, state machine, utility, GOAP, EQS), brain debugger view |
| [collaboration](collaboration.md) | — | `GraphDiff`, `merge3` for graph assets |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `graph.*` tools |

**Interface requests**

- [reflection](../core/reflection.md): node and pin attributes on reflected types
  (`#[reflect(node(category, title, keywords))]`, `#[reflect(pin(input|output, type))]`) so
  adapters can generate `NodeDesc` automatically.
- All graph-owning domain modules: stable per-graph `u64` node IDs stored in source, and a common
  RON header section (`nodes`, `links`, `groups`, `editor`) for diff/merge. Domains keep any
  additional sections they need.
- [materials-shaders](../rendering/materials-shaders.md), [vfx](../rendering/vfx.md),
  [animation](../simulation/animation.md), [scripting](../gameplay/scripting.md): a debug-values
  hook (`last value per pin` / `active state`) readable from a PIE world, behind the `editor` feature.

## Performance budgets

Measured on "PC high" (README §2.1) in the editor, unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Canvas frame, 500-node graph, all visible | ≤ 1 ms CPU | 2 ms | `bench_canvas_500` |
| Canvas frame, 10k-node graph, zoomed out (LOD) | ≤ 2 ms CPU | 4 ms | `bench_canvas_10k` |
| Pin compatibility highlight while dragging | ≤ 0.2 ms per frame | 0.5 ms | `bench_drag_highlight` |
| Palette search (2k node kinds) | ≤ 5 ms | 16 ms | `bench_palette` |
| Edit to material preview updated (cached permutations) | ≤ 300 ms | 1 s | `ui_test_material_edit` |
| Edit to material preview (new shader compile) | ≤ 1.5 s | 4 s | same, cold DDC |
| Edit to animation preview updated | ≤ 100 ms | 300 ms | `ui_test_anim_edit` |
| Edit to VFX preview restarted | ≤ 200 ms | 500 ms | `ui_test_vfx_edit` |
| Auto-layout 500 nodes | ≤ 100 ms | 400 ms | `bench_layout_500` |
| Diff two 2k-node graphs | ≤ 20 ms | 100 ms | `bench_diff_2k` |
| Three-way merge two 2k-node graphs | ≤ 50 ms | 200 ms | `bench_merge3_2k` |
| Open a 2k-node graph document | ≤ 300 ms | 1 s | `ui_test_open_graph` |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `egui-snarl` or `egui_node_graph2` | latest stable (verify at implementation time) | 1 | v1 canvas, nodes, pins and wires on `egui` | Data model tied to the widget; weak LOD and culling for 10k nodes; no diff overlay | Use only the drawing/interaction layer behind `GraphEditorWidget`; our `GraphModel` stays source of truth. Replace with an in-house canvas on `mer_ui_core` in v2. Why: 10k-node graphs, diff overlays and debug bubbles |
| `petgraph` | latest stable | 0 | Graph algorithms: cycle detection, topological order, SCCs | Generic structures, not our storage | Keep for algorithms on a temporary projection |
| `layout-rs` / Sugiyama crates | latest stable | 1 | Starting point for layered layout | Quality and speed vary; no fixed-node constraints | Implement our own Sugiyama with network simplex + Brandes–Köpf (well documented) in v2 for incremental layout with pinned nodes |
| `lyon` | latest stable | 0 | Tessellating Bézier wires and rounded node shapes | None significant | Keep, or move to GPU analytic curves in v2 |
| `similar` | latest stable | 0 | Text diff for comments and script text fields | Text only | Keep for text fields; structure uses `GraphDiff` |
| Blender node editor, Unreal Blueprints/Material editor, Houdini networks (study) | current | Reference | Interaction conventions (drag-to-empty search, reroutes, comments) | Not code we can use | Match expected gestures; add diff/merge and AI explain they lack |

## Everything needed to be fully operational

- **Domain readiness**: each domain crate exposes its graph asset type, node reflection
  attributes, validator and (where applicable) incremental compiler and debug hook.
- **Preview worlds**: preview scenes per domain (material sphere/plane/cube with HDRI set,
  animation stage with mannequin, VFX stage with scale reference, audio meters).
- **Content**: starter templates and snippet libraries per domain; icon and colour palette per
  pin type (colour-blind safe, with shape coding: circle data, triangle exec, diamond event).
- **Docs**: generated node reference per domain from `NodeDesc` docs; tutorial per domain
  (build a material, build a locomotion state machine, build a muzzle flash).
- **Infrastructure**: golden graph corpus per domain (≥ 50 real graphs each) for diff/merge and
  layout tests; preview golden images.

### Definition of done (v1, P2)

- [ ] `GraphModel`, widget, palette, validation display and diff work for material, animation and visual-script domains.
- [ ] Material and animation previews update within budget.
- [ ] *Sky Pool Drop*'s tier gates and wind are visual scripts edited on the graph page (phase 2, M3).
- [ ] Every graph edit is one undoable transaction; copy/paste with ID remapping.
- [ ] `graph.*` agent tools registered; "generate material from description" produces a valid, staged graph for 8 of 10 benchmark prompts.
- [ ] Usability: first-time technical artists build the tutorial PBR material in ≤ 10 min (≥ 80%).

v2 (P5) adds: VFX, procgen, quest/dialogue, DSP and behaviour adapters; live debugging; three-way merge
UI; in-house canvas on `mer_ui_core`. v3 (P7) adds: cross-domain paste, AI optimise with
measured cost reduction, 10k-node budgets.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Compatibility rules per domain, implicit conversion insertion, ID remapping on paste, palette ranking | 100% of rules covered per adapter |
| Property | Random edit sequences on random graphs; undo-all returns original asset bytes | Always |
| Property | `merge3(base, ours, theirs)` with non-overlapping edits equals applying both edit sequences | Zero divergences in 10k cases |
| Property | `diff(a, apply(a, d)) == d` for random diffs | Always |
| Golden | Layout of the golden corpus; canvas screenshots at three zoom levels; diff overlay rendering | Layout crossing count ≤ approved; perceptual diff ≤ 1% |
| Integration | Each adapter: open every corpus graph, validate, compile (where applicable), preview renders | 100% of corpus |
| UI automation | Tutorial flows per domain via agent surface and simulated input | All pass |
| AI benchmark | 10 prompts per domain for generate; 10 graphs for explain judged against reference answers | Generate: ≥ 80% valid and preview-correct (human rubric); explain: ≥ 90% factually correct |
| Perf | Budgets above | Hard limits block merge |
| Fuzz | Graph RON parsing, snippet paste, merge inputs | 1 CPU-hour per night per target, zero crashes |

## Implementing with AI

### Task slicing (in order)

1. **Core types and `GraphModel` trait** with a toy test domain (`test.math`) for all framework tests. Context: API sketch.
2. **Widget v1** over the toy domain: canvas, nodes, wires, selection, palette, comments. Gate: canvas budgets; goldens.
3. **Connection UX and compatibility caching**. Gate: drag-highlight budget; UI automation.
4. **Diff engine + overlay view**. Gate: diff property tests.
5. **Material adapter + preview** (needs materials-shaders node attributes). Gate: corpus integration; preview latency.
6. **Animation adapters (blend tree, state machine) + preview character**. Gate: corpus; preview latency.
7. **Visual-script adapter** (needs scripting's `GraphProgram` and `ScriptApi` node catalogue). Gate: corpus; *Sky Pool Drop* tier-gate fixture.
8. **Auto-layout** (Sugiyama for DAGs, stress majorisation for state machines). Gate: layout goldens.
9. **Agent surface + explain/generate tasks** for materials first. Gate: AI benchmark thresholds.
10. **Remaining adapters** (VFX, procgen, quest, dialogue, DSP, behaviour), one task each. Gate: per-domain corpus and tutorial UI test.
11. **Three-way merge + conflict UI**, wired into collaboration. Gate: merge property tests.
12. **Live debugging** per domain. Gate: debug value correctness against scripted PIE runs.
13. **v2 canvas** on `mer_ui_core`. Gate: goldens re-approved by humans; 10k-node budgets.

### Context to give agents

- This doc, the shell `Panel`/`Transaction` API, the target domain module's graph data model and
  validator docs, the toy domain as an example adapter, and the domain's golden corpus.

### Invariants to put in every prompt

1. The domain asset is the single source of truth; the widget holds no shadow graph state across frames except caches keyed by asset change tick.
2. Every edit is a reflected patch inside a shell `Transaction`.
3. Node IDs are stable for the node's lifetime and never reused within a graph.
4. Adapters never implement domain semantics (compilation, execution); they call the domain crate.
5. AI features return diffs for review; they never edit the open document directly.
6. Pin colours are always paired with shape coding (accessibility).

### Known traps for agents

- Re-deriving node IDs from array index (breaks diff/merge on reorder).
- Validating on every frame instead of on change.
- Implementing type compatibility in the widget instead of the adapter.
- Recompiling the whole material on parameter-only changes (domains expose parameter updates without recompiles).
- Hand-writing `NodeDesc` lists that drift from the domain's node types; generate from reflection.

### Human review required

- Pin type colour/shape conventions, default gestures, and the common graph file header format.
- Explain/generate task templates and benchmark thresholds.

## Agent surface

Registered under `graph.` with [`mer_engine_mcp`](../ai-tooling/engine-mcp.md). Reads need
`asset.read`. `graph.edit`, `graph.layout` and `graph.merge3` need `asset.write`, plus
`editor.drive` when they act on a document open in the studio; agent edits are staged for review.
`graph.preview.capture` needs `capture`; `graph.debug.values` needs `world.read`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `graph.domains` | — | `[{domain, asset_types}]` | None |
| `graph.catalogue` | `{domain}` | `[NodeDesc]` + param JSON Schemas | None |
| `graph.read` | `{asset, nodes?: [NodeId]}` | `{nodes, links, groups}` (JSON) or compact text | None |
| `graph.edit` | `{asset, ops: [{add_node or remove or connect or disconnect or set_param or move}]}` | `{tx_id, new_node_ids, diagnostics}` | Edits graph (one transaction) |
| `graph.validate` | `{asset}` | `[GraphDiagnostic]` | None |
| `graph.layout` | `{asset, scope}` | `{tx_id}` | Moves nodes |
| `graph.diff` | `{asset_a, asset_b}` or `{asset, rev_a, rev_b}` | `GraphDiff` | None |
| `graph.merge3` | `{base, ours, theirs}` | `{merged_preview_id, conflicts}` | Creates scratch merged doc |
| `graph.preview.capture` | `{asset, node?: NodeId, settings?}` | PNG / audio clip / anim GIF | None |
| `graph.debug.values` | `{asset, world}` | `[(PinRef, value)]` | None |
| `graph.explain` | `{asset, nodes?}` | Compact text and node docs for the selection | None (the caller does the explaining) |

Invariants exposed (`graph.invariants`): the six invariants above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Framework, `egui`-based canvas, material, animation and visual-script adapters, previews, diff view, generate tasks for materials | More domains needed (VFX in P3, procgen and quests in P4–P5); merge conflicts in team use |
| v2 | P5–P6 | All domain adapters (behaviour included), three-way merge UI, live debugging, in-house canvas, auto-layout v2 | 10k-node graphs and multi-team editing in P7 |
| v3 | P7 | Cross-domain paste, AI optimise with measured gains, graph-to-code conversions (visual script → Rust) with review, graph search across the project | — (10-year target) |

10-year notes: agents will author most graphs; humans read and adjust them. Readability of
generated graphs (layout, comments, subgraph structure) becomes a quality gate in itself.

## Risks and open questions

- **Domain divergence.** Domains may want bespoke UX (e.g. state machines vs dataflow). Mitigation:
  `GraphModel` supports both DAG and state-machine styles; per-domain widget extensions via
  `InspectorWidget` and node renderers, not forks.
- **Common file header adoption.** Domains might store graphs differently. Mitigation: interface
  request above; fallback is a per-domain converter to the common form for diff/merge only.
- **Shader compile latency** dominates material preview. Mitigation: parameter-only updates,
  per-node preview subgraphs, shared derived-data cache with the cook farm.
- **AI-generated graphs that validate but look wrong.** Mitigation: preview captures in the
  review diff, golden-image comparison against reference materials where available.
- **Open question**: should timelines (sequencer, animation curves) share a "track editor"
  framework in this module? Proposed: a shared track/timeline widget, owned by
  [narrative-cinematics](../gameplay/narrative-cinematics.md) editor panels for now; revisit if
  animation and audio need the same widget.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| GRAPH-D1 | One graph editor framework for all domains | One UX to learn; one diff/merge engine; less code | Per-domain editors (eight UIs, inconsistent) |
| GRAPH-D2 | Adapters live in L6; domains describe nodes via reflection | Respects layering (nothing below L6 depends on the editor) | Domains implement `GraphModel` (upward dependency) |
| GRAPH-D3 | Domain asset is the source of truth; edits are patches | Undo, collaboration and agents share one path | Widget-owned graph synced to asset (drift) |
| GRAPH-D4 | Stable random `u64` node IDs stored in source | Diff/merge survive reorder and copy/paste | Index-based IDs |
| GRAPH-D5 | Layout data in the same source file under an `editor` section | Layouts merge with content; stripped at cook | Separate layout sidecar files (orphaning) |
| GRAPH-D6 | Sugiyama for DAGs, stress majorisation for state machines | Proven algorithms matched to graph shape | Single force-directed layout (messy DAGs) |
| GRAPH-D7 | AI features return staged diffs only | Human review; consistent with shell (EDSHELL-D5) | In-place AI edits |
