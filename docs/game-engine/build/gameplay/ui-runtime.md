# UI runtime build spec (`euc_ui`)

| | |
|---|---|
| Module spec | [gameplay/ui-runtime.md](../../modules/gameplay/ui-runtime.md) |
| Crates | `euc_ui` (L4), on `euc_ui_core` (L4: tree, signals, layout, styling, text); `euc_loc_tools` (L4, a tool: cooked string tables) |
| Level now | v1 with the P3 mission HUD and the menu cursor |
| Next level | bitmap fonts, text input and the core split (M1), styling and world-space UI for the 3D slice (P3a), session browser (P3b), v2 (P5), v3 (P7) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- About 14,400 lines, 64 tests: `UiTree`, style sheets, taffy layout, swash text with fallback and
  shadows, widgets, signals, controller navigation, screen stack, `LocKey` strings, `DrawList`,
  `UiFeature` on the GPU (matched to the CPU `Canvas`), the mission HUD (crosshair, hit markers,
  damage arcs, kill feed, objectives, minimap, world markers), `MenuCursor`, the sample menu and
  HUD with GPU goldens, `UiDriver` (keys through the input bridge) behind the `ui_*` agent tools.
- Bitmap fonts picked by `font-family`, at whole-pixel scale, sharing `euc_math::GlyphGrid` with
  the canvas `BitmapFont`.
- `euc_ui_core` (tree, signals, layout, styling, text, draw list, widget trait) with no renderer
  dependency; `euc_ui` re-exports it.
- UI-02 (done): `TextField` (caret, selection, IME preedit, clipboard) and `TextInput` from
  platform text events; `NameEntry` stays for controller-only grid entry.
- The session browser and lobby (UI-09, done): `SessionBrowser` (the model: rows, filter, sort,
  selection, party, ready check, commands out) and `SessionBrowserScreen`, with a golden; the game
  client passes online data in through `euc_client`'s conversions.
- UI materials (MAT-18, review): `DrawCmd::Material` quads drawn by Ui-domain materials behind
  the `materials` feature; their tint without it.
- Distance-field glyphs (UI-10, review): MTSDF fields made in the engine from swash outlines
  for text at `ui.msdf.min_px` and up or `text-rendering: geometricPrecision`.
- Fields on kernel jobs with hinted bitmaps until a run's fields land, ASCII prewarm, per-page
  LRU eviction and `bench_msdf` (UI-18, done).
- A field for every printable ASCII glyph of the engine font and a generator doing a fifth fewer
  instructions with the same bytes (UI-19, review).
- No holes where contours meet: a pass that mends a channel where the field, drawn, reads the
  wrong side deep inside a quad of texels; only `*` changes (UI-20, done).
- A bundled monospace font, JetBrains Mono Regular (OFL-1.1), behind the `mono-font` feature and
  picked by `font-family: monospace` (UI-22, done).
- Drawn touch controls (`TouchOverlay`, `TouchUi` with a "turn your phone" prompt,
  `thumb_layout`) over INPUT-19's touch view (UI-23, done).
- The accessibility tree, incremental updates, screen-reader requests as frame input, the audit
  and `ui_a11y_audit`, and AccessKit's bridge on Windows and macOS (UI-12, review).
- Messages and locales (UI-11, done): MessageFormat 2 messages with CLDR plurals and numbers
  (ICU4X, only in `euc_ui_core`), locale fallback through CLDR parents, a live pseudo-locale,
  `lint_tables` and `xtask loc-check`, and `bench_locale_switch`.
- The localisation audit of the open screens (`UiTree::loc_audit`) and the `ui_loc_audit` and
  `ui_set_locale` tools (UI-35, review).
- The system's language when `ui.locale` is empty: `euc_platform::preferred_locales` matched
  against the loaded tables by `match_locale` (UI-36, review).
- Screen readers on Linux, through AccessKit's AT-SPI adapter (UI-28, review).
- Menu narration: `MenuNarrator` in `euc_ui_core`, the speech hook and system voices in
  `euc_platform::speech`, and `ui.narration` live (UI-31, review).
- Cooked string tables (`.mloc`, `xtask loc-cook`) and `LocaleSet::switch`, which loads one language
  at a time (UI-34, review).
- Floating numbers (`NumberPops`, `FloatingNumbers`; UI-41, review), `@keyframes` animations with
  `opacity` that fades what is under it (UI-42, review), `Counter` and `Reel` (UI-43, review).
- Template parts with props and slots, keyed lists (`each`), conditions (`when`) and `KeyedRows` for
  rows built in code (UI-44, review).
- **Missing:** style inheritance, box shadows, `em`
  units, field generation within its budget, BiDi and complex scripts, a multi-line text field, ECS bindings, templates,
  transitions, world-space UI, HDR paper white, per-layer draw lists, partial atlas uploads, goldens
  beyond the sample menu and HUD, most of the agent surface (`ui_dump`, `ui_focus`, `ui_press`,
  `ui_text` and `ui_open` are built over the sample screens and `UiDriver`). Settings: 27 keys, 18 live.

## Work packages

### UI-01 Bitmap-font text in the widget tree

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** A style can pick a bitmap font (a grid of fixed-size glyphs from an image) for text widgets,
drawn with nearest sampling at whole-pixel scale, so a pixel-art game's Settings screen matches the
game.

**Read first.** `src/text.rs`; `euc_renderer::canvas::BitmapFont` and `layout_text`.

**API.** `TextSystem::add_bitmap_font(name: &str, desc: BitmapFontDesc, image: &[u8])` with
`BitmapFontDesc { glyph_w, glyph_h, columns, first_char, map: Vec<(char, u16)> }`; `font-family`
selects it; layout snaps to whole pixels.

**Steps.** 1. Share the glyph-grid layout with the renderer's `BitmapFont` (move the pure layout into
`euc_ui` or a shared helper; no duplicate). 2. Atlas entries for bitmap glyphs with nearest sampling.
3. The engine Settings screen can draw in a game's bitmap font, loaded at run time.

**Tests.** `bitmap_text_snaps_to_pixels`, CPU canvas golden of a generated 8x8 font, GPU match.

**Done when.** `cargo test -p euc_ui -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** No font or text from a pack is committed; tests generate their font.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7; record `reviews/done-sweep/UI-01.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### UI-02 Text input and IME

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | PLAT-04 | done |

**Goal.** A text field widget with caret, selection, clipboard and IME preedit, on platform's text
input events.

**Tests.** `ime_preedit_then_commit`, `selection_replace`, navigation leaves the field on controller.

**Done when.** `cargo test -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** `name_entry.rs` either uses it or stays for grid entry by design.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B5 (sample, passed), with UI-15 filed (P4m); record `reviews/done-sweep/UI-02.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### UI-03 Split out `euc_ui_core`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** Tree, signals, layout, styling and text move to `euc_ui_core` with no renderer or game
dependency, so the editor can use it later (editor-shell v2).

**Tests.** Moved tests pass; `cargo tree -p euc_ui_core` has no `euc_renderer`.

**Done when.** `cargo test -p euc_ui_core -p euc_ui`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** No public API breaks for games except import paths, re-exported from `euc_ui`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch2-ruling-a.md` A6, with the architect's sign-off (delegated) for the `("euc_ui", "euc_ui_core")` peer edge; record `reviews/done-sweep/UI-03.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### UI-04 Golden captures and agent surface

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | — | done |

**Goal.** GPU golden captures of the sample menu and HUD on the software driver, and `ui.*` tools
(dump the tree, focus, press, read text).

**Tests.** Goldens; contract tests.

**Done when.** `cargo test -p euc_ui -p euc_engine_mcp`; `cargo run -p xtask -- ci`.

**Review.** Agents drive menus through the same input bridge as players.

Still open:
- Person check (delegated, Decision Maker, 2026-11-22): sample_menu and sample_hud goldens viewed and accepted (`reviews/done-sweep/batch17-ruling-b.md` B7).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch17-ruling-b.md` B7, with its goldens viewed and accepted (delegated person check); record `reviews/done-sweep/UI-04.md`, on `main` e8dd633d (`ci-logs/done-sweep/main-ci-e8dd633d.log`, "ci ok", no skips; the code was read at e8dd633d). Every dependency is `done`.

### UI-05 Style inheritance, shadows and `em` units

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | UI-03 | done |

**Goal.** Inherited properties (font, colour), box shadows, `em` units.

**Tests.** Selector and inheritance tests; shadow golden.

**Done when.** `cargo test -p euc_ui_core -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** Restyle cost stays local to changed subtrees.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch7-ruling-b.md` B6; record `reviews/done-sweep/UI-05.md`, on `main` 022822a3 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### UI-06 World-space markers and the rotating minimap

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Nameplates drawn in the 3D pass with a depth test and measured decluttering, a minimap that
turns with the player with a round mask.

**Tests.** Goldens; `rotated_minimap_keeps_markers_aligned`.

**Done when.** `cargo test -p euc_ui -p euc_renderer`; `cargo run -p xtask -- ci`.

**Review.** `ui.nameplates.max` still caps the count.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6; record `reviews/done-sweep/UI-06.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### UI-07 Templates and ECS bindings

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | L | UI-03, REFL-02 | done |

**Goal.** `.mui` templates (tree, classes, bindings) loaded as assets, and bindings from ECS
components and resources to widget properties.

**Tests.** Template round trip and robustness test; `binding_updates_on_component_change`.

**Done when.** `cargo test -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** Templates are data; game screens are game content.

**Note (ECS-22).** A binding names its type by path (`game::Health.current`) or by a short name
only one reflected type has. A game's UI loader calls `UiTemplate::check(&world)` once the world
has its registrations, in development builds and in tests: it names an unknown or ambiguous type.
At runtime such a row reads nothing and counts in `ExtractStats::unresolved`, and rows resolve
again when the world or its reflected registrations change.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-b.md` B2, with the architect's sign-off (delegated) for its `euc_ecs` change; record `reviews/done-sweep/UI-07.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### UI-08 Transitions and HDR output

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | — | done |

**Goal.** Property transitions (opacity, transform, colour), separate draw lists per layer, partial
atlas uploads, and paper white from the renderer on HDR targets.

**Tests.** Transition timing tests; HDR golden.

**Done when.** `cargo test -p euc_ui`; `cargo run -p xtask -- ci`.

**Review.** Reduced-motion profile disables transitions.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-b.md` B6; record `reviews/done-sweep/UI-08.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### UI-09 Session browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | M | ONLN-04 | done |

**Goal.** A generic session browser and lobby screen model (list, filter, join, party members) over
the online client.

**Tests.** Model tests with a fake client; menu golden.

**Done when.** `cargo test -p euc_ui -p euc_online`; `cargo run -p xtask -- ci`.

**Review.** No online calls from UI code; the game client passes data in.

**Built.** `euc_ui::session_browser`. `SessionBrowser` is the model: the game client passes in
`SessionRow`s (an opaque `SessionKey`, display name, mode, region, players, cap, ping, party members
in it), the party as `LobbyMember`s (leader, local, ready, presence) and a `BrowserStatus` (idle,
loading, joining, failed with a reason id). It keeps a `SessionFilter` (search, mode, region, hide
full, ping ceiling), a `SessionSort` (best, players, name; ties by name then key, so the order never
depends on arrival order) and the selection by key, which follows its session through a refresh.
`join_selected` hands back `BrowserCommand::Join` once, never for a full or hidden session and
never while a join is out; `toggle_ready` hands back the local member's ready check; nothing in the
model changes party or session state, which comes back in from the client. `SessionBrowserScreen`
shows the model with the engine's widgets on a menu screen (`show`, `command`, `close`, as the
Settings screen does): title, filter row, sessions in a scrolling list, status line, party, and
Join, New session, Refresh, Ready, Leave party and Back. A filter control changes the model; the
other controls return a `BrowserCommand`. A rebuild keeps focus on the same session or control.
`BrowserStyle` names the classes, `BROWSER_STYLE` styles the defaults and `BROWSER_STRINGS` with
`BROWSER_BUTTON_STRINGS` are the English text (`add_browser_strings`). `euc_ui` has no online
dependency and makes no call: `euc_client` (L5, `online` feature) converts with `session_row`,
`lobby_members`, `session_key` and `session_id`. Tests: `euc_ui/tests/session_browser.rs` (10: the
model's sort, filter, selection, join and ready check on data a fake client hands over, and the
screen driven through the input bridge), the `session_browser` golden at 640 by 400 in
`tests/goldens.rs` (GPU against the canvas and the PNG), and `euc_client/tests/lobby.rs`, where a
party and its private session on `FakeOnline` reach the browser and its Join command reaches
`join_session`. The golden helpers now take the frame size from the tree. Not built: a list of
sessions beyond the party's own (the services have no listing call until matchmaking, ONLN-08),
a search text field on the screen (the model filters by `search`), invites and kick on the screen,
and the `.mui` template form.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch23-ruling-b.md` B4 (sample, passed), with UI-16 filed; record `reviews/done-sweep/UI-09.md`, on `main` 24a8b6ca (`ci-logs/done-sweep/main-ci-24a8b6ca.log`, "ci ok", no skips; the code was read at 24a8b6ca). Every dependency is `done`.

### UI-10 Distance-field glyphs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | UI-05 | done |

**Goal.** Text at or above `ui.msdf.min_px` (and text a style asks to keep its shape) is drawn
from distance-field glyphs, so it stays sharp when a `transform` scales it, at any display scale
and, later, on world-space quads. Small text keeps the hinted coverage bitmaps it has now. The
fields are made in the engine from the outlines swash already gives, with no new crate.

**Read first.** Module spec: "Text", What to build item 8, the glyph atlas in "Data formats",
the `bench_msdf` budget, "Risks" (MSDF on CJK). `euc_ui_core/src/text.rs` (`GlyphAtlas`,
`TextSystem::glyph`), `widget.rs` (`PaintCx::text_px`), `draw.rs` (`DrawCmd`, `Placement`,
`shadow_coverage`), `raster.rs` (`Canvas`), `style.rs` (inherited properties), `euc_ui/src/gpu.rs`
and `ui.wgsl`. Chlumsky's MSDF thesis and msdfgen's edge colouring and error correction, read as
algorithms (no code taken).

**Change.** `euc_ui_core`: `src/field.rs` (new: shapes from outlines, edge colouring, the field
generator), `text.rs` (field pages in the atlas, `TextSystem::field_glyph`, the threshold),
`draw.rs` (`DrawCmd::FieldGlyph`, `field_coverage`), `raster.rs`, `widget.rs`, `style.rs`
(`text-rendering`), `tree.rs` (`UiTree::set_field_min_px`). `euc_ui`: `gpu.rs` (RGBA8 pages, the
new quad kind), `ui.wgsl`, `lib.rs` (`UiSettings::field_min_px`). `ui-runtime.settings.ron`:
`ui.msdf.min_px` live.

**Decision: MSDF with a true distance in alpha (MTSDF).** One RGBA8 texel holds three
pseudo-distance channels whose median rebuilds sharp corners at any magnification, and the true
signed distance in alpha, which soft shadows (and later outlines and glow) read. A single-channel
SDF rounds every corner once the glyph is drawn much larger than its field; fixing that needs a
larger field per glyph, which costs more atlas than the extra channels. The module spec already
plans RGBA8 MSDF pages.

**API.**

```rust
// euc_ui_core::field
pub struct Shape { /* contours of line and quadratic edges, cubics split into quadratics */ }
impl Shape {
    pub fn new() -> Self;
    pub fn move_to(&mut self, p: (f64, f64));
    pub fn line_to(&mut self, p: (f64, f64));
    pub fn quad_to(&mut self, c: (f64, f64), p: (f64, f64));
    pub fn cubic_to(&mut self, c1: (f64, f64), c2: (f64, f64), p: (f64, f64));
    pub fn close(&mut self);
    pub fn bounds(&self) -> Option<[f64; 4]>;
}
pub struct Field { pub width: u32, pub height: u32, pub texels: Vec<[f32; 4]>, pub suspect: u32 }
pub fn generate(shape: &Shape, width: u32, height: u32, limit: f64) -> Field;
impl Field { pub fn median(&self, x: u32, y: u32) -> f32; pub fn to_rgba8(&self, range: f64) -> Vec<u8>; }

// euc_ui_core::text
pub const FIELD_EM_PX: f32 = 48.0;
pub const FIELD_RANGE: f32 = 12.0;
pub const FIELD_MIN_PX: f32 = 24.0;
impl TextSystem {
    pub fn field_glyph(&mut self, font: FontId, id: u16) -> Option<AtlasGlyph>;
    pub fn uses_field(&self, font: FontId, size_px: f32, rendering: TextRendering) -> bool;
    pub fn set_field_min_px(&mut self, px: f32);
    pub fn prepare_fields(&mut self, font: Option<FontId>, text: &str) -> usize;
}
impl UiTree { pub fn set_field_min_px(&mut self, px: f32); }
// euc_ui: UiSettings::field_min_px, FIELD_MIN_PX_KEY
impl AtlasPage { pub fn channels(&self) -> u32; pub fn texel(&self, x: u32, y: u32) -> [u8; 4]; }

// euc_ui_core::draw
DrawCmd::FieldGlyph { rect: Rect, page: u16, uv: Rect, color: Color, range: f32, blur: f32 }
pub fn field_coverage(rect: Rect, uv: Rect, range: f32, blur: f32, x: f32, y: f32,
                      texel: impl Fn(u32, u32) -> [u8; 4]) -> f32;

