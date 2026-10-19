# Collaboration (`euc_collab`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Claude Opus 5.5 (high) |
| Last updated | 2026-10-15 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | editor |
| Layer | L6 Tooling |
| Crate(s) | `euc_collab` (editor client: operations, presence, locks, changelists, conflict UI), `euc_collab_server` (session sequencer service), `euc_collab_vcs` (`VcsProvider` backends) |
| Depends on | [editor-shell](editor-shell.md), [asset-database](../assets/asset-database.md), [reflection](../core/reflection.md); also [graph-tools](graph-tools.md) (`GraphDiff`/`merge3`), [transport](../networking/transport.md) (QUIC channels), [verification](../ai-tooling/verification.md) (pre-submit gates), `euc_agent_surface` (`Permission`, `AuditEntry`; L0, README §7.1 rule 6; the `collab.*` tools register with [engine-mcp](../ai-tooling/engine-mcp.md) through it) |
| Used by | Every editor user and agent; [agent-orchestration](../ai-tooling/agent-orchestration.md) (agents as participants, workspace branches); [world-editor](world-editor.md) (presence, cell locks); [build-system](../build-ops/build-system.md) (CI on the changes this crate opens, through the forge webhook; no crate edge) |
| Phase first needed | P1 (stub: Git status for change review), v1 by P2 (Git + LFS, changelists, locks), v2 real-time multi-user by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** v1 is built. `euc_collab` holds the `VcsProvider` trait and its data, changelists stored in `.eucalyptus/changelists/` (moved from `.meridian/changelists/` on first use after the rename), hard-lock policy from the `collab.*` settings, lock records, provenance trailers, pre-submit checks and per-file source-control state. `euc_collab_vcs` holds `GitBackend`, which runs the `git` and `git lfs` commands for status, diff (binary files by size), log, a file at a revision, stage, unstage, discard, commit with trailers, branch create and switch, sync (fetch, then fast-forward or merge) and push. Git LFS is used when it is installed: `track_in_lfs` writes lockable patterns to `.gitattributes`, locks go to the LFS server when the remote offers them, and otherwise to a local record in the git folder that every worktree of the clone shares. The pre-submit checks cover files, locks, provenance, LFS tracking, asset decoding and dependencies, and the commands in `collab.submit_checks`. An agent's changelist needs its task's trailers and a person's approval. The studio's Changes page stages, groups by changelist, locks, checks, commits, lands a done task with its trailers, syncs, pushes, switches and makes branches, and shows history. Content cards show changed, new and lock badges. The studio refuses to save over a hard-locked file someone else holds, through `Project::write_file`.

**Still to do.** Shelving, the forge calls (pull requests, merge queue, forge events) and a Perforce-class depot backend return "not supported yet". Syncing only some folders needs sparse checkout. Review comments, the agent surface tools (`collab_status`, `collab_lock` and the rest) and an override for failed checks by a person with the right role are not built. `collab.lock_whole_cells` waits for world cells. No studio editor saves binary assets yet, so the save guard has no caller beyond its test. Live sessions (sequencer, presence, soft locks, claims) are v2.

## Purpose and scope

A GTA-scale game is built by hundreds of people and, in Eucalyptus's model, thousands of agents.
Collaboration makes that safe: many participants editing the same world at once, seeing each
other, not overwriting each other, and landing their work through version control with review.
Humans and AI agents are both first-class participants (`ParticipantKind::Human`,
`ParticipantKind::Agent`) with the same presence, locks and review flow; agents get narrower,
explicit permission scopes.

There are two complementary modes:

- **Live sessions**: several editors (and agents) connected to one session see each other's
  changes within a frame or two, like a shared document. Changes accumulate in a shared
  session changelist.
- **Version control**: durable history, branches, reviews and merges, through Git + LFS or a
  Perforce-class backend behind `VcsProvider`. Live session changes land in VCS as changelists.

**In scope**

- Operation-based sync of editor `Transaction`s as `Operation`s through a session sequencer.
- CRDT-based sync for text (scripts, dialogue lines, notes) and other append/merge-friendly data.
- Presence: who is here, what they have selected, where their camera is, what they are editing.
- Locking: soft locks (advisory, live) and hard locks (VCS-level exclusive checkout for binaries and cells).
- `VcsProvider` trait with Git + LFS and Perforce-class backends; status, diff, history, branch, shelve, submit.
- Changelists: grouping changes, descriptions, links to tasks, validation before submit, in-editor review. An agent's changelist is approved when a person marks its task done; the task board is the one approval record.
- Branch-aware asset database views (what an asset looks like on another branch).
- Conflict detection and resolution UI (property, graph, actor file, binary).
- Agents as participants: identity, scoped permissions, rate limits, region/asset claims, visible activity.

**Out of scope (owned elsewhere)**

