# UI runtime (`euc_ui`)

| | |
|---|---|
| Created | 2026-10-14 |
| Author | Grok 4.7 Extra High |
| Drafted by | Claude Opus 5.5 (high) |
| Last updated | 2026-10-17 |
| Updated by | Claude Code |
| Review date | — |
| Reviewed by | — |
| Status | Draft |

| Field | Value |
|---|---|
| Group | gameplay |
| Layer | L4 Gameplay |
| Crate(s) | `euc_ui_core` (layout, text shaping, styling, reactive core; shared with the editor), `euc_ui` (game runtime: widgets, HUD, rendering feature, localisation, accessibility). `euc_ui` depends on `euc_ui_core`, a same-layer edge listed in `engine/layers.ron`'s peers (UI-03). `euc_loc_tools` (a tool, in no game: string folders read and cooked to `.mloc`, for `xtask loc-check` and `loc-cook`) depends on `euc_ui_core`, a same-layer edge listed there too (UI-34). |
| Depends on | [renderer](../rendering/renderer.md) (`RenderFeature`, `View`), [rhi](../rendering/rhi.md) (via renderer), [materials-shaders](../rendering/materials-shaders.md) (`MaterialDomain::Ui`), [input](input.md), core/* ([ecs](../core/ecs.md), [reflection](../core/reflection.md), [platform](../core/platform.md) text/IME events, [math](../core/math.md), [memory](../core/memory.md), [diagnostics](../core/diagnostics.md)), assets/* ([asset-database](../assets/asset-database.md), [asset-pipeline](../assets/asset-pipeline.md) font/atlas processors, [io-streaming](../assets/io-streaming.md)) |
| Used by | Game crates, [player-settings](player-settings.md) (its Settings screen is drawn with these widgets; a same-layer edge listed in `xtask`'s peers), [narrative-cinematics](narrative-cinematics.md) (subtitles, phone UI, choices), [scripting](scripting.md) (reads UI's `#[script_api]` items from the type registry; no crate edge), editor-shell (studio) (shares `euc_ui_core`), world-editor (studio) (UI designer viewport) |
| Phase first needed | P1 (stub), v1 by P2, v2 by P5, v3 by P7 |
| Status | Design |

## Implementation status

**Done.** A retained tree (`UiTree`) with generational ids, style sheets with type, class, id and state selectors joined by descendant (`.hud Text`) and child (`.hud > Text`) combinators, and variables (`StyleSheet`, `DEFAULT_THEME`); a change to an element's classes, id or state restyles the elements under it. Flex and grid layout through taffy. Text is shaped and rasterised with swash into a glyph atlas (`TextSystem`), with font fallback and word wrap. `font-family` and `font-weight` pick a font by its full name, the name it was added under or its family, with the nearest weight (`TextSystem::find_font`); the picked font is tried first and the rest of the chain is the fallback. `text-shadow` (offset, blur and colour) draws a soft shadow under every glyph of a run. Style inheritance (UI-05): colour, accent colour, font size, family and weight, text shadow and text alignment come from the parent's computed style unless a rule sets them, and `inherit` takes any property from the parent. Restyle runs parents before children and reaches a child only when an inherited property of its parent changed (or any property, where the child uses `inherit`), so a change stays inside its subtree; a parent's transition does not restyle its children each frame. A length (sizes, edges, gap, radius, border and stroke widths, positions, shadow lengths) may be given in `em`: the element's font size times the number, or the parent's in `font-size`; `rem` and viewport units are not supported. `box-shadow` (offset, blur, spread and colour; no inset shadows or lists) draws a `DrawCmd::BoxShadow` under the box's background, blurred as CSS blurs it: the rounded box under a Gaussian with a standard deviation of half the blur, exact along one axis and integrated in four fixed samples along the other (Evan Wallace's method), with the same f32 code and polynomial `erf` on the CPU canvas and the GPU. Unlike CSS, the shadow is not cut out under the box, so a see-through background shows a little of it; spread rounds a sharp corner by the spread, where CSS keeps it sharp; and the shadow's colour defaults to black, not `currentColor`. The default theme sets the text colour and size on `Screen` (`--fg`, 18), so text takes them from its ancestors unless a rule sets them (text placed outside any screen gets the plain defaults, white at 16); widgets that draw in a fixed colour (`Crosshair`, `DamageIndicator`, the meters, `TextField` and others) set white and 16 themselves. During a transition, children inherit the transition's end value, not the animated one; `inherit` given through a variable does not restyle children when the parent changes; and `alert-color` is not inherited. The engine font is Ubuntu Light under `engine/content/fonts/`. Widgets: text, button, toggle, slider, choice (carousel), list with clipping and scroll, panel, progress bar, image and a dead-zone view (`StickView`). Signals, memos and effects (`ReactiveCx`) bind widget properties; a change runs only the bindings that read it and repaints only their nodes. Spatial controller navigation with explicit overrides, tab order, pointer hover, press and drag, and a screen stack with HUD, menu and modal layers, back and focus restore. The menu input context (`menu_context`, `UiInputBridge`) consumes everything below it and repeats navigation while held. String tables keyed by `LocKey` with arguments, locale switching and missing-key reports. `ui.locale` and `ui.scale` are read by key (`UiSettings`). A frame produces a `DrawList` of boxes, rounded boxes, circles, arcs with round ends, images, glyph quads with atlas UVs, glyph shadows (a tent blur of the glyph's atlas coverage) and clip rectangles. `UiFeature` draws it on the GPU at the renderer's `Ui` insertion point, after post-processing, at output resolution and in the output's colour space. It draws instanced quads from one instance buffer that is rebuilt only when the list changes: signed-distance boxes and discs with the same one pixel of anti-aliasing as `Canvas`, glyphs from the coverage atlas, images from the image store, and clip rectangles tested per pixel. A game hands it each frame with `UiFrameHandle::submit`, which copies only the atlas pages and images that changed; each is uploaded only when it changes. `UiRenderer::render` draws a tree into a swapchain image without the 3D renderer. On lavapipe the GPU image matches `Canvas` within one level per channel at every pixel (two with glyph shadows and arcs), and `Canvas` stays the reference. HUD widgets: `Prompt` (the bound control in a key cap and the action, following rebinds through `control_label`), `Meter` (switches to `alert-color` below a threshold), `RingMeter` (the same meter as a ring filled clockwise from 12 o'clock over a track, its band `stroke-width` wide), `Toast` with `ToastFeed` (fades in, holds and fades out on a timer), `Subtitle` (speaker line and text) and `Compass` (heading, marks and a target clamped to the edges). All bind to signals. `ui.subtitles.enabled`, `size`, `background`, `speaker_names` and `speaker_colors` are read by key (`SubtitleSettings`). The layout debug view outlines every box. An accessibility tree lists roles, names, values and focus.
**Done (HUD pointer input, UI-21, done).** With no menu or modal open, the enabled focusable widgets of every HUD screen take the pointer (hover, press, release to activate, sliders' drag) and never focus or navigation; a menu or modal still takes everything while open. `UiInputBridge::sync` keeps a pointer context (`POINTER_CONTEXT`, `ui.pointer`, priority 99, `ConsumePolicy::None`) pushed that binds `UI_POINT` to the left mouse button, so the pointer reads whether or not the menu context is pushed and the game's own actions on that button still fire. `UiTree::widget_under(x, y)` names the front-most widget the pointer would press and `UiTree::pointer_over(x, y)` is true over one or while a menu or modal is open, so a game can keep a UI click off the world.

**Done (UI materials, MAT-18, done).** `DrawCmd::Material { rect, material, uv, tint }` draws a quad with a Ui-domain material from `euc_materials`, in its place in the draw list and clipped like any other. Behind `euc_ui`'s `materials` feature (off by default: a 2D client links no material system), `UiRenderer::set_materials` and `UiFeature::with_materials` hand the renderer the material runtime; a run of one material's quads is its own batch, drawn with the material's pipeline, which shares the UI's groups 0 to 2 (`layout_descs`, `instance_layout`, the contract in `euc_materials::ui`). A material still compiling draws nothing. Without the feature or a runtime, and in the CPU rasteriser, a material quad draws its tint.
**Built (the UI on WebGL2, RHI-34, review).** On a device without shader depth loads (`DeviceCaps::shader_depth_loads`, false on GL, so WebGL2), world-anchored UI is not occluded by the scene: the quads shader is built without its scene-depth `textureLoad`, which naga's GLSL cannot express and which made `euc_ui.quads` fail to compile on WebGL2 since UI-06. The bind group layouts are the same, since UI materials share them, and a GL device draws no 3D scene to occlude against.

**Done (mission HUD, phase 3).** A `Line` draw command (a stroke with round ends) in the draw list, the CPU rasteriser and the GPU shader, matched on lavapipe. `Crosshair` with `CrosshairStyle` (gap, arm length, thickness, dot, outline and colour, read from the new `ui.crosshair.*` settings) and a `spread` property for weapon bloom. `HitMarker` with `HitMarkerFeed` (four diagonal strokes, fading; a kill is longer and in `alert-color`). `DamageIndicator` with `DamageFeed`: arcs around the centre that keep the source's world bearing, so they turn with the player, merge hits from nearly the same direction and fade. `KillFeed` with `KillFeedModel` (killer, weapon in `accent-color`, victim; the local player's rows highlighted; newest at the bottom; rows hold, fade and are capped). `ObjectiveTracker` (a box per objective, filled when done or failed, a count such as `1/3`, done rows dimmed). `Minimap` over a map texture placed in the world by `MapFrame`: the window around the player, cropped to the image, markers as dots, squares, arrows or icons (objectives clamp to the edge), and the player's arrow. `project_markers` places `WorldMarker`s through the game's projection callback: waypoints always show, clamped to the edge with an arrow when off screen or behind; nameplates show only on screen and in range, fade with distance, are capped at `ui.nameplates.max` nearest first and move up out of each other's way; `WorldMarkers` draws them (rings with the distance, labels and health bars). Lists reach the widgets as one `PropValue::Hud` value. Tests draw each widget and a whole mission HUD frame on the CPU canvas.

**Done (menu cursor).** `MenuCursor` is a toolkit-free selection for lists and grids: directions move it, it stops or wraps at the edges, handles a short last row, and keeps a scrolling window of rows in view, with `more_above` and `more_below` for scroll arrows. Games that draw their own menus (on the pixel canvas) keep one per menu.

**Done (golden captures and agent tools, UI-04).** `sample_menu` and `sample_hud` build a main menu (title, three buttons and a toggle with `#id`s) and a HUD (prompt, meter, compass, status line) from the engine's own widgets and font. `tests/goldens.rs` draws each on the GPU, checks it against the CPU canvas on any adapter, and on a software driver against its PNG in `tests/goldens/` (2 levels per channel; `EUC_UI_BLESS=1` rewrites them). `UiDriver` holds a tree with an `ActionMap` and the `UiInputBridge`: `press` sends a key down and up through the menu context, so a test or an agent moves focus and activates widgets by the bindings a keyboard uses; `dump`, `focus` and `text` read and focus by selector. The `ui_*` agent tools (below) drive the sample screens with it.

**Done (bitmap fonts, UI-01).** `TextSystem::add_bitmap_font(name, BitmapFontDesc, image)` adds a font drawn from a grid of fixed-size glyphs in an RGBA8 image (ink is the alpha): cells run from `first_char` row by row, and `map` sends other characters to other cells. `font-family` picks it by the name it was added under, so a game loads its font at run time and a style sheet such as `* { font-family: pixel; }` puts the Settings screen in it. It draws at the whole multiple of its glyph height nearest the font size (at least 1x), every glyph on a whole pixel; a missing character leaves a blank cell and is reported, and a bitmap font is never a fallback for other fonts. Its atlas entries are the cells scaled up by whole texels (nearest), so each draws one atlas texel per pixel and the GPU matches `Canvas` exactly. Cells and advances come from `euc_math::GlyphGrid`, which the renderer's canvas `BitmapFont` also lays out with. `sample_bitmap_font` generates an 8x8 font for tests, so no font from a pack is committed.

**Done (the `euc_ui_core` split, UI-03).** `euc_ui_core` holds the tree, signals, layout, style sheets, text (vector and bitmap fonts with the glyph atlas), string tables, the draw list with the CPU `Canvas`, and the `Widget` trait with its contexts, properties and the containers (`Panel`, `Screen`, `List`). It depends on `euc_input`, `euc_math`, `euc_reflect`, swash and taffy, and not on the renderer or RHI. `euc_ui` keeps the standard leaf widgets, the HUD and mission HUD widgets, the input bridge and driver, the GPU pass and the samples, and re-exports every core item, so games change nothing. Two things sit in the core for now because `PropValue` names them: the mission HUD's list data (`HudData` and its rows, in `hud_data`) and `euc_input::StickPreview`. The `ui.*` settings stay with `euc_ui`'s `UiSettings`.

**Done (text input and IME, UI-02).** `TextField` is one line of editable text with a caret, a selection (Shift with the caret keys), the IME's composition drawn underlined at the caret with its cursor, a character limit and a placeholder. The tree sends it `UiEvent::Text` edits (`TextEdit::Insert`, `Preedit` and `Key` with an `EditKey`) from `UiFrameInput::text` while it has focus, and keeps a clipboard of its own (`clipboard`, `set_clipboard`) that copy, cut and paste use, for the app to sync with the OS once platform has one. `TextInput` turns the platform's `Char`, IME and key events into those edits, with Ctrl+A, C, X and V as shortcuts. A frame with text edits does not also take left, right or accept, since they came from the same keys; up and down, and a controller's D-pad and accept, still leave or submit the field. `UiTree::text_input_area` is the focused field's box for `euc_platform::set_text_input`. `NameEntry` stays as the grid entry for screens a controller alone drives. There is no Cmd key (macOS shortcuts), word-wise movement, multi-line field or pointer placement of the caret yet.

**Done (transitions and HDR output, UI-08).** A style can list `transition: <property> <duration> [easing] [delay]`, comma-separated, for `opacity`, `transform`, `color`, `background`, `border-color`, `accent-color` or `all`, with `linear`, `ease-in`, `ease-out` and `ease` (`ease-in-out`) curves and times in `ms` or `s`. When a restyle changes such a property (a state, class or inline change), the painted value eases from what was drawn to the new one; layout, hit testing and `UiTree::style` see the new style at once, and `UiTree::shown_style` gives the painted one. A change mid-flight starts from the drawn value. `UiTree::advance(dt)` runs once a frame (`Client::update_ui` calls it unless the game did, UI-42); `animating()` says whether anything is still moving. A node's first style never transitions. `transform: translate(x, y) scale(s)` moves and scales an element and everything under it at draw time (`Placement`, about the box's centre, translation in UI pixels), without changing layout. `ui.reduced_motion` (`UiSettings`, `UiTree::set_reduced_motion`) makes changes take effect at once and ends running transitions. Each screen layer (world, HUD, menu, modal) has its own draw list and revision (`UiTree::layer_list`), and `UiRenderer` keeps an instance buffer per layer, so a HUD change leaves the menu's instances alone (`UiRenderStats::layer_rebuilds`). An atlas page remembers the boxes written to it lately, and `UiFrameHandle` sends only the box that changed since the renderer last looked (`page_upload_bytes`); a new page, or one the renderer is too far behind on, goes whole. The renderer passes `paper_white_nits` in `PrepareContext` and `BuildContext`: `r.post.paper_white` on a float (scRGB) output, `None` on SDR. `UiFeature` hands it to `UiRenderer::set_paper_white`, which draws the UI's white at paper white over 80 nits (`white_level`); `sample_hud_on_an_hdr_target_is_scaled_to_paper_white` checks that every pixel of the HUD on an `Rgba16Float` target at 200 nits is 2.5 times the 80-nit frame, against a golden of that frame (`sample_hud_hdr.png`). There is no rotation or skew, no transition on layout properties (width, padding), and no HDR10 (PQ) output, which waits for post's HDR output.

**Done (world markers and the rotating minimap, UI-06).** `Minimap::rotating()` turns the map so the player's heading is up (markers, marker arrows and the map turn together; the player's arrow points up), and `round()` makes it a disc with a round frame, markers clamping to its rim; both are also the `rotate` and `round` properties. The map is a `DrawCmd::TurnedImage`: an image turned about a pivot with an optional disc mask, drawn the same by `Canvas` and the GPU shader. `rotated_minimap_keeps_markers_aligned` checks at four headings that a marker's dot sits on the map texel for its world point, and `rotated_round_minimap_matches_its_golden` checks the GPU against the canvas and `rotated_minimap.png`. Nameplates follow the spec's World-space UI section: screen-space quads after the 3D pass with a one-tap occlusion test. A new `ScreenLayer::World` (under the HUD, never focused) holds them in a second draw list. `project_markers_measured` declutters each plate by the box `nameplate_size` measures for its label and health bar (`project_markers` keeps the fixed `plate` box), still capped by `ui.nameplates.max`, and gives each nameplate an `Occluder` (its projected point and depth). `WorldMarkers` wraps each plate's commands in `DrawCmd::Occlude`. `UiFeature` draws the world layer as its own pass (`ui.world`) right after post's output, binding `gbuffer.depth` and the view's projection terms. The shader reads the scene's reverse-Z depth once at each run's anchor, scaled to the depth texture's size, and drops the run's quads when the scene is nearer. `UiDraw::record_occluded` does the same outside the renderer. `nameplates_behind_the_scene_are_hidden_by_one_depth_tap` draws a plate in front of a depth-cleared wall and one behind it. Instances are now 112 bytes (an occluder per quad) and the globals 32. The Open question on one list or two stays open; this build uses two.

**Done (agent surface in this crate, UI-14).** The `ui_*` tools (`ui_open`, `ui_dump`, `ui_focus`, `ui_press`, `ui_text`) live in `UiSurface` behind the `tools` feature, over `euc_agent_surface` without `host`, and `euc_engine_mcp` only registers it. Names, schemas and versions are unchanged, and a build without `tools` links none of it.

**Done (templates and ECS bindings, UI-07).** `UiTemplate` is the `.mui` document: RON, versioned (`TEMPLATE_VERSION`), a tree of nodes that each name a widget type, an optional `#id`, classes, constant properties (`Key`, `Raw`, `Bool`, `Float`, `Int`, `Color`, or a `Prop` the caller passes) and bindings. The asset pipeline lists `.mui` as a RON format (`AssetFormat::UiTemplate`). `from_ron` checks the version, at most 4,096 nodes and 32 levels, and every binding path's syntax; a random, truncated or mangled document is an error, never a panic. A binding names a widget property and a source: a component on an entity the caller names (`Component(entity: "pawn", path: "Weapon.ammo")`) or a resource (`Resource(path: "Match.paused")`), with an optional `kind` (`Float`, `Int`, `Bool`, `Text`) and an optional `over` path that makes `value / over` for bars. `UiTemplate::check` types the bindings against the world's reflected components and resources (`World::reflected_info`, the new `reflected_resource_info`): an unknown type or field is `UiError::Template`, and a field whose declared type cannot make the kind is `UiError::BindingType`; fields under a nested type are checked when read. `instantiate` builds the tree under a parent through a `WidgetFactory` (the containers and the standard and HUD widgets, made empty; a game registers its own) and returns the root with a `UiBindings` table; a missing widget type, entity or prop is an error and leaves nothing in the tree. `UiBindings::extract(world, tree, cx)` walks the flat table of `(entity, component, field path, node, property)` rows: a component row is read only when `World::value_changed` (the component's change tick, by name) says it was written since the last extract, and resource rows (resources carry no ticks) are read every time. Each value goes into the row's `Signal<PropValue>`, which drives a tree binding, so the next `UiTree::update` reruns only the bindings whose values changed (`binding_updates_on_component_change`). `set_entity` points the rows at another entity, such as a respawned pawn. Entities are named slots the game fills, not the spec's `EntityRef` (`LocalPlayerPawn` and the rest wait for player slots); parts, lists and conditions came with UI-44 (below); there is no cooked binary form, and a property name a widget does not read is ignored, since widgets do not declare their properties.

**Done (session browser and lobby, UI-09, done).** `SessionBrowser` is a model the game client feeds: session rows under an opaque key, the party's members with leader, ready and presence, and a status. It filters (search, mode, region, hide full, ping ceiling), sorts in an order that never depends on arrival order, keeps the selection on its session through a refresh, and hands back what the player asked for as a `BrowserCommand` (refresh, join, create, set ready, leave party, back); a join goes out once and never for a full session. `SessionBrowserScreen` draws it on a menu screen with the engine's widgets, styled through `BrowserStyle`'s class names, with English text in `BROWSER_STRINGS`. The UI makes no online call and has no online dependency; `euc_client` converts online services' `Session`, `Party` and `Presence` (`session_row`, `lobby_members`). Tests: the model on data a fake client hands over, the screen through the input bridge, a GPU golden, and a round trip through `FakeOnline` in `euc_client`.

**Done (AltGr text, UI-15, done).** AltGr characters (Ctrl+Alt on Windows) type into text fields instead of being taken as shortcuts.

**Built (held input clears on focus loss, UI-17, done).** When the window loses focus, the platform's `RawInput` releases every key and mouse button still down, so a release that went to another app (Alt-Tab) does not leave a modifier, a movement key or a button stuck: back in the window, Ctrl+A, C, X and V work in a text field at once. Every winit platform sends a focus event, so no frame-based fallback is kept.

**Done (party cue and leader label, UI-16, done).** The session browser marks the party's row in text, and the leader keeps the "Leader" label when ready.

**Done (distance-field glyphs, UI-10, done).** Text at or above `ui.msdf.min_px` (font size times the UI scale, 24 px by default; the setting is live) is drawn from distance fields, as is any text whose style says `text-rendering: geometricPrecision` (inherited; `optimizeLegibility` and `optimizeSpeed` keep hinted bitmaps at any size; bitmap fonts never use fields). A glyph's field is an MTSDF made once from its swash outline at a 48 px em with 12 texels of distance range, in the engine and with no new crate (`euc_ui_core::field`): edge colouring by corners, per-channel pseudo-distances and the true distance in alpha, the outline of the fill where contours overlap or cross themselves (Ubuntu's `&` and `@` do), a sign check against the non-zero fill, and clash correction; only `+ - * /` and `sqrt` in `f64`, so the bytes do not depend on the platform or the order glyphs are made in. Fields live on RGBA8 atlas pages beside the R8 coverage pages and are uploaded the same way. `DrawCmd::FieldGlyph` is read bilinearly by hand (four loads, the same `f32` order) on the canvas and in `ui.wgsl`, the median giving the outline with one pixel of anti-aliasing at the drawn scale, so it stays sharp under `transform: scale()` and any UI scale; on lavapipe the GPU matches the canvas within two levels. A field glyph keeps its fractional pen position. Its text shadow reads the true distance under a Gaussian edge of half the blur (as box shadows), reaching at most six field texels past the outline. Against swash's unhinted coverage the mean error is about 0.02 at 24 px and under 0.01 at 96 px and up. `TextSystem::prepare_fields` makes a string's fields ahead of time; a field takes about 0.4 ms in a release build here, over the 60 µs `bench_msdf` budget, and is made on the thread that paints.

**Built (distance fields off the painting thread, UI-18, done).** With a job pool (`UiTree::set_field_jobs`; `euc_client::Client::update_ui` hands the tree the client's pool), a glyph's field is made on a kernel job (`FIELD_JOB`): the painting thread takes the glyph's outline (a few µs) and never waits. A text run whose fields are not all ready draws from hinted bitmaps at the drawn size, shadows included; `UiTree::update` lands finished fields before painting, in the order they were asked for, and repaints the runs that waited, so a run swaps from bitmaps to fields in one frame, every glyph at once (each moves by under half a pixel, from a whole-pixel pen to its fractional one). `UiTree::wait_fields` waits for every pending field, after which a frame is the one a tree without jobs draws (the canvas images are equal); a pool without workers makes fields where they are asked for, and so does a tree without a pool. With `ui.msdf.prewarm` (live, on by default) and a pool, each font's printable ASCII fields are made on background jobs as it loads. The atlas keeps four pages of each kind and, when a kind is full, empties its least recently used page (a page is used when a glyph on it is looked up or placed, or a frame draws from it); only that page's glyphs are made again, the renderer re-uploads that page alone, and the tree repaints once (`GlyphAtlas::epoch`). The generator does about 2.45 times fewer instructions a glyph with the same bytes (pinned by a hash of the engine font's printable ASCII fields): edges gathered per 4-texel cell nearest first with an early stop, each edge's terms worked out once, only the minima of the distance's cubic solved from the chord's crossing, no allocation in the fill test. `bench_msdf` measures about 0.33 ms a glyph in a release build here (0.55 ms before), still over the 60 µs target and the 150 µs limit; the first frame of a 13-glyph 24 px title costs about 0.5 ms with a pool against about 5 ms without. `K` and `N` of the engine font have no field (their outlines look suspect to the generator) and draw from bitmaps at every size.

**Done (fields for every glyph, a cheaper generator, UI-19, done; the hard limit moved to UI-27).** Every printable ASCII glyph of the engine font has a field. `K` and `N` had none since UI-10: one texel each, at a notch or spike thinner than a texel, lay within 0.35 texels of an edge with no change of fill among its eight neighbours, which the generator reads as an edge inside the fill (`Field::suspect`). Where no neighbour shows the change, the fill on either side of the nearest point of the nearest edge now decides. The other 92 glyphs keep their bytes (the pinned hash is unchanged, with `K` and `N` pinned beside it), and no golden moves. The generator does 19% fewer instructions a glyph (2.43 M to 1.98 M under `xtask instr`, which now counts `bench_msdf`), with the same arithmetic for every value it keeps: chord-aligned boxes as a tighter cull, candidates in the order of the tighter of their two boxes, fill tests that read only their row's edges and skip edges wholly to one side, fill rows in one sweep, the clash test on sign masks, a quadratic's endpoint parameter and sign worked out only for the winner, and `f64::max` without its NaN handling. `bench_msdf` measures about 0.22 ms a glyph here (0.25 ms before on the same container, same session), still over the 60 µs target and the 150 µs limit: the distance pass is three quarters of the time, at about 1,400 instructions a texel, most of it bookkeeping around about two exact distances a texel that the design needs. `*` had two small holes where its arms meet, at 96 px and up (the legacy clash pass misses them; UI-20 mends them). A later round kept every byte and made `bench_msdf` about 8% faster here (about 290 to 272 µs a glyph): the distance pass works a cell at a time, edge by edge, with a bitmask box cull, the cubic's per-edge terms worked out once, and the first Newton steps without branches; still over the limit.

**Done (no holes where contours meet, UI-20, done).** Where a glyph's arms meet at a stretch of fill under two texels across, a channel can carry an edge's pseudo-distance from beyond its end across the fill, and between two texels that each read right the median of the interpolated channels dips to the wrong side: the two holes of `*`, 0.62 texels deep. After the clash pass, the generator looks at the field as drawn in every quad of texels that share a side but have no two channels on it at all four corners (about nine a glyph): where a point on the quad's side reads the other more than an eighth of a texel from every edge, on a grid of eight a texel side, it moves the one corner channel (one on the other side from its texel's median, part or all the way to it) that most lowers the deepest such point around that texel. A field with no such point is untouched, so only `*` changes; the other 93 glyphs keep their bytes and no golden moves. `*` now draws within the sample's bounds at every size (worst 0.52 at 96 px, 0.50 at 200 px), and stars of narrow spokes, overlapping spokes and crossing bars built in the tests are mended. The generator does 4.3% more instructions a glyph (1.98 M to 2.06 M); `bench_msdf` moved within the container's noise. Quads that straddle the outline, pinholes finer than an eighth of a texel, and spokes under about 1.5 texels across are not all mended.

**Built (a bundled monospace font, UI-22, done).** `engine/content/fonts/` holds JetBrains Mono Regular 2.304 (OFL-1.1) with `OFL.txt` beside it. `TextSystem` reads each vector font's fixed-pitch flag (`is_monospace`), and `font-family: monospace` picks the first monospaced font in the chain (the nearest weight of its family); with none it is skipped as before. The default theme's `.mono` class sets it, and text under it inherits it. `euc_ui`'s `mono-font` feature, off by default, builds the font in (`MONO_FONT`, `MONO_FONT_LICENCE`, `add_mono_font`), so a game without it carries none of its 260 KiB. Its licence ships in every package that links `euc_ui`, through `engine/licence_texts/ported.ron` (PKG-25).

**Built (drawn touch controls, UI-23, done).** `TouchOverlay` paints `euc_input`'s `TouchView` (through `PropValue::Hud(HudData::Touch)`) while it is shown: stick base rings and knobs, button discs with labels from `TouchButtonLook`, pressed and held in the accent colour, and for an aiming button its reach and where it points. `TurnPhoneIcon` draws a phone and a quarter turn. `TouchUi` puts both on a HUD screen of its own with a `.touch-turn` prompt (`touch.turn_phone` in `TOUCH_STRINGS`), shown while the game plays in landscape and `turn_to_landscape` says the window is upright, which hides the controls. `thumb_layout(ThumbLayout, width, height)` lays out a stick over the left half and up to eight buttons on arcs round the bottom right corner. The client does not draw them itself; a game calls `TouchUi::update` with `Input::touch_view()` each frame.

**Built (touch controls, UI-24 to UI-26, done).** `TouchUi::set_buttons` relabels the buttons in place through the overlay's `buttons` property (`HudData::TouchButtons`; `TouchButtonLook` now lives in `euc_ui_core`, re-exported by `euc_ui`), and the overlay skips a button whose view is `hidden` (INPUT-20). The prompt shows only while the view is `shown` (touch in use) or `TouchUi::force_prompt` is set. The rings' width is the overlay's `stroke-width` (default 2, times the scale). A game that needs no UI tree can paint the same controls into its 2D canvas with `euc_client::TouchCanvas` (KERN-48).

**Built (accessibility tree, UI-12, review).** Ruling: reviews/ui12-ruling.md. The tree's plain data lives in `euc_platform::a11y` (`A11yRole`, now with `Window`, and `AccessibilityNode` moved there and re-exported at their old paths; `A11yNodeId`, `A11yRect`, `A11yRange`, `A11yLive`, `A11yActions`, `A11yAction`, `A11yRequest`, `A11yUpdate`), so `euc_ui_core` depends on `euc_platform` directly. `UiTree::accessibility_tree` (it replaces `accessibility()`) builds the whole tree: the root is the tree's root with role `Window`, its children the visible screens (HUD screens, the top menu and every modal, never the `World` layer), parents before children in reading order. `display: none` and `UiTree::set_a11y_hidden` subtrees are left out, and so is decoration: a non-focusable image or group with no label, no value and nothing included under it (the crosshair, hit markers, damage arcs). Ids are `(generation << 32) | slot` (`UiTree::a11y_id`, `a11y_node`), so an id holds for a node's life and a reused slot gets a new one. A node carries its role, its name (`LocKey`) and label resolved through the tree's strings (pseudo-locale included), value, range (`Widget::range`: `Slider`, `ProgressBar`, `Meter`, `RingMeter`), checked, disabled, modal (a screen on the Modal layer), live (`Widget::live`: `Toast` and `Subtitle` are polite), bounds in the window's pixels, actions and children; focus and the locale's language are on the update. Actions: focus and scroll-into-view for focus candidates, activate for what the pointer reaches (the focus scope, or the HUD per UI-21), increment and decrement for sliders and choices, set-value where there is a range. `UiTree::set_a11y_label` names a node over its widget's label and `.mui` templates take an optional `a11y: Some((label: Some(Key(..)), hidden: true))` (`TemplateA11y`; the format version is unchanged). `A11yTracker` sends the whole tree first and after `reset`, then only the nodes that changed (a parent whose children changed is a changed node; removed nodes drop out of their parent), and `None` when nothing did; it builds nothing while `UiTree::a11y_revision` holds (a frame that repaints, lays out or moves focus, a strings revision, a `set_a11y_*` or `set_disabled` call raises it). A screen reader's requests arrive in `UiFrameInput::a11y` and are applied before text, back, navigation, accept and pointer: focus, activate (focusing as a click does), adjust, set-value (the new `UiEvent::SetValue`, which `Slider` clamps and snaps to its step) and scroll-into-view, each making the `UiCommand` the same key or click makes; a stale id, a hidden, covered or disabled node, or one without the action is ignored. `UiDriver::a11y` replays one. `a11y_audit` lists unnamed controls and meaningful images (`MissingName`), focusable nodes with no area (`EmptyBounds`) and sliders, choices and progress bars without a value (`MissingValue`); the sample menu and HUD audit clean (the sample HUD's meter and compass are named). The OS bridge is `euc_platform::a11y::ScreenReaderBridge` over AccessKit on Windows and macOS (platform spec); `euc_client` opens its window hidden, makes the bridge and shows the window when `ui.screen_reader` (new, live, on by default, at the next start) is on, passes it every window event, takes its requests into each `update_ui` frame and sends `A11yTracker` updates only while a screen reader is connected, so with none the UI does no accessibility work. The bridge mirrors the one tree `update_ui` is given; a game with several screen-space trees is not covered.

**Done (messages and locales, UI-11, done).** Ruling: reviews/ui11-ruling.md. Strings are MessageFormat 2 messages in the engine's subset (`euc_ui_core::loc::mf2`, an in-house parser and evaluator), parsed when a table is built so formatting never parses: `{$var}`, `{$var :number}`, `{$var :integer}`, `{$var :string}`, `{|literal|}`, the escapes `\{ \} \| \\`, `.input` declarations and `.match` over one or more selectors (exact number keys beat plural categories; one all-`*` variant is required). `:number` and `:integer` take `select` (`plural`, `ordinal`, `exact`), the fraction-digit bounds and `useGrouping` (`auto`, `never`). `.local`, markup, attributes, other functions and the old `{name}` placeholder are errors (`LocError`, `UiError::Loc`), never text. Plural categories and locale digits, separators and grouping come from ICU4X's compiled CLDR data (`icu_plurals`, `icu_decimal`, `icu_locale`), used only by `euc_ui_core` and kept out of its API (`PluralCategory` is the engine's). A placeholder with no function formats as before. A missing argument draws `{$name}` and is reported. A table value is a message or an entry with `comment`, `max_chars` and `context` (`StringEntry`); a game keeps `strings/<locale>/<feature>.ron`. Locale tags are normalised (`pt_br` is `pt-BR`), a locale with no table reads its CLDR parents' (`fr-CA` reads `fr`), and a key served from the fallback (source) table while another locale is current is drawn and reported missing. `PseudoLoc::Expanded` accents only a message's literal text, never argument values, and `ui.pseudo_loc` is live (`off`, `expanded`; `rtl` waits for UI-32). `lint_tables` finds missing, stale and unparsable keys, unknown variables, bad tags, plural categories left to `*` and text over `max_chars`; `xtask loc-check` runs it over a game's `strings/` folder and code, and `check-deps` over the engine's fixture tables. `bench_locale_switch` measures a cold switch on a 500-widget menu, table parse included: about 1.8 ms in a release build here, against the 100 ms target. The engine's own tables (session browser, Settings screen, touch prompt and the sample menu, whose text now comes from `SAMPLE_MENU_STRINGS`) are valid messages. Not yet: BiDi, script itemisation and line breaking (UI-32), right-to-left layout (UI-33), cooked `.mloc` tables and translator formats (UI-34), dates, times and money (UI-37).

**Built (localisation audit and agent tools, UI-35, review).** `UiTree::loc_audit(locale)` lists what a player of a locale would see wrong on the visible screens: keys the locale and its CLDR parents lack (`MissingKey`: screen-reader names and a choice's other options too), texts bigger than the box their widget gives them (`Overflow`, with both sizes; wrapped text by height, a one-line label by width, and a slider's or choice's label that runs into its control), and characters no font in the chain has (`MissingGlyphs`). It lays the screens out in that locale, records what each widget formats and paints instead of drawing it, and puts the tree back: the locale, the layout, `take_missing` and the glyph atlas do not change. Text a player types is not checked for overflow, nor is a child that sticks out of its parent. With `ui.pseudo_loc` on it checks the pseudo-locale, which finds tight labels before a translation exists. The `ui_loc_audit` and `ui_set_locale` tools run it, and a timed locale switch, on the open sample screen. A locale switch now also measures every text again: since UI-11 it relabelled widgets at the old text's size, which is why `bench_locale_switch` now reads 10 to 13 ms here and not the 1.8 ms above.

**Built (the system's language, UI-36, review).** With `ui.locale` empty, `UiSettings::apply` asks `euc_platform::preferred_locales` for the player's languages (Windows display languages, macOS preferred languages, the Linux language variables, a browser's `navigator.languages`) and sets the first that a loaded table serves, or the fallback table when none does. `match_locale(preferred, tables)` is the choice as a pure function: a preferred tag matches a table through the same CLDR parents as `Strings::set_locale`, the player's order decides, and the preferred tag itself becomes the locale, so `en-GB` over an `en` table keeps British number formats. A preferred tag with no such table takes another region's of the same language and likely script, under that table's tag (`pt-PT` takes `pt-BR`; `zh-TW` never takes `zh-Hans`); `set_locale` stays strict. `apply_with_locales` takes the list instead, for tests that must not depend on the machine. The list is read at each `apply`; a change in the system's settings is not watched. Not yet run on Windows, macOS or in a browser.

**Built (menu narration, UI-31, review).** Ruling: reviews/ui31-ruling.md. For a player without a screen reader, `ui.narration` (off by default, live) reads menus aloud with the system's voice. `euc_ui_core::narration` decides what is said: `MenuNarrator::update` reads `UiTree::accessibility_tree` when `a11y_revision` moved and gives `Utterance`s, in this order: a new screen's name (the one holding the focus, or the top modal) and, for a modal, the text above its first control; a new focus as a phrase ("Volume, slider, 4"), or only the value, state or label that changed at the same one; then live regions, polite ones queued and assertive ones interrupting. A text field is never read back as the player types, and subtitles are never narrated (`Widget::spoken`, `AccessibilityNode::spoken`; screen readers still read them). It keeps its own memory of the tree, apart from `A11yTracker`. The phrases are twelve MessageFormat 2 messages (`NARRATION_STRINGS`, `add_narration_strings`) a game translates in its tables; an id no table has speaks the built-in English and is not reported missing. `euc_client` holds the narrator and the voice (`euc_platform::speech`): turning the setting on opens the voice and says the open screen, off closes it, `ui.narration_rate` (50 to 300%) and `ui.narration_volume` apply at once, losing window focus stops it, and `Client::set_speech` takes a console's or game's own voice. Nothing is built with it off, and offscreen clients make no system voice. When the system says a screen reader is running, narration is dropped. `UiDriver::narrate` gives a test what a player would hear. No one has heard any of the voices yet.

**Built (Linux screen readers, UI-28, review).** Ruling: reviews/ui28-ruling.md. Orca reads and drives the same tree over AT-SPI, through AccessKit's Unix adapter behind platform's `ScreenReaderBridge`; nothing changed in the UI crates. Static text now reaches every screen reader as its node's value: AccessKit names a `Label` by it, so before this a title, toast or subtitle had no name. Checked over D-Bus with a stand-in for the accessibility bus (names, roles, press, toggle, slider value); no one has used Orca on it yet.

**Built (cooked tables, one language at a time, UI-34, review).** Ruling: reviews/ui34-ruling.md. A game ships its strings as one `.mloc` a locale and `locales.ron`, both written by `xtask loc-cook --strings <dir> --out <game>/content/loc` (the new tool crate `euc_loc_tools`: `read_strings`, `cook`, `write`). It lints first (`lint_tables`, and `LocKeySet` over every id): one error and nothing is written; `--allow-missing <tag>` excuses the missing keys of a language still being translated, never the source's. Files are written only when their bytes change. The format (`StringTable::to_mloc`, `from_mloc`) holds the messages' source text, parsed on load; comments, contexts and `max_chars` are never in it, and ids only with `--ids`, so without them a key no table has draws as its hash. The reader rejects any file that is not exactly what the writer makes (`UiError::CookedTable`), allocates nothing from an unchecked count, and is fuzzed (`mloc`). The asset cook packs `.mloc` as it is and `Content::read` gives it. `LocaleSet::from_ron` reads `locales.ron` for a language menu, and `LocaleSet::switch(strings, wanted, read)` loads the source and the wanted language's CLDR chain and unloads the language before, all or nothing, so a browser's pending read keeps the old language and the caller asks again next frame. To follow the system's language a game gives `match_locale` the set's tags. `Strings::remove` unloads a table that is neither the fallback nor in use. The engine does not call `switch` itself, and `from_ron` tables work as before. On `bench_locale_switch`'s 500 strings, reading the table takes 0.28 ms from `.mloc` and 0.51 ms from RON, of a cold switch of about 10 ms.

**Built (keyframe animations, UI-42, review).** Ruling: reviews/ui41-ruling.md. A style sheet's `@keyframes name { from { … } 20%, 80% { … } to { … } }` eases the properties a transition can, and `animation: name duration [easing] [delay] [count | infinite] [alternate] [forwards | backwards | both]` plays them, comma-separated, over any transition. An animation starts when its name appears in an element's style or the element shows, and `UiTree::replay` starts it again; its end is a `UiCommand` with `UiAction::AnimationEnded(name)`, so a game starts the next step from it. Layout, hit testing and `UiTree::style` do not see it. Reduced motion leaves `transform` out, keeps opacity and colours in their time and does not play an infinite one. `Client::update_ui` calls `advance(dt)` when the game has not since the last update; a tree driven by `UiTree::update` directly still needs the call. `opacity` now fades everything under an element: overlapping children show through each other (not CSS group opacity), and a `Material` quad fades only when its graph uses vertex alpha. `UiAction` and `HudData` are `#[non_exhaustive]`.

**Built (counters and reels, UI-43, review).** `Counter` counts from the number on screen to its new `value` over `seconds`, in the locale's digits or a message, in a box that does not change while it counts; a screen reader reads the end value. `Reel` runs a strip of `ReelItem`s (label, image, colour) at least `turns` times round and stops with the item the game chose (`stop`) in the middle; the engine draws no lots. Each sends `UiAction::Finished`. They move through `Widget::advance`, which the tree calls only on widgets that were changed or are moving.

**Built (floating numbers, UI-41, review).** `NumberPops` is a pool, capped by `ui.numbers.max`, of numbers at world points: `add(target, pos, amount, look)` pops one up, or adds to the number that target already has when its last hit was under `merge_s` ago. A `PopLook` gives a kind its colour, size, merge group and message. `show` projects them through the game's camera as world markers are, and `FloatingNumbers` (its default `text-shadow` blur is a tenth of the font size, the most a distance-field glyph has room for) draws them, optionally hidden behind the scene on `ScreenLayer::World`. The engine reads no damage event.

**Built (template parts, lists and conditions, UI-44, review).** Ruling: reviews/ui44-ruling.md. A `.mui` document may name `parts`, each with props (with or without a default) and slots, and a node may be a use of one (`part`) in place of a widget. A use gives props as constants or bindings, and its children fill the part's slots. Parts are expanded before anything is built, with every name resolved to where it was written, inside the same 4,096 nodes and 32 levels. `each` repeats a node for each element of a bound list and `when` builds a node only while a test holds, both followed by `UiBindings::extract`: rows are matched by `key`, so one keeps its widgets, focus and animations when the list is reordered; a list on a component is read only when the component was written, and an element's bindings only when the element changed. `ExtractStats` counts rows built, removed and cut (over `max`, 1,024 unless given, or over 16,384 live widgets). `UiBindings::row` says which row a command came from. `KeyedRows` is the same diff for rows built in code. Signals and binding slots of removed rows are used again. Every row up to `max` is built, on screen or not (UI-45). `UiBindings` is no longer `Clone`.

**Still to do.** Field generation within its budget (on the GPU in v3, or a cheaper exact solver), fields for outlines the generator finds suspect (`K` and `N` of the engine font), BiDi and complex-script line breaking (UI-32) and the rest of localisation (UI-33, UI-37, UI-38, and XLIFF and PO files for translators, UI-40), lists that build only the rows on screen (UI-45), springs, world-space UI, and the rest of the agent surface (below). On the GPU: HDR10 (PQ) output, and goldens beyond the sample menu and HUD. GPU time is only measured on lavapipe (about 0.3 ms for 14 quads at 128 by 96); no budget is claimed. For the mission HUD: map tile streaming from an atlas, a per-pixel depth test or fading for nameplates partly behind the scene (one tap hides or shows a whole plate), camera-facing world-space quads for prompts. For the session browser: a list beyond the party's own session (when online services can list sessions), a search field, invites and kick on the screen. Golden captures of the mission HUD frame wait for a person to approve them. Drawing input glyph images in `Prompt` (`euc_input::InputGlyphs` gives each control's image path when a game supplies a glyph set; prompts show its label as text). The subtitle queue with timing, reading speed and line rules (`ui.subtitles.chars_per_second`, `max_lines`, `max_line_chars`), and sound captions. `ui.debug.layout` is read by key but stays off the live list until session settings arrive with Play. The rest of the debug overlay (focus path, binding sources, redraw heat) and the remaining accessibility settings. Screen readers: the browser (UI-29), text editing by assistive technology (UI-30), and contrast in the audit, which waits for the high-contrast theme.

**Built (gradients, polygons, rounded clips and image mips, UI-46, review).** On the GPU and the CPU canvas alike. `xtask loc-lift` (UI-47, review) moves raw text from a game's code to its string table. The client tells the system where the focused text box is, and `Client::set_text_box` does it for a box the game draws (UI-48, review); on-screen keyboards are UI-49.

**Built (wide text shadows, UI-50, review).** A shadow under large text fades out inside its letter's box; its blur is held to about a tenth of the letter's size.

## Purpose and scope

`euc_ui` is the in-game UI framework: HUDs, menus, inventory screens, maps, phone screens,
subtitles, world-space prompts and nameplates. It is a retained widget tree with fine-grained
reactive data binding, flexbox/grid layout, GPU-rendered vector shapes and SDF text, full
localisation (including RTL and complex scripts) and accessibility. A competitive HUD must cost
well under a millisecond at 120 fps and never add input latency; a GTA-scale game needs hundreds
of screens in 30+ languages authored by designers and agents without Rust.

`euc_ui_core` (layout, text, styling, reactivity) is shared with the editor GUI
(editor-shell (studio), decision D8): the editor starts on `egui` and moves
onto `euc_ui_core` in v2, so engine and editor have one text and layout stack.

**In scope**

- Retained `UiTree` of widgets with reactive `Binding<T>`s (signals) and dirty-tracking for layout and paint.
- Layout: flexbox and CSS grid, absolute positioning, safe areas, DPI and resolution scaling, aspect-ratio-aware anchors.
- Styling: `Style` sheets with selectors, states (hover, focus, pressed, disabled), themes, semantic colour tokens.
- Text: shaping (HarfBuzz-class), BiDi and RTL, line breaking, font fallback chains, MSDF/SDF glyph atlases, rich text markup, text input with IME.
- Rendering: GPU vector UI (rounded rects, paths, gradients, images, nine-slice, masks, blur backdrop) as a renderer `RenderFeature`; world-space UI.
- Standard widget library and HUD widgets: minimap, compass, kill feed, hit markers, damage indicators, ammo/health, interaction prompts, nameplates, waypoint markers.
- Localisation: string tables and lookup for [reflection](../core/reflection.md)'s `LocKey`, ICU MessageFormat (plurals, gender, select, numbers, dates), pseudo-localisation, per-locale fonts.
- Accessibility: screen-reader tree (`AccessibilityNode`), colour-blind safe palettes, subtitles and captions system, scalable text, reduced motion, high-contrast theme, UI narration.
- Controller and keyboard navigation (spatial focus), mouse and touch.
- UI animation: tweens, springs, keyframe timelines, transitions on style properties.

**Out of scope (owned elsewhere)**

- Editor panels, docking and inspector: editor-shell (studio) (built on `euc_ui_core`).
- What the HUD shows (health values, ammo, objectives): data from [gameplay-framework](gameplay-framework.md) and [narrative-cinematics](narrative-cinematics.md) ECS components, read through reflection bindings.
- Dialogue content, timing and speaker logic: [narrative-cinematics](narrative-cinematics.md) (UI renders subtitles it is given).
- Screen-wide colour-blind correction filters: [post-upscaling](../rendering/post-upscaling.md) (`ColorGrade`); UI owns semantic palettes only.
- Raw keyboard/IME events: [platform](../core/platform.md); actions: [input](input.md).
- UI sounds playback: [audio-engine](../audio/audio-engine.md), from `SoundEventId`s that games post (widget style hooks name the event).
- UI layout authoring tool (WYSIWYG designer): editor crates using this crate's agent surface.
- Which settings exist, where they are saved, and session locks: [player settings](player-settings.md). This crate supplies the widgets, palettes, subtitles and glyphs.

## What to build

1. **`euc_ui_core` reactive core**: `Signal<T>`, `Memo<T>`, `Effect` with fine-grained dependency tracking (SolidJS/Leptos-style); updates propagate only to dependent widgets, not tree-wide diffs.
2. **`UiTree`**: retained arena of widget nodes (generational `UiNodeId`), parent/child links, per-node dirty flags (`style`, `layout`, `paint`, `a11y`), one tree per `UiRoot` (screen-space layer, world-space panel, split-screen viewport).
3. **`Widget` trait and standard library**: text, rich text, image, button, toggle, slider, dropdown, text field, list/virtualised list, grid view, scroll view, tabs, modal, tooltip, progress bar, radial menu, 3D model preview (render-to-texture view).
4. **`Binding<T>`**: binds a widget property to a signal, an ECS component field by reflection path (`"Health.current"` on an entity), a resource field, or a `LocKey` with arguments; typed against `euc_reflect` schemas at load time.
5. **ECS bridge**: `UiExtract` system copies only the bound, changed (`Changed<T>`) fields from the main world during `Extract` into signals; UI logic and layout then run in the variable-rate `Frame` schedule without touching the main world.
6. **Layout engine**: flexbox and grid (Taffy-class), absolute/relative positioning, min/max constraints, aspect ratio, safe-area insets, incremental relayout of dirty subtrees only.
7. **Styling**: `Style` sheets (`.mss`, CSS subset) with class/id/type/state selectors, variables (design tokens), themes, transitions; compiled to a style table; inline style overrides.
8. **Text stack**: font loading and fallback chains per locale, shaping (OpenType features, ligatures, kerning), BiDi (UAX #9), line breaking (UAX #14), hyphenation, glyph cache with MSDF atlases for scalable sharp text, bitmap path for tiny sizes, emoji (colour fonts) support.
9. **Text input**: caret, selection, clipboard, IME composition events from platform, on-screen keyboard requests on consoles.
10. **UI renderer feature**: batches widgets into GPU draw lists (instanced quads with SDF shapes, text runs, images, clip/mask stack), one or two draw calls per layer typically; registered with [renderer](../rendering/renderer.md) as a `RenderFeature` after post-processing (HUD sharp at native resolution, not upscaled).
11. **World-space UI**: nameplates and prompts as camera-facing quads placed in the 3D pass with depth test options; large diegetic screens (phones, billboards) via render-to-texture.
12. **HUD widget set**: minimap/radar (tile streaming from a map atlas plus dynamic icons), compass bar, kill feed, hit markers (driven by gameplay hit-confirm events, bound by reflection), damage direction indicators, ammo/health/armour, crosshair (customisable), interaction prompts with input glyphs, waypoints with off-screen clamping.
13. **Input glyphs**: per-device glyph sets (keyboard, Xbox, PlayStation, Switch, generic) switched on `DeviceKindChanged`; rebinding-aware (shows the currently bound control).
14. **Focus and navigation**: spatial navigation for gamepad (nearest in direction with overlap scoring), explicit overrides, focus groups/scopes, focus restore on back, keyboard tab order, mouse/touch hit testing.
15. **UI input context**: pushes the `Menu` input context when modal screens open; maps actions (`UiAccept`, `UiBack`, `UiNavigate`, `UiTabLeft/Right`) to widget events.
16. **Screen stack**: screens and layers (HUD, menus, modals, toasts, debug), transitions, back-stack, pause integration, loading/streaming-safe screens.
17. **Localisation**: `LocKey` string tables per locale cooked from source (XLIFF/CSV/PO import), ICU MessageFormat 2 evaluation, number/date/currency formatting, locale switching at runtime, pseudo-localisation (expansion +40%, accents, RTL mirror) for testing, missing-key reporting.
18. **Subtitles and captions**: subtitle queue with speaker names/colours, timing from narrative's `SubtitleLine`, size/background/opacity options, sound captions (`[gunfire, left]`) driven by audio event caption keys, max line length and reading-speed rules.
19. **Accessibility**: `AccessibilityNode` tree mirrored to platform screen readers, UI narration (text-to-speech hook for menus), colour-blind safe semantic palettes (protan/deutan/tritan), high-contrast theme, text scale 50–200%, reduced motion, hold-vs-toggle presentation, minimum target sizes.
20. **UI animation**: tweens (easing functions), springs, keyframe timelines on style properties, sequenced transitions; reduced-motion aware.
21. **Markup and templates**: declarative `.mui` documents (widget tree + bindings + style refs), reusable components with props and slots, compiled to a cooked tree template; Rust builder API equivalent.
22. **Diagnostics**: UI debugger overlay (layout boxes, focus path, binding sources, redraw heat map), per-root CPU/GPU timings, overdraw stats.
23. **Agent surface**: inspect trees, query widgets, simulate navigation/clicks, capture UI screenshots, validate localisation, run accessibility audits (see Agent surface).

## How it works

### Frame pipeline

```mermaid
flowchart LR
    ECS[(Main world<br/>gameplay components)] -->|Extract: changed bound fields only| SIG[Signals<br/>euc_ui_core]
    IN[Input actions<br/>UiNavigate, UiAccept] --> EVT[Widget events<br/>focus, click, value]
    EVT --> SIG
    SIG -->|dependency graph| DIRTY[Dirty widgets<br/>style, layout, paint]
    DIRTY --> STY[Style resolve]
    STY --> LAY[Layout<br/>flex/grid, dirty subtrees]
    LAY --> TXT[Text shape + glyph cache]
    TXT --> PAINT[Paint: draw list per layer]
    PAINT --> RF[UI RenderFeature<br/>after post, native res]
    LAY --> A11Y[AccessibilityNode diff<br/>to platform screen reader]
    EVT -->|commands| CMD[UI commands to game<br/>events into main world]
```

1. **Extract** (read-only main-world access, per [ecs](../core/ecs.md)): `UiExtract` walks the
   binding table, a flat list of `(entity, component_id, field_path, signal)`, and for each
   component uses `Changed<T>` ticks to copy only changed fields into their signals.
   Cost is proportional to changed bound fields, not to the number of widgets.
2. **Frame schedule** (variable rate, after `Extract`): UI events from input, timers and
   animations update signals. Signal writes mark dependent effects; effects update widget
   properties and set dirty flags.
3. **Style → layout → text → paint** run only on dirty subtrees. Layout is incremental: a node
   whose size constraints did not change stops propagation (Taffy-style caching).
4. **Draw lists** are built per `UiRoot` layer: instanced SDF quads (rect, rounded rect, border,
   shadow), glyph quads from atlases, image quads, and path meshes; a clip/mask stack uses
   scissor where rectangular and stencil-free SDF masks otherwise. Unchanged layers reuse last
   frame's GPU buffers.
5. **Rendering**: the UI `RenderFeature` composites screen-space layers after post-processing and
   upscaling at native output resolution (sharp text under DLSS/FSR-class upscalers), with HDR
   paper-white scaling read from the renderer's `FrameContext` (the value is set there by
   [post-upscaling](../rendering/post-upscaling.md)'s `HdrOutput`; see Interface requests).
6. **Commands back to the game**: widgets never mutate the main world. Button clicks, slider
   changes and so on emit typed UI events (`Events<UiCommand>`), which game systems handle in the
   next `PreTick` (e.g. `EquipItem{slot}` → inventory transaction). This keeps UI out of the
   simulation and server builds compile without `euc_ui`.

### Reactivity model

```text
Signal<u32> ammo  ──►  Memo<String> ammo_text = fmt("{ammo}/{reserve}")  ──►  Text widget (paint dirty)
Signal<f32> hp    ──►  Effect: bar.width = hp / max_hp                     ──►  Bar (paint dirty only)
                  └─►  Effect: if hp < 0.25 { add class "low-health" }     ──►  style dirty → restyle
```

- Fine-grained signals avoid virtual-DOM diffing: a 120 fps HUD where only ammo changes touches
  one text node. Memos cache derived values; effects batch per frame (no re-entrancy).
- Bindings to ECS fields are typed at template load against the component's `euc_reflect` schema
  (`"Health.current": f32`); type mismatches are load errors with file/line, not runtime surprises.
- Lists use keyed diffing (`each` with a `key`, or `KeyedRows` in code) for inventories and kill
  feeds, with virtualisation for long lists (only visible rows instantiated; not built, UI-45).

### Layout

Flexbox and grid follow CSS semantics (via a Taffy-class engine in v1). Units: `px` (reference
1080p pixels, scaled by DPI and user text scale), `%`, `fr` (grid), `em` (font-relative), `vw/vh`,
`safe` (safe-area inset). Anchoring presets ("top-left HUD", "bottom-centre") compile to flex
rules. Split-screen gives each viewport its own `UiRoot` with its own size and safe area.

### Text

```text
LocKey + args ─► MessageFormat 2 eval (locale) ─► string
  ─► BiDi runs (UAX #9) ─► script/font itemisation with fallback chain
  ─► shaping (HarfBuzz-class) ─► glyph runs ─► line breaking (UAX #14) + hyphenation
  ─► glyph cache lookup ─► MSDF atlas (≥ 24 px) or bitmap atlas (< 24 px, hinted) ─► quads
```

- **MSDF** (multi-channel signed distance fields, Chlumsky) keep text sharp at any scale and in
  world space; glyphs are generated on demand into atlas pages (GPU compute or CPU job) and
  cached per font/glyph; CJK sets stream in by usage.
- **Shaping results are cached** per `(string hash, font, size bucket, locale)`, so static labels
  are shaped once. Dynamic numbers use a digit fast path (pre-shaped digit glyphs, tabular figures).
- **Font fallback chains** per locale (e.g. Latin UI font → Noto CJK → Noto Arabic → emoji);
  missing glyphs are reported by the localisation validator.

### Controller navigation

Spatial navigation picks the next focusable widget in the pressed direction by scoring candidates
whose bounds lie in the direction half-plane: `score = distance_along + 2 × distance_across −
overlap_bonus`. Focus scopes (a dialog, a tab page) trap navigation; explicit `nav_up/down/left/right`
overrides win. Focus history per screen restores the last focused widget on return. Navigation
repeats with acceleration while the stick is held (input `Pulse` trigger).

### World-space UI

- **Nameplates/prompts**: projected per frame from `WorldPos` (camera-relative per D11), sorted,
  decluttered (overlap avoidance and distance fading), drawn as screen-space quads after the 3D
  pass with optional occlusion test against depth (single tap). Budgeted: max 64 visible by default.
- **Diegetic screens** (phone, laptop, billboards): a `UiRoot` rendered to a texture view at the
  screen's resolution, sampled by a material; input routed by ray-hit UV when interacting.

### Localisation pipeline

Source strings live in per-feature tables keyed by `LocKey` (stable string ID hashed to `u64`).
Translators work in XLIFF/PO via import/export (UI-40); the cook step (`xtask loc-cook`, before the
asset cook) produces one compact binary table per locale, and a game loads the source's and the
current language's, not every one (`LocaleSet::switch`). Runtime locale switching rebuilds all
`LocKey` bindings (signals), no restart. Pseudo-localisation is a build-time locale used by CI.

### Accessibility

- The `AccessibilityNode` tree is derived from widgets (role, name from `LocKey`, value, state,
  actions, bounds) and diffed per frame; diffs go to the platform screen-reader bridge
  (AccessKit-class on desktop, platform APIs on consoles via [platform](../core/platform.md)).
- Screen-reader role mapping (UI-12; a "Human review required" item): the engine's `A11yRole` to
  AccessKit's role, which each adapter maps to UI Automation, NSAccessibility or AT-SPI.

  | `A11yRole` | Widgets | AccessKit role |
  |---|---|---|
  | `Window` | the tree's root | `Window` |
  | `Screen` | a screen | `Pane`, or `Dialog` with `modal` on the Modal layer |
  | `Group` | `Panel` and other containers | `GenericContainer` |
  | `Text` | `Text`, `Prompt`, `Toast`, `Subtitle` | `Label`, with the text as its value (where AccessKit reads it) |
  | `Button` | `Button` | `Button` |
  | `CheckBox` | `Toggle` | `CheckBox` |
  | `Slider` | `Slider` | `Slider` |
  | `ComboBox` | `Choice` (a carousel, no drop-down) | `SpinButton` |
  | `List` | `List`, `KillFeed`, `ObjectiveTracker` | `List` |
  | `ProgressBar` | `ProgressBar`, `Meter`, `RingMeter` | `ProgressIndicator` |
  | `Image` | `Image`, `Compass`, `Minimap`, decoration | `Image` |
  | `TextField` | `TextField` | `TextInput` |
- Semantic colour tokens (`danger`, `ally`, `enemy`, `objective`) are remapped per colour-vision
  mode; never encode meaning in colour alone (shape/icon redundancy is a lint rule on templates).
- Subtitles: queue with priority (story dialogue > important barks > ambient), reading-speed rule
  (≤ 17 characters per second by default), max two lines, speaker colour optional, size presets up
  to 200%, background opacity; sound captions from audio events with caption keys and direction.

### Threading and memory

- Extraction runs in `Extract`; UI frame work runs as kernel jobs in `Frame`: one job per
  `UiRoot` for style/layout/paint (roots are independent), text shaping as parallel jobs for
  newly dirty runs.
- Tree nodes live in per-root arenas (`MemTag::Ui`); draw lists in frame allocators; glyph
  atlases on the GPU with LRU eviction.
- Server builds exclude this crate entirely (README §7.1 rule 5).

## Public API sketch

Signatures only. Canonical names: `UiTree`, `Widget`, `Binding<T>`, `Style`,
`LocKey`, `TextShaper`, `AccessibilityNode`.

```rust
// ===== euc_ui_core: reactivity =====
pub struct Signal<T: 'static> { /* id into reactive runtime */ }
impl<T: Clone + PartialEq + 'static> Signal<T> {
    pub fn get(&self, cx: &ReactiveCx) -> T;          // tracks dependency when read inside a memo/effect
    pub fn set(&self, cx: &mut ReactiveCx, v: T);     // no-op if equal
}
pub struct Memo<T: 'static> { /* derived, cached */ }
pub fn memo<T: Clone + PartialEq + 'static>(cx: &mut ReactiveCx, f: impl Fn(&ReactiveCx) -> T + 'static) -> Memo<T>;
pub fn effect(cx: &mut ReactiveCx, f: impl FnMut(&mut ReactiveCx) + 'static) -> EffectId;

// ===== euc_ui_core: tree and widgets =====
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UiNodeId { index: u32, generation: u32 }

pub struct UiTree { /* arena, dirty sets, style table, focus state */ }
impl UiTree {
    pub fn new(desc: UiRootDesc) -> UiTree;
    pub fn root(&self) -> UiNodeId;
    pub fn insert(&mut self, parent: UiNodeId, widget: Box<dyn Widget>) -> UiNodeId;
    pub fn remove(&mut self, node: UiNodeId);
    pub fn instantiate(&mut self, parent: UiNodeId, template: &UiTemplate, props: &PropValues) -> Result<UiNodeId, UiError>;
    pub fn find(&self, selector: &str) -> Vec<UiNodeId>;   // "#ammo", ".hud-item", "Button:focus"
    pub fn focus(&mut self, node: UiNodeId);
    pub fn layout_rect(&self, node: UiNodeId) -> Rect;
    pub fn update(&mut self, cx: &mut ReactiveCx, frame: &UiFrameInput) -> UiFrameOutput; // style, layout, paint
}

#[derive(Clone, Debug)]
pub struct UiRootDesc { pub kind: UiRootKind /* Screen{layer}, World{size_px}, Texture{view} */, pub viewport: Option<ViewportId>, pub scale: f32 }

/// A UI element. Most widgets are compositions of primitives; custom widgets implement this.
pub trait Widget: 'static {
    fn type_name(&self) -> &'static str;
    fn measure(&mut self, cx: &mut LayoutCx, constraints: SizeConstraints) -> Size { cx.default_measure(constraints) }
    fn paint(&self, cx: &mut PaintCx, rect: Rect);
    fn event(&mut self, cx: &mut EventCx, ev: &UiEvent) -> EventResult { EventResult::Ignored }
    fn accessibility(&self, cx: &A11yCx) -> Option<AccessibilityNode> { None }
    fn focusable(&self) -> bool { false }
}