// euc_ui_core::style
pub enum TextRendering { Auto, Geometric, Hinted }   // `text-rendering`, inherited
```

**Steps.**
1. `field.rs`: a shape from move, line, quadratic and cubic commands (cubics become quadratics
   within a twentieth of a texel); edge colouring by corners (an angle over about 8 degrees);
   per texel the nearest edge of each colour by true distance, its pseudo-distance in that
   channel, and the true distance in alpha; a sign pass against the non-zero fill of the outline,
   so contour direction does not matter; the clash pass that sets texels whose channels would
   interpolate into a false edge to their median. Only `+ - * /` and `sqrt` in `f64`, so the
   same outline gives the same bytes on every platform.
2. The atlas keeps RGBA8 field pages beside the R8 coverage pages; a page says how many channels
   it has. A glyph's field is made once at `FIELD_EM_PX` and serves every size.
3. `PaintCx::text_px` draws a vector font's glyph from its field when `uses_field` says so:
   `text-rendering: geometricPrecision` always, `optimizeLegibility` and `optimizeSpeed` never,
   `auto` at `ui.msdf.min_px` and above (font size times UI scale). Bitmap fonts never.
   Field glyphs keep their fractional pen position. Text shadows of field glyphs read the alpha
   channel: a Gaussian edge of the style's blur, as box shadows are blurred.
4. `Canvas` and `ui.wgsl` sample the field bilinearly by hand (four loads, the same `f32` order)
   and give one pixel of anti-aliasing at the drawn scale, so the GPU matches the canvas.
5. `ui.msdf.min_px` read by `UiSettings`, applied with `UiTree::set_field_min_px`.

**Tests.** `field.rs`: a square's median and alpha against its analytic distances; a circle of
quadratics against `|p - c| - r`; the same field for either contour direction and a ring's hole;
a corner kept sharp by the median where one channel rounds it; determinism. `text.rs`: the
engine font's glyphs drawn from their fields at 24, 48, 96 and 200 px against swash's unhinted
coverage at that size (mean and worst error, no stray texels); one field serves every size;
the atlas bytes do not depend on the order glyphs were made in. Paint: field glyphs at and above
the threshold, bitmaps below, `text-rendering` forcing either way, bitmap fonts never. GPU: field
glyphs and their shadows, plain and under a `transform` scale, against the canvas on lavapipe.

**Settings.** `ui.msdf.min_px` live (8 to 64 px, 24 by default). The field's em size and range are
constants, not settings: they change atlas memory and shader cost together and are not a player
or game choice yet.

**Done when.** `cargo test -p euc_ui_core -p euc_ui` and `cargo run -p xtask -- ci` pass.

**Review.** No new crate. Goldens whose text is 24 px or more change and are listed for approval.
A field glyph's GPU coverage stays within the canvas tolerance. The generator's cost per glyph is
measured and stated against the `bench_msdf` budget.

**Built (review).** As above, with these choices:
- **MTSDF, made in the engine.** No crate: msdfgen is C++ behind FFI and `fdsm`, its Rust port, is young,
  and swash already gives outlines. The generator follows msdfgen's published algorithms
  (simple edge colouring with a fixed seed, pseudo-distances, the legacy clash pass) written
  from the descriptions. The alpha channel's true distance is what soft shadows read, and is
  ready for outlines and glow.
- **The outline of the fill.** Ubuntu Light's `&` and `@` cross themselves, and variable and
  CFF fonts overlap contours; edges inside the fill would draw false edges. Each edge is
  sampled twice a texel and kept only where the fill differs on its two sides (refined by
  bisection), turned so the fill is on its left, and the pieces chained into new contours.
  A glyph whose field still looks wrong (`Field::suspect`) draws from coverage bitmaps.
- **A 48 px em and 12 texels of range.** At a 32 px em the thinnest strokes of Ubuntu Light
  (about 1.5 texels across the `&`) left holes when magnified; 48 px has none from 24 to 200 px.
  The range gives shadows room (a sixth of the font size past the outline at 24 px and up) and
  one pixel of anti-aliasing down to an eighth of the em. About 8 KB a Latin glyph; a 4 MB page
  holds about 500.
- **Distances are measured only to `limit` (7 texels).** Bytes clamp at 6 anyway; edges whose
  boxes are farther are skipped, which with Newton's method in place of bisection took a glyph
  from 2.3 ms to about 0.4 ms in a release build here.
- **`text-rendering` picks.** It is CSS's own property and inherited, so a world-space or
  zooming panel asks once; `auto` follows `ui.msdf.min_px` at the drawn size. The draw does not
  look at ancestors' `transform`, so text a transform scales up should say
  `geometricPrecision`.
- **The session browser golden changed**: its 24 px title now draws from fields.

Provisional on: MTSDF over single-channel SDF; the em size and range as constants, not
settings; no new crate; the `text-rendering` mapping.

Still open:
- Generation costs about 0.4 ms a glyph in release here, against the module's 60 µs target
  and 150 µs hard limit (`bench_msdf`, not built). It runs on the painting thread; making it
  on a job, prewarming a font's Latin set at load, and the GPU fill of v3 are later work.
  `prepare_fields` lets a game make them behind a loading screen now.
- Atlas pages are cleared whole when either kind runs out (four of each); LRU eviction and
  CJK subsetting are the module's open risk.
- World-space quads (a 3D text renderer) can place `field_glyph` entries scaled by
  `size / FIELD_EM_PX`; none is built. Rotation is not drawn yet (no rotating text command).
- Edges near a stem junction move by up to about 0.6 px at 200 px (the median's known
  rounding at concave corners); no hole or blot at any tested size.
- Carried to UI-18 (delegated review, Decision Maker, 2026-11-28): `reviews/done-sweep/retro-UI-10.md` S1, field generation over its hard limit on the painting thread.
- Person check (delegated, Decision Maker, 2026-11-28): approved, reviews/done-sweep/batch27-ruling-C.md P14. Approve the changed `session_browser` golden (title in field glyphs).
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-20, reviews/done-sweep/batch27-ruling-C.md P15. Run `cargo test -p euc_ui --test fields --test goldens` on a real GPU: field glyphs must
  match the canvas there as on lavapipe.
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch27-ruling-C.md P16. Look at large field text (`text-rendering: geometricPrecision` under `transform: scale(5)`)
  and its soft shadow, and accept the look against hinted text at 24 px.
- Person check (delegated, Decision Maker, 2026-11-28): accepted, reviews/done-sweep/batch27-ruling-C.md P17. The provisional choices: MTSDF over single-channel SDF, the em size (48 px) and range (12) as constants rather than settings, no new crate, and the `text-rendering` mapping.

**Spec.** Task slicing step 4.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, with #662 retro-reviewed (`reviews/done-sweep/retro-UI-10.md`, no B; S1 filed as UI-18); the golden approved (P14) and its provisional choices accepted (P17); carries: UI-18, a real GPU run to VER-20 (P15), the look to VER-23 (P16); record `reviews/done-sweep/UI-10.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### UI-11 Messages and locales (MessageFormat 2, plurals, numbers, missing-key lint)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-10 | done |

**Goal.** Messages in ten languages with correct plurals, numbers and selects, locale fallback
through CLDR parents, a live pseudo-locale, a missing-key lint a game's build can run, and the
locale-switch budget measured. Ruling: reviews/ui11-ruling.md (points 2 to 11 are the API, data
and tests).

**Read first.** That ruling; spec Localisation pipeline, Data formats, Performance budgets, UI-D6
and UI-D7; `euc_ui_core/src/loc.rs`; REFL-06.

**Done when.** Ruling point 15.

**Review.** Ruling point 15, plus: when UI-12 has merged, accessibility names re-resolve on a
locale switch, and `A11yUpdate::language` is the normalised tag.

**Ruling.** reviews/ui11-ruling.md (Decision Maker, delegated, 2026-12-19): the outline's XL UI-11
is split into seven packages. This first slice is messages and locales; BiDi, shaping and line
breaking are UI-32, and the rest are UI-33 to UI-38 below. Messages are MessageFormat 2 with an
in-house parser, not Fluent. ICU4X (`icu_plurals`, `icu_decimal`, `icu_locale`, 2.4 line,
Unicode-3.0, already on `deny.toml`'s allow list) is approved with compiled data, only through
`euc_ui_core`. The locale-switch budget row is "Locale switch at runtime (500-widget menu, table
parse included)", 100 ms target and 300 ms hard limit, measured by `bench_locale_switch`. No font
is added. UI-13 now depends on UI-11 and UI-32.

**Built.**
- `euc_ui_core::loc` is a folder (`mod.rs`, `mf2.rs`, `lint.rs`), re-exported by `euc_ui`.
- `mf2.rs`: the MessageFormat 2 subset, parsed when a string is added to a table, so formatting
  never parses. Simple messages with `{$var}`, `{$var :number}`, `{$var :integer}`,
  `{$var :string}`, `{|literal|}`, number literals and the escapes `\{ \} \| \\`; complex
  messages with `.input` declarations and a quoted pattern or `.match` over one or more
  selectors (exact number keys win over plural categories; exactly one all-`*` variant).
  `:number` and `:integer` take `select` (`plural`, `ordinal`, `exact`),
  `minimumFractionDigits`, `maximumFractionDigits` and `useGrouping` (`auto`, `never`).
  `.local`, markup, attributes and other functions are errors (`LocError::Unsupported`,
  `UnknownFunction`, `BadOption`), as is `{name}` without `$` (`LocError::LegacyPlaceholder`).
  `Message::parse`, `Message::variables`, `LocError` (`thiserror`), and `UiError::Loc { id,
  error }` from `StringTable::insert` and `from_ron`.
- Plural categories, locale digits, separators and grouping come from ICU4X's compiled CLDR data
  (`icu_plurals`, `icu_decimal`, `icu_locale` 2.4, `default-features = false`,
  `compiled_data`), built once when a locale is chosen. No ICU type is in a public signature:
  the engine's `PluralCategory { Zero, One, Two, Few, Many, Other }` is.
  `Strings::plural_category(n, ordinal)` and `plural_categories(ordinal)`. `deny.toml` bans the
  three crates outside `euc_ui_core`, and AGENTS.md "Licences" records the decision.