- Undo/redo, transactions and diff review widget: [editor-shell](editor-shell.md).
- Graph structural diff and merge algorithms: [graph-tools](graph-tools.md) (`GraphDiff`, `merge3`).
- Asset identity, metadata and provenance records: [asset-database](../assets/asset-database.md).
- Agent planning, workspaces and approval policy: [agent-orchestration](../ai-tooling/agent-orchestration.md).
- CI pipelines and merge gates: [build-system](../build-ops/build-system.md) and [verification](../ai-tooling/verification.md).
- Game-runtime networking: [networking](../networking/replication.md); collaboration uses [transport](../networking/transport.md) only as a channel.

## What to build

1. **`Operation` model**: serialisable form of a committed shell `Transaction` (patches with base versions, structural ops, asset ops) plus author, session sequence number and dependency vector.
2. **Session sequencer service (`euc_collab_server`)**: per-session authoritative ordering of operations, rebroadcast, late-join snapshot, persistence of the session log, auth via project identity; horizontally sharded by world region for flagship sessions.
3. **Client sync engine**: sends local operations optimistically, receives the ordered stream, rebases pending local ops on top of remote ones (operational transform over reflected field paths), and applies remote ops through `TransactionManager::apply_remote`.
4. **Field-level conflict rules**: last-writer-wins per reflected field path in sequencer order; structural conflicts (edit on a despawned entity, reparent cycles) rejected with a reason and surfaced to the losing author.
5. **CRDT documents**: text fields marked `#[reflect(collab = "text")]`, script files, dialogue lines and notes synced as sequence CRDTs; list-like fields marked `collab = "list"` use a list CRDT.
6. **`Presence`**: participant list with name, avatar/colour, kind (human/agent), current document, selection, camera frustum, cursor in graphs, active tool, and status (idle, editing, running agent task).
7. **Locks (`LockRequest`)**: soft locks on entities, cells, graph nodes and documents (advisory, shown in UI, auto-expire on disconnect); hard locks mapped to VCS exclusive checkout (Git LFS locks or Perforce exclusive open) for binary assets and, by policy, for whole cells.
8. **`VcsProvider` trait and backends**: Git + LFS (via an in-process Git library) and a Perforce-class backend; operations: status, diff, log, branch/switch, shelve/unshelve, sync, submit, lock/unlock, blame; large-binary aware (partial clone/sparse checkout, LFS batch transfers).
9. **Changelists (`Changelist`)**: named groups of changed files with description, task link, author(s), validation status and review state; default "session" changelist per live session; agents' work arrives as separate changelists.
10. **Pre-submit validation**: runs asset validation rules, cooks touched assets, runs the quick [verification](../ai-tooling/verification.md) gate set locally or remotely, and blocks submit on failures (with override only for allowed roles).
11. **In-editor review**: open a changelist (local, shelved or remote PR) in the shell's diff review component; comment on entities, properties, graph nodes and code lines; request changes; approving an agent's changelist is marking its linked task done; visible in the content browser and outliner as badges.
12. **Branch-aware asset views**: compare an asset or cell between branches/revisions in the viewport (side-by-side or swipe), "what changed in this district since last week".
13. **Conflict resolution UI**: for sync/merge conflicts, per-type resolvers: property table (ours/theirs/base per field), graph three-way (from graph-tools), actor-file merge (per entity), binary (pick one, or open both in external tool), text (CRDT or line merge).
14. **Agent participants**: identity from the task's harness run (an opaque run ID from [agent-orchestration](../ai-tooling/agent-orchestration.md)), permission scopes per session (which documents, regions, asset types), rate limits on operations per second, region/asset *claims* that stop two agents editing the same area, and a visible activity feed.
15. **Activity feed and notifications**: who changed what, mentions in review comments, "your locked asset was requested", agent run completions.
16. **Offline and reconnect**: queue operations while disconnected, rebase on reconnect, warn on conflicts; work without a session (VCS-only) at all times.
17. **Agent surface**: `collab.*` tools for presence, locks, changelists, VCS status/diff, review comments and conflict resolution.

## How it works

### Architecture

```mermaid
flowchart LR
    subgraph E1[Editor A - human]
        TX1[TransactionManager] --> C1[euc_collab client]
    end
    subgraph E2[Editor B - human]
        TX2[TransactionManager] --> C2[euc_collab client]
    end
    subgraph AG[Agent workspace - headless editor]
        TX3[TransactionManager] --> C3[euc_collab client]
    end
    C1 <-->|QUIC: ops, presence| S[Session sequencer<br/>euc_collab_server]
    C2 <--> S
    C3 <--> S
    S --> LOG[(Session log<br/>ops + snapshots)]
    C1 --> V1[VcsProvider]
    C2 --> V2[VcsProvider]
    C3 --> V3[VcsProvider]
    V1 & V2 & V3 <--> VCS[(Git + LFS server<br/>or Perforce-class depot)]
    LOG -->|session changelist| V1
```

- The **sequencer** gives every operation a global sequence number per session. It does not
  interpret patches; it only orders, stores and fans out. This keeps the server simple and
  stateless beyond the log (any replica can take over from the log).
- The **client** is authoritative for applying ops to its local `EditorWorld` and assets. All
  clients apply the same ordered stream, so they converge.
- **VCS is the durable truth.** The session log is a working buffer; when the session's work is
  submitted, the files written by the editors become a changelist like any other.

