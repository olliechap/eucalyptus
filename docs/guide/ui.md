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

## Make menus readable by screen readers

On Windows (NVDA, Narrator) and macOS (VoiceOver) a screen reader reads and drives the UI that
`Client::update_ui` is given: titles, buttons, toggles and their state, sliders and their value,
and the focus as it moves. The reader's own commands (activate, focus, up and down on a slider)
arrive as the same `UiCommand`s a key or click makes, so the game does nothing new for them. The
player's `ui.screen_reader` setting (on by default, at the next start) turns it off. Linux and
the browser are not built yet (UI-27, UI-28).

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

## Not built yet

- A paper theme: style sheets are the game's (a theme is a style sheet, not an engine change).