- A placeholder with no function formats as before (`LocArg`'s `Display`, no grouping). A missing
  argument draws `{$name}` and is reported through `take_missing`; nothing panics.
- Tables: a value is a message or `(text: "…", comment: "…", max_chars: Some(24), context: "…")`
  (`StringEntry`; `StringTable::entry`, `message`, `ids`, `insert_entry`). A game keeps
  `strings/<locale>/<feature>.ron`. Tags are normalised (`normalise_locale`: `pt_br` is
  `pt-BR`); `set_locale("fr-CA")` with only `fr` loaded reads `fr` through CLDR parents
  (`LocaleFallbacker`), and fails only when nothing in the chain is loaded. `Strings::locale()`
  is the normalised tag asked for. A key served from the fallback (source) table while another
  locale is current is drawn and reported by `take_missing` (UI-D7).
- `BROWSER_STRINGS` and the Settings screen's `SCREEN_STRINGS` read `{$name}`; their doc
  comments say so. The sample menu's text comes from `SAMPLE_MENU_STRINGS`, which
  `sample_menu` adds as its `en` table (the goldens are unchanged).
- `PseudoLoc::Expanded` accents a message's literal text only, never argument values, then pads
  by 40%. `ui.pseudo_loc` is live: `UiSettings::pseudo_loc` reads `off` and `expanded` (`rtl`
  reads as `off` until UI-32), and `apply` calls `set_pseudo`.
- The lint: `lint_tables(source, others, code_ids) -> Vec<LocIssue>` with `LocIssueKind`
  (errors `MissingKey`, `Syntax`, `UnknownVariable`, `BadLocale`; warnings `StaleKey`,
  `PluralCategoryNotCovered`, `TooLong`) and `LocSeverity`; `StringTable::read_ron_lenient`
  keeps entries that do not parse so the lint reports every one. `cargo run -p xtask --
  loc-check --strings <dir> [--rust <dir>]… [--source en]` reads every locale folder, takes code
  ids from REFL-06's scan of the `--rust` folders, prints every issue and exits 1 on an error.
  `xtask check-deps` (so `ci`) runs a "loc check" step beside "loc key check" over
  `euc_ui_core/tests/fixtures/strings/` (en, fr, ru, ar, ja; `fixture.*` ids, used by no game).
- `bench_locale_switch` (`euc_ui_core/tests/bench_locale_switch.rs`, ignored, on
  `euc_verify_harness::bench`): 50 panels of ten 16 px labels over generated 500-id `en` and
  `fr` tables (French text 1.4 times longer, 50 plural matches, 50 `:number`); a sample parses
  the `fr` RON, adds it, switches and updates to the first painted frame. In a release build in
  this container: cold switch median 1.84 ms over 15 samples, warm switch (both tables loaded)
  0.68 ms. `verify/baselines/reference/euc_ui_core.json` has the row with no samples.
- Size: `xtask web`'s 2D fixture's `game_bg.wasm` went from 10,016,625 to 10,017,140 bytes
  (+515 B; the fixture formats no message, so the CLDR data is not linked in), well under the
  1 MB that would move per-locale data into UI-34.

**Tests.** `euc_ui_core` (`tests/loc.rs`): `mf2_simple_messages_and_escapes`,
`mf2_rejects_bad_syntax_without_panic` (with a `ui_message` target and MF2 seeds in
`fuzz_decoders`), `mf2_legacy_placeholder_is_an_error`, `plural_categories_for_the_ten_locales`,
`plural_select_uses_visible_fraction_digits`, `ordinal_select_in_english`,
`exact_number_keys_beat_categories`, `string_select_for_gender`,
`number_formatting_follows_the_locale`, `unannotated_placeholders_format_as_before`,
`missing_argument_draws_fallback_and_is_reported`,
`locale_tags_normalise_and_fall_back_through_cldr_parents`,
`keys_served_from_the_fallback_table_are_reported_missing`,
`pseudo_expanded_leaves_arguments_alone`, `rich_entries_read_with_comment_and_max_chars`,
`lint_finds_each_issue_kind`; `lookup_formats_switches_and_reports_missing` now expects
`menu.quit`, served from the fallback, to be reported; `the_generated_tables_switch_cleanly`
beside the bench. `euc_ui` (`tests/loc.rs`): `engine_strings_are_valid_messages`,
`locale_switch_relabels_the_sample_menu_and_browser`, `pseudo_loc_setting_is_read_and_applied`.
`euc_settings`: `catalogue_strings_are_valid_messages`. `xtask`:
`loc_check_passes_on_the_fixtures`, `loc_check_fails_on_a_missing_key`.

**Still open.**
- Plain `ar` formats with Latin digits: CLDR 46 made them Arabic's default, so the test checks
  Arabic-Indic digits under `ar-EG` and `ar-u-nu-arab`, and Latin under `ar` and
  `ar-u-nu-latn` (the ruling expected `ar` to give Arabic-Indic digits).
- Accessibility names re-resolving on a locale switch is checked once UI-12 (#1110) merges.
- The operating system's language is UI-36 (review).

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1120. Accessibility names re-resolve on a locale switch and the update carries the normalised tag (`a11y_locale_switch_renames_nodes`), which closes the Still open line on UI-12. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### UI-12 Accessibility tree

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-07 | review |

**Scope.** An accessibility tree and the platform bridge. Gate: sample-menu audit.

**Ruling.** reviews/ui12-ruling.md (Decision Maker, 2026-12-18): the model in `euc_platform::a11y`, AccessKit through `euc_platform`'s `accessibility` feature with the Windows and macOS adapters only, requests as UI frame input, `ui.screen_reader`, the audit and its tool, and the follow-ups UI-28 to UI-31.

**Spec.** Task slicing step 9; [ui-runtime.md](../../modules/gameplay/ui-runtime.md) "Accessibility"; [platform.md](../../modules/core/platform.md) Implementation status.

**Done when** (from the ruling). `cargo test -p euc_ui_core -p euc_ui -p euc_platform --features euc_platform/accessibility`, `cargo run -p xtask -- check-server`, `check-settings`, `cargo check -p euc_platform --no-default-features --features window,accessibility --target x86_64-pc-windows-msvc` and `--target aarch64-apple-darwin`, then `cargo run -p xtask -- ci` with cargo-deny run.

**Review.** The role mapping table (the spec's "Human review required"); requests produce the same commands as keys and clicks; no `cfg` in callers; no allocation with no screen reader; `accesskit_unix` absent from `Cargo.lock`'s resolve for every workspace build.

**Built (review).**
- `euc_platform::a11y` (always built): `A11yNodeId`, `A11yRole` (moved from `euc_ui_core`, with `Window`), `AccessibilityNode` (id, role, name, label, value, range, checked, disabled, modal, live, bounds, actions, children; `focused` moved to `A11yUpdate::focus`), `A11yRect`, `A11yRange`, `A11yLive`, `A11yActions`, `A11yAction`, `A11yRequest`, `A11yUpdate`. With `accessibility` (`window`, `accesskit` 0.25, `accesskit_winit` 0.34 without defaults on Windows and macOS only): `to_accesskit`, `request_from_accesskit`, `TOOLKIT_NAME`. `ScreenReaderBridge` (with `window`): `new`, `inactive`, `SUPPORTED`, `window_event`, `is_active`, `take_full_request`, `update`, `take_requests`; it does nothing off Windows and macOS or without the feature.
- `euc_ui_core`: depends on `euc_platform` (no features) and re-exports `A11yRole` and `AccessibilityNode` at their old paths. `UiTree::accessibility_tree` replaces `accessibility()`; `a11y_id`, `a11y_node`, `a11y_revision`, `set_a11y_label`, `set_a11y_hidden`, `is_a11y_hidden`; `UiFrameInput::a11y` applied first in `handle_input`; `UiEvent::SetValue(f32)`; `Widget::range` and `Widget::live`; `A11yTracker` and `a11y_audit` with `A11yIssue` and `A11yIssueKind` (`src/a11y.rs`, `src/tree/a11y.rs`).
- `euc_ui`: `Slider` takes `SetValue` and gives a range, `ProgressBar`, `Meter` and `RingMeter` give a 0..1 range, `Toast` and `Subtitle` are polite live regions; `TemplateNode::a11y` (`TemplateA11y { label, hidden }`); `UiDriver::a11y`; `SCREEN_READER_KEY`; the sample HUD names its meter and compass; the `ui_a11y_audit` tool beside `ui_dump` (catalogue regenerated).
- `euc_client`: `euc_platform` with `accessibility` on native targets only; `open_window` opens hidden, makes the bridge and shows the window when `ui.screen_reader` is on and `ScreenReaderBridge::SUPPORTED`; `run.rs` passes every window event to the bridge first; `update_ui` takes requests into the frame's input, resets the tracker on a full-tree request and sends updates only while the bridge is active. `examples/a11y_menu.rs` opens the sample menu (with a slider) in a window for the person checks.
- `ui.screen_reader` (Toggle, default true, Machine, restart, live) in `ui-runtime.settings.ron`.
- `engine/Cargo.toml` and the lock: `accesskit` 0.25.2, `accesskit_winit` 0.34.3, `accesskit_consumer` 0.39.3 (dev), with `accesskit_windows`, `accesskit_macos` and `accesskit_ios` under the adapter; no other new crate. `deny.toml`: wrappers for `accesskit`, `accesskit_winit`, `accesskit_consumer` and the three adapters; `accesskit_unix` denied. `xtask/src/server.rs`: `accesskit` in `FORBIDDEN`. AGENTS.md "Licences" paragraph.
- Choices where the ruling left room or the code disagreed: the bridge type exists with `window` (not only `accessibility`), so the browser client, which builds without `accessibility`, carries no `cfg`; `ScreenReaderBridge::inactive()` and `SUPPORTED` were added for headless clients and the hidden-window decision; a node with a value or range is not decoration (so `Compass` and `Minimap` are read, and the audit names them when unlabelled); `Toast`, the widget `ToastFeed` drives, is the polite one; the audit counts a node as a control by its role as well as its actions, so a disabled unnamed button is still found; `accesskit_ios` is in the lock for iOS targets (the adapter's dependency) and gets a wrapper entry.

**Tests.** `euc_ui_core/tests/a11y.rs`: `a11y_ids_hold_across_frames_and_change_on_reuse`, `a11y_tree_has_one_root_and_matching_children`, `a11y_update_is_none_when_nothing_changed`, `a11y_update_sends_only_changed_nodes`, `a11y_label_override_and_hidden_subtree`, `a11y_requests_match_keys_and_clicks`, `a11y_set_value_clamps_and_snaps`, `a11y_requests_outside_scope_are_ignored`, `a11y_locale_switch_renames_nodes`. `euc_ui/tests/a11y.rs`: `sample_menu_passes_the_a11y_audit`, `sample_hud_tree_reads_without_an_os`, `audit_finds_an_unnamed_button`, `template_a11y_label_and_hidden`, `the_driver_replays_screen_reader_requests`; `agent_surface::tests::ui_a11y_audit_reads_the_sample_screens_clean`. `euc_platform/tests/a11y.rs` (feature `accessibility`, runs on Linux): `updates_build_a_valid_accesskit_tree`, `partial_updates_apply`, `requests_convert_from_accesskit`. `xtask`: `a_shared_crate_with_screen_readers_is_refused`. The HUD allocation test passes unchanged.

**Still open:**
- Person check: NVDA on Windows 10 or 11 (`cargo run -p euc_client --example a11y_menu --no-default-features`) reads the window's and menu's titles, each button, the toggle's state and the slider's value; Tab and arrow focus is announced; NVDA's activate and the slider's up and down work; the focus rectangle sits on the widget at 100% and 200% display scale.
- Person check: VoiceOver on macOS does the same with VO-Space and VO-arrows.
- Read (delegated, `reviews/done-sweep/sweep11-ruling.md`): the twelve role choices are sound, but text nodes put their words in AccessKit's label, and AccessKit names a `Role::Label` node from its value, so text, prompts, toasts and subtitles had no name on Windows and toasts and subtitles were never announced. Fixed: `to_accesskit` sets the value (`text_has_a_name_an_adapter_reads`). The NVDA and VoiceOver trials above should also check that a toast and a subtitle are announced. Once the fix is gated, those trials may be carried to VER-23 and this WP marked by a delegated review.
- `cargo check -p euc_client` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` could not run in the Linux container: `libmimalloc-sys`'s build script needs an MSVC toolchain (`lib.exe`) and an Apple clang (`-arch`), which the container does not have. `euc_platform`'s adapter code checks on both targets; the client's use of it is `cfg`-free and builds on Linux.
- `cargo run -p xtask -- ci` was not run in full (hours); the targeted checks under Done when were.
- Orca on Linux is carried by UI-28, not a condition of this WP.

### UI-13 v3: GPU atlas fill and dense world UI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | UI-11, UI-32 | todo |

**Scope.** GPU atlas fill, a vector path if the budget needs it, world-space UI at city density.

**Spec.** Evolution path v3.

### UI-14 Move the `ui_*` agent surface into `euc_ui`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | S | — | done |

**Scope.** The `ui_*` tools live in `euc_engine_mcp/src/ui.rs` today. Move them into `euc_ui`
behind its `tools` feature, over an optional dependency on `euc_agent_surface` without `host`, as
diagnostics' `mem_*` surface did (MEM-05). `euc_engine_mcp` only registers the surface and keeps
its tests passing unchanged. Tool names, schemas and versions do not change.

**Spec.** [engine-mcp](../../modules/ai-tooling/engine-mcp.md), "Where module surfaces live"; this
module's spec.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_ui --features tools`; `cargo test -p euc_engine_mcp --test contract`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch20-ruling-a.md` A10, with the Done when line added; record `reviews/done-sweep/UI-14.md`, on `main` b667ab27 (`ci-logs/done-sweep/main-ci-b667ab27.log`, "ci ok", no skips; the code was read at b667ab27; main a23930bc adds only #567 (`euc_replication`) and #568 (`euc_physics`, tested with its dependents in `ci-logs/phys30-targeted-75f2c7e5.log`)). Every dependency is `done`.

### UI-15 AltGr text in a text field

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | UI-02 | done |

**Goal.** Off the P3b → P4 gate. Filed by the UI-02 done ruling (`reviews/done-sweep/batch17-ruling-b.md` B5). `TextInput::edits`
treats any held Ctrl as a shortcut, and Windows reports AltGr as Ctrl+Alt, so AltGr characters (`@`,
`€`, `{` on many European layouts) would be dropped. Track Alt, and pass `Char` through when both
are held.

**Tests.** Ctrl+Alt then `Char('@')` inserts `@`.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (text fields).

**Built (review).** `TextInput` tracks Alt as well as Ctrl. Ctrl and Alt held together (AltGr on Windows) pass characters through as text and make no shortcut. Test: `tests/text_field.rs::altgr_characters_are_text_not_shortcuts`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch27-ruling-C.md`, clear in `reviews/p4m-b2-pr589-review.md` (S6 filed as UI-17); record `reviews/done-sweep/UI-15.md`, on the full ci at 1d9f28ee (`ci-logs/done-sweep/main-ci-1d9f28ee.log`, "ci ok"; later changes to its crates are additive, per the ruling). Every dependency is `done`.

### UI-16 Session browser: party cue and leader label

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | UI-09 | done |

**Goal.** Off the P3b → P4 gate. Filed by the UI-09 done ruling (`reviews/done-sweep/batch23-ruling-b.md` B4), from the two nits in
`reviews/ui09-pr410-review.md`, unfixed on main.
- N1: the party row is marked by colour only (`.sessions-row-party`, `session_browser.rs`). Add a
  text cue.
- N2: a ready leader loses the "Leader" label. Show it independently of the ready state.

**Tests.** The party row carries its text cue; a ready leader still shows "Leader".

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (session browser).

**Built.** A session row holding the player's party uses `sessions.row.party` (or `sessions.row.unmeasured.party`), which say "Your party" in text as well as by colour. The leader's line is `sessions.member.leading` ("{name}  Leader  {state}"), so a ready leader still shows "Leader". The `session_browser` golden is re-blessed. Tests: `tests/session_browser.rs::the_screen_lists_sessions_and_the_party`, `tests/goldens.rs::session_browser_matches_its_golden`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row UI-16; record `reviews/done-sweep/UI-16.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### UI-17 Modifiers clear when focus is lost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | UI-15 | done |

**Scope.** No modifier is reset when the window loses focus. After Alt-Tab the Alt release is
often never delivered, so `alt` sticks and Ctrl+A, C, X and V stop working in text fields until
Alt is pressed again; Ctrl and Shift have the same weakness. Clear Ctrl, Alt and Shift on focus
loss, or on a frame with no key events where the platform sends no focus event. Filed by the
review of #589 (`reviews/p4m-b2-pr589-review.md` S6).

**Tests.** Alt pressed, focus lost with no release, focus back: Ctrl+A selects all in a text
field.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (text input), UI-15.

**Built.** Batch 7. The fix is in the platform, so it covers the action map as well
as text fields. After the review of #714 it releases every held input, not only the modifiers: a
movement key held across Alt-Tab (or Cmd-Tab on macOS, where winit sends no synthetic releases)
would otherwise stick. `RawInput` keeps the keys pushed as down, in order, and a bit for each
mouse button; `set_window_focused(false)` (the client calls it on winit's `Focused(false)`) pushes
a release for each still down, once. Buttons the raw input thread left down are released first by
its own hand-off, so none is released twice. Every winit platform sends that focus event, so the
frame-based fallback the scope allows is not needed. Tests: `euc_platform`
`losing_focus_releases_every_key_and_button_left_down` (Ctrl, a held W, Alt and the right button
are released once each, in the order they went down; a released key, a released button and a
repeat are not); `euc_ui` `tests/text_field.rs::modifiers_clear_when_focus_is_lost` (Alt down,
focus lost and back, then Ctrl+A selects all; without the focus loss the stuck Alt makes it no
shortcut).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m5-ruling.md` row UI-17; record `reviews/done-sweep/UI-17.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### UI-18 Distance-field glyphs within their budget, off the painting thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | UI-10 | done |

**Goal.** A frame never makes a distance field on the painting thread when the UI has a job
pool: a glyph whose field is not ready draws as a hinted bitmap, its field is made on a kernel
job, and the text run swaps to fields in one frame once every field it needs has landed. The
generator is profiled and made faster without changing a byte of its output, and `bench_msdf`
records its cost per glyph against the module's row. A font's printable ASCII fields are made
on jobs as it loads, so most Latin text never waits. The atlas evicts the least recently used
page of a kind instead of clearing every page, so running out of room regenerates one page's
glyphs, not every visible field.

**Read first.** Module spec: "Text" (the MSDF atlas, "generated on demand into atlas pages (GPU
compute or CPU job)"), "Data formats" (glyph atlas: "LRU per page"; MSDF pages "pre-baked for
Latin UI sets"), the budget row `bench_msdf` (60 µs on a job, 150 µs), "Risks" (MSDF on CJK),
module rule 1 (the canvas stays the reference). UI-10 above, its **Built** paragraph and Still
open list. `euc_ui_core/src/field.rs` (`generate`), `text.rs` (`GlyphAtlas::insert`, the
whole-atlas clear, `TextSystem::field_glyph`, `make_field`, `prepare_fields`), `widget.rs`
(`PaintCx::text_px`), `tree.rs` (`update`, `repaint`, `paint_nodes`); `euc_ui/src/gpu.rs`
(`UiFrameHandle::submit_layers`, page uploads by `changed_since`); `euc_ui/src/lib.rs`
(`UiSettings`). Kernel: `JobSystem::spawn`, `JobHandle::{is_done, wait, panicked}`, `JobMode`
(a pool with no workers runs a job inline; a shuffle pool runs a job only when waited for).
`euc_client::Client::{jobs, update_ui}`. APIPE-14 and APIPE-39 (#790, #800) for a CPU encoder
made faster and parallel with its bytes pinned. `euc_verify_harness::bench`.

**Change.** `euc_ui_core`: `field.rs` (the generator's speed: edges gathered per cell of texels
and taken nearest first, the terms of each edge worked out once, only the minima of the
distance's cubic solved, from the chord's crossing, the fill test without allocation, the clash
pass reading each texel's sides once), `text.rs` (fields on jobs, `FieldState`,
`request_field`, `collect_fields`, `wait_fields`, prewarm, per-page LRU eviction, the atlas
`epoch`), `tree.rs` (landing fields before painting, repainting the runs that waited, touching
the pages a frame draws, `set_field_jobs`, `wait_fields`, `set_field_prewarm`), `widget.rs`
(`text_px` draws a run from bitmaps while any of its fields is pending), `Cargo.toml`
(`euc_kernel`, an L0 crate, so no new layer edge; `euc_verify_harness` as a dev-dependency),
`tests/bench_msdf.rs` (new: the bench and the pinned bytes of the Latin fields),
`tests/field_jobs.rs` (new: the text system on jobs, eviction). `euc_ui`: `lib.rs`
(`UiSettings::field_prewarm`, `FIELD_PREWARM_KEY`), `Cargo.toml` (`euc_kernel` for tests),
`tests/field_jobs.rs` (new: the tree, the swap on the canvas). `euc_client`: `client.rs`
(`update_ui` hands the client's job pool to the tree). `ui-runtime.settings.ron`:
`ui.msdf.prewarm`, live. `verify/baselines/reference/euc_ui_core.json` is not changed: its
`bench_msdf` row already holds the module's numbers.

**API.**

```rust
// euc_ui_core::text
pub const FIELD_JOB: &str = "euc.ui.field";
pub enum FieldState { Ready(AtlasGlyph), Pending, Missing }
pub struct FieldStats {
    pub inline: u64,      // fields made on the calling thread
    pub on_jobs: u64,     // fields made on jobs and landed
    pub pending: usize,   // fields on jobs not yet landed
    pub evictions: u64,   // atlas pages evicted
}
impl TextSystem {
    pub fn set_field_jobs(&mut self, jobs: Option<Arc<JobSystem>>);
    pub fn has_field_jobs(&self) -> bool;
    pub fn request_field(&mut self, font: FontId, id: u16) -> FieldState;  // never waits
    pub fn field_glyph(&mut self, font: FontId, id: u16) -> Option<AtlasGlyph>; // waits
    pub fn collect_fields(&mut self) -> usize;   // lands the finished ones, in request order
    pub fn wait_fields(&mut self) -> usize;      // waits for and lands every pending one
    pub fn pending_fields(&self) -> usize;
    pub fn set_field_prewarm(&mut self, on: bool);
    pub fn prewarm_fields(&mut self, font: FontId) -> usize;  // printable ASCII, on jobs
    pub fn field_stats(&self) -> FieldStats;
    pub fn begin_frame(&mut self);                     // the atlas's use clock
    pub fn touch_pages(&mut self, cmds: &[DrawCmd]);   // pages a frame draws from
}
impl GlyphAtlas {
    pub fn epoch(&self) -> u64;      // bumps when a page is evicted: earlier UVs may be stale
    pub fn evictions(&self) -> u64;
}
impl UiTree {
    pub fn set_field_jobs(&mut self, jobs: Option<Arc<JobSystem>>);
    pub fn wait_fields(&mut self) -> usize;
    pub fn set_field_prewarm(&mut self, on: bool);
}
// euc_ui: UiSettings::field_prewarm, FIELD_PREWARM_KEY = "ui.msdf.prewarm"
```

**Steps.**
1. `bench_msdf` (ignored, `bench::exclusive()` first): the engine font's printable ASCII
   fields made from nothing on one thread, the time per glyph in µs. A plain test pins the
   bytes of those fields (a hash of each field's size, offsets and RGBA8 texels), so a change
   to the generator that moves a byte fails until the hash is updated on purpose.
2. Profile `generate` (callgrind instruction counts per glyph, because wall time on a shared
   container moves by a third) and make it faster without moving a byte. Which edge wins a
   texel depends only on distances, with ties to the lower index, so the order edges are
   looked at is free: gather edges per 4-texel cell, nearest the cell's centre first, and stop
   once the next box is farther than any channel still looks. Work out each edge's terms
   once (the same operations, so the same bits). Solve the distance's cubic only where its
   slope turns from falling to rising (a maximum is never nearest), starting Newton from the
   chord's crossing and stopping at 1e-8 in the parameter (the distance moves with its
   square). The fill test and the clash pass stop allocating and recomputing.
3. Fields on jobs. With a pool set, `request_field` takes the glyph's outline on the calling
   thread (a few µs), spawns `generate` and the byte conversion as a job named `FIELD_JOB`
   at `TaskPriority::Normal` (prewarm at `Background`), and answers `Pending`. Finished fields
   land in the atlas when `collect_fields` runs, in the order they were asked for; after
   `wait_fields` the field pages are the ones made without jobs, byte for byte. A job that
   panics lands as `Missing` (the glyph keeps its bitmap). Without a pool, or with a pool that
   has no workers (its jobs run inline), fields are made where they are asked for, as before.
   `field_glyph` keeps its meaning: it waits for a pending field.
4. The swap. `text_px` asks for every field a run needs first. If any is pending, the whole run
   draws from hinted bitmaps at the drawn size (with their shadows), and the node is marked as
   waiting. `UiTree::update` lands finished fields before painting and repaints the nodes that
   waited once anything landed; a run swaps from bitmaps to fields in one frame, every glyph at
   once. The swap moves each glyph by under half a pixel (bitmaps sit on whole pixels, fields
   keep their fractional pen) and changes hinted shapes for unhinted ones; nothing else moves.
5. Prewarm. With `ui.msdf.prewarm` on and a pool set, adding a vector font (or setting the pool
   with fonts loaded) asks for its printable ASCII fields at background priority. Without a
   pool nothing is prewarmed: making 94 fields inline would stall a load.
6. Eviction. Each atlas page keeps the use clock of its last use: a glyph looked up or placed
   on it, or a draw command of an emitted frame that reads it (`touch_pages`, from
   `UiTree::repaint`). When a kind is full (four pages), the page of that kind used least
   recently (ties: the lowest index) is emptied and reused, its glyphs dropped from the map;
   `epoch` bumps and the tree repaints, so only that page's glyphs are made again. The page's
   whole box goes to the renderer as one upload (`changed_since` sees it as new); other pages
   and the GPU's textures stay. `generation` no longer bumps.
7. Determinism for tests and loading screens: `UiTree::wait_fields` (and `TextSystem::wait_fields`)
   waits for every pending field and marks the waiting nodes, so the next `update` draws the
   same frame as a tree without jobs. A shuffle pool runs a field only when it is waited for.
8. `euc_client::Client::update_ui` gives the tree the client's job pool the first time it sees
   the tree without one, so games drawing through the client get fields on jobs and prewarm by
   default.

**Tests.** `field.rs` tests unchanged and passing (the generator's bytes did not move; the
pinned hash proves it on the whole Latin set). `tests/field_jobs.rs`: with a two-worker pool, a
tree whose first frame shows a 24 px title makes no field on the painting thread
(`FieldStats::inline` stays 0), draws the title from bitmaps, and after `wait_fields` and one
update draws it from fields; the canvas image then equals that of a tree without jobs; a run
never mixes bitmaps and fields; after `wait_fields` the field pages hold the same bytes
whichever pool made them (normal, deterministic) and the same as inline; a font added with prewarm on
has its ASCII fields pending and then landed with no request; prewarm off asks for none;
eviction: filling the field pages past four evicts only the least recently used page, the
glyphs on the others keep their entries, the epoch bumps, and the next frame redraws the
evicted text correctly; a pool with no workers makes fields inline; `field_glyph` waits for a
pending field. `euc_ui/tests/field_jobs.rs`: the tree's side of the above, with the canvas
image after `wait_fields` equal to the inline tree's. `bench_msdf` records against the
module's row.

**Settings.** `ui.msdf.prewarm` (bool, on by default, live): a game with many fonts, or none of
its large text in Latin, turns it off. Whether fields go on jobs is not a setting: it follows
whether the tree has a pool, which the client always gives it.

**Done when.** `cargo test -p euc_ui_core -p euc_ui -p euc_client`, `cargo test --release -p
euc_ui_core --test bench_msdf -- --include-ignored`, `cargo run -p xtask -- check-settings`,
`check-plan`, `check-deps`, `check-server` and `cargo run -p xtask -- ci` pass.

**Review.** No new crate; the `euc_kernel` edge goes down four layers, so `layers.ron` is not
touched. The field bytes do not change (the pinned hash and UI-10's tests), so no golden moves.
The painting thread never waits on a field while a pool with workers is set. The before and
after numbers of `bench_msdf` on the same container are in the Built paragraph.

**Built (review).** As above, with these choices:
- **Bytes kept, not changed.** Every speed-up leaves the generator's output alone: which edge
  wins a texel depends only on the distances (ties to the lower index), so culling and order
  are free, and the terms worked out once are made by the same operations. The hash of the
  engine font's printable ASCII fields (`tests/bench_msdf.rs`) is the one UI-10's generator
  gives, so no golden moved. Solving only the cubic's minima and stopping Newton at 1e-8 could
  in principle move a last bit; the hash says no byte moved on the whole Latin set.
- **Profiled by instruction counts.** Wall time on this container moves by a third between
  runs, so callgrind's counts per glyph decided each step: 5.78 M instructions a glyph before,
  2.36 M after. `bench_msdf` (31 samples, release, here): 551 µs a glyph before (UI-10's
  generator, same container, same day), 325 µs after. Still over the 60 µs target and the
  150 µs limit: about 1,600 exact quadratic distances a glyph remain, each a cubic solve of
  70 to 100 ns here, and they are needed (nearly nine in ten win a channel). Reaching the limit needs
  a cheaper exact solver or the GPU fill of v3; neither moves bytes less than this did.
- **Off the painting thread is what the frame needed.** The first frame of a 13-glyph 24 px
  title costs about 0.5 ms with a pool against about 5 ms inline (release, here). With
  prewarm a Latin title usually finds its fields made.
- **A run swaps whole.** Mixing bitmaps and fields within a word would show two weights side by
  side for a frame; the defined swap is one frame for the whole run, moving each glyph by under
  half a pixel. A run with a ligature (`fi`) that prewarm does not make waits for one job.
- **Landing in request order**, so the field pages after `wait_fields` are the inline ones,
  whatever pool or worker count made them; a frame that lands only some lands them in that
  order too.
- **No pool, no change.** A tree without a pool (tools, tests, goldens) makes fields where they
  are asked for, as UI-10 did, so every golden draws the same. The client gives its pool to a
  tree the first time `update_ui` sees it without one; a pool with no workers (two cores or
  fewer) makes them inline.
- **Per-page LRU, not per-glyph.** The shelf packer cannot reuse a single glyph's hole, and the
  module spec's atlas is "LRU per page". A page's use is stamped when a glyph on it is looked
  up or placed and when an emitted frame's draw list reads it, so pages the last frame drew
  from outlast pages nothing has used since. When a frame needs more than four pages of a
  kind, it repaints (at most three times) and may evict what it drew: the module's open CJK
  risk. `generation` no longer moves, so the renderer keeps
  its textures and re-uploads the evicted page alone.
- **Prewarm on by default, only with a pool.** 94 fields a font on background jobs (about
  750 KB of a 4 MB field page); without a pool it would stall the load, so it does nothing.

Provisional on: none (UI-10 is `done`).

Still open:
- `bench_msdf` is over the module's row (325 µs against 60 µs and 150 µs here). Field
  generation on the GPU (v3) or a cheaper exact distance to quadratics is the next step. Filed
  as UI-19.
- `K` and `N` of Ubuntu Light have no field (`Field::suspect`, since UI-10) and draw from
  bitmaps at every size; a title in capitals shows two hinted letters among field ones. Filed
  as UI-19.
- `euc_client::Client::update_ui` hands its pool over untested (no test opens a client and
  draws a tree); the tree's side is tested with its own pool.
- Fields are made for every font in the chain on prewarm, fallback fonts included.
- Person check (delegated, Decision Maker, 2026-11-29): accepted for now, reviews/done-sweep/batch32-ruling.md P5: the work is off the painting thread, and UI-19 carries the row. Accept `bench_msdf` over its target and hard limit for now (325 µs a glyph on
  this container), with the work off the painting thread, or hold UI-18 open until the
  generator meets 150 µs.
- Person check (delegated, Decision Maker, 2026-11-29): carried to VER-23, reviews/done-sweep/batch32-ruling.md P1. Look at a 24 px title in a running game as its fields land (hinted bitmaps,
  then one frame later fields) and accept the swap.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-29): `reviews/done-sweep/batch32-ruling.md` row 3; `bench_msdf` over its row accepted for now, carried by UI-19 (P5); no baseline approval needed (Q4); carry: the look to VER-23 (P1); record `reviews/done-sweep/UI-18.md`, on the full ci with Miri at 9289ed61 plus PR A (`ci-logs/p4m/b15a-ci-32ca6924.log`, tree 1b7e7f8e, code-equal to aa2a6d64 except #842 and #843), `ci-logs/p4m/main-clippy-016d16b6.log`, and the runs at aa2a6d64 in `ci-logs/done-sweep/extra-b32.log` and `ci-logs/done-sweep/extra-b32-ruler.log` (the standing rule, condition 2). Every dependency is `done`.

### UI-19 The distance-field generator within its hard limit, and fields for every glyph

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | UI-18 | done |

**Goal.** Every glyph of the engine font's printable ASCII set has a distance field, and
`bench_msdf` comes in under the module's 150 µs hard limit a glyph, on the way to its 60 µs
target. Since UI-10 the generator has found `K` and `N` suspect, so they draw from hinted
bitmaps at every size and a title in capitals shows two hinted letters among field ones. UI-18
made the generator 1.7 times faster with the same bytes (551 to 325 µs a glyph, 5.78 M to
2.36 M instructions) and moved it onto kernel jobs; `bench_msdf` is still over the limit. The
fields of glyphs that have one keep their bytes where they can; any change of bytes is
measured against the current fields and its goldens re-blessed on purpose.

**Read first.** Module spec: "Text" (the MSDF atlas), the `bench_msdf` budget row (60 µs on a
job, 150 µs), "Risks" (MSDF on CJK), module rule 1. UI-10 and UI-18 above: their **Built**
paragraphs and Still open lists, the UI-10 ruling (`reviews/done-sweep/batch27-ruling-C.md`
P14 to P17: MTSDF, the 48 px em and 12-texel range as constants, no new crate) and its retro
(`reviews/done-sweep/retro-UI-10.md`, S1). `euc_ui_core/src/field.rs` (`generate`,
`outline_of_fill`, `texel_distances`, `QuadTerms::signed_distance`, `cubic_minima_in_unit`, the
crack check, `correct_clashes`), `text.rs` (`field_bytes`, `TextSystem::outline_shape`),
`tests/bench_msdf.rs` (the bench and the pinned hash). APIPE-39 (#800) for a deterministic CPU
encoder halved with its bytes pinned: cheap lower bounds before exact work, early exits, inner
loops without allocation. `euc_verify_harness::bench` (`exclusive`, `counted`) and
`xtask instr`.

**Change.** `euc_ui_core`: `src/field.rs` (the crack check asks the fill either side of the
nearest edge where no neighbour shows a change; the speed-ups), `src/text.rs` (a test that
every printable ASCII glyph has a field within the error bounds of UI-10's sample),
`tests/bench_msdf.rs` (the units `xtask instr` counts; the hash split into the 92 glyphs that
had fields and `K` and `N`). No settings, no new crate, no layer edge.

**API.** No public change. Inside `field.rs`:

```rust
fn on_outline(edges: &[Edge], fill: &FillEdges, p: P) -> bool;  // the crack check's fallback
struct ChordBox { /* a box along an edge's chord: a tighter cull than its axis box */ }
struct Candidate { centre: f64, k: u32, color: u8, bounds: [f64; 4] }  // a cell's edges, side by side
impl FillEdges { fn near_row(&self, y: f64) -> &[u32]; fn filled_pair(&self, a: P, b: P) -> (bool, bool); }
```

**Steps.**
1. Find why `K` and `N` are suspect, fix it in the generator, and test that every printable
   ASCII glyph of the engine font has a field that draws within the bounds UI-10's sample is
   held to (mean and worst error against swash's unhinted coverage at 24, 48, 96 and 200 px).
2. Split the pinned hash: the 92 glyphs that had fields keep UI-10's hash; `K` and `N` get
   their own, a new byte set listed for approval.
3. Count `bench_msdf` for `xtask instr` (`bench::counted` per glyph after the warm-up) and
   profile with callgrind's counts per glyph, since wall time on a shared container moves by
   tens of percent between runs.
4. Make the generator cheaper with the same arithmetic for every value it keeps: tighter lower
   bounds before exact distances, early exits, no allocation or NaN handling in the inner
   loops. Where a speed-up would move a byte, measure what it buys before taking it.
5. Record before and after on this container, in the same session: `bench_msdf`, per glyph,
   and instructions from `xtask instr`.

**Tests.** `latin_field_bytes_are_pinned`: all 94 glyphs have fields; the 92 that had them
hash as UI-10 made them; `K` and `N` hash as pinned. `every_printable_ascii_glyph_has_a_good_field`
(`text.rs`): each printable ASCII glyph alone, at 24, 48, 96 and 200 px, within mean 0.06 and
worst 0.65 of swash's unhinted coverage. UI-10's field tests unchanged and passing.
`bench_msdf` (ignored, `bench::exclusive()` first) runs with every glyph making a field.

**Settings.** None. The em size, range and measuring limit stay constants (UI-10 ruling P17).

**Done when.** `cargo test -p euc_ui_core -p euc_ui -p euc_client`, `cargo test --release -p
euc_ui_core --test bench_msdf -- --include-ignored`, `cargo run -p xtask -- instr --bench
euc_ui_core:bench_msdf:bench_msdf`, `check-plan`, `check-settings`, `check-deps`, `check-server`
and `cargo run -p xtask -- ci` pass. (Until 2026-12-17 also: `bench_msdf` under 150 µs a glyph
here; moved to UI-27 by the ruling below.)

**Review.** No new crate, no layer edge, no setting. The 92 old fields keep their bytes (the
hash); `K`'s and `N`'s bytes are new and listed for approval. No golden moves (no golden draws
`K` or `N` from fields). The generator still uses only `+ - * /` and `sqrt` in `f64` and no
SIMD, so the same glyph gives the same field on every machine and thread. The before and after
numbers on the same container are in the Built paragraph.

**Built (review).** As above, with these choices:
- **`K` and `N`: a notch or spike thinner than a texel.** One texel of each lay within 0.35
  texels of an edge (`K`'s arm junction; the tip of `N`'s diagonal, a texel centre exactly on
  the outline) with all eight neighbours on its own side of the fill, which the crack check
  takes for an edge inside the fill. The check now asks, only where no neighbour shows a change,
  whether the fill differs on the two sides of the nearest point of the nearest edge (moved a
  twentieth of a texel off an end, where both sides of a spike's tip lie outside). Their
  fields draw like the rest: worst error 0.34 and mean at most 0.024 from 24 to 200 px.
- **Bytes kept.** Every speed-up keeps the arithmetic of the values the field keeps: culls are
  lower bounds with slack (the chord box adds an absolute 1e-12 squared texels, so a rotated
  box never culls an exact tie at a shared corner), the order edges are measured in was already
  free (ties go to the lower index), and a quadratic's endpoint parameter and sign are worked
  out by the same operations, only for the winner. The 92 old fields hash as UI-10 made them,
  so no golden moved.
- **Measured by instructions.** `bench_msdf` now counts glyphs for `xtask instr`. On this
  container (Xeon at 2.3 GHz), same session: UI-18's generator with the `K` and `N` fix,
  2.43 M instructions and 250 to 258 µs a glyph (`bench_msdf` median of 15 samples, three
  runs; 282 µs earlier in the day); now 1.98 M (−19%) and 213 to 241 µs. Per glyph (median of
  41 makes): mean 255 to 223 µs, median 251 to 212, slowest `@` 734 to 602, `W` 564 to 457;
  `K` 260 and `N` 239 µs now. UI-18 recorded 325 µs on its container.
- **Where the time goes.** The distance pass is about three quarters (about 160 µs a glyph),
  the outline of the fill about 9%, the clash pass 4%, fill rows and the sign check 3% each.
  The pass measured about 1.9 exact distances a texel, of which 1.3 were final winners (before
  the chord boxes, which cut the quadratics measured by a sixth), and does about 1,400
  instructions a texel in all: most of it the four channels' bookkeeping (it spills
  registers after every win), the candidates' culls, and the fixed work of each texel.
- **Tried and dropped** (each measured): measuring the previous texel's winners first (more
  instructions; the winners were already measured first); branchless channel updates and a
  search-then-pick split (more instructions than the mispredictions they save); a 6-texel
  measuring limit (−7.6%, moves bytes); a looser Newton stop (−1.5%, keeps the hash but
  changes the arithmetic). No change of algorithm found would buy the 1.5 times still needed
  without moving bytes of every glyph.

**Built (reopened round, still over the limit).** After the ruling (batch33 Q1) the WP stays
open; this round banks byte-exact speed-ups and records why the limit was not reached:
- **Changes, every byte kept** (the three pinned hashes pass; no golden moves): the distance pass
  works a cell at a time, edge by edge in the order of a lower bound that holds for every texel
  of the cell (the box's gap to the cell, or the distance from its centre less the farthest
  texel's), with each texel's reach kept channel by channel so the box cull of one edge at the
  cell's texels is one loop that yields a bitmask; the cubic's per-edge terms (`3a`, `2b`,
  `(2b)^2`, `4 (3a)`, `2 (3a)`, which slope form applies) are worked out once (`Cubic`), and
  `f(0)` is `d`; the first two Newton steps run without branches, a finished step leaving `t`,
  `lo` and `hi` as the loop would. Ties still go to the lower index, so the order edges are
  measured in never changes a field.
- **Measured here** (Xeon at 2.1 GHz, shared, timings move by about 10% between runs):
  `bench_msdf` about 290 to 272 µs a glyph (median of eight interleaved pairs of runs of the
  old and new binaries); instructions about level (2.05 M to 2.07 M a glyph, cachegrind over
  the whole bench); branch mispredictions 13.5k to 10.5k a glyph (cachegrind's model). A
  model of the time (instructions / 4 + 20 cycles a mispredict) matched the old binary's 260 µs
  and puts the new one about 7% lower.
- **Where the time goes:** the distance pass is about three quarters of it (about 195 µs of
  the old 290), outline of the fill and fill rows about 35 µs, sign and crack checks, clashes
  and inversions about 30 µs. Per glyph (1,438 texels): about 1,160 quadratic and 1,060 line
  distances win a channel and must be measured exactly (losers measured are only about 100),
  which is about 470k instructions before any bookkeeping; a quadratic costs about 340.
- **Tried and dropped** (each measured): four texels in lockstep (the same operations lane by
  lane, picked without branches; bit for bit the scalar result, vectorised to SSE2 by the
  compiler, but 45% more instructions and 15% faster on quadratics; explicit SIMD needs
  `unsafe`, which the crate forbids); channel updates and pseudo-distances without branches
  (more instructions than the mispredictions saved); a byte pass shaped for SIMD (no change);
  cells of 5, 6 and 8 texels (within noise of 4).

Still open from this round: `bench_msdf` about 270 µs a glyph here against 150 µs. A byte-exact
CPU generator seems to bottom out well above the limit on this CPU; the likely routes are the
GPU fill of v3 (UI-13), or a ruling that lets field bytes move for an algorithm change.

Provisional on: UI-18 (review, not yet `done`). Its person checks carry forward: the swap of a
24 px title from bitmaps to fields in a running game.

Still open:
- `bench_msdf` is over the hard limit: about 220 µs a glyph here against 150 µs (and the 60 µs
  target). The exact brute-force design costs about 1,400 instructions a texel; meeting the
  limit on this CPU needs about 1.2 M a glyph. The next steps are the GPU fill of v3 (UI-13), or
  a CPU path that measures several texels in lockstep with baseline SIMD (SSE2, NEON: the same
  IEEE operations, so the same bytes), or msdfgen's newer error correction in place of the
  legacy clash pass if bytes may move.
- `*` has two small holes where its arms meet, at 96 px and up (worst error 1.0 at 200 px),
  which the legacy clash pass misses; the new test exempts `*` from its worst-error bound. Filed
  as UI-20.
- Person check (delegated, Decision Maker, 2026-11-29): the field bytes of `K` and `N` (`K_N_FIELDS`): approved for UI-19's marking, reviews/done-sweep/batch33-ruling.md P11. Approve the new field bytes of `K` and `N` (`K_N_FIELDS` in
  `tests/bench_msdf.rs`): they now draw from fields at `ui.msdf.min_px` and up, as every other
  glyph does.
- **Ruling (delegated, Decision Maker, 2026-12-17).** The byte-exact CPU route is exhausted
  (SIMD and every exact cut come to about 170 µs; AVX needs `unsafe` and still leaves about
  160 µs), and UI-13's GPU fill is P7. The 150 µs clause leaves UI-19's Done when; UI-19's own
  goals (a field for every glyph, `K` and `N`, the byte-exact cuts) are met, so it goes to
  `review` for a person's mark, recorded at about 220 µs and 1.98 M instructions a glyph here.
  The limit moves to UI-27, where field bytes may move; the budget row is not restated.
- **SIMD route measured (2026-12-16), not built.** A person allowed baseline SIMD with the same
  bytes (SSE2, NEON; 2026-12-13). Profiled first at main (`49a8789a4`), callgrind over the
  whole bench: 2.08 M instructions a glyph; `QuadTerms::signed_distance` is 20% of them, the
  distance pass's culls and channel bookkeeping in `generate_with` about half, `to_rgba8` and its
  conversions about 7%, `sides_along` 5%, the candidate sort and copy 2.5%. Only the exact
  distances (quadratics and lines, about a quarter) take two `f64` lanes, so even twice as fast
  there saves about 12%, and with every other byte-exact cut listed above about 25%: about
  170 µs against 150 µs (225 µs a glyph measured here, under load). Four lanes (AVX) need
  runtime detection, which calls a `#[target_feature]` function and so needs `unsafe`, which the
  crate forbids. So SIMD alone does not meet the limit; the routes left are the GPU fill (UI-13)
  or field bytes that may move.
- Not accepted (delegated, Decision Maker, 2026-11-29), reviews/done-sweep/batch33-ruling.md Q1: the Done when stands; UI-19 is reopened until `bench_msdf` is under 150 µs a glyph here (2,064,727 instructions a glyph at f176a02d, `extra-b33.log` L1032; about 1.2 M needed). Person check: accept `bench_msdf` over its 150 µs hard limit for now (about 220 µs a glyph
  here, 1.98 M instructions), with the work on jobs since UI-18, or hold UI-19 open until it
  meets the limit.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-19): `reviews/done-sweep/sweep9-ruling.md` row 5: built in #1099. UI-18 is `done`; the 150 µs clause is UI-27's (delegated ruling, 2026-12-17); `K` and `N` bytes approved (batch33 P11); the release `bench_msdf` and `xtask instr` pass at `40dede62e` (`ci-logs/dm/sweep9-ui19-40dede62.log`). Base: main `40dede62e`'s full `xtask ci` (`ci-logs/dm/main-40dede62-full-ci.log`: all 71 steps at that commit and tree, resumed after container restarts and once after a full disk, on the 1.3.275 validation layer, 0 SIGSEGV, 0 VUID, Miri and cargo-deny run; one timing flake in `euc_verify` passed on the test step's rerun and is VER-69; `ci ok`, exit 0). Every dependency is `done`.

### UI-20 Distance fields have no holes where contours meet

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | UI-19 | done |

**Goal.** A distance-field glyph draws without holes or blots where its contours meet, at
every size up to the module's largest, as hinted text would. The engine font's `*` has two
small holes where its arms meet, at 96 px and up (worst error 0.67 at 96 px and 1.0 at 200 px
since UI-10), and is the one glyph `every_printable_ascii_glyph_has_a_good_field` exempts from
its worst-error bound (UI-19, Still open). The fix is general: no glyph is named, and shapes
built in the tests (stars of narrow spokes as one contour and as overlapping contours, crossing
bars) show the same class mended. The other 93 glyphs keep their bytes (UI-10's hash and
`K_N_FIELDS`), the generator stays deterministic, and it does not get meaningfully slower.

**Read first.** Module spec: "Text" (the MSDF atlas), the `bench_msdf` budget row, module rule
1. UI-10, UI-18 and UI-19 above: their **Built** paragraphs and Still open lists, the UI-10
ruling (`reviews/done-sweep/batch27-ruling-C.md` P14 to P17: MTSDF, the 48 px em and 12-texel
range as constants, no new crate) and its retro (`reviews/done-sweep/retro-UI-10.md`).
`euc_ui_core/src/field.rs`: `color_contour` (edge colouring), `Edge::pseudo_distance` (the
extension of an edge beyond its ends), `texel_distances`, `outline_of_fill`, the sign pass and
crack check in `generate`, `correct_clashes` and `clash` (the legacy error correction).
`src/text.rs` (`every_printable_ascii_glyph_has_a_good_field`, `field_error`) and
`tests/bench_msdf.rs` (the pinned hashes, the bench). Chlumsky's MSDF thesis and msdfgen's
newer error correction, read as algorithms (no code taken).

**Change.** `euc_ui_core`: `src/field.rs` (a pass after the clash pass that finds where the
field, drawn bilinearly, reads the wrong side of the fill deep inside a quad of texels and
mends the one channel that most lowers it; the clash pass hands on each texel's sign mask with
its fill; constructed-shape tests), `src/text.rs` (`*` held to the worst-error bound),
`tests/bench_msdf.rs` (the pinned hash split into the 91 glyphs, `K` and `N`, and `*`). No
settings, no new crate, no layer edge.

**API.** No public change. Inside `field.rs`:

```rust
const INVERSION_DEPTH: f64 = 0.125;   // texels from every edge before a wrong point is a hole
fn generate_with(shape: &Shape, width: u32, height: u32, limit: f64, inversions: bool) -> Field;
fn correct_inversions(texels: &mut [[f64; 4]], sides: &mut [u8], width: u32, height: u32,
                      edges: &[Edge], fill: &FillEdges);
fn walk(w: &QuadWalk, x0: f64, y0: f64, size: f64, c: &[[f64; 3]; 4],
        wrong: &mut impl FnMut(P, f64) -> bool) -> bool;   // the wrong points of a quad
fn correct_clashes(texels: &mut [[f64; 4]], fills: &[bool], width: u32, height: u32) -> Vec<u8>;
```

**Steps.**
1. Diagnose `*`: is it overlapping contours, edge colouring at a shared corner, or a pass
   inverting a texel? Check the other glyphs at 24, 48, 96 and 200 px and constructed shapes
   (overlapping squares, crossing bars, narrow spokes) for the same class.
2. Mend it in the generator for every shape, after the clash pass, without moving a byte of a
   field that has no such fault.
3. Hold `*` to the worst-error bound; add constructed-shape tests that have a hole without the
   pass and none with it, for one contour, overlapping contours and crossing contours.
4. Split the pinned hash so the 91 glyphs, `K` and `N`, and `*` are pinned apart; measure
   `bench_msdf` and `xtask instr` before and after on this container.

**Tests.** `every_printable_ascii_glyph_has_a_good_field`: every printable ASCII glyph, `*`
included, at 24, 48, 96 and 200 px, within mean 0.06 and worst 0.65 of swash's unhinted
coverage. `latin_field_bytes_are_pinned`: the 91 glyphs hash as UI-10 made them, `K` and `N`
as UI-19 pinned them, `*` as pinned here. In `field.rs`: `holes_where_spokes_meet_are_mended`
(5 and 6 spokes 1.4 to 1.6 texels across where they meet, as one contour and as overlapping
contours), `holes_where_bars_cross_are_mended` (bars 2 texels across: a plus, rotated, three
bars): each has a point visibly wrong deeper than a quarter texel at 4 px a texel without the
pass, and none with it; `a_field_with_no_dip_is_not_touched` (a square, a ring, overlapping
squares and wide crossing bars keep every texel); the same shape gives the same bytes, a mended
one too. UI-10's field tests unchanged and passing.

**Settings.** None. The depth, the sampling and the sweeps are constants of the generator, as
the em size and range are (UI-10 ruling P17).

**Done when.** `cargo test -p euc_ui_core -p euc_ui -p euc_client`, `cargo test --release -p
euc_ui_core --test bench_msdf -- --include-ignored`, `cargo run -p xtask -- instr --bench
euc_ui_core:bench_msdf:bench_msdf`, `check-plan`, `check-settings`, `check-deps`, `check-server`
and `cargo run -p xtask -- ci` pass.

**Review.** No new crate, no layer edge, no setting. The 91 old fields and `K` and `N` keep
their bytes (the hashes); `*`'s bytes are new and listed for approval. No golden moves (no
golden draws `*` from a field). The generator still uses only `+ - * /` and `sqrt` in `f64`.
The before and after numbers on the same container are in the Built paragraph.

**Built (review).** As above, with these choices:
- **The cause: two channels crossing over between texels, not overlap or colouring.** `*` is
  one contour (no overlap), coloured as every glyph is. Its arms are about 1.44 texels across
  where they meet, between two concave junctions. A channel of a texel there takes the
  pseudo-distance of the neighbouring arm's side, extended beyond its end at the junction,
  which reads the other side of the fill (texel (16, 14): blue -0.81 where the median is
  +0.64). Between two such texels, with different channels crossed over, the median of the
  interpolated channels dips to the wrong side: a hole 0.62 texels deep. Each texel reads
  right at its centre, and the legacy clash pass, which needs two channels to jump between
  neighbours, misses it (one channel jumps). msdfgen's current selector extends an edge beyond
  its ends in the same way and leaves this to its newer error correction. Every other glyph of
  the engine font reads the wrong side no deeper than a sixteenth of a texel.
- **A pass that looks at the field as drawn.** After the clash pass, every quad of texels whose
  four texels share a side (a texel on the outline counts for either) but have no two channels
  on that side at all four corners can dip: about nine a glyph. In those, a recursive walk finds
  the points, on a grid of eight a texel side, that read the other side while lying on the
  quad's own side more than an eighth of a texel from every edge. Sub-squares are passed over
  when the medians of their channels' least and greatest values say they cannot read that side,
  and a corner texel's true distance gives an edge-free disc where the fill is known without
  asking. Where such a point is found, the pass tries moving each corner channel that sits on the
  other side from its texel's median a quarter, half, three quarters or all the way to it, and
  keeps the change that most lowers the deepest wrong point in the four quads that texel touches.
  A change that lowers nothing is not made, so a field with no such point is untouched, byte for
  byte. Flattening whole texels to their median (msdfgen's choice) or to their true distance was
  tried: on `*` both left a blot in the narrow wedge outside a junction, worse than one channel
  moved part way.
- **Bytes kept.** Only `*` changes: four texels, one channel each. The 91 glyphs hash as UI-10
  made them, `K` and `N` as UI-19 pinned them, and no golden moves. `*` draws within the
  sample's bounds: worst error 0.31, 0.32, 0.52 and 0.50 at 24, 48, 96 and 200 px (0.67 at 96 px
  and 1.0 at 200 px before), mean at most 0.055.
- **Constructed shapes.** Stars of five and six spokes, 0.8 to 2.4 texels across at the centre
  and 3.25 at the tips, at 32 placements each, as one contour and as overlapping spokes: a point
  visibly wrong (off by more than 0.65 of a pixel's coverage at 4 px a texel) deeper than a
  quarter texel in 1,008 of 2,176 fields before, 479 after. At 1.6 texels and up: 84 of 1,152
  before, 9 after; at 1.2 to 1.5, 420 of 512 before, 116 after. Bars 2 texels and more across
  crossing (two and three bars): 21 of 192 before, none after. Overlapping spokes draw like the
  one contour they make (`outline_of_fill` resolves them first).
- **Measured.** On this container, same session: before, 1,979,333 instructions a glyph
  (`xtask instr`) and `bench_msdf` 280, 284 and 287 µs (medians of 15 samples, three runs); after,
  2,064,728 (+4.3%) and 279, 283 and 291 µs, within the container's noise. About 1% is the scan
  of every quad's sign masks, 1.8% the walks of the quads that may dip, and 1.5% weighing the
  four changes of `*` (one glyph in 94). Making the scan branch-free and a tighter pairwise
  bound in the walk were tried and cost more than they saved.

Provisional on: UI-19 and UI-18 (review, not yet `done`). Their person checks carry forward:
`bench_msdf` over its hard limit, and the swap of a 24 px title from bitmaps to fields.

Still open:
- Quads that straddle the outline are not looked at. In constructed shapes some holes lie there:
  a bar 2 texels across leaving a square (5 of 16 overlapping-square fields keep a wrong point
  0.56 deep), the narrow wedge where two bars cross at 0.3 to 0.6 radians (21 of 48, 0.39 deep).
  Looking at them too mended more (stars: 186 left instead of 479, in a trial that also weighed
  the total depth) but made the generator about 2.9 times dearer, since the outline runs through every such quad; a cheap test for which of
  them can hold a hole is the next step.
- Pinholes: a point about a sixteenth of a texel across, on the line between two texels, where
  the three channels cross nearly together, is finer than the grid of eight a texel the pass
  looks on. An exact search along texel pairs at the channels' crossings (msdfgen's way) would
  find them.
- Spokes under about 1.5 texels across where they meet are finer than a 48 px em resolves; the
  pass mends most, not all (116 of 512 star fields at 1.2 to 1.5 texels keep a hole).
- Person check: approve the new field bytes of `*` (`STAR_FIELD` in `tests/bench_msdf.rs`).
- Person check: accept the pass's cost, 4.3% more instructions a glyph (1.98 M to 2.06 M; wall
  time within noise here), on top of `bench_msdf` already over its 150 µs limit.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-23): `reviews/done-sweep/sweep11-ruling.md`. The new field bytes of `*` and the 4.3% cost approved. The generator's limit and the holes left are UI-27's. Base: main `b7a0eda19`, gated as `73a1cd775` (same tree, `7a5468ad`). Every dependency is `done`.

### UI-21 Clickable widgets on a HUD screen while the game keeps its input

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** A game can put a button on a HUD screen (a toolbar, a build palette, an inventory slot)
and click it during play, while the game's own actions stay live, and can ask whether the pointer
is over a widget so a click on the UI is not also a click on the world. Today HUD screens never
take input or focus (`ScreenLayer::takes_focus`), and the UI's pointer action (`UI_POINT`) is
bound only in the menu context, which `UiInputBridge::sync` pushes while a menu is open; a
`Button` on a HUD screen is drawn but cannot be clicked. Found writing the game guide
(`docs/guide/ui.md`).

**Read first.** `euc_ui_core/src/tree.rs` (`ScreenLayer::takes_focus`, `candidates`, `hit`, the pointer part of `update`, `wants_input`); `euc_ui/src/bridge.rs` (`menu_context`, `UiInputBridge::sync`, `frame`); `euc_input`'s `ConsumePolicy`; `euc_client/src/input.rs` (`sample`); `docs/guide/ui.md`.

**Change.** `euc_ui_core/src/tree.rs`; `euc_ui/src/bridge.rs` and `lib.rs`; `euc_ui/tests/ui.rs`; `docs/guide/ui.md`.

**API.** `UiTree::pointer_over(x, y) -> bool` and `UiTree::widget_under(x, y) -> Option<UiNodeId>`; `euc_ui::pointer_context()`, `POINTER_CONTEXT` (`ui.pointer`) and `POINTER_PRIORITY` (`MENU_PRIORITY - 1`). `UiInputBridge::sync` keeps its signature.

**Steps.** Pointer hover, press and activate for enabled widgets on HUD screens, from the pointer
alone (no focus, no navigation), with the pointer read from the action map whether or not the
menu context is pushed; `UiTree::pointer_over(x, y) -> bool` (or the widget under it) for the
game. Menus and modals keep their behaviour and still take everything while open.

**Tests.** `euc_ui/tests/ui.rs` `a_hud_button_takes_a_click_while_the_game_keeps_its_input`: through the real action map and bridge, a HUD button clicked with no menu yields one `Activated` command and no focus while the game's action on the left button fires; a world click gives no command; a menu over it consumes the button and the HUD button is out of reach; closed again, the HUD takes the pointer back.

**Settings.** None.

**Done when.** A test where a HUD button is clicked with no menu open yields its `UiCommand`,
the game's own action bound to the same mouse button still fires unless the game checks
`pointer_over`, and a menu opened over it still traps input; `cargo test -p euc_ui`;
`docs/guide/ui.md` updated.

**Review.** Menus and modals keep their behaviour; HUD widgets never take focus or navigation; the pointer context consumes nothing; the guide's "Not built yet" line is gone.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (screens, pointer input).

**Built (review).** HUD widgets take the pointer with no menu or modal open (hover, press, activate, no focus); `UiInputBridge::sync` keeps a non-consuming `ui.pointer` context binding `UI_POINT` to the left button; `UiTree::pointer_over` and `widget_under` added; `docs/guide/ui.md` updated. `cargo test -p euc_ui -p euc_ui_core` passes. Choice: panels and text take no pointer, so `pointer_over` is false over a toolbar's background; a game that wants that checks the panel's `layout_rect`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-15): `reviews/done-sweep/sweep8-ruling.md` row 11: MARK; built in #1071 (`35b42a676`). Retro read. `a_hud_button_takes_a_click_while_the_game_keeps_its_input` passes; `docs/guide/ui.md` describes HUD buttons and `pointer_over`, and its "Not built yet" line is gone. Base: main `2b25b29c7`'s full `xtask ci` (`ci-logs/dm/main-2b25b29c-full-ci.log`: all 60 pre-merge steps at that commit and tree, resumed once after the container's 2-hour limit, parallel on the 1.4.304 validation layer with 0 SIGSEGV and 0 VUID; `ci ok`, exit 0; Miri not installed and not required for this WP). Every dependency is `done`.