### Operation lifecycle and rebasing

```mermaid
sequenceDiagram
    participant A as Client A
    participant S as Sequencer
    participant B as Client B
    A->>A: commit tx (local, optimistic), op a1 based on seq 41
    B->>B: commit tx, op b1 based on seq 41
    A->>S: a1 (base 41)
    B->>S: b1 (base 41)
    S->>S: assign a1 = 42, b1 = 43
    S-->>A: 42 (ack a1), 43 (b1)
    S-->>B: 42 (a1), 43 (ack b1)
    B->>B: rebase pending b1 over a1 (transform), confirm
    A->>A: apply b1 at 43
    Note over A,B: both converge to state after 43
```

- Each patch addresses **field paths** (`entity_guid / component / field.path[3]`). Two ops on
  different paths commute. Two ops on the same path: the later sequence number wins
  (last-writer-wins), and the earlier author's inspector shows a brief "overwritten by B" notice.
- **Rebase** of pending local ops over remote ops is operational transform on paths: array
  inserts/removes shift indices; ops on removed entities become no-ops with a conflict notice;
  reparenting that would create a cycle is rejected.
- **Structural ops** (spawn/despawn) use stable `EntityGuid`s generated client-side (random
  128-bit), so concurrent spawns never collide.
- **Undo in a session** is author-scoped (EDSHELL-D9): undoing creates a new forward op that
  inverts only the author's own earlier op, transformed over everything that happened since.
- **Text and list fields** marked for CRDT carry CRDT update blobs instead of patches; the
  sequencer orders them too, but correctness does not depend on ordering.

### Late join and snapshots

The sequencer stores a compacted snapshot every 10,000 ops or 5 minutes (state of touched
files as content hashes plus pending CRDT docs). A joining client syncs VCS to the session's
base revision, downloads the latest snapshot's changed files, then replays ops after it.

### Presence

Presence is a separate, lossy, unordered channel (unreliable QUIC datagrams), sent at 10 Hz:
`{participant, document, selection (≤ 64 ids + count), camera (WorldPos + quat + fov), cursor, tool, status}`.
Rendering is done by the panels: viewport frusta and name tags ([world-editor](world-editor.md)),
outliner row badges, graph cursors ([graph-tools](graph-tools.md)), coloured tab dots in the shell.
Presence for agents shows their task title and progress, and the region they have claimed.

### Locks and claims

| Kind | Scope | Enforcement | Typical use |
|---|---|---|---|
| Soft lock | Entity, graph node, document, cell | Advisory; UI warns and asks before editing; ops still accepted | Live sessions, quick coordination |
| Claim | Region (cell set) or asset set | Enforced by sequencer for agent participants; advisory for humans | Agents working in parallel without overlap |
| Hard lock | File (binary asset, cell folder by policy) | VCS-level exclusive checkout; editor refuses edits without it | Binary assets (textures, meshes, audio), terrain tiles |

- Lock requests go to the sequencer (soft/claim) or the VCS provider (hard). Hard locks are
  mirrored into presence so everyone sees them.
- Locks expire: soft locks on disconnect; claims at agent run end or after 30 minutes idle;
  hard locks never auto-expire but show age, and an admin can break them with a notification.

### Version control

