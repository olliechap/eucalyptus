# UI runtime build spec (`euc_ui`)

| | |
|---|---|
| Module spec | [gameplay/ui-runtime.md](../../modules/gameplay/ui-runtime.md) |
| Crates | `euc_ui` (L4), on `euc_ui_core` (L4: tree, signals, layout, styling, text) |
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
- **Missing:** style inheritance, box shadows, `em`
  units, field generation on a job, BiDi and complex scripts, a multi-line text field, ECS bindings, templates,
  transitions, world-space UI, HDR paper white, per-layer draw lists, partial atlas uploads, goldens
  beyond the sample menu and HUD, most of the agent surface (`ui_dump`, `ui_focus`, `ui_press`,
  `ui_text` and `ui_open` are built over the sample screens and `UiDriver`). Settings: 26 keys, 16 live.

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

### UI-11 Localisation for 10 languages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | XL | UI-10 | todo |

**Scope.** ICU message formatting, BiDi, complex-script shaping and line breaking, pseudo-locale.
Gate: locale-switch budget; missing-key lint.

**Spec.** Task slicing step 8; Evolution path v2.

### UI-12 Accessibility tree

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | L | UI-07 | todo |

**Scope.** An accessibility tree and the platform bridge. Gate: sample-menu audit.

**Spec.** Task slicing step 9.

### UI-13 v3: GPU atlas fill and dense world UI

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | L | UI-11 | todo |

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
| P4m | XS | UI-09 | review |

**Goal.** Off the P3b → P4 gate. Filed by the UI-09 done ruling (`reviews/done-sweep/batch23-ruling-b.md` B4), from the two nits in
`reviews/ui09-pr410-review.md`, unfixed on main.
- N1: the party row is marked by colour only (`.sessions-row-party`, `session_browser.rs`). Add a
  text cue.
- N2: a ready leader loses the "Leader" label. Show it independently of the ready state.

**Tests.** The party row carries its text cue; a ready leader still shows "Leader".

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (session browser).

**Built (review).** A session row holding the player's party uses `sessions.row.party` (or `sessions.row.unmeasured.party`), which say "Your party" in text as well as by colour. The leader's line is `sessions.member.leading` ("{name}  Leader  {state}"), so a ready leader still shows "Leader". The `session_browser` golden is re-blessed. Tests: `tests/session_browser.rs::the_screen_lists_sessions_and_the_party`, `tests/goldens.rs::session_browser_matches_its_golden`.

### UI-17 Modifiers clear when focus is lost

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | UI-15 | review |

**Scope.** No modifier is reset when the window loses focus. After Alt-Tab the Alt release is
often never delivered, so `alt` sticks and Ctrl+A, C, X and V stop working in text fields until
Alt is pressed again; Ctrl and Shift have the same weakness. Clear Ctrl, Alt and Shift on focus
loss, or on a frame with no key events where the platform sends no focus event. Filed by the
review of #589 (`reviews/p4m-b2-pr589-review.md` S6).

**Tests.** Alt pressed, focus lost with no release, focus back: Ctrl+A selects all in a text
field.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (text input), UI-15.

**Built (review).** Batch 7. The fix is in the platform, so it covers the action map as well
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

### UI-18 Distance-field glyphs within their budget, off the painting thread

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | UI-10 | todo |

**Scope.** Filed by the UI-10 done ruling (`reviews/done-sweep/batch27-ruling-C.md`; `reviews/done-sweep/retro-UI-10.md` S1). Field
generation costs about 0.4 ms a glyph in release against the module's 60 µs target and 150 µs
hard limit, on the painting thread, and on by default (`ui.msdf.min_px` 24), so the first frame
showing a 20-glyph title spends about 8 ms making fields. Atlas pages are cleared whole when either
kind runs out (four of each), which sends every visible field glyph through generation again.
Build `bench_msdf` against the module's row; make fields off the painting thread (on a kernel job,
drawing hinted bitmaps until a field is ready) and/or prewarm a font's Latin set at load; and
address the whole-page clear.

**Tests.** `bench_msdf` records against the module's row. A frame that first shows a 24 px title
does not make fields on the painting thread.

**Spec.** [ui-runtime.md](../../modules/gameplay/ui-runtime.md) (text rendering), UI-10.

## Module rules for implementers

1. The CPU `Canvas` stays the reference; GPU output matches it within the stated tolerance.
2. Only changed nodes restyle, relayout and repaint.
3. Strings come from string tables by `LocKey`; no literal player-facing text in engine code.
