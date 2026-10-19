# Engine improvements

Recommended changes to the shared engine for this game. Add a row only when a later prompt has a real recommendation. Do not invent rows.

| Area | Recommendation | Why | Status |
| --- | --- | --- | --- |
| Game client | Honour `r.pipeline`: a `forward2d` game gets a pixel canvas, not the 3D world features | The new-game flow saved `forward2d` as live, but the client always built the deferred path, so a 2D game had no way to draw pixel art | Done (`ClientDesc::two_d`, `Features::canvas`) |
| Renderer | A pixel canvas: persistent textures, a fixed logical resolution scaled by whole pixels, bitmap fonts | The sprite feature re-uploaded one atlas every frame and drew in clip space | Done (`Canvas2dFeature`) |
| World | A tilemap module: tilesets with flags and animations, metatiles, layers, border patterns | Every 2D tile game needs them and none existed | Done (`euc_tilemap`, new spec) |
| Gameplay framework | Grid movement and wandering | Top-down tile games move a cell at a time | Done (`euc_gameplay::grid`) |
| Narrative | Text boxes that type, scroll, page and wait | Signs, people and battle messages | Done (`euc_narrative::dialogue`) |
| UI runtime | A menu cursor with no widgets | Menus drawn on the canvas | Done (`euc_ui::MenuCursor`) |
| New-game flow | 2D games start on the 2D path | They were scaffolded with the 3D starter scene | Done (`EmptyCanvas`) |
| Audio | A Game Boy-style sound chip (two pulse channels, a wave channel, noise) and a sequencer for note data | The game is silent; its music and sound effects are note data, not recordings | Open |
| UI runtime | Bitmap-font text in the widget tree, so the engine's Settings screen can match a pixel game | OPTION in the start menu should open the engine's Settings screen | Open |
| Tilemap | Several layers per map with draw priority | The original draws some tiles over sprites (grass); the game redraws them by hand | Open |
| Narrative | A question in a dialogue: a text that ends in a choice (yes or no, or a short list), with the answer handed back | The game asks YES/NO in five places (people, "use next creature?", "switch before the trainer's next?", forgetting a move, abandoning it) and builds each from a `TextBox` held open plus a `MenuCursor` | Open |

## Details

### Audio

`euc_audio` mixes recorded PCM. The original's music and sound effects are note and envelope commands for its sound chip. A generic chip synthesiser (pulse with duty and sweep, a 4-bit wave channel, an LFSR noise channel, envelopes) plus a tick-driven sequencer would play them from data the importer converts, and would serve any retro-style game.

### UI runtime

The start menu and battle menus are drawn on the canvas with the bitmap font. The engine's Settings screen is built from `euc_ui` widgets with vector fonts; it can already draw over the canvas, but it would look out of place without a bitmap-font text style.

### Narrative

`euc_narrative::dialogue` plays lines and ends with `End::Wait` or `End::Hold`; a choice after the text is left to the game. A `Dialogue` that can end in a `Choice { options }`, and a `TextBox` that reports the option picked (from the same button presses it already reads), would serve any game with yes/no questions and short menus inside conversations.

### Tilemap

Grass hides the lower half of a sprite standing in it. The game redraws the grass tiles over the sprite; a per-tile "draw over sprites" flag with a second layer pass in `euc_tilemap` would make this generic.
