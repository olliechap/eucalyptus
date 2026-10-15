# Meridian studio GUI

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Last updated | 2026-10-14 |
| Updated by | Grok 4.7 Extra High |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

The studio GUI is the window people and agents share while making a Meridian game. It is a three-pane shell: a left sidebar, a middle intent surface, and a right results surface, with a strip of live tabs above the panes. This document is the layout developers build. The shell's commands, transactions, and panel API stay in [editor shell](../modules/editor/editor-shell.md). World tools stay in [world editor](../modules/editor/world-editor.md). Graph editing stays in [graph tools](../modules/editor/graph-tools.md). Agent runs stay in [agent orchestration](../modules/ai-tooling/agent-orchestration.md).

Nothing here is implemented. The editor still renders through `mer_renderer` ([main doc](../README.md) decision D8). This plan borrows structure from shadcn's notes on AI-app layout. It does not embed React, Tailwind, or shadcn/ui.

## 1. Sources

X returned 403 for the status page. The post text below is the body returned by the fxtwitter API for the same id. The reply thread has 206 replies, so it was not treated as a short thread and was not read.

**Post.** shadcn, 29 September 2026, [status 2104873649702387819](https://x.com/shadcn/status/2104873649702387819). Points, in his wording:

- Vertical space in the sidebar is navigation: organizational, hierarchical, a tree, "history". It does not need to stay on screen.
- Horizontal tabs are the working set: the threads that are live. They stay visible. Give them icons, colors, and status so the state is readable at a glance.
- In ChatGPT, Claude Code, and T3 Code, horizontal space is expensive. Tabs at the top let you tuck the sidebar away and leave more room for the right panel. He names that panel as preview, browser, and code view.
- With the sidebar tucked, you still see what is running, what is done, and what needs your input.
- The post attaches one image (1083×866). Labels in that image could not be read reliably, so this plan does not quote them. The argument in the text is the source.

**Quoted post.** The 29 September post quotes shadcn, 26 September 2026, [status 2103764235876450734](https://x.com/shadcn/status/2103764235876450734). fxtwitter truncated the quote at "chatgpt = new". The same status on the twiscan mirror continues with the lines below, which match the Digg and nitter excerpts of that status. Points:

- The sidebar is the part he praises ("sidebar is goated").
- He says the app is moving closer to the Slack layout.
- He calls out a bookmark action, and asks for a bookmarks icon in the sidebar.
- Wishlist: horizontal tabs.
- He wants the ChatGPT and Codex entries replaced, with "chatgpt = new chat, codex = new task".

He does not use the words "intent" or "results" in either post. The three names in this plan are the studio reading of those notes plus the requested shell: left sidebar, middle intent, right results. Slack is his comparison, not a column spec he wrote out.

## 2. The shell

Default workspace: *Level design*. Every pane is a dock root. Panels tab, split, and float inside a pane. The default assignment is fixed so a person can select, state an intent, review, and press Play without arranging windows.

```text
+----------------------------------------------------------------------------------------------+
| File Edit View Play Build Help | Workspace: Level design v |  [> Play] [||] [>|]  [Ask|Task] |
| [Select][Move][Rotate][Scale]  snap 0.5m | Search or ask (Ctrl+P) ........ | Bookmarks       |
| Working set   (o) Ask · lamps     (●) Task · market · running     (!) Task · asphalt · needs |
+------------------+------------------------------------------------+--------------------------+
| Sidebar          | Intent                                         | Results                  |
| icon rail + tree | the open tab's thread                          | viewport, diff, inspector|
| (tuck to icons)  | plan, steps, questions                         | graph, PIE, content grid |
+------------------+------------------------------------------------+--------------------------+
| Ready | Cells 42/1,204 | PIE off | 2 collaborators | lighting-1 running | sidebar tucked: off |
+----------------------------------------------------------------------------------------------+
```

Starting sizes, saved per workspace in `layouts/<workspace>.ron`:

| Region | Expanded | Collapsed | Minimum |
|---|---|---|---|
| Sidebar | 280 px | 48 px icon rail | 220 px |
| Intent | 400 px | 0 px (tab strip remains) | 320 px |
| Results | the rest | cannot collapse | 640 px |
| Tab strip | 36 px, full width under the toolbar | stays visible | — |

`Ctrl+B` / `Cmd+B` toggles the sidebar, the same shortcut as the shadcn/ui sidebar. `Ctrl+\` toggles the intent body. `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle the working set. Camera bookmarks keep `Ctrl+1..9` from the world editor.

### What stays put when a pane hides

The tab strip and the toolbar stay. Tucking the sidebar gives width to results, which is the reason the 29 September post gives for top tabs. Hiding the intent body gives width to results while a person is flying the camera or dragging a gizmo. The open tab's status icon stays in the strip, so a run that starts needing input is visible without opening the thread.

Play controls stay in the toolbar on every workspace. The status bar stays: cooks, streaming, collaborators, and the agent that is running. Long work uses that bar and non-modal toasts, matching the editor shell. One search field (`Ctrl+P` / `Cmd+P`) covers commands, assets, entities, settings, docs, and a plain-language request. A plain-language query becomes a new intent tab after the person confirms the proposed command sequence.

## 3. Left sidebar

The sidebar is the tree and the history. It is organizational. It is not the list of live threads.

Icon rail, top to bottom:

| Icon | Expanded body | Source module |
|---|---|---|
| World | Outliner for the open level: hierarchy, folders, layers, lock and hide. Unloaded rows stay grey. | [world editor](../modules/editor/world-editor.md) |
| Content | Folder tree, collections, smart filters. The thumbnail grid opens in results. | editor shell content browser |
| Graphs | Open and recent graph assets, grouped by domain. | [graph tools](../modules/editor/graph-tools.md) |
| History | Closed intents and agent runs, newest first, with author and outcome. | [agent orchestration](../modules/ai-tooling/agent-orchestration.md) |
| Bookmarks | Pinned intents, world bookmarks, and saved cameras. | 26 September post (bookmarks icon); world-editor bookmarks |
| Problems | Validation, cook errors, budget violations, each with go-to and a fix command. | editor shell problems list |
| People | Collaborators and agents in this project, presence, locks. | [collaboration](../modules/editor/collaboration.md) |

The footer of the sidebar is the project and the user: project name, workspace preset, theme, and the kill switch for agent runs (`agents.paused`). Under that footer sits an info button. It is not a settings control. It opens the module map.

### Module map

The info button opens the module map in place of the intent and results panes. The sidebar stays, so the same button (or Esc) closes the map and brings the three panes back.

The map is a layered network, one band per layer in the [engine overview](../README.md). Tooling is the top band. Foundation is the bottom band. Each module from that overview is a node in its layer. An edge is a downward dependency named in the module specs: a crate may depend on lower layers, and on a same-layer peer only when the specs name that edge. Hovering a node brightens its edges and dims the rest. The nodes are not a table and they are not a force-directed graph.

Each node carries Phase 1 progress as a ring, with a legend on the map. An empty ring is not started, a partial ring is a stub, and a full ring is v1. The ring is the work that exists in the tree. The detail pane also shows the maturity the Phase 1 plan still calls for. Clicking a node opens that detail beside the map: what the module does, its layer, what it depends on, what depends on it, and its Phase 1 progress.

When a world tool is active (sculpt, foliage, spline, place), its options, the viewport, and the inspector are panels inside the results pane. The sidebar stays the tree. Brush size and strength also sit on the viewport HUD.

## 4. Middle intent

Intent is one live thread. The tab strip above is the working set of those threads. Each tab shows an icon, a short title, a color, and a status.

| | Ask | Task |
|---|---|---|
| Comes from | "chatgpt = new chat" on 26 September | "codex = new task" on 26 September |
| Writes | Nothing. Read-only scope. | `EditorWrite`, always staged |
| Use | Explain a selection, search, "why is this value this?" | A change that can land in the level, a graph, or code |
| Composer placeholder | "Ask about the selection" | "Describe the change" |

Status on every tab, from the 29 September line about seeing what is running, done, or needing input:

| Status | Meaning | Tab mark |
|---|---|---|
| Running | An agent step or a cook/preview is in flight | spinner, accent color |
| Done | The thread has a result ready to read or accept | check, neutral color |
| Needs input | The run is blocked on a question, a permission, or an approval gate | badge, warning color |

The color is the tab's identity color, chosen when the tab is created, and it does not change with status. Status is a separate mark so color-blind users are not relying on hue. Shape plus text matches the editor shell's accessibility rules.

Inside the open tab, top to bottom:

1. **Title and context chips.** Selection, asset, log line, problem, or "what I'm looking at". The chip sends ids. A viewport capture is attached only when the role asks for one.
2. **Transcript.** The person's messages and the agent's replies. Short. The transcript is not the place for a 2,000-line diff.
3. **Plan card**, for a Task. Numbered steps the person can edit before Run. Cost and crate write set when the planner has them. Buttons: Run, Edit plan, Cancel.
4. **Trace.** One row per step: tool name, one-line result, link that focuses the matching object in results. Running row stays at the bottom.
5. **Question card**, when status is Needs input. One question, the options, and a free-text field. Submitting returns the run to Running.
6. **Composer** pinned to the bottom of the pane.

Ask and Task are created from the toolbar pair or from the search field. Closing a tab parks it in History. It does not cancel a running Task; cancel is a button on the plan card.

An intent tab can be restored across sessions. Its id is stable. The layout file stores the open set and which tab is focused.

## 5. Right results

Results are what the open intent is about, and what the person is editing by hand. The 29 September post names preview, browser, and code view. In this studio those are:

| Result tab | Shows | When it is the default |
|---|---|---|
| Viewport | World or PIE view, gizmos, staged-entity highlight, tool HUD | A level is open |
| Inspector | Reflection-driven properties for the selection. Follows selection from the viewport, outliner, content grid, and graph nodes | An entity, asset, or node is selected |
| Content | Thumbnail grid for the folder selected in the sidebar | The person picked Content and no level is in front |
| Graph | `GraphEditorWidget` canvas | A graph asset is the selection |
| Diff | Before/after viewport, property diffs, graph diff, code diff, changelist | A Task has a staged group, or a review is open |
| Log | Structured `tracing` output | A problem or a cook is in the status bar |
| PIE clients | One view per local client | Play is active |

The viewport and the inspector split the results pane vertically by default (viewport on top, inspector below, inspector about 280 px). Diff replaces that split until the review is finished, with a toggle back to the live viewport. Graph results use the canvas as the main area and the node details where the inspector sits.

Preview worlds (material sphere, animation character, VFX stage, procgen ghosts) render in the viewport tab. They are results, not a second window.

Staged agent edits draw in the viewport with the existing "AI change" highlight (cyan in the editor shell's assistant flow) until the person accepts or rejects them. Ghost procgen entities stay in the preview world, not in `EditorWorld`.

## 6. How a person moves through it

1. **Launcher** (before the shell): recent projects, templates, sample projects, "Describe your game". That last action opens the shell on a Task tab whose first message is the description.
2. **Land in the workspace.** Sidebar shows the project tree. Intent shows the empty state for this workspace. Results show the default viewport or the template level.
3. **Direct edits** go through results and the sidebar: drag an asset from the content grid into the viewport, tune it in the inspector, undo. Each edit is an `EditorCommand` in a `Transaction`. No intent tab is required. If the intent pane is open it stays quiet.
4. **A request** is typed in the composer or the search field. Ask answers in the transcript and can focus a result. Task shows a plan card. Run starts the agent flow below.
5. **Play** snapshots the editor world and binds client views in results. The intent tab can stay open. PIE-only property edits stay marked in the inspector.
6. **Review** happens in the Diff result before anything is saved as the level. Section 9.
7. **Leave.** Auto-save and the transaction journal behave as the editor shell specifies. Open intent tabs restore next launch.

Workspaces change which sidebar icons and result tabs are visible. They do not change the three panes.

| Workspace | Sidebar emphasis | Default result |
|---|---|---|
| Level design | World, Content | Viewport + inspector |
| Art and lighting | Content, World | Viewport, lit mode |
| Animation | Graphs | Graph + animation preview |
| Gameplay and scripting | Graphs, Problems | Graph or code diff |
| Audio | Graphs | Graph + audio preview |
| Networking and playtest | Problems, People | PIE clients |
| Performance | Problems | Budget heatmap viewport |

## 7. How an agent moves through it

Agents do not get a private window. A run the person started in the editor is one Task tab. A run started from the CLI, an issue, or telemetry appears as a new Task tab in History, and in the working set if it needs this user.

| Step | Intent shows | Results show | Owner |
|---|---|---|---|
| Intake | The request text and context chips | The selection or asset the chips name | Editor shell turns the composer into a `TaskRequest` |
| Plan | Plan card: steps, write set, acceptance gates, cost | Nothing new yet | `mer_agents` planner. Human-required plans wait on an Approve button |
| Act | Trace rows as steps finish. Status Running | Staged highlights, ghost previews, captures the step produced | Implementer calls `editor.invoke` with `stage: true`, plus `world_editor.*` or `graph.*` |
| Blocked | Question card or permission prompt. Status Needs input | The object the question is about, focused | `ApprovalGate` or `agents.request_help` |
| Review | "Ready to review" with counts. Status Done | Diff tab: before/after, per-change accept, provenance | Editor shell staging group. See section 9 |
| Landed | One line: accepted, rejected, or partially accepted | Highlights clear. Accepted edits are ordinary undo history | `TransactionManager` commits or undoes the group |

Headless agents that never join this editor still use `meridian-headless` and the MCP session host. Their changelist shows up in the People and History sidebar entries when it shares the project. Presence in the viewport is drawn only for agents that joined the collaboration session.

The same `EditorCommand` path serves the GUI and the agent. The dispatcher tags `Author` with `ParticipantKind::Agent` and the run id.

## 8. Four sessions

### 8.1 Empty project

Just created from a template. No level has been saved over the template yet. Sidebar World says the template level name and "Drag an asset here or press `Shift+A` to add". Content shows the template folders. History is empty and says "Tasks you run will be listed here". Intent is an Ask tab, focused, with five example requests for the workspace (the editor shell's empty-assistant rule). Results show the template viewport, the inspector says "Nothing selected", and the content grid shows the template props. The status bar reads Ready. No modal tour. The first-run tutorial anchors to the composer, the viewport, and Play, as data-driven tutorial steps.

### 8.2 World-editing session

A designer is dressing a street. The intent body is hidden (`Ctrl+\`). The working set still shows their open Ask tab, idle. Sidebar stays on World. They press `P` and Place options open in the results pane beside the viewport. They search "lamp" (`Ctrl+P`), drag from the content grid in results into the viewport, and set the light color in the inspector. One undo step per drag. The outliner row appears under the street. They press `F` to frame it. They tuck the sidebar while scrubbing the gizmo so the viewport gains the 280 px. Play drops them in on the street. Stop returns to the same camera. This is editor-shell workflow W2, laid out in the three panes.

### 8.3 Agent run

The designer opens a Task and types: "Add a street market to Block_A with 12 stalls and evening lighting."

Intent shows the plan card:

1. Find stall assets.
2. Place 12 stalls along the sidewalk spline.
3. Add warm lights at 2700 K.

They press Run. The tab mark goes to Running. Trace advances. Results stay on the viewport: new entities highlight as they are staged, the camera frames Block_A on the first placement, and the inspector follows the latest stall if nothing else is selected. At step 2 the run asks which stall mesh. The tab mark goes to Needs input, including if the designer has tucked the intent pane. They pick a mesh. The run finishes at Done and opens the Diff result.

Every mutating call is a staged transaction in one group keyed by the run id. The world on disk does not contain the market yet.

### 8.4 Review before it lands

Diff fills the results pane.

```text
+-----------------------------------------------------------------------------+
| Market on Block_A · lighting-1 · staged · not saved                         |
| [Before] [After] [Split]     37 entities · 1 asset · 0 code files           |
|-----------------------------------------------------------------------------|
| Viewport, after: stalls and lights in the AI-change highlight               |
|-----------------------------------------------------------------------------|
| [x] 12 stalls placed along Spline_Sidewalk                                  |
| [x] 12 point lights, 2700 K                                                 |
| [ ] M_StallFabric created · licence: generated · [open graph]               |
|     Provenance: task, run, model, context-pack hash                         |
| [Accept selected]  [Accept all]  [Reject all]  [Explain]                    |
+-----------------------------------------------------------------------------+
```

Accept writes one undo step on the level document and clears the highlight. Reject undoes the group. Partial accept keeps the ticked rows and undoes the rest. The new material, if rejected, is not saved. If accepted, it is an asset transaction with provenance.

Code and gameplay scripts in the same group show a unified diff and the verification findings in the Diff tab. Accept hot-reloads through scripting. Protected-area changes (public API, `unsafe`, networking, a budget change) show an approval card in intent and stay staged until the named human approves. That gate is the orchestrator's `ApprovalGate`, computed from the diff, not from the agent's claim.

Bulk world operations that are not from an agent follow the same Diff tab when they pass the world editor's threshold (more than 100 entities or one cell): procgen bake, apply-to-prefab, bulk replace. The preview is the result. Confirm is the accept button.

PIE "keep changes" is a Diff of the play session against the editor snapshot. Those rows land only if ticked, as one transaction, which is the editor shell's existing stop flow.

## 9. Module map

| GUI piece | Crate | Existing API it binds to |
|---|---|---|
| Panes, tab strip, layouts, commands, undo, staging, Diff widget | `mer_editor` | `Panel`, `DockArea`, `EditorCommand`, `Transaction` (`staged`, `group`), `editor.stage.list`, `editor.stage.review` |
| Outliner, viewport, gizmos, tool options, region minimap | `mer_editor_world` | `Viewport`, `EditorTool::options`, `Outliner`, `world_editor.*` |
| Graph canvas, palette, graph diff | `mer_editor_graph` | `GraphEditorWidget`, `GraphDiff`, `graph.*` |
| Plan, trace, question, approval, provenance line | `mer_agents` | `Task`, `TaskPlan`, `AgentRun`, `ApprovalGate`, `ChangeProvenance`, `agents.*` |
| Tool calls behind the trace | `mer_engine_mcp` | `editor.invoke`, session audit ranges shown on the provenance line |
| Context chips that name a spec or symbol | `mer_knowledge` | Context pack hash on the provenance line; search hits in `Ctrl+P` |
| Findings inside Diff and Problems | `mer_verify` | `Finding` |
| People, locks, changelist rows inside Diff | `mer_collab` | `Presence`, `Changelist`, `ParticipantKind` |
| Thumbnail and preview pixels | `mer_renderer` | Editor overlay pass, preview worlds |

`DockArea` in the default workspace:

| Area | Pane |
|---|---|
| Left | Sidebar |
| Center | Intent |
| Right | Results, including the viewport |
| Bottom | Unused by the default workspace. A workspace preset may dock Log here. The assistant is Center, not Bottom |
| Floating | Detached PIE clients and the second monitor |

The editor shell's assistant panel is this intent pane. The Diff review UI named there is the results pane.

## 10. Roadmap

The shell exists in some form from P1. Later phases fill panes. Maturity names match [the roadmap](../roadmap/README.md) and the editor shell's v1/v2/v3.

| Phase | Game | What the three panes are that phase |
|---|---|---|
| P1 | *Two-Up* | Stub shell. Sidebar: project, log, problems. Intent: one Ask and one Task, plan card, accept/reject of a staged change. Results: inspector, cvar list, output log, a 2D ring preview. No outliner and no 3D viewport. Rings are data files. PIE can play the ring in results. Proves editor-shell workflow W4 in miniature: ask for a change to the toss, review it, ship it through the gates. |
| P2 | *Sky Pool Drop* | v1 shell. Sidebar gains World, Content, Graphs, History, Bookmarks. Results gain the 3D viewport, inspector, content grid, material and animation graphs, and tool options beside the viewport. Staging and before/after are required for content agents. Designers build the crane from this window. |
| P3 | *Night Shift* | Results gain multi-client PIE with a conditioner preset per client, and a net debug result tab. A Task can be "run two clients at 80 ms and report hit disagreements". Intent shows the bot finding; results show the client views. |
| P4 | *Scrub Derby* | Sidebar World understands the world index. Terrain, foliage, and spline options open in the results pane with the viewport and minimap. Procgen preview and bake use the Diff result before commit. Retained UI starts here (`mer_ui_core`), pane by pane, as the editor shell's v2. |
| P5 | *Aus Vegas* | Several Task tabs at once (multi-agent). Quest and dialogue graphs open as results, with palette, canvas, and preview inside that pane. People in the sidebar shows live collaborators and agents. City block tools open in the results pane the same way. Review lists group by intent so a district dressing run is one tab, not one row per prop. |
| P6 | *Open City Sessions* | Telemetry regressions arrive as Task tabs (status Needs input if a human must confirm live impact). Results can show a replay viewport and the gate report. Packaging and live-patch progress stay in the status bar and a result log, not a modal. |
| P7 | *Aus Vegas Online* | The sidebar is tucked by default; the tab strip is the way a person supervises many runs. Diff ranks structural deletes and code above prop moves. Voice and palette commands still create Ask and Task tabs. A remote session streams the results viewport. Usability target stays the editor shell's v3 bar. |

P1's editor is allowed to be one window with the three regions even while most panels are empty. Empty regions use the empty states in section 8.1 so the layout does not change shape when P2 fills it.

## 11. Decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| GUI-D1 | Three panes: sidebar, intent, results, plus a working-set tab strip | Matches the requested shell and the 29 September split between history, live threads, and the right panel | A bottom-docked assistant beside a classic outliner/viewport/inspector frame |
| GUI-D2 | Sidebar collapses to an icon rail; intent body can hide; the tab strip cannot | Horizontal space goes to results, while running / done / needs-input stay visible | Collapsing tabs into the sidebar |
| GUI-D3 | Ask and Task are different tab kinds | 26 September: new chat versus new task. Ask cannot stage writes | One composer that sometimes writes |
| GUI-D4 | The viewport docks in results (Right), not in Center | Center is the intent thread. The world is a result of that thread and of direct editing | Viewport as the center pane, assistant as a bottom tab |
| GUI-D5 | Tool options, the viewport, and the inspector are panels inside the results pane. Graph palette, canvas, and preview are too | The shell stays sidebar, intent, results | A second three-column frame in place of the shell |
| GUI-D6 | Staged work is reviewed in the Diff result before it is saved or hot-reloaded | Editor shell EDSHELL-D5, world editor WORLDED-D6, graph tools GRAPH-D7 | Applying agent edits as they stream |
| GUI-D7 | Structure from these notes; drawing through `PanelCtx` and `mer_renderer` | D8. The notes describe layout, not a web toolkit | Embedding shadcn/ui in the engine process |

## 12. Pictures inside the shell

- [World editor](../modules/editor/world-editor.md) tool mode: options, viewport, and inspector are panels inside results. Sidebar and intent stay in the shell.
- [Graph tools](../modules/editor/graph-tools.md) default layout: palette, canvas, and preview are panels inside results.
- [Agent orchestration](../modules/ai-tooling/agent-orchestration.md) calls the chat, plan, and run UI the intent pane. The diff is the results pane.
- [Collaboration](../modules/editor/collaboration.md) changelist picture is the inside of that Diff result, not another shell.