### UI-22 A bundled monospace font

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | — | done |

**Goal.** A game can draw its UI in a monospace font without shipping one of its own. Asked for by
a game whose style calls for 13 px monospace panels and which keeps them in HTML until the engine
has one. The engine bundles one OFL-1.1 monospace font, a style picks it with `font-family:
monospace`, and a game that does not ask for it carries none of its bytes.

**Read first.** Module spec "Text"; `euc_ui_core/src/text.rs` (`add_font`, `find_font`,
`GENERIC_FAMILIES`); `engine/content/manifest.ron`; `engine/licence_texts/ported.ron` and
`euc_package/src/notices.rs` (PKG-25); README §7.2 (OFL-1.1 is allowed).

**Change.** `engine/content/fonts/` (`JetBrainsMono-Regular.ttf`, `OFL.txt`); `euc_ui_core`
(`text.rs`: fixed pitch read from the font, `monospace` picks it; `style.rs`: `.mono` in the
default theme); `euc_ui` (`src/fonts.rs`, the `mono-font` feature); `euc_package` (the font's
licence among the notices); `engine/licence_texts/jetbrains-mono.txt`; `ci/pre-merge.ron` (the
feature's clippy and test steps); README's licence paragraph.

**API.**

```rust
impl TextSystem { pub fn is_monospace(&self, font: FontId) -> bool; }
pub const MONO_FAMILY: &str;          // "JetBrains Mono"
pub const MONO_FONT_FILE: &str;       // "JetBrainsMono-Regular.ttf"
pub const MONO_FONT_LICENCE_ID: &str; // "OFL-1.1"
#[cfg(feature = "mono-font")] pub const MONO_FONT: &[u8];
#[cfg(feature = "mono-font")] pub const MONO_FONT_LICENCE: &str;
#[cfg(feature = "mono-font")] pub fn add_mono_font(text: &mut TextSystem) -> Result<FontId, UiError>;
```

**Tests.** `monospace_picks_the_monospaced_font_and_its_advances_are_equal` (euc_ui_core);
`tests/mono_font.rs`: `the_built_in_font_is_the_content_file_with_its_licence`,
`monospace_text_in_a_tree_lays_out_with_equal_advances`; euc_package
`a_package_linking_euc_ui_carries_the_mono_font_licence`.

**Settings.** None.

**Done when.** `cargo test -p euc_ui_core -p euc_ui`, `cargo test -p euc_ui --features mono-font
--test mono_font`, `cargo test -p euc_package --lib notices`, clippy native and wasm32,
`check-deps`, `check-feature-tests`.

**Review.** The font's licence and its place in the notices; no new crate, no layer edge.

**Built.** JetBrains Mono 2.304 Regular (266,776 bytes; its name table: OFL-1.1, "Copyright
2020 The JetBrains Mono Project Authors") is in `engine/content/fonts/` with `OFL.txt` (that
copyright line and the OFL-1.1 text) beside it, both listed in `content/manifest.ron`. Only the
Regular weight is bundled. A font's `post` table fixed-pitch flag is read as it is added
(`TextSystem::is_monospace`); `font-family: monospace` picks the first monospaced vector font in
the chain (the nearest weight of its family), and with none it is skipped as before, so no
existing tree changes. Bitmap fonts are never picked by `monospace`. The default theme has `.mono
{ font-family: monospace; }`, inherited by the text under it. `euc_ui`'s `mono-font` feature (off
by default) builds the font in (`MONO_FONT`, `MONO_FONT_LICENCE`, `add_mono_font`), from the
content file, so a game without it carries none of the bytes; `euc_client` passes the feature on.
The licence reaches packages through PKG-25's list: `licence_texts/ported.ron` names
`jetbrains-mono.txt` for `euc_ui`. A pack does not see features, so every package that links
`euc_ui` carries the notice, with or without the font.

