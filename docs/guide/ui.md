# UI

There are two kinds of text and panels in a 2D game, and the engine has both. Do not draw UI
in HTML beside the canvas, and do not upscale pixel text for menus.

| You want | Use |
|---|---|
| Menus, dialogs, inventories, price lists, settings: crisp at the window's resolution, over a low-resolution canvas | `euc_ui` through `Client::update_ui` |
| Small HUD text that is part of the pixel art | `euc_renderer::BitmapFont` (`small` is 4 × 6, `debug` is 8 × 8) on the canvas; `TextStyle::outlined`, `shadowed` or `boxed` with `BitmapFont::styled_quads` over busy ground |

## euc_ui over the canvas

`euc_ui` is in the 2D client's features (`euc_client::FEATURES_2D` is the canvas and the UI). It
draws after the canvas at output resolution: TTF and distance-field text, panels, buttons,
toggles, sliders, lists, images (portraits), HUD widgets (`Meter`, `Prompt`, `Toast`, `Subtitle`),
pointer hover and press, controller navigation, screens (HUD, menu, modal) and string tables.
The game owns a `UiTree` and a `ReactiveCx`; the client feeds them input and draws them.

```rust
use euc_ui::{Button, Panel, ReactiveCx, ScreenLayer, Text, TextSource, UiAction, UiRootDesc, UiTree};

// Once, at start. The window's size comes from the client.
let (w, h) = client.size();
let mut ui = UiTree::new(UiRootDesc { width: w as f32, height: h as f32, scale: client.ui_scale() });
ui.text_system().add_font("ui", font_bytes)?;      // the game's own TTF
ui.add_style_sheet(r#"
    .hud { padding: 8; gap: 6; align-items: start; }
    Panel { background: #ffffff; border-color: #1c1b19; border-width: 1; padding: 6; gap: 4; }
    Text, Button { color: #1c1b19; font-size: 13; }
"#)?;
let mut cx = ReactiveCx::new();
let coins = cx.signal(0u32);
let (_, hud) = ui.push_screen(ScreenLayer::Hud);
ui.add_class(hud, "hud");
let panel = ui.insert(hud, Panel)?;
let label = ui.insert(panel, Text::new(TextSource::Raw("Coins: 0".into())))?;
ui.bind(&cx, label, "text", move |cx| {
    euc_ui::PropValue::Text(TextSource::Raw(format!("Coins: {}", coins.get(cx))))
})?;

// A menu screen, pushed when the player pauses. While it is open it takes every click and key.
let (_, menu) = ui.push_screen(ScreenLayer::Menu);
let reset = ui.insert(menu, Button::new(TextSource::Raw("Reset".into())))?;
ui.set_id(reset, "reset");

// Each frame, after the canvas is submitted and before render_2d.
let (w, h) = client.size();
ui.set_viewport(w as f32, h as f32, client.ui_scale()); // follows resizes, displays and ui.scale
let out = client.update_ui(&mut ui, &mut cx, dt); // after client.input.sample(ui.wants_input())
for command in out.commands {
    if command.id.as_deref() == Some("reset") && command.action == UiAction::Activated {
        coins.set(&mut cx, 0);
    }
}
```

Points that are easy to miss:

- **Signals, not rebuilding.** Bind a widget property to a `Signal` with `UiTree::bind`; setting
  the signal updates only the widgets bound to it. Do not remove and re-insert widgets each frame.
- **Clicks arrive as commands.** A button activates on release over it, by pointer, Enter or the
  pad's accept. Give it an `#id` with `set_id` and match `UiCommand::id`.
- **Menus take the input.** While a `ScreenLayer::Menu` or `Modal` screen is open
  (`UiTree::wants_input`), pass `true` to `client.input.sample` so the game's own actions go quiet.
- **HUD buttons take the pointer during play.** With no menu or modal open, a `Button` (or any
  enabled widget that takes focus) on a `ScreenLayer::Hud` screen hovers, presses and activates
  by the mouse or a finger (a toolbar, a build palette, an inventory slot). It never takes focus
  or controller navigation, and the game's own actions on the same button still fire, so before
  acting on a world click ask `ui.pointer_over(x, y)` with the cursor (`client.input.map().cursor(player)`,
  in window pixels): it is true over a HUD widget and whenever a menu is open.
  `ui.widget_under(x, y)` names the widget. Panels and text take no pointer, so a click on a
  toolbar's background is the world's unless you check its `layout_rect` too. World screens
  never take input.