// ===== Bindings =====
/// A property source. Typed against reflection schemas when the template loads.
pub enum Binding<T: 'static> {
    Const(T),
    Signal(Signal<T>),
    Memo(Memo<T>),
    /// ECS field by reflection path on an entity resolved at bind time (e.g. local player's pawn).
    Component { entity: EntityRef, path: ReflectPath, map: Option<fn(&ReflectValue) -> T> },
    Resource { path: ReflectPath },
    Loc { key: LocKey, args: Vec<(&'static str, Binding<LocArg>)> },
}

#[derive(Clone, Debug)]
pub enum EntityRef { Fixed(Entity), LocalPlayerPawn(PlayerSlotIndex), LocalPlayerController(PlayerSlotIndex), Tagged(&'static str) }

// ===== Styling =====
#[derive(Clone, Debug, Default, Reflect)]
pub struct Style {
    pub display: Display,                 // Flex, Grid, None
    pub position: Position,               // Relative, Absolute
    pub size: Size2<Length>, pub min_size: Size2<Length>, pub max_size: Size2<Length>,
    pub margin: Edges<Length>, pub padding: Edges<Length>,
    pub flex: FlexStyle, pub grid: GridStyle,
    pub background: Paint, pub border: Border, pub corner_radius: Corners<f32>, pub shadow: Option<Shadow>,
    pub opacity: f32, pub transform: Affine2,
    pub font: FontStyle,                  // family token, size, weight, features
    pub color: ColorToken,                // semantic token resolved per theme/colour-vision mode
    pub transitions: SmallVec<[Transition; 2]>,
}

pub struct StyleSheet { /* compiled selectors -> property blocks */ }
impl StyleSheet {
    pub fn parse(src: &str) -> Result<StyleSheet, Vec<StyleDiagnostic>>;
}

// ===== Text =====
/// Stable localisation key: `LocKey(u64)`, the hash of a namespaced string ID such as
/// "hud.ammo.count", with a `const fn from_id`. Defined in euc_reflect so any crate can store keys;
/// this crate owns the string tables, lookup and the collision check at build.
pub use euc_reflect::LocKey;

pub trait Localizer {
    fn format(&self, key: LocKey, args: &LocArgs, out: &mut String) -> Result<(), LocError>;
    fn locale(&self) -> &Locale;
    fn set_locale(&mut self, locale: Locale) -> Result<(), LocError>;
}

/// Shapes text into positioned glyph runs. Cached.
pub trait TextShaper {
    fn shape(&mut self, text: &str, style: &FontStyle, locale: &Locale, max_width: Option<f32>) -> ShapedText;
}

pub struct ShapedText { pub lines: SmallVec<[ShapedLine; 2]>, pub size: Size, pub direction: TextDirection }

// ===== Accessibility =====
#[derive(Clone, Debug, PartialEq)]
pub struct AccessibilityNode {
    pub role: A11yRole,                   // Button, Text, Slider, CheckBox, List, ListItem, Dialog, ...
    pub name: Option<LocKey>,
    pub value: Option<String>,
    pub state: A11yState,                 // focused, disabled, checked, expanded
    pub actions: A11yActions,             // Activate, Increment, Decrement, ScrollIntoView
    pub bounds: Rect,
}

/// Live view of the `ui.*` accessibility cvars. Player settings stores the choices and writes the cvars.
#[derive(Clone, Debug, Reflect)]
pub struct AccessibilitySettings {
    pub text_scale: f32,                  // 0.5..=2.0
    pub color_vision: ColorVisionMode,    // Normal, Protan, Deutan, Tritan
    pub high_contrast: bool,              // separate from the palette, as player settings stores it
    pub reduced_motion: bool,
    pub narration: bool,
    pub subtitles: SubtitleSettings,
}

// ===== Screens, HUD and subtitles =====
pub struct Screens<'w> { /* system param */ }
impl Screens<'_> {
    pub fn push(&mut self, screen: AssetRef<UiTemplate>, layer: Layer, props: PropValues) -> ScreenHandle; // pushes Menu context if modal
    pub fn pop(&mut self, handle: ScreenHandle);
    pub fn top(&self, layer: Layer) -> Option<ScreenHandle>;
}

/// Submitted by narrative (dialogue) or games; rendered per AccessibilitySettings.
#[derive(Clone, Debug, Reflect)]
pub struct SubtitleLine { pub speaker: Option<LocKey>, pub text: LocKey, pub args: LocArgs, pub start: f64, pub duration: f32, pub priority: SubtitlePriority }

#[derive(Clone, Debug, Reflect)]
pub struct CaptionEvent { pub caption: LocKey, pub direction: Option<Vec2>, pub importance: u8 }

/// UI → game commands, handled by game systems in PreTick.
pub struct UiCommand { pub screen: ScreenHandle, pub name: &'static str, pub payload: ReflectValue }

#[derive(thiserror::Error, Debug)]
pub enum UiError {
    #[error("template {0}: {1}")]
    Template(AssetId, String),
    #[error("binding type mismatch at {path}: expected {expected}, schema has {found}")]
    BindingType { path: String, expected: &'static str, found: String },
    #[error("missing localisation key {0:?} for locale {1}")]
    MissingLocKey(LocKey, String),
    #[error("font fallback has no glyph for U+{0:04X}")]
    MissingGlyph(u32),
}
```

## Data formats and schemas

- **`.mui` template (UI markup)**: RON-based declarative tree, e.g.
  `UiTemplate(root: (widget: "Panel", classes: ["hud-ammo"], children: [(widget: "Text", bind: [(prop: "text", source: Component(entity: "pawn", path: "Weapon.ammo"), kind: Some(Text))])]))`.
  Supports reusable `parts` with props and slots, repeated nodes (`each`, with a `key`), conditions
  (`when`) and style class lists. Validated against widget schemas exported by `euc_reflect`; cooked to a binary
  `UiTemplate` with bindings pre-resolved to `(component_id, field_path)` where possible.
- **`.mss` style sheet**: CSS subset: selectors (type, `.class`, `#id`, `:hover/:focus/:pressed/:disabled`, descendant, child), properties mirroring `Style`, variables (`--ui-accent`), `@theme` blocks, `@media (aspect < 1.5)`, transitions. Cooked to a style table.
- **Design tokens (`tokens.ron`)**: colours (semantic, with per-colour-vision variants), spacing scale, type scale, radii, motion durations.
- **String tables**: source `strings/<locale>/<feature>.ron`, one folder per BCP-47 tag (`strings/en/menu.ron`, `strings/pt-BR/menu.ron`), each a RON map of id to an MF2 message or to `(text: "…", comment: "…", max_chars: Some(24), context: "…")`; import/export XLIFF 2.0 and PO for translators; cooked `loc/<tag>.mloc`: a sorted `(LocKey u64, offset, len)` index and UTF-8 messages, compressed by the package; `loc/locales.ron` lists the languages (`euc_ui_core::loc`'s `cooked.rs` has the layout).
- **Fonts**: TTF/OTF/variable fonts cooked by [asset-pipeline](../assets/asset-pipeline.md) into font assets with precomputed metrics, subset per locale package; MSDF pages generated at runtime (or pre-baked for Latin UI sets).
- **Glyph atlas**: GPU texture array, 2048² pages, RGBA8 MSDF (or R8 bitmap), LRU per page.
- **Input glyph sets**: per device family image atlases + mapping table `Control → glyph`.
- **CVars owned**: `ui.scale` (1.0), `ui.text_scale` (1.0), `ui.color_vision` (Normal), `ui.high_contrast` (false), `ui.locale` (OS locale), `ui.reduced_motion` (false), `ui.subtitles.*`, `ui.nameplates.max` (64), `ui.debug.layout` (false), `ui.msdf.min_px` (24), `ui.pseudo_loc` (off), `ui.narration` (false), `ui.narration_rate` (100%), `ui.narration_volume` (100%). The player-facing ones carry `player_scope = Profile`, so [player settings](player-settings.md) lists and writes them.

## Integration points

| Module | UI consumes | UI provides |
|---|---|---|
| [renderer](../rendering/renderer.md) | `RenderFeature`, `RenderGraph`/`PassBuilder`, `View` (for render-to-texture UI), `FrameContext` | UI render feature after post; texture views for diegetic screens |
| [input](input.md) | Actions (`UiAccept`, `UiBack`, `UiNavigate`, ...), `ContextStack`, `DeviceKindChanged`, `BindingProfile` (read-only, for glyphs) | `Menu` context push/pop on modal screens. Rebinding screens belong to [player settings](player-settings.md), built from these widgets |
| [ecs](../core/ecs.md) | `Extract` schedule read access, `Changed<T>` ticks, `Events<T>` | `Events<UiCommand>` |
| [reflection](../core/reflection.md) | Schemas and reflection paths for bindings, `CVar<T>`, `#[script_api]` attribute, `LocKey` | Widget and template schemas; string tables and lookup for `LocKey` |
| [materials-shaders](../rendering/materials-shaders.md) | `MaterialDomain::Ui` for widget, text and diegetic-screen materials | — |
| [platform](../core/platform.md) | Text/IME events, clipboard, safe-area insets, the screen-reader tree's data and its bridge (`euc_platform::a11y`, `ScreenReaderBridge`, UI-12), the speech hook and system voices (`euc_platform::speech`, UI-31), on-screen keyboard | Accessibility updates for the bridge (`A11yTracker`), and the requests it queues applied as frame input; what menu narration says (`MenuNarrator`) |
| [asset-database](../assets/asset-database.md), [asset-pipeline](../assets/asset-pipeline.md), [io-streaming](../assets/io-streaming.md) | `AssetRef`, font/template/string-table processors, streaming of string tables and CJK font subsets | UI asset types and processors |
| [gameplay-framework](gameplay-framework.md) | ECS components read via reflection bindings (health, ammo, inventory, prompts, kill events) | `UiCommand`s handled by game systems (no crate edge either way) |
| [player-settings](player-settings.md) | — | Menu screens, the Panel, Text, Button, Toggle, Slider, Choice, List and StickView widgets, `UiCommand`s and string tables for its Settings screen (`SettingsScreen`) |
| [narrative-cinematics](narrative-cinematics.md) | — | `SubtitleLine` queue, choice/dialogue widgets, phone/messages screen widgets |
| [audio-engine](../audio/audio-engine.md) | The caption key and direction audio-engine carries on `SoundEvent`s, forwarded by games as `CaptionEvent` (no crate edge). Dialogue subtitles come from narrative's `SubtitleLine`, not from audio | UI sound hooks that game code posts as `SoundEventId`s (style hooks name the event) |
| [post-upscaling](../rendering/post-upscaling.md) | HDR paper white (through renderer `FrameContext`) | The UI layer for post's final composite. Screen-wide colour-blind filters are post cvars that player settings writes |
| editor-shell (studio) | — | `euc_ui_core` (layout, text, styling, reactivity) for the in-house editor UI (v2) |
| [scripting](scripting.md) | — | `#[script_api]` items (screens, widgets, signals) discovered via the type registry |
| [engine-mcp](../ai-tooling/engine-mcp.md) | `AgentSurface` | `ui.*` commands |

**Interface requests**

- [reflection](../core/reflection.md): accepted. `LocKey(u64)` and its `const` hash live in `euc_reflect` and are re-exported here; this crate owns string tables, lookup and tooling. Input, gameplay, narrative and player settings store keys with no `euc_ui` edge.
- [renderer](../rendering/renderer.md): expose HDR paper-white nits and output colour space in `FrameContext`, and a render-feature slot "after post/upscale, before present" at native output resolution.
- [platform](../core/platform.md): screen-reader bridge (AccessKit-class on desktop; platform APIs on consoles), IME composition events, safe-area insets per window. The desktop bridge is built on Windows and macOS (UI-12) and Linux (UI-28); the browser is UI-29, consoles stay in private backends.

## Performance budgets

Console baseline, 4K output, competitive HUD unless stated.

| Metric | Target | Hard limit | How measured |
|---|---|---|---|
| UI CPU per frame, competitive HUD (≈ 300 widgets, ammo/health/kill feed changing) | ≤ 0.25 ms | 0.5 ms | `bench_hud_150` + frame telemetry |
| UI CPU per frame, heavy menu (inventory grid 200 items, 2,000 widgets) | ≤ 1.0 ms | 2.0 ms | `bench_inventory_menu` |
| UI GPU per frame, HUD at 4K | ≤ 0.2 ms | 0.4 ms | GPU timestamps |
| UI GPU per frame, full-screen menu with backdrop blur | ≤ 0.6 ms | 1.0 ms | GPU timestamps |
| Extract cost per changed bound field | ≤ 50 ns | 150 ns | `bench_ui_extract` |
| Draw calls per screen-space layer | ≤ 4 | 16 | debug stats |
| Text shaping, cached hit / new 40-char Latin string / new 40-char Arabic string | ≤ 0.2 µs / ≤ 15 µs / ≤ 40 µs | 1 µs / 40 µs / 100 µs | `bench_shape` |
| MSDF glyph generation (new glyph) | ≤ 60 µs per glyph on a job | 150 µs | `bench_msdf` |
| Screen open (template instantiate + first layout) for a 500-widget menu | ≤ 4 ms | 8 ms (spread over ≤ 2 frames) | `bench_open_menu` |
| Input action → visible focus change | next frame | 1 frame | latency markers |
| Locale switch at runtime (500-widget menu, table parse included) | ≤ 100 ms | 300 ms | `bench_locale_switch` |
| Memory: UI runtime (trees, styles, caches) / glyph atlases | ≤ 48 MB / ≤ 64 MB | 96 MB / 128 MB | `MemTag::Ui` budget |
| Allocations per frame in HUD steady state | 0 | 0 | allocation-counting tests |

Ties to README §2.3: at 120 fps the frame is 8.3 ms; UI's CPU share (0.5 ms hard) runs off the
simulation critical path (variable-rate `Frame` schedule) and its GPU share fits inside post time.

## Open-source starting points

| Crate / library | Version line | Tier | What we use it for | Limits at our scale | How we improve or replace it, and why |
|---|---|---|---|---|---|
| `taffy` (MIT) | latest stable (verify at implementation time) | 1 | Flexbox and grid layout in `euc_ui_core` | Generic tree trait overhead; caching good but not tuned for our incremental dirty model | Wrap behind our layout API; contribute caching improvements; in-house only if profiling shows > 30% of UI CPU in layout |
| `rustybuzz` / `harfrust` (MIT; HarfBuzz ports) | latest stable | 1 | Text shaping | Slower than C HarfBuzz for some scripts | Wrap behind `TextShaper`; option to bind HarfBuzz (MIT) via FFI if shaping cost exceeds budget |
| `parley` + `swash` (Apache-2.0/MIT, Linebender) or `cosmic-text` (MIT/Apache-2.0) | latest stable | 1 | Rich text layout, font fallback, BiDi, line breaking; glyph outlines | API churn; built for desktop apps | Use as layout reference/bootstrap; our cache and atlas path stays in-house |
| `icu4x` (Unicode licence) | latest stable | 0 | Plurals, number/date formatting, segmentation (UAX #14), locale data | Data size (needs slicing per locale package); MF2 support partial | Use with data slicing; in-house MessageFormat 2 parser/evaluator over icu4x primitives. Licence Unicode-3.0: approved (delegated), reviews/ui11-ruling.md (`icu_plurals`, `icu_decimal`, `icu_locale` 2.4 with compiled data, only through `euc_ui_core`) |
| `unicode-bidi` (MIT/Apache-2.0) | latest stable | 0 | UAX #9 BiDi | None significant | Keep (or via icu4x) |
| `msdfgen` (MIT, C++) / `fdsm` (Rust MSDF) | latest stable | 1 | MSDF glyph generation | C++ FFI or young Rust port | Start with Rust port; reimplement in a GPU compute shader in v2 for faster atlas fills |
| `accesskit` (MIT/Apache-2.0) | latest stable | 0 | Screen-reader bridge on Windows/macOS/Linux | Desktop only | Use behind [platform](../core/platform.md); console bridges in private backends |
| `vello` (Apache-2.0/MIT, GPU compute 2D) | latest stable | Reference / 1 (v3) | Possible GPU path rendering for complex vector UI | Compute-heavy; integration with our render graph needed | v1 uses instanced SDF quads + `lyon`-tessellated paths; evaluate vello for v3 vector-heavy screens |
| `lyon` (MIT/Apache-2.0) | latest stable | 0 | Path tessellation for icons and shapes | CPU tessellation cost for animated paths | Cache tessellations; v3 alternative above |
| `egui` (MIT/Apache-2.0) | latest stable | 0 (debug UI only) | In-game debug overlays in P1 | Immediate mode, not for shipping game UI | Keep for developer overlays; shipping UI is `euc_ui` |
| Leptos / SolidJS reactivity (study) | — | Reference | Fine-grained signal design | Web frameworks | Reimplement the model in `euc_ui_core` with frame-batched effects |

Licence flags: `icu4x` data and code are under the Unicode licence (Unicode-3.0, permissive):
approved (delegated), reviews/ui11-ruling.md, for `icu_plurals`, `icu_decimal` and `icu_locale`
through `euc_ui_core`; `deny.toml` already allowed the licence. Fonts: ship Noto (OFL-1.1) fallback sets; OFL allows bundling with games
but needs human licence approval.

## Everything needed to be fully operational

- **Shared core**: `euc_ui_core` published inside the workspace so editor-shell (studio) can move onto it in v2 without a second text stack.
- **Font sets**: Noto (OFL-1.1) fallback per locale, subset at cook. Licence approval is a human gate (the open-source table already flags OFL).
- **String pipeline**: XLIFF/PO round-trip, pseudo-locale (+40%, RTL mirror) in CI, missing-key report that fails the build for shipping locales.
- **Input glyphs**: atlases for keyboard, Xbox, PlayStation, Switch and a generic pad, plus the rebinding table from [input](input.md).
- **HUD and menu templates**: `.mui` / `.mss` for the shipping screens of the current phase (P1 title, mode select, play, pause, results and settings; P2 menus and HUD; P3 mission objectives and the session browser; P4 race boards and the world map; P5 the pager, the phone and 10-language loc).
- **Platform bridges**: IME, safe area, on-screen keyboard, and the screen-reader bridge requested from [platform](../core/platform.md) (Windows and macOS since UI-12, Linux since UI-28; browser UI-29). Headless, `AccessibilityNode` is still built and tested in-process.
- **Renderer slot**: the "after post, before present" feature slot and HDR paper-white on `FrameContext` (interface request already in Integration points).
- **Debug overlay**: layout boxes, focus path, binding source, redraw heat. Uses the `egui` path only for this developer view.
- **Golden captures**: one HUD frame and one menu frame per theme, in [verification](../ai-tooling/verification.md)'s `GoldenStore`.

### Definition of done

- [ ] All 23 "What to build" items exist behind the API in this doc.
- [ ] Competitive HUD and the heavy-menu benches meet the hard limits. Targets are tracked.
- [ ] Steady-state HUD does zero allocations per frame.
- [ ] A locale switch completes within 300 ms and does not restart the process.
- [ ] Pseudo-locale and at least one RTL locale pass layout on the shipping menus.
- [ ] Screen-reader tree exposes name, role and value for every focusable widget in the sample menu.
- [ ] Controller navigation reaches every focusable widget in the sample screens with no trap.
- [ ] Game screens do not import `egui`. Debug overlays may.
- [ ] Agent surface contract tests green, including the localisation and accessibility audits.

## Testing and acceptance criteria

| Kind | What | Pass threshold |
|---|---|---|
| Unit | Flex/grid cases, selector matching, focus move, binding dirty bits, MF2 plurals | Line coverage ≥ 90% on layout, style and binding modules |
| Property | Random widget trees versus a slow reference layout (positions within 1 px) | 2k trees per CI run |
| Locale | Pseudo-locale and an RTL fixture on HUD and inventory | No overflow outside the safe area; no missing-glyph boxes for the fixture strings |
| Accessibility | Sample menu `AccessibilityNode` tree | Every button has a name; contrast tokens meet 4.5:1 for body text in the high-contrast theme |
| Input | Gamepad spatial nav, mouse hit test, IME commit | Focus matches the scripted path; committed text equals the IME string |
| Golden | HUD and menu captures | Pixel match within the verification image tolerance, or a human-approved diff |
| Perf | Benches in the budget table | Hard limits block merge; > 5% regression versus baseline blocks merge |
| Alloc | HUD steady state | 0 allocations per frame |
| Integration | Open inventory, rebind a key, switch locale, return to HUD | HUD bindings show the new locale and the new glyph |

## Implementing with AI

### Task slicing (in order)

1. **`euc_ui_core` signals and `UiTree`**. Context: the reactivity and layout subsections. Gate: binding unit tests.
2. **Layout wrap over `taffy`**. Gate: property test versus the reference.
3. **Style sheets and tokens**. Gate: selector tests.
4. **Text shaping and a Latin MSDF atlas**. Gate: `bench_shape` for Latin. Complex scripts are the next task, not this one.
5. **Render feature** (instanced quads, one HUD). Gate: golden HUD and the GPU budget.
6. **Widgets and `.mui` templates**. Gate: inventory open test.
7. **Focus and the `Menu` input context**. Gate: navigation integration.
8. **Localisation and pseudo-locale**. Gate: locale-switch budget and the missing-key lint.
9. **Accessibility tree**. Gate: sample-menu audit. Platform bridge stays a separate task against [platform](../core/platform.md).
10. **HUD set** (kill feed, minimap, glyphs) as phase tasks, each with one golden.
11. **Agent surface**. Gate: contract tests.

### Invariants

1. HUD steady state does not allocate.
2. UI reads the ECS world only in `Extract`, and only `Changed` fields that a binding names.
3. Shipping screens do not use `egui`.
4. A missing `LocKey` is reported, never silently blank in a shipping locale.
5. Reduced motion disables non-essential tweens.
6. The UI feature draws after post, at output resolution.
7. `euc_ui_core` does not depend on the renderer.

### Known traps

- Relayout of the whole tree on one text change.
- Shaping on the frame thread for a cache miss instead of a job.
- Binding a path that does not exist and panicking. Missing paths are errors.
- Fixing an RTL fixture by hard-coding left alignment.
- Pulling gameplay components in by concrete type instead of reflection paths.

### Human review required

New widgets in the standard library, the colour-token set, the screen-reader mapping, and any change to the extract schedule.

## Agent surface

Registered with [`euc_engine_mcp`](../ai-tooling/engine-mcp.md) under `ui.`. Mutations need `world.write`; `ui.screenshot` needs `capture`. Tools follow `AgentSurface` (`Permission`, not the kernel `Scope`).

| Command | Input | Output | Side effects |
|---|---|---|---|
| `ui.tree` | `{root}` | Widget tree with ids, types, rects | None |
| `ui.widget` | `{id}` | Style, bindings, focus state | None |
| `ui.focus` | `{id}` | `{ok}` | Moves focus |
| `ui.invoke` | `{id, action}` | `{ok}` | Fires the widget action |
| `ui.screenshot` | `{root}` | Image ref in the session | None |
| `ui.loc_audit` | `{locale}` | Missing and overflow keys | None |
| `ui.a11y_audit` | `{root}` | Nodes missing name or contrast | None |
| `ui.set_locale` | `{locale}` | `{ms}` | Switches locale |

Invariants exposed to agents: the seven invariants above.

Built so far (UI-04), with underscores as every MCP tool name has: `ui_dump` (the tree: `ui.tree` with labels, values and focus), `ui_text` (the text of the nodes a selector matches), `ui_focus` (by selector rather than id), `ui_press` (a menu key through the input bridge, which stands in for `ui.invoke` with the player's own path) and `ui_open`. They drive the server's own sample menu and HUD, not a running game's UI, which waits for sessions with a UI. `ui_a11y_audit` (UI-12) is `ui.a11y_audit` for the open sample screen: the accessibility tree's node and focusable counts and the audit's issues (missing name, empty bounds, missing value), without contrast. `ui_loc_audit` (UI-35) is `ui.loc_audit` for the open sample screen: per issue the node, string id, text and kind (`missing_key`, `overflow` with the sizes, `missing_glyphs` with the characters), in the locale given or the current one, with the screen left as it was. `ui_set_locale` (UI-35) is `ui.set_locale`: it switches the open screen and returns the milliseconds to the painted frame. The sample menu has only its English table, so they take `en` and its regions until sessions have a UI. `ui.widget` and `ui.screenshot` are not built.

## Evolution path

| Version | Phase | Contents | Trigger to move on |
|---|---|---|---|
| v1 | P2–P4 | Text, widgets, menus, HUD, data binding, controller navigation, glyphs, `euc_ui_core`, render feature (P2); mission objectives and the session browser (P3); race boards, the world map and race HUD (P4). `egui` remains the debug overlay | P5 needs 10-language localisation with RTL, accessibility, the pager and the phone |
| v2 | P5–P6 | ICU loc for 10 languages, RTL, accessibility, the pager and phone widgets narrative fills; the editor moves onto `euc_ui_core` with editor-shell v2 (P5) | City-density world UI or vector-heavy screens miss the GPU budget |
| v3 | P7 | GPU atlas fill, vello-class vector path only if the budget says so, world-space UI at city density (nameplate cap already cvar'd) | — |

The header matches the roadmap: stub at P1, v1 at P2, v2 at P5, v3 at P7.

## Risks and open questions

- **`LocKey` lives in `euc_reflect`.** Accepted (Interface requests). Crates outside UI import `euc_reflect::LocKey`, not the `euc_ui` re-export, so they gain no UI edge.
- **Screen-reader bridge** is built on Windows, macOS and Linux through AccessKit (UI-12, UI-28), but no screen reader has read it yet (their person checks). On Linux AccessKit brings an async runtime, allowed for this one use; a release that moves to zbus's `zruntime` needs a new decision (reviews/ui28-ruling.md). Mitigation: the tree, its updates and its requests are tested headless, and the AccessKit conversion is fed to AccessKit's own tree checker on every target.
- **Taffy cost** on the inventory grid. Mitigation: the wrap stays until layout exceeds 30% of UI CPU, which is the open-source table's replacement rule.
- **HDR paper white** missing from `FrameContext`. Mitigation: SDR UI until the renderer request lands.
- **MSDF on CJK** can blow the 64 MB atlas target. Mitigation: subset fonts per locale and LRU pages; the hard limit is 128 MB.
- **Open question**: whether world-space nameplates share the screen-space draw list or a second one. Current lean: a second list in the 3D pass, still capped by `ui.nameplates.max`.

## Design decisions

| ID | Decision | Rationale | Alternatives rejected |
|---|---|---|---|
| UI-D1 | Retained tree plus fine-grained signals | HUD updates a few fields, not a full rebuild | Immediate mode for shipping UI (`egui` stays a debug tool) |
| UI-D2 | `euc_ui_core` shared with the editor | One text and layout stack (README D8) | A second widget crate for the editor |
| UI-D3 | Extract bindings on the frame schedule | UI must not extend the sim tick | Reading the ECS world during layout |
| UI-D4 | Draw HUD after post at native resolution | Competitive text stays sharp | Upscaling the HUD with the scene |
| UI-D5 | Layout library behind our API | `taffy` can be replaced if the budget says so | Calling `taffy` types from game screens |
| UI-D6 | ICU for plurals and dates | Localisation is a P5 ship requirement, not an add-on | Hand-rolled plurals |
| UI-D7 | Missing keys are errors | A blank button is a content bug | Falling back to the key id in shipping builds |