Still open:
- Person check, met: the notice in every `euc_ui` package (rather than only those with `mono-font`),
  through PKG-25's "ported" list, was approved (delegated) in
  `reviews/done-sweep/sweep2-b-ruling.md` row 5, with the OFL-1.1 font. A feature-aware notice
  would need the pack to read resolved features from `cargo metadata`.
- Bold, italic and other weights are not bundled; a game that wants them ships its own.
- No GPU golden draws the font; the sample game's test (KERN-46) checks it on an adapter.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 5: MARK; built in #1045 (`e7c870d2f`); the OFL-1.1 font approved (licence, delegated), its person check (the notice in every `euc_ui` package through PKG-25's list) approved, and the four `ci/pre-merge.ron` steps signed off (qa-lead, delegated) in the ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### UI-23 Drawn touch controls and the "turn your phone" prompt

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | INPUT-19 | done |

**Goal.** INPUT-19 left drawing to each game: a game that plays in a phone's browser drew its own
stick, buttons, aim and portrait prompt. The UI draws them from the input module's `TouchView`, a
game lays out a stick and N buttons in one call, and the web page shell keeps every touch for the
game (no zoom, scroll, pull to refresh or long-press menu).

**Read first.** INPUT-19 (its Built paragraph and Still open); `euc_input/src/touch.rs`
(`TouchView`, `TouchLayout`, `turn_to_landscape`); `euc_ui/src/widgets.rs` (`StickView`) and
`mission.rs` (lists through `PropValue::Hud`); `xtask/src/web.rs` (`PAGE`).

**Change.** `euc_ui_core` (`HudData::Touch`; theme rows for `TouchOverlay`, `TurnPhoneIcon` and
`.touch-turn`); `euc_ui` (`src/touch.rs`); `xtask/src/web.rs` (the page). `euc_ui` already
depends on `euc_input` (L2), so no layer edge is added.

**API.**

```rust
pub enum HudData { /* as now */ Touch(euc_input::TouchView) }
pub struct TouchButtonLook { pub label: TextSource, pub aims: bool }
pub struct TouchOverlay { pub view: TouchView, pub buttons: Vec<TouchButtonLook> } // property `view`
pub struct TurnPhoneIcon;
pub struct TouchUi { pub landscape: bool, /* nodes */ }
impl TouchUi {
    pub fn new(ui: &mut UiTree, buttons: Vec<TouchButtonLook>) -> Result<Self, UiError>;
    pub fn update(&mut self, ui: &mut UiTree, view: &TouchView, width: u32, height: u32);
    pub fn prompt_shown(&self) -> bool;
}
pub struct ThumbLayout { pub buttons: u8, pub stick_radius: f32, pub stick_dead_zone: f32,
    pub button_radius: f32, pub button_dead_zone: f32, pub margin: f32, pub scale: f32 }
pub fn thumb_layout(desc: &ThumbLayout, width: u32, height: u32) -> TouchLayout;
pub const TOUCH_STRINGS: [(&str, &str); 1];
pub fn add_touch_strings(table: &mut StringTable) -> Result<(), UiError>;
```