- **Menus and modals take everything.** For a shop, a dialogue choice or a pause menu push a
  `ScreenLayer::Menu` or `Modal` screen: it takes focus, navigation and every click (the HUD's
  widgets are out of reach), the game's own actions are quiet while it is open, and Back
  (Escape, the pad's East) closes it with a `UiAction::Closed` command.
- **Fonts.** For a monospace font (panels, stats, logs), turn on `euc_ui`'s (or `euc_client`'s)
  `mono-font` feature, call `euc_ui::add_mono_font(ui.text_system())`, and use
  `font-family: monospace` or the theme's `.mono` class (JetBrains Mono, OFL-1.1). For any other
  font, ship your own TTF in the game's `content/` and read it through `client.content`, or
  `include_bytes!` it; the style sheet picks it with `font-family`.
- **A panel over the game each frame**. Keep your own `UiTree` and signals, then call
  `Client::update_ui(&mut ui, &mut cx, dt)` before `render` or `render_2d`;
  `euc_client::PanelSample` is a small working example.
- **Settings.** `ui.scale`, `ui.reduced_motion` and `ui.locale` are the player's settings; the
  client applies them. Pass `client.ui_scale()` (the display's scale factor times `ui.scale`) in the root description and to `set_viewport` each frame, as above, so a
  3x phone draws text three times as large; give the same scale to `ThumbLayout::scale`.
- **Templates.** Screens can also be data (`UiTemplate`, RON) with bindings, if you prefer
  that to building the tree in code.

The crate docs (`euc_ui`'s `lib.rs`) list every widget; `euc_ui::sample_menu` and `sample_hud`
are two small screens to read.

## Animate a banner, a counter or a prize strip

A style sheet times the steps; the game only says when they start.

```css
@keyframes banner {
    from { opacity: 0; transform: translate(-80, 0); }
    20%, 80% { opacity: 1; transform: none; }
    to { opacity: 0; }
}
.banner { opacity: 0; animation: banner 2s ease-out both; }
```

- **Start it** by adding the class, showing the element or calling `UiTree::replay(node)`. **The next
  step** starts from the end: `update_ui` returns a command with
  `UiAction::AnimationEnded("banner".into())`. Keyframes ease `opacity`, `transform`, `color`,
  `background`, `border-color` and `accent-color`. For a change between two styles, a
  `transition` is enough.
- **An element's own style is its resting place**, since that is what shows before, after and
  whenever an animation does not play. With `ui.reduced_motion` on, `transform` is left out, colours
  and opacity keep their time so the sequence still ends, and an `infinite` animation does not play.
- **`opacity` fades everything under the element.** Children that overlap show through each other
  as they fade.
- **`Client::update_ui` moves animations and transitions** by the `dt` you pass, so pass real time,
  not a slowed or paused game's. To drive them yourself call `ui.advance(dt)` first (`0.0` holds them). A
  tree you update with `UiTree::update` needs that call every frame.

`Counter` counts to its new value; `Reel` spins and stops on the item you chose:

```rust
let coins_label = ui.insert(panel, Counter::new(0.0).with_message(LocKey::from_id("hud.coins")))?;
ui.bind(&cx, coins_label, "value", move |cx| PropValue::Int(i64::from(coins.get(cx))))?;

let items = names.iter().map(|n| ReelItem::new(TextSource::key(n))).collect();
let reel = ui.insert(menu, Reel::new(items))?;
// Pick the winner with the game's own random stream, then:
ui.set_prop(reel, "stop", PropValue::Int(winner));
ui.set_prop(reel, "spin", PropValue::Int(spin_number)); // a new number each time: the same item can win twice
```

Both send `UiAction::Finished` when they get there; give out the prize when you pick it, not then.
`Counter::new(0.0)` counts up from 0 when it is first bound, and `Counter::default()` shows its first
value at once. `jump` sets a counter without counting, and `show` places a reel without a spin. A bound `stop` can
start at -1. Play a tick sound when `Reel::position().round()` changes.
Keep reel labels short: one wider than its tile is cut at both ends.

## Show damage numbers

`NumberPops` pops numbers out of the world. Quick hits on one target add up into one number.

```rust
// Once. Look 0 is a normal hit and look 1 a critical; add your own (healing, a pickup).
let numbers = ui.insert(world_screen, FloatingNumbers::default())?; // ScreenLayer::World or Hud
let mut pops = NumberPops::new(&mut cx, PopDesc::default());
pops.bind(&mut ui, &cx, numbers)?;

// On a hit: any id for the target, a steady point on it (above its head), the amount, the look.
pops.add(target_id, head, 34.0, if critical { 1 } else { 0 });

// Each frame, before update_ui.
pops.follow(target_id, head); // for a target that moves
pops.tick(dt);
pops.show(&mut cx, &view, reduced_motion, |p| project(p)); // as for project_markers
```

- Pass a steady point, not where the shot landed, or a number that adds up jumps about.
- A `PopLook` has a colour, a size, a `group` (only looks of one group add up, so healing never joins
  damage) and a message: `+{$n :integer}`, or one without `n`, such as "Blocked". Put the most
  important look last: when two add up, the later one's look stays.
- Numbers past `ProjectionDesc::fade_end_m` (50 m unless you set it) are not drawn.
- `PopDesc::occluded` hides numbers behind the scene, only on `ScreenLayer::World` and not on WebGL2.
- In your own style for them, keep the `text-shadow` blur to a tenth of the `font-size`; a wider one is
  cut off square.
- `ui.numbers.max` caps how many show: `PopDesc::with_settings`, and `NumberPops::set_max` when it
  changes.

## Build a list, a card or an inventory

Write the screen as a `.mui` template. The game keeps its data in components or resources that
derive `Reflect` (registered with `World::register_reflect` or `register_reflect_resource`), and the
template follows it. A game with no ECS builds rows in code (below).

```ron
UiTemplate(
    parts: {
        "Slot": (
            props: {"item": None, "tint": Some(Color("#ffffff"))},   // None: a use must give it
            root: (widget: "Panel", classes: ["slot"], children: [
                (widget: "Button", bind: [(prop: "label", source: Prop(name: "item", path: "name"))]),
                (widget: "Text", props: {"color": Prop("tint")},
                 bind: [(prop: "text", source: Prop(name: "item", path: "count"), kind: Some(Text))],
                 when: Some((source: Prop(name: "item", path: "count"), test: Above(1.0)))),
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
let template = UiTemplate::from_ron(&text)?;
template.check(&world)?;        // in development builds and tests: names and types
let props = TemplateProps::default().entity("pawn", pawn);
let (root, mut bindings) = template.instantiate(&mut ui, screen, &WidgetFactory::standard(), &props)?;

// Each frame, before update_ui.
bindings.extract(&world, &mut ui, &mut cx);

// A command from a row says which item it was.
if let Some(row) = bindings.row(&ui, command.node) {
    buy(row.key);               // RowKey::Int(id)
}
```

- **Parts.** A use gives props with `props` (constants) or `bind` (live values). Its children go in the
  part's `children` slot, or in another with `fill: Some("name")`. What is written inside a slot shows
  when nothing fills it.
- **Lists.** `each` repeats its node for each element. Give a `key` that is each element's own (an id):
  a row then keeps its widgets, focus and animations when the list is sorted or filtered. Without one,
  rows go by position. `Item(name: "it", path: "name")` reads the element and `Index(name: "it")` its
  place from 0. Lists nest.
- **Conditions.** `when` builds the node while its test holds: `Yes` (the default), `No`, `Is(…)`,
  `Not(…)`, `Above(…)`, `Below(…)`. Missing, `false`, 0, an empty text, an empty list and `None` are
  `No`. On a node with `each` it filters the rows.
- `each` and `when` cannot sit on the root of a template or a part; put a `Panel` around them.
- A whole number shown as text needs `kind: Some(Text)`.
- Put a long list on a component, not a resource: a component is read only when it was written, a
  resource on every `extract`.
- Every row has the same `id`, so find a row with `bindings.row`, not by `#id`.
- `ExtractStats::cut` above 0 means rows were left out: over the list's `max`, or over 16,384 widgets
  in one template.

**In code.** `KeyedRows` does the same for rows you build yourself:

```rust
let mut rows = KeyedRows::new(list);   // .after(heading) to start below another child

// When the players change.
rows.sync(&mut ui, players.iter().map(|p| p.id), |ui, id| {
    ui.insert(list, Button::new(TextSource::Raw(name_of(*id))))
})?;
let clicked = rows.key(&ui, command.node);
```

`sync` builds a row only for a new key; update what is in a row that stays with `set_prop` or a
signal.

## Draw shapes of your own

A widget that paints itself, or a game that fills a `DrawList`, has:

| Need | Use |
|---|---|
| A fill from one colour to another | `list.gradient(rect, from, to, (0.0, 1.0))` for top to bottom; `DrawCmd::Gradient` for round corners |
| A triangle, an arrow, any outline | `list.polygon(&points, color)` |
| A panel whose contents stop at its round corners | `list.push_clip(rect, radius)` and `list.pop_clip()` |
| A big picture drawn small without sparkling | `images.add_mipped(w, h, rgba)` in place of `add` |

**See-through colours that match the design.** The engine mixes in linear light, so a black panel at 80% comes
out lighter than in a design tool. Set `ClientDesc::ui_blend` to `UiBlend::Srgb` and the UI mixes as CSS does. The
3D world is not changed. A game with a pixel canvas keeps the linear mix.

**A text box of your own.** `euc_ui`'s text field tells the system where it is by itself, which is where an input
method puts its list of words. For a box you draw yourself, call `client.set_text_box(Some(rect))` while it is
open and `None` after. It does not open a phone's keyboard yet (UI-49).

## Translate my game's text

Player-facing text comes from string tables by id (`TextSource::key("shop.title")`, or
`TextSource::Loc(LocKey::from_id("shop.price"), args)`), never from literals, so a player can
switch language without a restart.

**Folders.** Keep one folder per language, named by its BCP-47 tag, in the game's repository:
`strings/en/shop.ron`, `strings/fr/shop.ron`, `strings/pt-BR/shop.ron`. Each file is a RON map
of id to message, or to an entry with notes for translators:

```ron
{
    "shop.title": (text: "Shop", comment: "The shop screen's heading.", max_chars: Some(20)),
    "shop.price": "{$coins :integer} coins",
}
```

Load each locale's files with `StringTable::from_ron(locale, &text)` (it fails on a message that
is not valid, naming the id) and add them with `ui.strings_mut().add(table)`. The first table
added is the source and the fallback. `ui.strings_mut().set_locale("fr-CA")` switches at run
time; a locale with no table of its own reads its parent's (`fr-CA` reads `fr`, `pt-BR` reads
`pt`), and tags are normalised (`pt_br` is `pt-BR`). `ui.locale` (the player's setting) does the
same through `UiSettings::apply`. Left empty, it follows the player's system: `apply` takes the
first of the languages the system (or the browser) prefers that the loaded tables serve, or the
source table when none does. So add every table before `apply`, and in a test or a capture that
must not depend on the machine's language call `apply_with_locales(&mut ui, scale, &[])`. A
system language whose region has no table takes another region's (`pt-PT` takes `pt-BR`), but
`set_locale` and a player's own `ui.locale` read only parents, so name a folder `pt` when one
translation serves both. A key a locale lacks is drawn from the
source table and reported by `ui.strings().take_missing()`; a key no table has draws as `⟦id⟧`.

**Messages are MessageFormat 2** (the engine's subset). Arguments are `{$name}`; `{name}` without
`$` is an error, not text. Write `\{`, `\}`, `\|` and `\\` for those characters.

- Plurals: `.input {$count :integer} .match $count 0 {{No items}} one {{{$count} item}} * {{{$count} items}}`.
  Each language uses its own categories (`one`, `few`, `many`, …; Russian needs `one`, `few`
  and `many`, Arabic six); an exact number (`0`) wins over a category, and `*` is required.
  `select=ordinal` gives 1st, 2nd, 3rd.
- Numbers: `{$km :number maximumFractionDigits=1}` and `{$n :integer}` use the locale's digits
  and separators (`1,234.5` in English, `1.234,5` in German); `useGrouping=never` drops the
  separators. A placeholder with no function (`{$n}`) prints the value as it is.
- Gender, or any other choice: pass it as an argument and select on it,
  `.input {$g :string} .match $g female {{…}} male {{…}} * {{…}}`.

**Pseudo-locale.** Set `ui.pseudo_loc` to `expanded` (or call
`ui.strings_mut().set_pseudo(PseudoLoc::Expanded)`) to see every message accented and 40%
longer, with argument values left as they are, and find text that overflows its box.

**Check the tables in the game's build.** From an engine checkout at the game's pin:

```bash
cargo run -p xtask -- loc-check --strings <game>/strings --rust <game>/src
```

It reports, per locale, missing ids (from the source table and from the ids the code passes to
`LocKey::from_id` and `TextSource::key`), messages that do not parse, variables a translation
uses that the source does not, and bad folder names as errors (exit 1), and stale ids, plural
categories left to `*` and text over `max_chars` as warnings. `euc_ui::lint_tables` is the same
check as a function.

**Ship the tables cooked.** Loading RON is fine while you develop, and for a small game. To ship,
cook the tables into the game's content, before `eucalyptus-cook` packs it:

```bash
cargo run -p xtask -- loc-cook --strings <game>/strings --rust <game>/src --out <game>/content/loc
```

It runs the same check, and on any error writes nothing and exits 1. It writes one
`<tag>.mloc` per language and `locales.ron`, the list of languages with their own names (the string
`locale.name` in each table, or `--name fr=Français`, or else the tag). They are build output:
ignore `content/loc/` in the game's git. Comments and ids are left out, since ids can name content
nobody should see yet, so a missing key draws as `⟦hash⟧`; `--ids` keeps ids for a playtest build.
`--allow-missing de` lets a language that is still being translated through with warnings.

Then load one language at a time. `switch` reads the source language and the wanted one, sets the
locale and unloads the language before:

```rust
use euc_ui::{match_locale, LocaleSet, UiError};

#[derive(Debug)]
enum LoadError { Ui(UiError), Asset(AssetError) }
impl From<UiError> for LoadError { fn from(e: UiError) -> Self { Self::Ui(e) } }

let set = LocaleSet::from_ron(&content.text("loc/locales.ron")?)?;
// The player's choice; when it is empty, the first language of their system the game has.
let tags: Vec<&str> = set.locales().iter().map(|l| l.tag.as_str()).collect();
let wanted = match settings.locale.as_str() {
    "" => match_locale(&euc_platform::preferred_locales(), &tags).unwrap_or_default(),
    chosen => chosen.to_string(),
};
let switched = set.switch(ui.strings_mut(), &wanted, &mut |file| {
    content.read(&format!("loc/{file}")).map_err(LoadError::Asset)
});
match switched {
    Ok(_) => settings.apply(&mut ui, display_scale)?,
    // A browser is still fetching a table: nothing changed. Call it again next frame.
    Err(LoadError::Asset(AssetError::Io(IoError::Pending { .. }))) => {}
    Err(other) => return Err(other),
}
```

It is all or nothing: after any error the old language is still there, whole. Call it before
`UiSettings::apply`, at the start and when the player picks a language. Match the system's languages
over the set's tags as above, not over `strings().locales()`, which lists only what is loaded. A
language menu is `set.locales()`: show each `name` and store its `tag` in `ui.locale`.

**Check the screens in a test.** `ui.loc_audit(Some("fr"))` lists what a French player would see
wrong on the open screens: strings the tables lack, texts bigger than the box their widget gives
them (with both sizes in pixels), and characters no font has. It leaves the tree as it was, so
one test can go through every language the game ships and assert `issues` is empty for each
screen. `ui.loc_audit(None)` with the pseudo-locale on finds tight labels before there is a
translation. An agent runs the same audit on the engine's sample screens with the `ui_loc_audit`
tool.

**Fonts.** The engine's font (Ubuntu Light) covers Latin, Greek and Cyrillic: six of the ten
languages the engine tests (en, fr, de, es, pt-BR and ru). Japanese, Korean, Chinese and
Arabic need a font the game ships: Noto (OFL-1.1) is the recommendation. Noto CJK is roughly 5 to
10 MB per weight per region and about 19 MB as the pan-CJK collection, so ship it only in a game
that has those languages, from the game's own `content/`, and add it with
`ui.text_system().add_font`. Arabic joins and runs right to left only once UI-32 lands (below).

**A game written with raw text.** `cargo run -p xtask -- loc-lift --rust <game>/src --strings <game>/strings`
lists every `TextSource::Raw("...")` in the code with the id it would get. Add `--write` to put the text in the
source locale's table and the ids in the code. It leaves text built with `format!` for you, because its values
need names.

## Make menus readable by screen readers

On Windows (NVDA, Narrator), macOS (VoiceOver) and Linux (Orca) a screen reader reads and drives the
UI that `Client::update_ui` is given: titles, buttons, toggles and their state, sliders and their
value, and the focus as it moves. The reader's own commands (activate, focus, up and down on a
slider) arrive as the same `UiCommand`s a key or click makes, so the game does nothing new for them.
The player's `ui.screen_reader` setting (on by default, at the next start) turns it off. The browser
is not built yet (UI-29).

What the game does:

- **Name what has no text.** A button or toggle reads its label; an icon-only button, a meter or
  an image that carries meaning has none, so give it one with a string-table key:
  `ui.set_a11y_label(node, Some(TextSource::key("hud.health")))`. In a `.mui` template:
  `(widget: "Button", id: Some("close"), a11y: Some((label: Some(Key("menu.close")))))`.
- **Hide decoration.** An unnamed image or panel with nothing readable under it is left out on
  its own. To leave out something that has text (a flourish, a background ticker), call
  `ui.set_a11y_hidden(node, true)`, or `a11y: Some((hidden: true))` in a template.
- **Check it in a test.** `euc_ui::a11y_audit(&ui.accessibility_tree())` lists every control or
  meaningful image with no name, every focusable widget with no area, and every slider or meter
  with no value; assert it is empty for each screen. The tree itself is plain data, so a test can
  read it with no OS. An agent runs the same audit on the engine's sample screens with the
  `ui_a11y_audit` tool.
- **One tree.** The screen reader mirrors the one `UiTree` passed to `Client::update_ui`. A game
  that draws a second screen-space tree of its own is not read.

## Read menus aloud

For a player who sees the screen badly and uses no screen reader, the engine can read menus aloud
with the system's own voice. Players turn it on with `ui.narration` (off by default); its speed
and volume are `ui.narration_rate` and `ui.narration_volume`. All three are on the settings
screen's Accessibility page. If the game lists its settings rows itself
(`PlayerSettingsDesc::rows`), add the three keys, or players cannot turn it on.

`Client::update_ui` does the rest: it says a screen's name as it opens, each control as focus
reaches it ("Play, button", "Volume, slider, 4"), a value as it changes, and toasts. A modal's text
is read before its first button. Subtitles are left out, because the line is already spoken. To
use a voice of the game's own, or a console's, implement `euc_platform::speech::SpeechBackend` and
pass it to `client.set_speech`.

What the game does:

- **Name each screen.** Narration says the name of the screen that holds the focus:
  `ui.set_a11y_label(screen, Some(TextSource::key("menu.options.title")))`, on the node
  `push_screen` gave. A title drawn as `Text` in a menu is not read by itself.
- **Focus the first control when a menu opens.** A menu with nothing focused says nothing until the
  player moves; a modal is read as it opens either way.
- **Name what has no text,** as for screen readers above. The audit finds the icon-only controls.
- **Translate the phrases.** `euc_ui::NARRATION_STRINGS` lists the twelve `narration.*` ids with
  their English. Put them in the game's `strings/en/`, so translators get them with the rest; for a
  table built in code, `euc_ui::add_narration_strings(&mut table)` adds them. Until a language has
  them, its players hear the English phrase in that language's voice.
- **Test it.** `UiDriver::narrate()` returns what a player would hear since the last call.

What to tell players:

- Use narration or a screen reader, not both. With NVDA, JAWS or VoiceOver running, narration says
  nothing. Windows does not report Narrator and Linux does not report Orca, so there both would
  speak.
- On Linux it needs speech-dispatcher, which most desktops install. Without it the game logs one
  line and goes on in silence.
- On Windows some languages have only newer voices that SAPI, which the engine uses, does not
  list. Their text is read by the default voice.
- A browser speaks only after the player's first click or key press. Some of Chrome's voices send
  the text to a server; the engine picks a voice on the player's machine when there is one for the
  language.

## Not built yet

- Lists that build only the rows on screen (UI-45): every row up to `max` (1,024 unless you set it)
  is built, so page or filter a longer list.
- A paper theme: style sheets are the game's (a theme is a style sheet, not an engine change).
- Right-to-left text and layout, script-aware line breaking and per-locale font chains (UI-32,
  UI-33); dates, times and
  money in messages (UI-37); XLIFF and PO files for translators (UI-40).