- **Git + LFS** backend (v1, small/medium teams): sparse checkout per region (cell folders
  outside the user's regions are not checked out), partial clone for history, LFS for binaries
  with lockable file patterns, commit = changelist, PR = review.
- **Perforce-class backend** (v2, large teams and flagship): exclusive checkout, streams/branches,
  shelving, changelists native; required at flagship scale for binary throughput and locking.
  Implemented against the vendor's API only through `VcsProvider`; licence flagged for human
  approval (see Open-source starting points).
- **Changelist flow**: edits mark files modified in the asset database (state: `modified`,
  `locked by`, `out of date`). The changelist panel groups them; "Validate" runs pre-submit gates;
  "Submit" writes via the provider. For Git, submit creates a commit on a branch and can open a
  PR with `open_change`. CI starts from the forge's webhook ([build-system](../build-ops/build-system.md)).

### Changelist and review panel

```text
+-------------------------------------------------------------------------------+
| Changelists                                   | Review: CL 18233 "Market lights" |
|  v Default (12 files)        [Validate][Submit]|  Author: lighting-1 (agent)      |
|     cells/12_40/actors/...   modified          |  Task: #4411  Approver: Sam      |
|     M_WetAsphalt.mmat        modified  locked  |  Gates: cook OK, perf OK, 1 warn |
|  v Session "Downtown pass" (88 files, 3 people)|  [Viewport before/after] [Graph] |
|  > lighting-1 (agent) 37 files   ready for review |  Comments (2)                |
|  > Shelved: "Fog test"                          |   Sam on Light_17: "too bright" |
|                                                 |  [Approve] [Request changes]    |
+-------------------------------------------------------------------------------+
```

### Agents as participants

- An agent joins as a headless editor client with identity `{ParticipantKind::Agent, run, harness}`.
- Its permission scopes come from its task (via [agent-orchestration](../ai-tooling/agent-orchestration.md)
  and [engine-mcp](../ai-tooling/engine-mcp.md) `Permission`s): allowed documents, asset types,
  regions, maximum ops per second (default 200), maximum files per changelist (default 2,000).
- Agents must hold a **claim** for the region or assets they edit; the sequencer rejects ops
  outside the claim. This is what lets 50 agents dress 50 districts in parallel.
- Agent work in a live session is staged (shell staging groups) and lands as its own changelist
  for review; it never mixes into a human's changelist.

### Usability rules

- Collaboration must be **visible but quiet**: colour-coded presence, no pop-ups for remote
  edits, a single activity feed.
- **Never block local editing on the network**: ops apply locally first; disconnects queue.
- **Explain conflicts in user terms**: "Sam changed Light intensity to 4.0 after you set 2.0"
  with one-click "use mine".

## Public API sketch

```rust
// ---------- Participants ----------
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub enum ParticipantKind { Human, Agent }

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Reflect)]
pub struct ParticipantId(pub u128);

#[derive(Clone, Debug, Reflect)]
pub struct Participant {
    pub id: ParticipantId,
    pub kind: ParticipantKind,
    pub display_name: String,
    pub colour: [u8; 3],
    pub agent_run: Option<String>,         // opaque run ID from agent-orchestration; Some for agents
    pub permissions: Vec<Permission>,      // from engine-mcp (euc_agent_surface)
}

// ---------- Sessions ----------
pub struct CollabSession { /* connection, pending ops, applied seq, presence cache */ }

pub struct SessionDesc {
    pub server: Url,
    pub project: AssetId,
    pub branch: String,
    pub base_revision: VcsRevision,
    pub regions: Vec<CellId>,              // optional: only receive ops for these regions
}

impl CollabSession {
    pub async fn join(desc: SessionDesc, me: Participant) -> Result<CollabSession, CollabError>;
    pub fn leave(self);
    pub fn participants(&self) -> &[Participant];
    pub fn presence(&self) -> &[Presence];
    pub fn publish_presence(&self, p: PresenceUpdate);
    /// Called by the shell after every local commit.
    pub fn submit_local(&self, tx: &Transaction) -> Result<OpTicket, CollabError>;
    /// Drains ordered remote ops; the shell applies them via TransactionManager::apply_remote.
    pub fn poll_remote(&self, out: &mut Vec<Operation>);
    pub fn state(&self) -> SessionState;   // Connected { seq }, Reconnecting { queued }, Offline
}

// ---------- Operations ----------
#[derive(Clone, Debug, Reflect)]
pub struct Operation {
    pub id: OpId,
    pub seq: Option<u64>,                  // assigned by sequencer
    pub base_seq: u64,
    pub author: ParticipantId,
    pub tx_label: String,
    pub body: OpBody,
}

#[derive(Clone, Debug, Reflect)]
pub enum OpBody {
    Patch { target: OpTarget, path: FieldPath, patch: Patch },
    Spawn { guid: EntityGuid, cell: CellId, data: Vec<u8> },      // reflected entity blob
    Despawn { guid: EntityGuid },
    AssetCreate { id: AssetId, content: ContentHash },
    AssetDelete { id: AssetId },
    AssetRename { id: AssetId, to: String },
    Crdt { doc: CrdtDocId, update: Vec<u8> },
}

pub enum OpTarget { Entity(EntityGuid), Asset(AssetId), Setting(String) }

/// Operational transform of a pending local op over an applied remote op.
pub fn transform(local: &Operation, remote: &Operation) -> Transformed;
pub enum Transformed { Unchanged(Operation), Rewritten(Operation), Dropped(ConflictNotice) }

// ---------- Presence ----------
#[derive(Clone, Debug, Reflect)]
pub struct Presence {
    pub who: ParticipantId,
    pub document: Option<DocumentId>,
    pub selection: Vec<SelectionItem>,     // capped at 64 + total count
    pub selection_total: u32,
    pub camera: Option<(WorldPos, Quat, f32)>,
    pub tool: Option<String>,
    pub status: PresenceStatus,            // Idle, Editing, Playing, RunningTask { title, progress }
    pub claims: Vec<ClaimId>,
}

// ---------- Locks and claims ----------
#[derive(Clone, Debug, Reflect)]
pub struct LockRequest {
    pub kind: LockKind,                    // Soft, Claim, Hard
    pub target: LockTarget,                // Entity(EntityGuid), Cells(Vec<CellId>), Asset(AssetId), Document(DocumentId), File(PathBuf)
    pub reason: String,
    pub ttl_s: Option<u32>,
}

pub enum LockOutcome { Granted(LockId), Held { by: ParticipantId, since: SystemTime }, Denied(String) }

pub trait LockService {
    fn request(&self, req: LockRequest) -> LockOutcome;
    fn release(&self, id: LockId);
    fn locks_for(&self, target: &LockTarget) -> Vec<LockInfo>;
}

// ---------- Version control ----------
pub trait VcsProvider: Send + Sync {
    fn name(&self) -> &'static str;                      // "git-lfs", "depot"
    fn capabilities(&self) -> VcsCaps;                   // exclusive_lock, shelving, sparse, streams
    fn status(&self, paths: &[PathBuf]) -> Result<Vec<FileStatus>, VcsError>;
    fn diff(&self, path: &Path, a: VcsRevision, b: VcsRevision) -> Result<FileDiff, VcsError>;
    fn log(&self, path: Option<&Path>, limit: usize) -> Result<Vec<RevisionInfo>, VcsError>;
    fn read_at(&self, path: &Path, rev: VcsRevision) -> Result<Vec<u8>, VcsError>;
    fn sync(&self, to: VcsRevision, scope: &SyncScope) -> Result<SyncReport, VcsError>;
    fn lock(&self, path: &Path) -> Result<LockOutcome, VcsError>;
    fn unlock(&self, path: &Path) -> Result<(), VcsError>;
    fn shelve(&self, cl: &Changelist) -> Result<ShelfId, VcsError>;
    fn submit(&self, cl: &Changelist) -> Result<VcsRevision, VcsError>;
    fn branches(&self) -> Result<Vec<String>, VcsError>;
    fn switch(&self, branch: &str) -> Result<(), VcsError>;
    // Forge calls requested by agent-orchestration (branches, PRs, merge queue).
    fn create_branch(&self, name: &str, from: VcsRevision) -> Result<(), VcsError>;
    fn push(&self, branch: &str) -> Result<(), VcsError>;
    fn open_change(&self, branch: &str, title: &str, body: &str, trailers: &[(String, String)]) -> Result<ChangeRef, VcsError>;
    fn enqueue_merge(&self, change: &ChangeRef) -> Result<(), VcsError>;
    fn merge_status(&self, change: &ChangeRef) -> Result<MergeStatus, VcsError>;
    fn revert(&self, commit: VcsRevision) -> Result<VcsRevision, VcsError>;
    /// Webhook-style forge events (queue results, review state) since a cursor.
    fn events(&self, since: EventCursor) -> Result<(Vec<ForgeEvent>, EventCursor), VcsError>;
}

#[derive(Clone, Debug, Reflect)]
pub struct Changelist {
    pub id: ChangelistId,
    pub description: String,
    pub files: Vec<PathBuf>,
    pub authors: Vec<ParticipantId>,
    pub task: Option<String>,              // opaque task ID from agent-orchestration
    pub trailers: Vec<(String, String)>,   // Eucalyptus-* provenance trailers, as data
    pub validation: ValidationState,       // NotRun, Running, Passed, Failed(Vec<Finding>)
    pub review: ReviewState,               // Draft, InReview, Approved { by } (the linked task marked done), ChangesRequested
}

#[derive(thiserror::Error, Debug)]
pub enum CollabError {
    #[error("not connected to session")]
    Offline,
    #[error("operation outside claim for agent {0:?}")]
    OutsideClaim(ParticipantId),
    #[error("rate limit exceeded for participant {0:?}")]
    RateLimited(ParticipantId),
    #[error("permission {0:?} required")]
    Permission(Permission),
    #[error(transparent)]
    Vcs(#[from] VcsError),
}
```

## Data formats and schemas

- **Wire protocol** (QUIC, TLS 1.3): reliable stream for ops (`OpEnvelope { session, seq?, base_seq, author, body: euc_reflect binary }`),
  unreliable datagrams for presence, separate stream for snapshot download (content-addressed blobs by `ContentHash`).
  Protocol version negotiated at join; schema hash of reflected types must match or the client is
  asked to update.
- **Session log** (server): append-only segments `session/<id>/ops-<n>.mlog`, zstd-compressed,
  snapshot manifests `snap-<seq>.ron` listing `{path, ContentHash}`; retained 30 days after the
  session's changelists are submitted.
- **Changelist metadata**: `.eucalyptus/changelists/<id>.ron` locally; mirrored into commit
  trailers (Git: `Eucalyptus-Task:`, `Eucalyptus-Run:`, `Eucalyptus-Approved-By:` and the other
  [agent-orchestration](../ai-tooling/agent-orchestration.md) trailers) or depot changelist fields.
- **Review comments**: anchored to `{path, entity_guid?, field_path?, node_id?, line?}`; stored in the
  forge (Git PR comments) or the depot review tool through the provider, with a local cache.
- **Lock policy file** `Config/CollabPolicy.ron`: hard-lock file patterns (`*.mtex`, `*.mmesh`,
  `terrain/**`), claim requirements for agents, rate limits, submit gate list. In v1 these are the
  settings `collab.hard_lock_patterns`, `collab.agent_max_cl_files` and `collab.submit_checks`,
  saved in the project's `config/`.
- **Lock records** (v1): the local record `<git common dir>/eucalyptus/locks.ron` (moved from `meridian/locks.ron`) and the last LFS
  server answer `<git common dir>/eucalyptus/lfs-locks.ron`. Neither is committed.
- **CVars owned**: `collab.presence_hz` (10), `collab.snapshot_every_ops` (10000),
  `collab.agent_ops_per_s` (200), `collab.agent_max_cl_files` (2000), `collab.claim_idle_expiry_s` (1800),
  `collab.offline_queue_max_ops` (100000).

## Integration points

| Module | Collaboration consumes | Collaboration provides |
|---|---|---|
| [editor-shell](editor-shell.md) | `Transaction`, `TransactionManager::apply_remote`, `Selection`, diff review component, `Panel` | `CollabSession`, `Operation` stream, `Presence`, changelist and review panels, `ParticipantKind` for authorship |
| [world-editor](world-editor.md) | Cell/actor file layout (entities keyed by ecs `EntityGuid`) | Presence for viewports/minimap/outliner, cell locks and claims |
| [graph-tools](graph-tools.md) | `GraphDiff`, `merge3` | Graph conflict resolution entry point |
| [asset-database](../assets/asset-database.md) | `AssetId`, `ContentHash`, `AssetRecord` (source-control state), `Provenance`, `ValidationRule` | `VcsStateFeed` implementation (modified, locked, out of date), branch-aware lookups |
| [reflection](../core/reflection.md) | `Patch`, field paths, `TypeRegistry` schema hash, collab attributes | — |
| [transport](../networking/transport.md) | QUIC `Connection`, `Channel` | — |
| `euc_agent_surface` ([engine-mcp](../ai-tooling/engine-mcp.md)) | `Permission`, `AuditEntry`, `AgentSurface` | `collab.*` tools, registered with the engine MCP server |
| [agent-orchestration](../ai-tooling/agent-orchestration.md) | Run and task IDs and provenance trailers, as data (orchestration depends on this crate, so no edge back) | `VcsProvider` (branches, push, changes, merge queue, revert, events), agents as participants, claims, agent changelists for review |
| [build-system](../build-ops/build-system.md) | — | Changes on the forge with Eucalyptus trailers. CI starts from the forge webhook, so there is no crate edge |
| [verification](../ai-tooling/verification.md) | Quick pre-submit `Gate` set, `Finding` | Validation state on changelists |

**Interface requests**

- [reflection](../core/reflection.md): stable `FieldPath` addressing for `Patch` targets and a
  field attribute `collab = "text" | "list" | "lww"` (default `lww`).
- [ecs](../core/ecs.md): stable `EntityGuid(u64)`, which ecs defines and
  [world-partition](../world/world-partition.md) persists (same request as
  [world-editor](world-editor.md)).
- [agent-orchestration](../ai-tooling/agent-orchestration.md): a task must carry the region/asset
  claims its run requests so the sequencer can enforce them.

## Performance budgets

Measured with the P7 flagship project, a session of 100 humans + 200 agents, on a 16 vCPU
sequencer VM, clients on "PC high", same-region network (≤ 30 ms RTT), unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| Remote edit visible to others (op commit to applied on peer) | ≤ 100 ms p95 | 250 ms | `soak_collab_latency` |
| Presence update visible (camera, selection) | ≤ 150 ms p95 | 400 ms | same |
| Sequencer throughput per session shard | ≥ 20,000 ops/s | 5,000 ops/s | `bench_sequencer` |
| Client apply cost per remote op (typical patch) | ≤ 20 µs | 100 µs | `bench_apply_remote` |
| Client rebase of 100 pending ops over 1,000 remote ops | ≤ 10 ms | 50 ms | `bench_rebase` |
| Main-thread time spent on collab per editor frame | ≤ 0.5 ms | 1 ms | `euc.collab.frame` span |
| Late join (region of 40 cells, 50k ops since snapshot) | ≤ 20 s | 60 s | `test_late_join` |
| Presence bandwidth per client (300 participants) | ≤ 30 KB/s down | 100 KB/s | interest-filtered presence metric |
| VCS status of 1M tracked files (sparse, warm) | ≤ 1 s | 3 s | `bench_vcs_status_1m` |
| Submit of a 2,000-file changelist (excluding gates) | ≤ 30 s | 120 s | `test_submit_large` |
| Lock request round trip (soft/claim) | ≤ 50 ms | 200 ms | `bench_lock_rtt` |
| Hard lock round trip (VCS) | ≤ 500 ms | 2 s | provider metric |

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `gix` (gitoxide) | latest stable (verify at implementation time) | 1 | In-process Git: status, diff, log, read-at-revision, sparse checkout | Write paths (push, some merges) less mature than libgit2; LFS not built in | Use for reads and status (fast, pure Rust); shell out to `git`/`git-lfs` for push and LFS in v1; contribute or build missing write paths in v2. Why: pure Rust, fast status on huge trees |
| `git2` (libgit2 bindings) | latest stable | 0 (fallback) | Write operations where `gix` lacks support | C dependency; slower on huge repos; libgit2 is GPLv2 with linking exception (needs human licence review) | Only behind `VcsProvider`; drop once `gix` covers writes |
| `git-lfs` (CLI) | latest stable | 0 | LFS transfers and locks in v1 | Process spawning; batch performance | Replace with in-process LFS batch client in v2 |
| Perforce Helix Core C++ API (P4API) | vendor current | 0 (proprietary) | Perforce-class backend for flagship teams | Proprietary licence; C++ FFI | Wrap behind `VcsProvider` in a separate crate excluded from the open workspace; **human licence approval required**. Long term, evaluate an in-house content depot (see Risks) |
| `yrs` (Yjs port) or `loro` | latest stable | 1 | Sequence/list CRDTs for text, scripts, dialogue | Generic CRDTs; memory overhead for long histories | Wrap behind our CRDT doc type; compact histories at snapshot time; pick one after benchmarking on script-sized docs |
| `automerge` | latest stable | Reference | JSON-like CRDT design reference | Overhead too high for per-field world edits | Not used for world data; ideas for rich-text merging |
| `quinn` (via transport) | via [transport](../networking/transport.md) | 0 | QUIC streams and datagrams | — | Owned by transport |
| `tokio` (server only) | latest stable | 0 | Async runtime for `euc_collab_server` | Not used in engine runtime (kernel owns threads) | Server is a backend service, like `euc_online` services |
| Unreal Multi-User Editing, Figma multiplayer, Google Docs OT (study) | current | Reference | Session model, presence UX, OT/LWW design | Not code we can use | Central sequencer + LWW per field follows Figma's published approach |

## Everything needed to be fully operational

- **Services**: `euc_collab_server` deployable (container image via
  [packaging-deployment](../build-ops/packaging-deployment.md)), session log storage (object
  store), auth integration with the studio identity provider, region-sharded deployment for
  flagship sessions.
- **VCS infrastructure**: Git server with LFS and file locking (self-hosted forge) for v1;
  Perforce-class depot servers with edge/replica proxies for v2; CI hooks in
  [build-system](../build-ops/build-system.md).
- **Policy**: `CollabPolicy.ron` defaults per template; hard-lock patterns for binary types;
  agent claim rules.
- **Editor UI**: presence rendering in viewports/outliner/graphs/tabs, changelist panel, review
  panel, conflict resolvers, activity feed, lock indicators, offline banner.
- **Test infrastructure**: simulated multi-client harness (100+ headless editors in one machine
  with a conditioned network), recorded real-session op logs for regression replay.
- **Docs**: team workflow guide (sessions vs branches, when to hard-lock), agent participation
  rules, admin guide (breaking locks, session recovery), `AGENT.md`.

### Definition of done (v1, P2; live sessions v2, P5)

- [ ] `VcsProvider` Git + LFS backend: status, diff, log, lock, sync, submit, branch from the editor.
- [ ] Changelist panel with pre-submit validation and in-editor review of local/remote changelists.
- [ ] Asset database shows source-control state badges.
- [ ] Hard locks for binary patterns enforced in the editor.
- [ ] Agents' changes arrive as separate changelists with provenance trailers.
- [ ] (v2) Live sessions: ops, presence, soft locks, claims, rebasing, late join, offline queue.
- [ ] (v2) Conflict resolvers for property, actor file, graph and text.
- [ ] (v2) Perforce-class backend behind the same trait (after licence approval).
- [ ] All hard-limit budgets met at P4 scale (20 humans + 50 agents); P7 scale by v3.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | `transform()` cases (same path, array shifts, despawned target, reparent cycle), lock expiry, CRDT wrapper | 100% of listed cases |
| Property (convergence) | N clients (2–16) issue random op sequences with random network delays and reorderings; all apply the sequenced stream | All clients reach identical snapshot hashes in 100% of 10k runs per CI, 1M nightly |
| Property (intent) | Ops on disjoint field paths are never lost | Zero lost ops |
| Property (undo) | Author-scoped undo in a session never reverts another author's field value | Zero violations |
| Fault injection | Sequencer crash and failover, client disconnect mid-op, duplicated/reordered packets | Convergence after recovery; no lost acknowledged ops |
| Claims | Agent ops outside claim | 100% rejected with `OutsideClaim` |
| VCS backends | Contract test suite run against each `VcsProvider` (temp repos/depots) | All pass for each backend |
| Scale soak | 300 simulated participants editing a flagship-scale world for 4 hours | Budgets met; no divergence; memory growth ≤ 2% after warm-up |
| UI automation | Two editors: concurrent edit with conflict notice; changelist validate + submit; review comment round trip | All pass |
| Usability | Two first-time users co-edit a street and resolve one property conflict | ≥ 80% complete in ≤ 5 min without help |
| Fuzz | Op envelope decoding, session log segments, policy file | 1 CPU-hour per night per target, zero crashes |
| Security | Unauthenticated join, scope escalation by agent, forged author IDs | All rejected; audit entries written |

## Implementing with AI

### Task slicing (in order)

1. **`VcsProvider` Git + LFS** (status, diff, log, lock, sync, submit, branch) behind the trait in the API sketch. Gate: the VCS contract tests on a temp repo.
2. **Changelists and review** in the editor shell: validate, submit, comment round trip. Gate: the UI automation row.
3. **Asset-database badges** for locked and modified. Gate: a badge updates when the provider reports a lock.
4. **Hard locks** for the binary patterns in `CollabPolicy.ron`. Gate: a second editor cannot write a locked binary.
5. **Agent changelists** with provenance trailers and claim checks (`OutsideClaim`). Gate: the claims test.
6. **Live session** (v2, P5): join, sequenced ops, `transform()`, presence, soft locks, late join, offline queue. Gate: the convergence property tests.
7. **Conflict resolvers** for property, actor file, graph and text. Gate: author-scoped undo never reverts another author's field.
8. **Perforce-class backend** only after a human approves the proprietary licence. Gate: the same `VcsProvider` contract suite.

### Context each task needs

This doc's API sketch, the editor-shell `Transaction` and `Panel` types, and the asset-database lock and provenance fields. Task 6 also needs the transport QUIC channel. Do not give an agent the Perforce SDK.

### Invariants

1. Humans and agents are both `ParticipantKind` values. Agents use narrower scopes.
2. Live-session ops land in version control as changelists. The session log is not the durable history.
3. `transform()` is the only way a pending local op meets an applied remote op.
4. A hard lock on a binary pattern is enforced in the editor, not only in the UI.
5. Proprietary VCS backends stay out of the open workspace until a human approves the licence.

### Human review required

The Perforce (or any proprietary) backend, the libgit2 linking exception, and any change to claim scopes for agents.

## Agent surface

Registered under `collab.` with [engine-mcp](../ai-tooling/engine-mcp.md). `collab.status` needs `asset.read` and `collab.lock` needs `asset.write`. `collab.join` needs `editor.drive` bound to that session; `collab.presence` and `collab.ops` need `world.read` on it. `collab.submit` writes outside the workspace asset store, so it is `External`, which the engine server refuses in v1 (engine-mcp invariant 8); a person submits from the studio, and agents land work with `agents.submit`.

| Command | Input | Output | Side effects |
|---|---|---|---|
| `collab.status` | `{path?}` | provider status rows | None |
| `collab.lock` | `LockRequest` | `LockOutcome` | Takes or refreshes a lock |
| `collab.submit` | `{changelist}` | `{revision}` | Submits through `VcsProvider` |
| `collab.join` | `SessionDesc` | `{session}` | Connects a live session (v2) |
| `collab.presence` | — | `[Presence]` | None |
| `collab.ops` | `{since}` | `[Operation]` | None |

Invariants exposed as `surface.invariants {namespace: "collab"}`: the five items above.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| S | P1 | Git only, no editor locks | Designers need changelists inside the editor |
| v1 | P2 | `VcsProvider` Git + LFS, changelists, hard locks, agent provenance | One file per actor is in place and a city team is editing together |
| ↑ | P3–P4 | Multi-client PIE stays in the editor shell; P4 stores one file per actor | Real-time multi-user editing is the city workflow |
| v2 | P5 | Live sessions: sequenced ops, presence, soft locks, conflict resolvers; the Perforce-class backend if a human approved its licence | Flagship team size and console cert need the same flow at larger scale |
| v3 | P7 | Sessions and the depot at flagship team size | — |

Roadmap §4 puts real-time multi-user at P5 (v2), not at P4. P4 is the one-file-per-actor increment.

## Risks and open questions

- **libgit2 is GPLv2 with a linking exception.** Mitigation: `git2` stays a fallback behind `VcsProvider`; a human reviews the exception before it ships.
- **Perforce-class API is proprietary.** Mitigation: separate crate, excluded from the open workspace, no dependency until a human approves the licence.
- **Sequencer failover.** Mitigation: the fault-injection row in Testing; acknowledged ops are not dropped.
- **Agent scope escalation.** Mitigation: claims reject `OutsideClaim` and write an audit entry.
- **Proposed: no new module.** The session sequencer is `euc_collab_server`, already named in the header.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| COLLAB-D1 | Agents and humans share `ParticipantKind` | One presence, lock and review flow | A side channel for agent edits |
| COLLAB-D2 | Central sequencer plus last-writer-wins per field | Matches the session model already described above | A full CRDT for every world property |
| COLLAB-D3 | `VcsProvider` hides Git and any later depot | The editor calls one trait | Git commands inlined in the shell |
| COLLAB-D4 | Live sessions are v2 at P5 | Roadmap cell is real-time multi-user at P5 | Starting live sessions at P4 |
| COLLAB-D5 | The v1 Git backend runs the `git` and `git lfs` commands with argument lists, checked paths and literal pathspecs | Keeps the person's Git configuration, hooks, credential helpers, signing and LFS filters, and adds no library | `git2` (a C library with its own licence review); `gix` for every call (no LFS, locks or push yet; a later choice for fast status) |
| COLLAB-D6 | The trait and its data live in `euc_collab`; backends live in `euc_collab_vcs` | The studio and tests use one trait; a depot backend joins without touching callers | One crate with Git inside |
| COLLAB-D7 | Without an LFS lock server, locks are a record in the clone's git folder (`eucalyptus/locks.ron`), and the studio says which kind is in use | Locks still work on one machine and across its worktrees; nothing pretends to be shared | Refusing to lock; a lock file committed to the repository |