**Tests.** In `touch.rs`: `the_overlay_draws_the_view_only_while_shown`,
`a_button_that_does_not_aim_draws_no_aim`, `the_prompt_shows_while_upright_and_hides_the_controls`,
`a_thumb_layout_fits_the_window_and_its_buttons_do_not_touch`; xtask
`the_page_holds_the_canvas_and_imports_the_module` (the page's rules).

**Settings.** None new: whether the controls show is `input.touch_controls` (INPUT-19), already
in `TouchView::shown`.

**Done when.** `cargo test -p euc_ui`, clippy native and wasm32, `cargo test -p xtask --bin xtask
the_page`, `check-layers`.

**Review.** Mouse and pad play draws nothing new; the layout and labels are the game's.

**Built.** `TouchOverlay` paints a `TouchView` over the screen while it is `shown`: each
stick's base ring and its knob (the accent colour while held), each button's disc with its label
(the accent colour while pressed), and for a button whose look `aims`, while pressed, its reach
(1.8 times its radius) and a line and dot to where it aims. `TurnPhoneIcon` draws an upright phone
and a quarter-turn arrow. `TouchUi` pushes its own HUD screen with the overlay and the prompt (a
`.touch-turn` panel with the icon and `touch.turn_phone`, "Turn your phone sideways"); `update`
shows the prompt while `landscape` (the default) and `turn_to_landscape(width, height)` hold, and
hides the controls under it. A tree with no string tables gets an English one; a game with its own
puts `TOUCH_STRINGS` in with `add_touch_strings`. `thumb_layout` puts the stick's region over the
left half below the top third, the first button in the bottom right corner and up to three more on
a quarter arc around it, the rest (up to eight in all) on a second arc, far enough out that no two
touch, sizes times `scale`. The page `xtask web` writes now also has `maximum-scale=1,
user-scalable=no`, `touch-action: none`, `overscroll-behavior: none`, `user-select: none` and
`-webkit-touch-callout: none` on the whole page, cancels `contextmenu` off the canvas (on it the
client's `ClientDesc::canvas_context_menu` still decides, PLAT-38) and Safari's `gesturestart`.

Still open:
- The client does not draw the controls by itself: a game makes a `TouchUi` and calls `update`
  with `Input::touch_view()` each frame (the KERN-46 sample does), so a game that draws its own
  keeps doing so.
- `xtask web --smoke` passed in the done sweep's base. Person check (carried to VER-23; sweep2-b-ruling row 6): the look on a real phone, on the touch page VER-60 files.
- Locking the screen's orientation is still not added (INPUT-19, Still open). Filed as PLAT-39 (sweep2-b-ruling row 4), done.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-b-ruling.md` row 6: MARK WITH CARRY (VER-23: the look on a real phone) AND FILING (VER-60, as VER-57 in the ruling: the touch check page); built in #1045 (`e7c870d2f`); no PR review: retro read in the ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### UI-24 Relabel touch buttons in place, and skip hidden ones

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | UI-23, INPUT-20 | done |

**Goal.** A `TouchButtonLook` was fixed when the overlay was made and the tree has no
`widget_mut`, so a game that relabels its buttons for a mode removed and remade its `TouchUi`
screen. The overlay takes new looks as a property, and draws no button the game hid.

**Read first.** UI-23; INPUT-20; `euc_ui/src/touch.rs`; `euc_ui_core/src/hud_data.rs`.

**Change.** `euc_ui_core` (`HudData::TouchButtons`; `TouchButtonLook` moves here, re-exported
from `euc_ui` at the same path); `euc_ui` (`src/touch.rs`).

**API.**

```rust
pub enum HudData { /* as now */ TouchButtons(Vec<TouchButtonLook>) }
impl TouchUi { pub fn set_buttons(&mut self, ui: &mut UiTree, buttons: Vec<TouchButtonLook>); }
// TouchOverlay property `buttons`
```

**Tests.** `buttons_relabel_in_place_and_hidden_ones_are_not_drawn`.

**Settings.** None.

**Done when.** `cargo test -p euc_ui -p euc_ui_core`, clippy native and wasm32.

**Review.** The screen and overlay node stay the same across a relabel.

**Built.** As the API: `set_buttons` sets the overlay's `buttons` property; the overlay
skips a button whose view is `hidden`. A match over `HudData` that names every variant needs the
new one.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 3: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### UI-25 Ask to turn the phone only while touch is in use

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | UI-23 | done |

**Goal.** The "turn your phone" prompt showed for any tall window, a narrow desktop window too.
It shows only while the touch controls are in use (the view is `shown`), unless the game forces it.

**Read first.** UI-23; `euc_ui/src/touch.rs`.

**Change.** `euc_ui` (`TouchUi`); `euc_client/tests/panel_sample.rs`.

**API.**

```rust
pub struct TouchUi { pub landscape: bool, pub force_prompt: bool, /* nodes */ }
```

**Tests.** `the_prompt_asks_only_while_touch_is_in_use_unless_forced`; `euc_client`'s
`an_upright_window_shows_the_turn_prompt` now checks no prompt with touch not in use.

**Settings.** None: in use is `input.touch_controls` through `TouchView::shown`.

**Done when.** `cargo test -p euc_ui`, the panel sample's test.

**Review.** With `input.touch_controls` automatic, a phone held upright asks once the first touch
lands; a game that can never be played upright sets `force_prompt`.

**Built.** As the API; the prompt shows while `landscape`, the window is upright, and the
view is `shown` or `force_prompt` is set.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 4: MARK WITH CARRY (VER-23: the prompt on a real phone and in a narrow desktop window); built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### UI-26 Touch ring width from the style sheet

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | UI-23 | done |

**Goal.** The rings' width was fixed at 2 times the scale. A game sets it in its style sheet.

**Read first.** UI-23; `euc_ui_core/src/style.rs` (`stroke-width`).

**Change.** `euc_ui` (`TouchOverlay`).

**API.** None new: `TouchOverlay` reads `stroke-width` (`TouchOverlay { stroke-width: 3; }`),
as `RingMeter` does; unset or 0 is 2, times the scale.

**Tests.** `the_ring_width_comes_from_the_style`.

**Settings.** None.

**Done when.** `cargo test -p euc_ui`.

**Review.** The default look is unchanged.

**Built.** As the API. `stroke-width` rather than `border-width`: on the overlay a
border width would also inset its layout box, and `stroke-width` is the property drawn strokes
already read.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-12): `reviews/done-sweep/sweep2-d-ruling.md` row 5: MARK; built in #1052 (`15e8fcc03`); no PR review on record: retro read in that ruling; on the green base ci at main `fd4d204c1`, segmented per the AUD-20 precedent (`ci-logs/p4m/b19-1c2cecae-ci.log`, every step through the provenance check, and `ci-logs/p4m/b19-4198fb19-tail.log`, rustdoc to cargo deny at `fd4d204c1`'s tree; "ci ok", every pre-merge step run, not resumed, cargo deny run). Every dependency is `done`.

### UI-27 The distance-field generator within its hard limit, bytes free to move

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | UI-19, UI-20 | todo |

**Goal.** Filed by UI-19's ruling (Decision Maker, 2026-12-17). `bench_msdf` under the module's
150 µs hard limit a glyph. Field bytes may change, but the generator stays deterministic: scalar
`+ - * /` and `sqrt` (`f32` allowed), the same bytes on every machine, thread and worker count,
and no `unsafe`. Candidates: msdfgen's newer error correction in place of the legacy clash pass,
a coarse-to-fine far field, `f32` lanes.

**Done when.** Every printable ASCII glyph within UI-10's bounds (mean 0.06, worst 0.65 against
swash's unhinted coverage at 24, 48, 96 and 200 px) and a far-field bound (at most 0.25 texel
within the range, so outlines and glows hold); goldens re-blessed with before and after images
listed for approval; about 1.2 M instructions a glyph under `xtask instr` here, with the 150 µs
wall-time row run by VER-20; `cargo run -p xtask -- ci`. If UI-27 cannot meet the limit, it
passes to UI-13.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) ("Text"; the `bench_msdf` budget
row); UI-10, UI-19.

### UI-28 Linux screen readers (AT-SPI)

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-12 | review |

**Scope.** Orca reads and drives the UI on Linux through AT-SPI, by `accesskit_unix` (its
`async-io` backend) behind `ScreenReaderBridge`. AccessKit's D-Bus threads (three, asleep when
idle) are the one exception to "no async runtime in a client", allowed by Ollie on 2026-12-23 for
clients only and through `accesskit_unix` only, and enforced by `xtask check-server` and
`deny.toml`. AccessKit's move to zbus 6 (AccessKit#881) brings `zruntime`, which the exception does
not cover: that upgrade needs a new answer.

**Ruling.** reviews/ui28-ruling.md; "The package" and its must-nots are binding.

**Spec.** That ruling; reviews/ui12-ruling.md point 15;
[ui-runtime.md](../../modules/gameplay/ui-runtime.md) "Accessibility";
[platform.md](../../modules/core/platform.md) Implementation status.

**Settings.** `ui.screen_reader`'s help names Orca; no new key.

**Done when.**
- `cargo test -p euc_platform --features accessibility`
- `cargo test -p xtask server::`
- `dbus-run-session -- xvfb-run -a cargo test -p euc_platform --features accessibility --test
  a11y_linux -- --ignored`
- `cargo run -p xtask -- check-server`, `check-settings`, then `ci` with cargo-deny run
- `cargo tree -p euc_client -i async-executor` shows no path but through `accesskit_unix`

**Review.** `RUNTIME_EXCEPTIONS` names no `tokio` or `zruntime`; shared and server crates get no
exception; every D-Bus crate in `deny.toml` is wrapped; no `cfg` in callers.

**Built (review).** As the ruling says. Provisional on: UI-12 (review).
- `euc_platform`: `accesskit_winit` on Linux with `accesskit_unix` and `async-io`; every `cfg` of
  `ScreenReaderBridge` takes Linux. The lock gains 47 packages, all under `accesskit_unix`, two of
  them (`windows-sys` and `windows-link` 0.101) for Windows targets only.
- `xtask/src/server.rs`: `RuntimeException`, `RUNTIME_EXCEPTIONS`; `check_async_runtime` walks a
  client again without the exception's package; `NO_ASYNC_RUNTIME` gains `async-io` and `zruntime`.
- `deny.toml`: wrappers for the adapter and the D-Bus stack, `tokio` denied on `accesskit_unix` and
  `zbus`.
- Two faults of UI-12, found by reading the sample menu over D-Bus: static text had no name on any
  platform, because AccessKit names a `Label` by its value (`to_accesskit` now sets it), and
  `examples/a11y_menu.rs` put its slider outside the menu, where it was neither drawn nor read.

**Tests.** `xtask`: `the_accesskit_unix_exception_passes_a_client`,
`a_second_path_to_async_executor_is_refused`, `tokio_through_accesskit_unix_is_refused` (and
`zruntime`), `a_shared_or_server_crate_gets_no_exception`. `euc_platform`:
`no_session_bus_is_harmless` (`#[ignore]`, by hand), and the static text's name in
`updates_build_a_valid_accesskit_tree`.

**Still open:**
- Person check: on GNOME (Wayland) and one X11 desktop, with Orca running, `cargo run -p euc_client
  --example a11y_menu --no-default-features`: Orca reads the window's and menu's titles, each
  button, the toggle's state and the slider's value, follows the focus, and its activate and value
  commands work; the window shows normally after its hidden start. With `ui.narration` on as well,
  both voices speak (`reviews/p5/held-batch-questions-ruling.md` point 3): turning narration off,
  as its help says, leaves only Orca.
- Person check: frame time in a sample scene with Orca off is the same as with `ui.screen_reader`
  off, and CPU and frame time with Orca running are acceptable.

### UI-29 Screen readers in the browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-12 | todo |

**Scope.** A hidden ARIA DOM mirror of `A11yUpdate` from `euc_client/src/web.rs` through `web-sys` (AccessKit has no web backend), with requests from DOM focus and click entering `UiFrameInput::a11y`; `ScreenReaderBridge` stays a no-op type on wasm32.

**Spec.** reviews/ui12-ruling.md points 8 and 15.

### UI-30 Text editing by assistive technology

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-12 | todo |

**Scope.** Caret and selection on `TextField`'s node, AccessKit's `SetTextSelection` and `ReplaceSelectedText` as requests, character bounds for the field, and list items with their position in the set.

**Spec.** reviews/ui12-ruling.md point 15.

### UI-31 Menu narration

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-12, UI-36 | review |

**Scope.** Menus read aloud for players without a screen reader: the narrator (what to say), the
speech hook, a system voice on Windows, macOS, Linux and in the browser, three live settings, the
client wiring, and tests with no audio and no OS voice.

**Ruling.** reviews/ui31-ruling.md; its API names, tests and must-nots are binding.

**Spec.** That ruling; [ui-runtime.md](../../modules/gameplay/ui-runtime.md) "Accessibility";
[platform.md](../../modules/core/platform.md) Implementation status.

**Settings.** `ui.narration` live; `ui.narration_rate` and `ui.narration_volume` new. The three and
`ui.screen_reader` are on the Accessibility page (`Page::of`).

**Done when.**
- `cargo test -p euc_ui_core -p euc_ui -p euc_settings`
- `cargo test -p euc_platform --features speech,accessibility`
- `cargo test -p euc_client narration`
- `cargo check -p euc_platform --no-default-features --features speech` for
  `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`, and clippy with `-D warnings` for
  `wasm32-unknown-unknown`
- `cargo run -p xtask -- check-server`, `check-settings`, `loc-keys`, then `ci` with cargo-deny run
- the `Cargo.lock` diff adds no package

**Review.** `// SAFETY:` on every block; no text reaches SSIP or SAPI unescaped; nothing built with
narration off; the `windows` version unchanged; no `cfg` in `euc_client` or `euc_ui`.

**Built (review).** As the ruling says. Provisional on: UI-12 and UI-36 (review).
- `euc_platform::speech`: `mod.rs` (the hook, `screen_reader_running`, each voice's rate and volume
  mapping, SAPI's escaping), `worker.rs` (the `euc-speech` thread), `ssip.rs`, `windows.rs`,
  `macos.rs`, `web.rs`. `[workspace.dependencies]` gains `windows` and four `objc2` crates at the
  lines already in the lock, which gains no package.
- `euc_ui_core::narration`: `MenuNarrator`, `NARRATION_STRINGS` (12), `add_narration_strings`.
  `Widget::spoken` and `AccessibilityNode::spoken`, true for `Subtitle`.
- `euc_ui`: `UiDriver::narrate`, the three setting keys. `euc_client`: `src/narration.rs` holds the
  narrator, the voice and the switch behind `Client`; `Client::set_speech`; the `a11y_menu` example
  takes `--narrate`, `--rate` and `--volume`.
- Where the ruling left room: a phrase some other language's table has, but not the current one or
  the source table, is spoken in English and reported missing; a live region inside a modal that
  just opened is read with the modal's text, once; `SPEAK` that the server refuses never sends the
  text, which it would read as commands; a reply is cut off at 64 lines.
- The ruling's title for the sample menu needs a named screen. `sample_menu` names none (UI-12's
  tests pin that), so the example and the test name it. A non-modal menu with nothing focused says
  nothing until the player moves, as the ruling's point 7 reads.

**Tests.** `euc_ui_core/tests/narration.rs` (the ruling's eleven); `euc_ui`:
`narration_strings_are_valid_messages`, `the_sample_menu_narrates`; `euc_platform`: the four plain
ones, `ssip_*` against a fake server, and the worker's queue and shutdown; `euc_client`:
`narration_setting_reaches_the_voice`, `narration_off_builds_no_tree`,
`a_running_screen_reader_silences_narration`, `narration_makes_no_system_voice_offscreen`,
`narration_follows_the_settings_and_the_ui`; `euc_settings`:
`the_new_rows_show_on_their_pages_with_their_scope`.

**Still open:**
- Person check: on Windows, `cargo run -p euc_client --example a11y_menu --no-default-features --
  --narrate`: the menu's title, focus moves, the toggle and the slider are heard; `--rate` and
  `--volume` change it; fast movement never lags behind; with NVDA running, narration is silent.
- Person check: the same on macOS, with VoiceOver as the screen reader.
- Person check: the same on a Linux desktop with speech-dispatcher, and no hang where it is not
  installed.
- Person check: the same in Chrome after the first click.
- Person check: the wording of the twelve phrases (`NARRATION_STRINGS`).

### UI-32 BiDi, scripts and line breaking

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-11 | todo |

**Scope.** Filed by UI-11's ruling (reviews/ui11-ruling.md, points 9 and 12):
- the crates in point 12: `unicode-bidi` 0.3, `default-features = false`, fed by
  `icu_properties`' `unicode_bidi` feature (its `BidiDataSource` impl), so there is one Unicode
  version; `icu_segmenter` 2.4 `LineSegmenter` for non-complex scripts, with CSS strictness for
  Japanese and keep-all for Korean; `icu_locale`'s `LocaleDirectionality`; swash kept as the
  shaper (`harfrust` is the named fallback only if swash fails the Arabic fixtures or
  `bench_shape`; `unicode-linebreak` is not used);
- runs by bidi level, script and font, with script, direction and language passed to swash, and
  bracket mirroring in RTL runs;
- line reordering, and `start`/`end` alignment by base direction;
- `TextSystem::set_locale_fonts(locale, &[FontId])` chains;
- the layout cache keyed by language and direction;
- `PseudoLoc::Rtl` (ar-XB style);
- `bench_shape` (its Latin and Arabic rows);
- the test fonts in point 9 (Noto Sans Arabic Regular, and a subset of Noto Sans JP and SC holding
  only the fixture characters, OFL-1.1 with `OFL.txt` and their copyright lines, under
  `euc_ui_core/tests/fonts/`, dev-only);
- the reading direction on `AccessibilityNode` if UI-12 has merged.

Gate: the Arabic, Japanese and Korean fixtures draw with no missing glyphs, plus new goldens; the
bench reruns with ar and ja.

Still open:
- Person check: the goldens, and an Arabic reader on the fixtures.

**Spec.** Text; Open-source starting points; Evolution path v2.

### UI-33 Right-to-left layout

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-32 | todo |

**Scope.** Filed by UI-11's ruling (reviews/ui11-ruling.md).
- The root's direction mirrors flex rows, start and end edges, insets, spatial navigation's left
  and right, and HUD anchors.
- `direction: ltr` opts a subtree out (maps, media icons).
- Pseudo-RTL passes layout on the sample menu, HUD and session browser (the Definition of done
  line).

**Spec.** Layout; Definition of done.

### UI-34 Cooked tables, one language at a time

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-11, UI-36 | review |

**Goal.** A game ships its strings as one small binary table per language, checked when it is built,
and holds only the source language and the one in use.

**Ruling.** reviews/ui34-ruling.md (Decision Maker, delegated, 2026-12-23) splits the outline: this
package is the cooked table, its command and loading; XLIFF and PO are UI-40. It also settles: no
asset-pipeline processor (the messages are at L4, so a tool crate above writes the file and the
pipeline packs it), no zstd inside `.mloc` (the package compresses every block), no streaming by
page (a language is one read), and no CLDR blob (every locale's plural, number and fallback data is
94,780 bytes of wasm, 36,544 gzipped, against UI-11's 1 MB threshold).

**Read first.** That ruling (points 1 to 8 are the format, API and tests); spec Localisation
pipeline and Data formats; `euc_ui_core/src/loc/`; `xtask/src/loc_check.rs`.

**Change.** `euc_ui_core`: new `src/loc/cooked.rs` and `locales.rs`; `loc/mod.rs`, `lib.rs`. New
crate `euc_loc_tools`. `euc_asset_db` (a type), `euc_asset_pipeline` (a format row). `xtask`: new
`loc_cook.rs`, `loc_check.rs`. `engine/layers.ron`: the crate's row and a peers edge.

**API.** `StringTable::to_mloc(ids)` and `from_mloc(bytes)`; `Strings::remove(locale)`;
`LocaleInfo`, `LocaleSet::{from_ron, source, locales, switch}`; `UiError::CookedTable`;
`euc_loc_tools::{read_strings, cook, write}`; `AssetFormat::LocTable`, `types::LOC_TABLE`. As in
the ruling's point 3.

**Tests.** `euc_ui_core`: `tests/cooked.rs`, `tests/locales.rs`, and an `mloc` target in
`fuzz_decoders`. `euc_loc_tools`: `tests/cook.rs`. `euc_asset_pipeline`:
`a_string_table_is_packed_as_it_is`. `xtask`: `loc_cook_builds_the_fixtures`,
`loc_cook_refuses_a_wrong_command`; the `loc_check_*` tests pass unchanged.

**Settings.** None.

**Done when.**
- `cargo test -p euc_ui_core -p euc_ui -p euc_loc_tools -p euc_asset_db -p euc_asset_pipeline`
- `cargo test -p xtask loc_`; `loc-cook` and `loc-check` on the fixtures
- `cargo clippy -p euc_ui --target wasm32-unknown-unknown -- -D warnings`
- `cargo test -p euc_ui_core --release --test bench_locale_switch -- --ignored`
- `cargo run -p xtask -- check-deps`, `check-server`, `check-settings`; last, `ci`

**Review.** The decoder on hostile bytes; `switch` is all or nothing; no `icu_*` type public; no
cooked file or game text committed; `loc-check` unchanged.

**Built (review).** As ruled. Provisional on: UI-11 and UI-36 (review).
- `.mloc` version 1 is described in `cooked.rs`. The lengths add up to the file exactly and text
  runs in index order with no gap, so a table has one encoding: the fuzz target checks that every
  file that reads is written back byte for byte. Beyond the ruling's limits, a tag is at most 255
  bytes.
- `switch` passes `read` the file name (`fr.mloc`); the game adds its folder. It asks for every
  missing table before it returns an error, so a browser's fetches run together. It unloads only
  the set's own languages, never a table the game added itself, and makes the source the fallback.
  A file that holds another locale than its name says is an error.
- `Strings::audit` lists a key by its hash when no table knows its id, so it still works over
  tables cooked without ids.
- `--allow-missing` or `--name` for a locale with no folder, and two folders that are one locale
  (`pt_br` and `pt-BR`), are errors.
- `bench_locale_switch` also switches from `.mloc`: in a release build on a container shared with other builds,
  reading the 500-string table alone takes 0.28 ms (31,994 bytes) against 0.51 ms from RON, and
  the whole cold switch 10.06 ms against 10.17 ms (15 samples each), nearly all of it layout.

**Still open:**
- Person check: the `layers.ron` row and edge for `euc_loc_tools` (a protected area).

### UI-35 Localisation agent tools

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-11 | review |

**Goal.** An agent, or a game's own test, can ask what a player of one language would see wrong on
the open screens (strings the language lacks, text bigger than its box, characters no font has),
and an agent can switch the open sample screen's language and read how long it took. Filed by
UI-11's ruling (reviews/ui11-ruling.md); reviews/p5/parallel-batching-ruling.md settles that the
audit reads the open screen, not every table.

**Read first.** Spec Agent surface, Localisation pipeline and UI-D7; `euc_ui/src/agent_surface.rs`
and `driver.rs`; `euc_ui_core/src/loc/mod.rs`, `text.rs`, `widget.rs` (`MeasureCx`, `PaintCx`) and
`tree/a11y.rs`; `docs/agents.md`.

**Change.** `euc_ui_core`: new `src/tree/loc_audit.rs`; `loc/mod.rs`, `text.rs`, `widget.rs`,
`tree.rs`, `lib.rs`. `euc_ui`: `src/agent_surface.rs`, `src/lib.rs`, new `tests/loc_audit.rs`.
`euc_engine_mcp_client/catalogue.json` (regenerated).

**API.**

```rust
impl UiTree {
    /// `None` audits the current locale. The tree is left as it was.
    pub fn loc_audit(&mut self, locale: Option<&str>) -> Result<LocAudit, UiError>;
}
pub struct LocAudit { pub locale: String, pub keys: usize, pub issues: Vec<LocAuditIssue> }
pub struct LocAuditIssue {
    pub node: UiNodeId, pub key: Option<String>, pub text: String, pub kind: LocAuditKind,
}
pub enum LocAuditKind {
    MissingKey, Overflow { need: Size, room: Size }, MissingGlyphs(Vec<char>),
}
```

Tools, in `UiSurface`: `ui_loc_audit {locale?}` (`world.read`) returns `{screen, locale, locales,
keys, issues}`, each issue `{node, id, key, text, kind}` with `need` and `room` for `overflow` and
`chars` for `missing_glyphs`; `ui_set_locale {locale}` (`world.write`) returns `{screen, locale,
ms}`.

**Steps.**
1. While an audit runs, `Strings::format` records each string and whether the locale has it, and
   `PaintCx::text_px`, which every widget's text goes through, records the text, its box and its
   laid-out size and draws nothing. So one walk sees all the text a widget shows, with no list of
   widgets to keep.
2. `loc_audit` lays the visible screens out in the locale, measures and paints each node against
   those records, then puts the locale, layout, layout cache, missing-key and missing-character
   sets back. A locale none of whose CLDR chain is loaded is `UiError::UnknownLocale` and changes
   nothing.
3. `ui_loc_audit` runs it on the open sample screen; `ui_set_locale` times `set_locale` and one
   driven frame. An unknown locale is `not_found`, naming the loaded ones.
4. Regenerate the catalogue; update `docs/agents.md` and the guide.

**Tests.** `euc_ui/tests/loc_audit.rs`: `audit_reports_keys_a_locale_lacks` (a choice's hidden
option, a screen-reader name and a key in no table included; a `display: none` node left out),
`audit_reports_text_bigger_than_its_box` (a button, a slider's label over its track, wrapped text
in a fixed height; not text that grows its box or a text field; the pseudo-locale finds a tight
label), `audit_reports_characters_no_font_has`, `audit_leaves_the_tree_as_it_was`,
`a_locale_switch_measures_text_again`. `agent_surface::tests`: `ui_loc_audit_reads_the_open_screen`,
`ui_loc_audit_reads_the_sample_hud`, `ui_set_locale_switches_the_open_screen`, and
`readers_cannot_press_or_focus` also checks the two permissions.

**Settings.** None.

**Done when.**
- `cargo test -p euc_ui_core -p euc_ui --features euc_ui/tools`
- `cargo test -p euc_settings -p euc_client`, and `cargo test -p euc_engine_mcp_client -p euc_engine_mcp
  --lib --test contract --test catalogue --test parity --test stdio`
- `cargo run -p xtask -- check-plan`, `check-deps`, `check-server`, `check-settings`

**Review.** An audit changes nothing a game can see; no cost outside an audit but one test of an
`Option` per painted text and per formatted string; nothing of `tools` in a shipped build.

**Built (review).** As expanded above. Provisional on: UI-11 (review).
- **A fix it needed.** Since UI-11, a locale switch relabelled widgets but laid them out at the old
  text's size, because taffy keeps a leaf's measured size until the leaf is marked. `UiTree::update`
  now measures every leaf again when the strings change (`remeasure_all`), so a switched screen is
  the size the audit judged. `a_locale_switch_measures_text_again` fails without it.
  `UiTree::set_viewport` measures again too when the scale changes, for the same reason
  (`a_scale_change_measures_text_again`; point 6a of `reviews/p5/batch1-questions-ruling.md`).
  Measuring costs time: `bench_locale_switch`'s cold switch in a release build went from 1.1 to
  1.4 ms without the fix to 10 to 13 ms with it, and a warm one from 0.5 to 0.6 ms to 3.2 to
  4.1 ms (two runs each, back to back, on a container shared with other builds), against the
  100 ms target.
- **Overflow** means: wrapped text taller than the box its widget gives it, or a one-line text wider
  than that box, or (a slider's or choice's label) a widget narrower than it asks for, so its label
  runs into the control beside it. One pixel is allowed for layout's rounding. A child that sticks
  out of its parent or off the screen is not checked.
- **`locale` is optional** in `ui_loc_audit` (the current one), since the sample HUD has no tables.
  A text the locale lacks is checked at the size of the text that stands in for it.
- A missing argument (drawn as `{$name}`) is not an audit issue; `Strings::take_missing` reports it.

**Still open:**
- The server's sample menu has only its English table, so on the shipped tools `ui_loc_audit` and
  `ui_set_locale` take `en` and its regions (`en-GB`); a game's own tables wait for sessions with a
  UI, as the rest of the surface does, and a game calls `UiTree::loc_audit` in its tests today.

### UI-36 The operating system's language

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | UI-11 | review |

**Goal.** With `ui.locale` empty, a game starts in the first of the player's preferred languages
that it has text for. Filed by UI-11's ruling (reviews/ui11-ruling.md).

**Ruling.** reviews/p5/parallel-batching-ruling.md: `sys-locale` 0.3 (MIT OR Apache-2.0) is
approved, only through `euc_platform`'s `window` feature, never in a server, recorded in AGENTS.md.
Browsers use `web-sys`. Windows and macOS are person checks.

**Read first.** That ruling; spec Data formats and schemas (`ui.locale`) and Localisation pipeline;
[platform](../../modules/core/platform.md); `euc_platform/src/clipboard.rs` (the same feature and
targets); `euc_ui_core/src/loc/mod.rs` (`chain_for`, `set_locale`); `UiSettings` in `euc_ui/src/lib.rs`.

**Change.** New `euc_platform/src/locale.rs`, its `lib.rs` and `Cargo.toml`; `engine/Cargo.toml`,
`Cargo.lock`, `deny.toml`; `xtask/src/server.rs`; `euc_ui_core/src/loc/mod.rs`; `euc_ui/src/lib.rs`;
`ui-runtime.settings.ron` (a comment); AGENTS.md.

**API.**

```rust
// euc_platform. BCP-47 tags, most preferred first; empty without `window`.
pub fn preferred_locales() -> Vec<String>;
// euc_ui_core::loc, re-exported by euc_ui. Pure.
pub fn match_locale(preferred: &[impl AsRef<str>], tables: &[&str]) -> Option<String>;
// euc_ui. `apply` keeps its signature and passes the system's languages here.
impl UiSettings {
    pub fn apply_with_locales(&self, ui: &mut UiTree, display_scale: f32, preferred: &[String])
        -> Result<(), UiError>;
}
```

**Steps.**
1. `preferred_locales`: `sys-locale` with `window` on the desktop, `navigator.languages` then
   `navigator.language` on wasm32, nothing in any other build. Each tag once, without `C` and
   `POSIX`.
2. `match_locale`: the first preferred tag, normalised, whose CLDR chain reads a table, by the code
   `Strings::set_locale` uses. The preferred tag is the answer, not the table's, so `en-GB` over
   `en` keeps British number formats. Failing that, before the next preferred tag: a table with the
   same language and likely script, the first in tag order, under its own tag (point 8 of
   `reviews/p5/batch1-questions-ruling.md`).
3. `UiSettings::apply` with `ui.locale` empty sets that locale, or the fallback table when nothing
   matches. A set `ui.locale` never asks the system.
4. `deny.toml` bans the crate outside `euc_platform`; `check-server` forbids it in a server.

**Tests.** `euc_platform` (`locale.rs`): `preferred_locales_are_distinct_and_name_a_language`,
`a_build_without_a_window_has_no_preferred_locales`, `linux_reads_the_language_variables` (in a
child process, so no test changes its own environment). `euc_ui_core` (`tests/loc.rs`):
`the_first_preferred_locale_with_a_table_is_matched`. `euc_ui` (`tests/loc.rs`):
`an_empty_locale_setting_follows_the_system`. `xtask`:
`a_shared_crate_with_the_system_language_is_refused`.

**Settings.** No new key. `ui.locale` now does what its help says; its comment is updated.

**Done when.**
- `cargo test -p euc_platform -p euc_ui_core -p euc_ui -p euc_input -p euc_settings -p euc_client`
- `cargo test -p euc_platform --no-default-features --lib locale`; `cargo test -p xtask server::`
- `cargo clippy -p euc_platform -p euc_ui -p euc_ui_core --target wasm32-unknown-unknown -- -D warnings`
- `cargo check -p euc_platform --no-default-features --features window` for
  `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`
- `cargo deny check`; `cargo run -p xtask -- check-server`, `check-deps`, `check-settings`

**Review.** No async runtime and no server link; `apply`'s signature unchanged; nothing asks the
system when the player chose a language.

**Built (review).** As expanded above. Provisional on: UI-11 (review).
- `sys-locale` 0.3.2 is the only crate the lock gains. It has no dependency on the desktop (`libc`
  on Android only).
- The system is asked on each `apply` and not watched: a language changed in the system's settings
  while the game runs shows at the next `apply` or start.
- `UiSettings::apply_with_locales` is there so a game's tests and captures do not depend on the
  machine's language; `&[]` gives the source table.
- A system set to `pt-PT` takes a lone `pt-BR` table; `Strings::set_locale` and a player's own
  `ui.locale` still read CLDR parents only (UI-11). A game that wants its Portuguese to serve both
  names the folder `pt`.

**Still open:**
- Person check: on Windows 10 or 11 with French first in Settings, Time and language, Language and
  region, a game with `en` and `fr` tables and `ui.locale` empty starts in French; with a language
  it has no table for first and French second, it starts in French too.
- Person check: the same on macOS (System Settings, General, Language and Region).
- Person check: the same in desktop Chrome with French first in its language settings; the browser
  code is checked by clippy for wasm32 and has not been run in a browser.

### UI-37 Dates, times and money

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | UI-11 | todo |

**Scope.** Filed by UI-11's ruling (reviews/ui11-ruling.md). `:datetime`, `:date` and `:time`
through `icu_datetime`, and `:currency` (crate decided then). It adds functions to `mf2.rs`, so it
keeps UI-40's `Display` and `Message::parts` exact, and it asks again whether CLDR data belongs in
per-locale files: dates are larger than the plural and number data UI-34 measured.

**Spec.** What to build 17.

### UI-38 Scripts beyond the ten

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | M | UI-32 | todo |

**Scope.** Filed by UI-11's ruling (reviews/ui11-ruling.md). Thai, Lao, Khmer and Myanmar line
breaking (ICU4X's LSTM or dictionary data, with its size decided then), Indic checks, colour
emoji, hyphenation.

**Spec.** Text; Evolution path.

### UI-39 Control labels wrap as they are measured

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | UI-35 | todo |

**Scope.** Filed by `reviews/p5/batch1-questions-ruling.md` (point 6b). `Button`, `Toggle`, `Slider`
and `Choice` measure their label wrapped but paint it on one line, so a long translation overlaps or
overflows. Paint it wrapped and vertically centred in the width it was measured for, clear of the
track, box or value. Labels that fit on one line draw exactly as before. `loc_audit` follows. Test
each widget with a long label. A changed golden waits for a person.

**Spec.** Text; Widgets; UI-35.

### UI-40 Translators' files: XLIFF 2.0 and PO

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-34 | todo |

**Goal.** A translator gets a game's strings in a file their tool opens (Poedit, Weblate, Crowdin),
with notes, placeholders and their own language's plural forms, and the edited file comes back into
the game's tables.

**Ruling.** reviews/ui34-ruling.md, its UI-40 half: the units a message becomes, both formats, the
API and command names, the import rules, the tests and Done when are binding there.

**Scope.** Filed by UI-34's ruling.
- `euc_loc_tools`: `exchange.rs`, `xliff.rs` (XLIFF 2.0, in-house over `quick-xml` 0.41, MIT, the
  version already in the lock, banned elsewhere in `deny.toml`) and `po.rs` (in-house). Nothing
  ships in a game.
- `euc_ui_core::loc`: `Display` for `Message`, `Message::parts` and `from_parts`,
  `plural_categories(locale, ordinal)`.
- `xtask loc-export` and `loc-import`. Import writes only the target language's files, never the
  source's, and refuses a DTD, an entity, an unknown placeholder and `msgid_plural`.

**Read first.** That ruling; UI-34; `euc_ui_core/src/loc/mf2.rs`.

**Settings.** None.

**Still open:**
- Person check: the XLIFF opens in Weblate or Crowdin and the PO in Poedit, with notes and
  placeholders shown, and an edited file imports back. It needs no new account: Poedit alone covers
  the PO half.

**Spec.** Localisation pipeline; Data formats and schemas.

### UI-41 Numbers that pop out of the world

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-06, UI-11 | review |

**Goal.** A game shows a number at a world point (damage, healing, a score, a pickup) that pops,
rises and fades. Quick hits on one target add up into one number. Filed from game feedback
(entry 20).

**Read first.** Spec "World-space UI"; UI-06; `euc_ui/src/mission.rs` (`HitMarkerFeed`,
`project_markers_measured`, `WorldMarkers`); `euc_ui_core/src/hud_data.rs`.

**Change.** `euc_ui` (`src/pops.rs`, new; `src/template.rs`'s factory; `src/lib.rs`);
`euc_ui_core` (`HudData::Pops`, `ScreenPop`; `FloatingNumbers` in the default theme); the
settings file; `docs/guide/ui.md`; the module spec's Implementation status and `progress.md`.

**API.**

```rust
pub struct PopLook { pub color: Option<Color>, pub size: f32, pub group: u8, pub message: Option<LocKey> }
pub struct PopDesc { pub looks: Vec<PopLook>, pub life_s: f32, pub fade_s: f32, pub pop_s: f32,
                     pub pop_scale: f32, pub rise: f32, pub spread: f32, pub merge_s: f32,
                     pub max: usize, pub occluded: bool }
impl PopDesc { pub const NUMBERS_MAX: &'static str = "ui.numbers.max"; pub fn with_settings(self, get) -> Self; }
pub struct NumberPops { /* a fixed pool */ }
impl NumberPops {
    pub fn new(cx: &mut ReactiveCx, desc: PopDesc) -> Self;
    pub fn add(&mut self, target: u64, pos: WorldPos, amount: f64, look: usize);
    pub fn follow(&mut self, target: u64, pos: WorldPos);
    pub fn tick(&mut self, dt: f32);
    pub fn show(&mut self, cx: &mut ReactiveCx, view: &ProjectionDesc, reduced_motion: bool,
                project: impl Fn(WorldPos) -> Option<Projected>);
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, node: UiNodeId) -> Result<(), UiError>;
    pub fn desc(&self) -> &PopDesc; pub fn set_max(&mut self, max: usize);
    pub fn clear(&mut self); pub fn len(&self) -> usize; pub fn is_empty(&self) -> bool;
}
pub struct FloatingNumbers; // the widget; property `pops`
pub struct ScreenPop { pub x: f32, pub y: f32, pub offset: (f32, f32), pub amount: f64,
                       pub message: Option<LocKey>, pub look: usize, pub color: Option<Color>,
                       pub size: f32, pub scale: f32, pub alpha: f32, pub occluder: Option<Occluder> }
impl Strings { pub fn number(&self, value: f64, decimals: u8) -> String; }
```

**Steps.**

1. The pool holds at most `max` numbers in storage taken once; a new one past that replaces the
   one longest since its last hit. `max` 0 shows none. `set_max` changes the cap live: lowering it
   drops the oldest, and storage grows only when it rises.
2. A hit joins a live number of the same `target` and look `group` whose last hit was under
   `merge_s` ago: the amounts add, the point moves to the new hit, the pop and the life start
   again, and the later look in `looks` wins (so a critical hit keeps its look). The rise goes on
   from where it was and is capped, so the number never jumps down. The sum is kept unrounded, an
   amount that is not finite is ignored, and a look out of range is look 0.
3. `target` is the game's own id. The engine reads no damage event and knows no rule.
4. The text is the look's `message` with the argument `n` (`+{$n :integer}`), or the whole number
   in the locale's digits. No text of the engine's own.
5. Colours: the look's, or the style's `color` for look 0 and `alert-color` for the rest. `size`
   multiplies the style's `font-size`.
6. Neighbours drift apart by a fixed pattern from the number's serial, not a random stream.
7. With reduced motion a number neither pops, rises nor drifts; it holds and fades.
8. Hidden behind the scene only when `occluded` is set, with UI-06's one-tap test at the point
   before the rise; only on `ScreenLayer::World`, and never on WebGL2.

**Tests.** `quick_hits_on_one_target_add_up`, `a_late_hit_starts_a_new_number`,
`groups_do_not_mix_and_a_critical_keeps_its_look`, `numbers_pop_rise_and_fade`,
`a_merged_number_never_jumps_down`, `the_pool_replaces_the_oldest_and_never_grows`,
`numbers_behind_the_camera_or_out_of_range_are_not_drawn`, `reduced_motion_holds_and_fades`,
`numbers_use_the_locale_and_a_message`, and a golden, `floating_numbers.png`.

**Settings.** `ui.numbers.max` (Int 0 to 256, default 64, live).

**Done when.** `cargo test -p euc_ui -p euc_ui_core`, clippy, `check-settings`, `xtask ci`.

**Review.** Nothing names a weapon, damage type or game; an idle pool costs nothing a frame.
Person check: `floating_numbers.png` (delegated, Decision Maker, 2026-12-23: approved).

**Built.** As the API. Ruling: reviews/ui41-ruling.md. The pop scales the drawn glyphs, so it makes
none at each size. Found on the way and fixed here: a language switch did not repaint text whose
style and box were unchanged, so the tree now repaints every node when the strings change.
Provisional on: none (UI-11 is `done`).

### UI-42 Keyframe animations

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-08 | review |

**Goal.** A style sheet describes an animation in timed steps and an element plays it, so a banner
can slide in, hold and leave with no game code timing it. Filed from game feedback (entry 21).

**Read first.** Spec "What to build" item 20; UI-08; `euc_ui_core/src/anim.rs`, `style.rs`,
`tree.rs` (`advance`, `restyle`, `emit`).

**Change.** `euc_ui_core` (`style.rs`, `anim.rs`, `tree.rs`, `draw.rs`, `widget.rs`); `euc_ui`
(`agent_surface.rs`, `hud.rs`); `euc_client` (`Client::update_ui`); `docs/guide/ui.md`; the module
spec's Implementation status and `progress.md`.

**API.**

```text
@keyframes banner { from { opacity: 0; transform: translate(-80, 0); } 20%, 80% { opacity: 1; transform: none; } to { opacity: 0; } }
.banner { animation: banner 2s ease-out 100ms 1 both; }
```

```rust
pub struct Animation { pub name: String, pub duration: f32, pub delay: f32, pub easing: Easing,
                       pub iterations: Option<u32>, pub alternate: bool,
                       pub fill_backwards: bool, pub fill_forwards: bool }
pub struct Style { /* as now */ pub animations: Vec<Animation> }
#[non_exhaustive] pub enum UiAction { /* as now */ AnimationEnded(String) }
impl DrawCmd { pub fn faded(self, k: f32) -> DrawCmd; }
impl UiTree { pub fn replay(&mut self, node: UiNodeId); pub fn has_advanced(&self) -> bool; }
```

**Steps.**

1. `@keyframes` takes `from`, `to` and percentages, several to a block, over the properties a
   transition can ease. Any other property is an error with its line. A property left out of 0% or
   100% takes the element's own value there. An unknown name in `animation` plays nothing, as in
   CSS. `extend` merges keyframes by name and the later sheet wins; `var()` works in them.
2. `animation: name duration [easing] [delay] [count | infinite] [alternate] [forwards |
   backwards | both]`, words in any order, `linear` by default, comma-separated, `none` for no
   animation, not inherited; a later one wins a property. The easing applies between
   each pair of keyframes, as in CSS, and a keyframe may set its own with
   `animation-timing-function`.
3. An animation starts when its name appears on an element's list, on the first style too, and
   stops when it leaves; other restyles leave it running. `replay` starts them again. A hidden
   element's stop with no report and start again when it shows.
4. Animations paint over transitions. Layout, hit testing and `UiTree::style` do not see them.
5. The end of the last count is a `UiCommand` with `AnimationEnded(name)` from the next `update`,
   so a game starts the next step from it. One that is stopped or infinite sends none.
6. Reduced motion: `transform` is left out and opacity and colours still play in their time, so a
   banner is still seen and still ends; an infinite animation does not play.
7. `Client::update_ui` calls `advance(dt)` when the game has not since the last update. Until now
   a game that did not know to call it saw no transition move. `advance(0.0)` counts as a call.
8. `opacity` fades everything under the element, not its own paint alone, so a banner takes its
   text with it. Only drawing changes: layout, hit testing, focus and `UiTree::style` do not.

**Tests.** `keyframes_parse_and_bad_ones_name_their_line`, `a_banner_enters_holds_and_leaves`,
`counts_alternate_and_infinite`, `fill_modes_before_and_after`, `an_end_is_reported_once`,
`restyles_leave_a_running_animation_alone_and_replay_restarts`,
`reduced_motion_keeps_time_and_drops_movement`, `an_idle_tree_repaints_nothing`, opacity through
nested elements, `faded_reaches_every_colour_and_leaves_the_rest`, the fuzz test over
sheets with `@keyframes`, and `euc_client`'s `update_ui_advances_animations_once`.

**Settings.** None: `ui.reduced_motion` is read already.

**Done when.** `cargo test -p euc_ui -p euc_ui_core -p euc_client`, clippy, `xtask ci`.

**Review.** Existing transition tests pass unchanged; no layout runs while an animation plays.

**Built.** As the API. Ruling: reviews/ui41-ruling.md. Two behaviour changes for games: transitions
now move in a game that never called `advance`, and `opacity` on a parent fades its children.
Overlapping children show through each other as they fade (not CSS group opacity), and a `Material`
quad fades only when its graph uses vertex alpha. Springs stay to do.

### UI-43 A number that counts, and a strip that spins

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-08, UI-11, UI-42 | review |

**Goal.** `Counter` counts to its new value. `Reel` spins a strip of items and stops on the one the
game chose. Filed from game feedback (entry 21).

**Read first.** UI-42; `euc_ui_core/src/widget.rs`; `euc_ui/src/widgets.rs`, `hud.rs` (`Meter`).

**Change.** `euc_ui_core` (`Widget::advance`, the tree's list of moving widgets,
`HudData::Reel`, `ReelItem`, the default theme); `euc_ui` (`src/moving.rs`, new; the template
factory); `docs/guide/ui.md`; the module spec's Implementation status and `progress.md`.

**API.**

```rust
pub enum Motion { Still, Moving, Ended }
pub trait Widget { /* as now */ fn advance(&mut self, dt: f32, reduced_motion: bool) -> Motion { Motion::Still } }
pub enum UiAction { /* as now */ Finished }
pub struct Counter { pub message: Option<LocKey>, pub decimals: u8, pub seconds: f32, pub easing: Easing, /* private */ }
// properties: value (Float or Int), jump (Float or Int), seconds (Float), message (Text key)
pub struct ReelItem { pub label: TextSource, pub image: Option<ImageId>, pub color: Option<Color> }
pub struct Reel { pub visible: u32, pub vertical: bool, pub seconds: f32, pub turns: u32, /* private */ }
// properties: items (HudData::Reel), stop (Int), spin (Int), show (Int), seconds (Float), turns (Int)
impl Reel { pub fn position(&self) -> f64; pub fn spinning(&self) -> bool; pub fn stopped_on(&self) -> Option<usize>; }
```

**Steps.**

1. `UiTree::advance` calls `Widget::advance` only on widgets a property change may have set moving;
   a still tree only checks a flag on each node and repaints nothing.
2. A `Counter`'s first value shows at once. A later one counts from the number on screen, also when
   it changes mid-count. Its box is measured with its widest digit for the wider of both ends and kept while
   it counts, so nothing beside it moves. `jump` shows a value at once and reports nothing.
   A screen reader reads the end value, never the ones between.
3. The game picks the item and sets `stop`; the engine draws no lots. The strip runs at least
   `turns` whole times round, slows, and stops with that item in the middle. A `stop` while it spins
   goes on from where it is. Out of range is ignored. A new `spin` number spins again, so the same
   item can win twice. New items during a spin land it at once when `stop` is still an item. A
   screen reader reads the item only once it stops.
4. Each sends `Finished` once when it gets there. `position` counts items passed, for a tick sound.
5. Reduced motion: both go straight to the end and still send `Finished`.

**Tests.** `a_counter_counts_to_its_new_value_and_reports_once`, `a_counter_changes_course_mid_count`,
`counting_moves_no_layout`, `a_counter_reads_its_end_value_to_a_screen_reader`,
`a_reel_stops_on_the_chosen_item_from_anywhere`, `a_reel_clips_and_centres`,
`the_same_item_can_win_twice`, `reduced_motion_lands_at_once`, `templates_make_counters`, and goldens `counter.png`, `reel.png`.

**Settings.** None.

**Done when.** `cargo test -p euc_ui -p euc_ui_core`, clippy, `xtask ci`.

**Review.** No random numbers in the engine; no per-frame work for a still widget.
Person check: `counter.png` and `reel.png` (delegated, Decision Maker, 2026-12-23: approved).

**Built.** As the API. Ruling: reviews/ui41-ruling.md. `UiTree::advance` looks at a
flag on each node and steps only widgets that were inserted, changed or are moving. The middle of
a reel is marked by a tick at each edge, so the item it stops on is not crossed out.
Provisional on: UI-42 (review).

### UI-44 Template parts, repeated lists and conditions

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-07 | review |

**Goal.** A `.mui` template repeats a node for each element of a bound list, shows a node only while
a condition holds, and reuses a part with props and slots, so a game builds an inventory, a score
board or a card once as data. Filed from game feedback (entry 21). Ruling:
reviews/ui44-ruling.md.

**Read first.** Spec "What to build" item 21, Reactivity model (keyed lists), the `.mui` format;
UI-07; `euc_ui/src/template.rs`; `euc_ui_core/src/tree.rs` (`insert_boxed`, `remove`, `bind`).

**Change.** `euc_ui` (`src/template.rs`; `src/template/expand.rs`, `src/template/rows.rs` and
`src/keyed.rs`, new); `euc_ui_core` (`tree.rs`: `reorder`, `parent`,
`holds_focus`, `hand_focus`, binding slots reused);
`engine/ci/code-pins/allow.ron`; `docs/guide/ui.md`; the module spec's Implementation status and
`progress.md`.

**API.**

```ron
UiTemplate(
    parts: {
        "Slot": (
            props: {"item": None, "tint": Some(Color("#ffffff"))},   // None: must be given
            root: (widget: "Panel", classes: ["slot"], children: [
                (widget: "Text", bind: [(prop: "text", source: Prop(name: "item", path: "name"))]),
                (widget: "Text", when: Some((source: Prop(name: "item", path: "count"), test: Above(1.0))),
                 bind: [(prop: "text", source: Prop(name: "item", path: "count"))]),
                (slot: Some("children")),
            ]),
        ),
    },
    root: (widget: "List", children: [
        (part: Some("Slot"),
         each: Some((source: Component(entity: "pawn", path: "Bag.items"), item: "it", key: Some("id"))),
         bind: [(prop: "item", source: Item(name: "it"))]),
        (widget: "Text", props: {"text": Key("bag.empty")},
         when: Some((source: Component(entity: "pawn", path: "Bag.items"), test: No))),
    ]),
)
```

```rust
pub struct UiTemplate { pub version: u32, pub parts: BTreeMap<String, TemplatePart>, pub root: TemplateNode }
pub struct TemplatePart { pub props: BTreeMap<String, Option<TemplateValue>>, pub root: TemplateNode }
pub struct TemplateNode { /* as now; exactly one of widget, part and slot */
    pub part: Option<String>, pub slot: Option<String>, pub fill: Option<String>,
    pub each: Option<TemplateEach>, pub when: Option<TemplateWhen> }
pub struct TemplateEach { pub source: BindSource, pub item: String, pub key: Option<String>, pub max: u32 /* 1024 */ }
pub struct TemplateWhen { pub source: BindSource, pub test: WhenTest /* Yes */ }
pub enum WhenTest { Yes, No, Is(TemplateValue), Not(TemplateValue), Above(f32), Below(f32) }
pub enum BindSource { /* as now */ Item { name: String, path: String }, Index { name: String }, Prop { name: String, path: String } }
pub enum RowKey { Index(usize), Int(i64), Text(String) }
pub struct TemplateRow { pub item: String, pub index: usize, pub key: RowKey, pub node: UiNodeId }
pub const MAX_LIVE_NODES: usize = 16_384; // widgets one instance may have alive
impl UiBindings { pub fn row(&self, tree: &UiTree, node: UiNodeId) -> Option<TemplateRow>; }
pub struct ExtractStats { /* as now */ pub fetched: usize, pub built: usize, pub removed: usize, pub cut: usize }
impl UiTree { pub fn parent(&self, node) -> Option<UiNodeId>;
              pub fn reorder(&mut self, parent, after: Option<UiNodeId>, nodes: &[UiNodeId]) -> Result<(), UiError>;
              pub fn holds_focus(&self, node) -> bool; pub fn hand_focus(&mut self, node) -> bool; }
/// The same keyed diff for rows built in code, for a game without an ECS.
pub struct KeyedRows<K> { /* private */ }
impl<K: Clone + Ord> KeyedRows<K> {
    pub fn new(parent: UiNodeId) -> Self; pub fn after(self, sibling: UiNodeId) -> Self;
    pub fn sync(&mut self, tree: &mut UiTree, keys: impl IntoIterator<Item = K>,
                make: impl FnMut(&mut UiTree, &K) -> Result<UiNodeId, UiError>) -> Result<(), UiError>;
    pub fn node(&self, key: &K) -> Option<UiNodeId>; pub fn key(&self, tree: &UiTree, node: UiNodeId) -> Option<&K>; }
```

**Steps.**

1. The additions are optional fields, so the format stays version 1 (as UI-12's `a11y` did).
2. Parts are expanded before anything is built. A use's `props` and `bind` are the part's props: a
   constant one is written in, a bound one becomes a binding wherever the part names it. `Prop`
   as a source extends the caller's path, so a part takes a whole row. Inside a part `Prop` names
   only the part's own; a use's `id` and `a11y` go on the part's root and its classes are added.
   An unknown prop or part, a missing one with no default, and a part that uses itself are errors,
   in parts nothing uses too. Item names belong to where they are written, so a part may use its
   caller's. A bound prop cannot go in an `a11y` label or what a `when` compares with.
3. A part's `(slot: Some("children"))` is where a use's children go; a child's `fill` names another
   slot. The slot's own children show when nothing fills it. What fills a slot reads the caller's
   names. An unknown slot, or one named twice, is an error.
4. `each` repeats its node for each element of a list. Rows keep their widgets, focus and state by
   `key` (a whole number, text, toggle or enum variant inside the element; the position without one)
   when the list is reordered, filtered or grows. A repeated key takes the next free row. Lists nest.
   `Index` is the element's place in its list. When the row with focus goes, focus goes to the row
   now in its place, else to the last row, else nowhere; under a dialog that is where focus comes
   back to.
5. `when` builds the node while its test holds and removes it when not. On a node with `each` it is
   asked for each row and may read the row's element. A missing value counts as empty: `No` and `Not`
   hold; `Some(x)` tests `x`. Neither may sit on a template's or part's root.
6. `UiBindings::extract` does it: a list on a component is read only when the component changed, and
   an element's bindings only when the element changed. A component or resource is copied out once an
   extract however many bindings read it (`ExtractStats::fetched`). Removed rows give their signals and binding
   slots back, so a feed that runs all night does not grow.
7. At most `max` rows are shown, counted after `when`, and at most `MAX_LIVE_NODES` widgets however
   lists nest; `ExtractStats::cut` counts the rows left out. A long list that builds only
   the rows on screen (virtualisation) is UI-45.
8. The size limits count the expanded template; expansion stops at the limit.
9. `check` types lists, keys, items and conditions; `entities` names theirs too. `UiBindings` keeps
   a copy of the `WidgetFactory` to build rows, and is no longer `Clone`.
10. `UiBindings::row` says which row a `UiCommand`'s node is in.

**Tests.** `parts_take_props_constants_and_bindings`, `slots_fill_and_fall_back`,
`bad_parts_are_errors_not_panics` (recursion, unknown names, expansion past the limit), `rows_follow_a_list_by_key`,
`rows_sit_between_their_siblings`, `focus_survives_a_reorder_and_moves_on_when_its_row_goes`,
`nested_lists`, `when_builds_and_removes`, `when_filters_rows`, `a_command_names_its_row`,
`an_unchanged_list_costs_no_reads`, `rows_that_come_and_go_do_not_grow_memory`,
`keyed_rows_from_code`, `reorder_takes_only_children`, `a_part_may_reuse_its_callers_item_name`,
`over_is_a_path_in_the_same_element_or_prop`, `a_node_built_later_reads_unchanged_values`,
`removing_the_component_empties_the_list`, `focus_under_a_modal_survives_row_changes`,
`focus_stays_when_a_screen_that_covers_nothing_opens`, `many_readers_copy_a_value_once`,
`a_row_the_game_removes_leaves_the_rest_in_order`, `bindings_of_removed_nodes_give_their_slots_back`,
`check_types_lists_and_conditions`, `nested_lists_stop_at_the_live_limit`, the round trip, and the fuzz target with parts, lists and conditions.

**Settings.** None.

**Done when.** `cargo test -p euc_ui -p euc_ui_core`, clippy, `check-code-pins`, `xtask ci`.

**Review.** UI-07's tests pass unchanged; an unchanged list does no tree work.

**Measured** (release, cloud container, the guide's bag with 1,000 rows of up to three widgets):
14 ms to build and lay out once, 0.13 ms a frame with nothing changed, 1.7 ms when one element
changes, 1.9 ms to reverse, 3.3 ms to clear.

### UI-45 Long lists that build only the rows on screen

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | UI-44 | todo |

**Outline.** Scope: an `each` in a scrolling `List`, and `KeyedRows`, keep widgets only for the rows
in view and a few either side, so a list of tens of thousands (a server browser, an auction house)
costs what is on screen. Scroll length and place from one row height, or from measured rows; focus,
controller navigation and the screen reader's item count work across rows that are not built; a row
that scrolls away gives its widgets back. Spec: "Reactivity model" (keyed lists), "Layout".
Start when a game has a list longer than UI-44's 1,024 rows.

## Module rules for implementers

1. The CPU `Canvas` stays the reference; GPU output matches it within the stated tolerance.
2. Only changed nodes restyle, relayout and repaint.
3. Strings come from string tables by `LocKey`; no literal player-facing text in engine code.

### UI-46 Gradients, polygons, rounded clips and image mips

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | UI-43 | review |

**Goal.** From a game's feedback list, entry 12 and 14. A game's own drawing had boxes, discs and rings only, a scrolling panel cut square through its round corners, and a large icon drawn small shimmered.

**Built (review).**
- `DrawList::gradient` (and `DrawCmd::Gradient`, with round corners), `DrawList::polygon` for any simple
  outline, a triangle included, and `DrawList::push_clip(rect, radius)` with `pop_clip`. Rounded clips
  nest: what shows is inside them all.
- `ImageStore::add_mipped` keeps smaller copies of an image, averaged in linear light, and blends between
  them. `add` is unchanged and stays right for pixel art.
- The CPU `Canvas` draws the same, so screenshots without a GPU match.

**Tests.** `gradients_polygons_rounded_clips_and_mips_match_the_canvas` in `euc_ui`'s `tests/gpu.rs` (every
pixel within 3 levels of the CPU's), and `shape.rs`'s and `raster.rs`'s unit tests.

**Decided (the Decision Maker, 2026-12-25, not Ollie).** See `reviews/engine-feedback-5-ruling.md`.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md).

### UI-47 Lift raw text into a string table

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | UI-35 | review |

**Goal.** From a game's feedback list, entry 7. A game written with `TextSource::Raw` everywhere had no tool to move its text to a string table.

**Built (review).** `cargo run -p xtask -- loc-lift --rust <dir>... --strings <dir> [--source <locale>]
[--prefix <id>] [--write]`. Each raw literal in the code becomes `TextSource::key(..)` with an id made
from where it is and what it says, and its text goes to the source locale's table. Without `--write` it
prints what it would do. Text with no letter in it stays. Text built with `format!` is listed and left,
because its values need names. Tests are skipped.

**Tests.** `loc_lift.rs`'s unit tests.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md).

### UI-48 Tell the system where a game's own text box is

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | PLAT-04 | review |

**Goal.** From a game's feedback list, entry 16. A game that draws its own text box had no way to tell the system where it is, so an input method's list of words opened elsewhere on the screen.

**Built (review).** The client tells the window where the focused text widget is, every frame, by itself. A
game that draws its own box calls `Client::set_text_box(Some(rect))` while it is open and `None` after.
`Client::text_box()` says what is set. `FieldState` and `note_awaiting`, which the feedback asked about, are
not about typing: they track the pictures large text is drawn from.

**Not built.** A phone browser's keyboard still does not open (UI-49).

**Tests.** `the_text_box_follows_focus_and_the_games_own` in `euc_client`.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md).

### UI-49 On-screen keyboards for text boxes

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | M | UI-48, PLAT-46 | todo |

**Scope.** Outline; expand before starting. Open a phone browser's keyboard for the text box UI-48 names, and
Steam's keyboard on a handheld, and take what is typed.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md).

### UI-50 A wide text shadow never shows a box

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | S | UI-10 | review |

**Goal.** From a game's feedback list, entry 35. Large text is drawn from distance fields that reach six texels past a
letter's outline. A shadow blurred wider than that was cut off, so a faint box showed behind every letter.

**Built (review).** A field shadow fades to nothing inside its letter's box. The blur is held to what the field can
show, about a tenth of the letter's size, and the last faint part of the fade is taken out. The GPU and the canvas
do the same arithmetic.

**Limits.** A wider blur looks like one of a tenth of the letter's size. Drawing a wider one needs a blurred copy of the
letter and is not planned.

**Tests.** `a_wide_shadow_never_shows_its_glyphs_box` and `field_glyphs_and_their_shadows_match_the_canvas` (at two
blurs). In the
`floating_numbers` reference picture 2,304 pixels changed by at most 4 levels, 20 of them by more than the test's 2.

**Decided (the Decision Maker, 2026-12-27, not Ollie).** `reviews/engine-feedback-10-ruling.md`.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md).

### UI-51 AccessKit on zbus 6.9 or later

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | UI-28 | blocked: AccessKit#881 |

**Goal.** The Linux screen-reader adapter leaves `zbus` 5, whose helper crates are marked unmaintained (RUSTSEC-2026-0370
to 0372). The fault it was filed for, RUSTSEC-2026-0724, is fixed in `zbus` 5.19.1; the engine has 5.19.2 since 2026-12-30,
which also fixes RUSTSEC-2026-0740 and 0741, and 0724 is gone from `engine/deny.toml`. It has 5.19.3
since 2027-01-01, which also fixes RUSTSEC-2026-0752, a deadlock that the adapter cannot reach, going by its source.
`a11y_linux` opens no accessibility connection, so it never reaches the part of `zbus` that serves objects: an ignored
test with a fake accessibility bus is wanted.

**Scope.** Upgrade AccessKit once a release accepts `zbus` 6.9. That brings `zruntime`, which needs a new answer from Ollie
first (UI-28). If none has come by 2027-01-27, the question goes back for a ruling.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) "Accessibility"; reviews/rustsec-2026-0724-ruling.md;
reviews/ui28-ruling.md; reviews/rustsec-2026-0752-ruling.md.

**Done when.** RUSTSEC-2026-0370, 0371, 0372 and 0724 are gone from `engine/deny.toml` and `cargo deny` passes.
