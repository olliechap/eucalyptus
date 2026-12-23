//! `ui_*`: the engine's sample menu and HUD, which agents read and drive as a player does.
//!
//! It lives here behind the `tools` feature (UI-14); `euc_engine_mcp` registers it.
//!
//! The surface holds its own UI tree, drawn in the engine font. `ui_press` sends a key down and
//! up through the menu input context and [`UiInputBridge`](crate::UiInputBridge), the path a
//! player's keyboard takes, so focus moves and buttons activate by the same bindings. A UI tree
//! holds its signals in `Rc`s, so it lives on a thread of the surface's own and calls reach it
//! over a channel.

use std::sync::mpsc;
use std::thread;

use crate::{
    a11y_audit, sample_hud, sample_menu, A11yRole, ReactiveCx, UiAction, UiCommand, UiDriver,
    UiKey, UiNodeInfo, UiTree, SAMPLE_HEIGHT, SAMPLE_WIDTH,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

/// The engine's UI font, built into the server.
const FONT: &[u8] = include_bytes!("../../../../content/fonts/Ubuntu-Light.ttf");

/// The screens `ui_open` opens.
pub const UI_SCREENS: [&str; 2] = ["menu", "hud"];

/// Presses one `ui_press` call may send.
const MAX_PRESSES: u64 = 64;

type Job = Box<dyn FnOnce(&mut UiState) + Send>;

/// UI tools over the sample screens.
pub struct UiSurface {
    jobs: mpsc::Sender<Job>,
}

impl Default for UiSurface {
    fn default() -> Self {
        Self::new()
    }
}

impl UiSurface {
    pub fn new() -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        // The thread ends when the surface, and with it the sender, is dropped.
        thread::Builder::new()
            .name("euc-mcp-ui".into())
            .spawn(move || {
                // PLAT-20: an overflow on this thread is reported too.
                let _ = euc_platform::guard_current_thread();
                let mut state = UiState::default();
                for job in queue {
                    job(&mut state);
                }
            })
            .expect("spawn the UI thread");
        Self { jobs }
    }

    /// Runs `f` on the UI thread and waits for its answer.
    fn run(
        &self,
        f: impl FnOnce(&mut UiState) -> Result<Value, ToolError> + Send + 'static,
    ) -> Result<Value, ToolError> {
        let stopped = || ToolError::failed("the UI thread stopped");
        let (reply, answer) = mpsc::channel();
        self.jobs
            .send(Box::new(move |state| {
                let _ = reply.send(f(state));
            }))
            .map_err(|_| stopped())?;
        answer.recv().map_err(|_| stopped())?
    }
}

/// What the UI thread holds: the open screen's name and its driver.
#[derive(Default)]
struct UiState {
    open: Option<(String, UiDriver)>,
}

impl UiState {
    /// The open screen, opening the sample menu on first use.
    fn driver(&mut self) -> Result<&mut UiDriver, ToolError> {
        if self.open.is_none() {
            let menu = Self::build("menu", SAMPLE_WIDTH, SAMPLE_HEIGHT)?;
            self.open = Some(("menu".into(), menu));
        }
        Ok(&mut self.open.as_mut().expect("opened above").1)
    }

    fn build(screen: &str, width: u32, height: u32) -> Result<UiDriver, ToolError> {
        let tree: Result<UiTree, _> = match screen {
            "menu" => sample_menu(FONT.to_vec(), width, height),
            "hud" => sample_hud(FONT.to_vec(), width, height),
            _ => {
                return Err(ToolError::invalid(
                    "/screen",
                    format!("one of {}", UI_SCREENS.join(", ")),
                ))
            }
        };
        let tree = tree.map_err(|e| ToolError::failed(e.to_string()))?;
        Ok(UiDriver::new(tree, ReactiveCx::new()))
    }

    fn open(&mut self, screen: String, width: u32, height: u32) -> Result<Value, ToolError> {
        let driver = Self::build(&screen, width, height)?;
        self.open = Some((screen, driver));
        self.dump()
    }

    fn dump(&mut self) -> Result<Value, ToolError> {
        self.driver()?;
        let (screen, driver) = self.open.as_ref().expect("opened above");
        let nodes: Vec<Value> = driver.dump().iter().map(node_json).collect();
        Ok(json!({
            "screen": screen,
            "wants_input": driver.tree.wants_input(),
            "focused": focused(driver),
            "frames": driver.frames(),
            "nodes": nodes,
        }))
    }

    fn focus(&mut self, selector: &str) -> Result<Value, ToolError> {
        let driver = self.driver()?;
        if driver.focus(selector).is_none() {
            return Err(ToolError::not_found(
                format!("a focusable node matching `{selector}`"),
                "Call ui_dump to see the nodes, their #ids and which take focus.",
            ));
        }
        Ok(json!({ "focused": focused(driver) }))
    }

    fn press(&mut self, key: UiKey, times: u64) -> Result<Value, ToolError> {
        let driver = self.driver()?;
        let mut commands = Vec::new();
        for _ in 0..times {
            commands.extend(driver.press(key));
        }
        let commands: Vec<Value> = commands.iter().map(command_json).collect();
        Ok(json!({
            "key": key.name(),
            "times": times,
            "commands": commands,
            "focused": focused(driver),
            "wants_input": driver.tree.wants_input(),
        }))
    }

    /// The open screen's accessibility tree, checked by `a11y_audit` (UI-12).
    fn a11y_audit(&mut self) -> Result<Value, ToolError> {
        self.driver()?;
        let (screen, driver) = self.open.as_ref().expect("opened above");
        let tree = driver.tree.accessibility_tree();
        let issues: Vec<Value> = a11y_audit(&tree)
            .into_iter()
            .map(|issue| {
                let node = tree.node(issue.node);
                let ui = driver.tree.a11y_node(issue.node);
                json!({
                    "node": ui.map(|n| n.index),
                    "id": ui.and_then(|n| driver.tree.node_id(n)),
                    "role": node.map(|n| role_name(n.role)),
                    "label": node.map(|n| n.label.clone()),
                    "kind": issue.kind.name(),
                })
            })
            .collect();
        Ok(json!({
            "screen": screen,
            "nodes": tree.nodes.len(),
            "focusable": tree.nodes.iter().filter(|n| n.actions.contains(crate::A11yActions::FOCUS)).count(),
            "issues": issues,
        }))
    }

    fn text(&mut self, selector: &str) -> Result<Value, ToolError> {
        let driver = self.driver()?;
        let texts: Vec<Value> = driver
            .text(selector)
            .into_iter()
            .map(|(node, text)| {
                json!({ "node": node.index, "id": driver.tree.node_id(node), "text": text })
            })
            .collect();
        Ok(json!({ "selector": selector, "texts": texts }))
    }
}

fn focused(driver: &UiDriver) -> Value {
    match driver.dump().into_iter().find(|n| n.focused) {
        Some(n) => json!({ "node": n.node.index, "id": n.id, "label": n.label }),
        None => Value::Null,
    }
}

fn role_name(role: A11yRole) -> &'static str {
    match role {
        A11yRole::Window => "window",
        A11yRole::Screen => "screen",
        A11yRole::Group => "group",
        A11yRole::Text => "text",
        A11yRole::Button => "button",
        A11yRole::CheckBox => "check_box",
        A11yRole::Slider => "slider",
        A11yRole::ComboBox => "combo_box",
        A11yRole::List => "list",
        A11yRole::ProgressBar => "progress_bar",
        A11yRole::Image => "image",
        A11yRole::TextField => "text_field",
    }
}

fn node_json(n: &UiNodeInfo) -> Value {
    json!({
        "node": n.node.index,
        "depth": n.depth,
        "widget": n.widget,
        "id": n.id,
        "label": n.label,
        "value": n.value,
        "checked": n.checked,
        "rect": [n.rect.x, n.rect.y, n.rect.w, n.rect.h],
        "focusable": n.focusable,
        "focused": n.focused,
        "disabled": n.disabled,
    })
}

fn command_json(c: &UiCommand) -> Value {
    let action = match &c.action {
        UiAction::Activated => json!("activated"),
        UiAction::Changed(value) => json!({ "changed": format!("{value:?}") }),
        UiAction::Closed => json!("closed"),
        UiAction::AnimationEnded(name) => json!({ "animation_ended": name }),
        UiAction::Finished => json!("finished"),
        other => json!(format!("{other:?}")),
    };
    json!({ "node": c.node.index, "id": c.id, "action": action })
}

impl AgentSurface for UiSurface {
    fn namespace(&self) -> &'static str {
        "ui"
    }

    fn summary(&self) -> &'static str {
        "The engine's sample menu and HUD: dump the widget tree, focus a node, press menu keys through the player's input path, read text, audit what a screen reader reads."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let selector = json!({
            "type": "object",
            "properties": { "selector": { "type": "string", "minLength": 1, "description": "`#id`, `.class`, a widget type such as `Button`, with an optional `:focus`, or a style-sheet selector such as `Panel > Button`." } },
            "required": ["selector"],
            "additionalProperties": false
        });
        vec![
            ToolDesc::new(
                "ui_open",
                "Open a sample screen",
                "Opens the sample menu or HUD fresh, at a size in pixels, and returns its tree. The menu is open until another call opens a screen.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"focused": {}, "frames": {"type": "integer"}, "nodes": {"type": "array", "items": {"type": "object", "properties": {"checked": {"type": ["null", "boolean"]}, "depth": {"type": "integer"}, "disabled": {"type": "boolean"}, "focusable": {"type": "boolean"}, "focused": {"type": "boolean"}, "id": {"type": ["null", "string"]}, "label": {"type": ["null", "string"]}, "node": {"type": "integer"}, "rect": {"type": "array", "items": {"type": "number"}}, "value": {}, "widget": {"type": "string"}}}}, "screen": {"type": "string"}, "wants_input": {"type": "boolean"}}, "required": ["focused", "frames", "nodes", "screen", "wants_input"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "screen": { "type": "string", "enum": UI_SCREENS, "default": "menu" },
                    "width": { "type": "integer", "minimum": 64, "maximum": 4096, "default": SAMPLE_WIDTH },
                    "height": { "type": "integer", "minimum": 64, "maximum": 4096, "default": SAMPLE_HEIGHT }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ui_dump",
                "Dump the widget tree",
                "Every node of the open screen in tree order: widget type, #id, label, value, checked state, rectangle, and whether it takes focus, has it, or is disabled.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"focused": {}, "frames": {"type": "integer"}, "nodes": {"type": "array", "items": {"type": "object", "properties": {"checked": {"type": ["null", "boolean"]}, "depth": {"type": "integer"}, "disabled": {"type": "boolean"}, "focusable": {"type": "boolean"}, "focused": {"type": "boolean"}, "id": {"type": ["null", "string"]}, "label": {"type": ["null", "string"]}, "node": {"type": "integer"}, "rect": {"type": "array", "items": {"type": "number"}}, "value": {}, "widget": {"type": "string"}}}}, "screen": {"type": "string"}, "wants_input": {"type": "boolean"}}, "required": ["focused", "frames", "nodes", "screen", "wants_input"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
            ToolDesc::new(
                "ui_focus",
                "Focus a node",
                "Focuses the first node matching a selector that can take focus, as a pointer does, and runs a frame.",
                Permission::WorldWrite,
            )
            .example("Focus the start button", serde_json::json!({"selector": "#start"}))
            .input(selector.clone()),
            ToolDesc::new(
                "ui_press",
                "Press a menu key",
                "Presses and releases a menu key through the menu input context and the UI input bridge, as a player's keyboard does: up, down, left, right, accept (Enter) or back (Escape). Returns the commands the UI sent the game and the focus after.",
                Permission::WorldWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"commands": {"type": "array"}, "focused": {"type": "object", "properties": {"id": {"type": "string"}, "label": {"type": "string"}, "node": {"type": "integer"}}}, "key": {"type": "string"}, "times": {"type": "integer"}, "wants_input": {"type": "boolean"}}, "required": ["commands", "focused", "key", "times", "wants_input"]}))
            .example("Accept", serde_json::json!({"key": "accept"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "key": { "type": "string", "enum": UiKey::ALL.iter().map(|k| k.name()).collect::<Vec<_>>() },
                    "times": { "type": "integer", "minimum": 1, "maximum": MAX_PRESSES, "default": 1 }
                },
                "required": ["key"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "ui_text",
                "Read text",
                "The label or text, in the current locale, of every node matching a selector.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"selector": {"type": "string"}, "texts": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "node": {"type": "integer"}, "text": {"type": "string"}}}}}, "required": ["selector", "texts"]}))
            .example("Every button's label", serde_json::json!({"selector": "Button"}))
            .input(selector),
            ToolDesc::new(
                "ui_a11y_audit",
                "Audit the accessibility tree",
                "Builds the open screen's accessibility tree, as a screen reader reads it, and lists what it would miss: a control or meaningful image with no name (missing_name), a focusable control with no area (empty_bounds), a slider, choice or progress bar without a value (missing_value). Label a node with UiTree::set_a11y_label or a template's a11y field.",
                Permission::WorldRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"focusable": {"type": "integer"}, "issues": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": ["null", "string"]}, "kind": {"type": "string", "enum": ["missing_name", "empty_bounds", "missing_value"]}, "label": {"type": ["null", "string"]}, "node": {"type": ["null", "integer"]}, "role": {"type": ["null", "string"]}}, "required": ["kind"]}}, "nodes": {"type": "integer"}, "screen": {"type": "string"}}, "required": ["focusable", "issues", "nodes", "screen"]}))
            .input(json!({ "type": "object", "properties": {}, "additionalProperties": false })),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "ui_open" => {
                let screen = args.str("screen").unwrap_or("menu").to_string();
                let width = args.u64("width").unwrap_or(u64::from(SAMPLE_WIDTH)) as u32;
                let height = args.u64("height").unwrap_or(u64::from(SAMPLE_HEIGHT)) as u32;
                self.run(move |ui| ui.open(screen, width, height))
            }
            "ui_dump" => self.run(UiState::dump),
            "ui_a11y_audit" => self.run(UiState::a11y_audit),
            "ui_focus" => {
                let selector = args.required_str("selector")?.to_string();
                self.run(move |ui| ui.focus(&selector))
            }
            "ui_press" => {
                let name = args.required_str("key")?;
                let Some(key) = UiKey::parse(name) else {
                    let keys: Vec<_> = UiKey::ALL.iter().map(|k| k.name()).collect();
                    return Err(ToolError::invalid(
                        "/key",
                        format!("one of {}", keys.join(", ")),
                    ));
                };
                let times = args.u64("times").unwrap_or(1);
                if !(1..=MAX_PRESSES).contains(&times) {
                    return Err(ToolError::invalid(
                        "/times",
                        format!("from 1 to {MAX_PRESSES}"),
                    ));
                }
                self.run(move |ui| ui.press(key, times))
            }
            "ui_text" => {
                let selector = args.required_str("selector")?.to_string();
                self.run(move |ui| ui.text(&selector))
            }
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
        .map(ToolOutput::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn agents_drive_the_menu_through_the_input_bridge() {
        let mut reg = Registry::new(Grants::all());
        reg.register(UiSurface::new()).unwrap();
        let dump = call(&mut reg, "ui_dump", json!({})).unwrap();
        assert_eq!(dump["screen"], "menu");
        assert_eq!(dump["focused"], Value::Null);
        let buttons: Vec<_> = dump["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["widget"] == "Button")
            .map(|n| n["label"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(buttons, ["Play", "Options", "Quit"]);

        let pressed = call(&mut reg, "ui_press", json!({ "key": "down", "times": 2 })).unwrap();
        assert_eq!(pressed["focused"]["id"], "options", "{pressed}");
        let pressed = call(&mut reg, "ui_press", json!({ "key": "accept" })).unwrap();
        assert_eq!(
            pressed["commands"],
            json!([{ "node": pressed["focused"]["node"], "id": "options", "action": "activated" }])
        );
        call(&mut reg, "ui_focus", json!({ "selector": "#subtitles" })).unwrap();
        let pressed = call(&mut reg, "ui_press", json!({ "key": "accept" })).unwrap();
        assert!(
            pressed["commands"][0]["action"]["changed"].is_string(),
            "{pressed}"
        );
        let text = call(&mut reg, "ui_text", json!({ "selector": "#title" })).unwrap();
        assert_eq!(text["texts"][0]["text"], "Main menu");
        let pressed = call(&mut reg, "ui_press", json!({ "key": "back" })).unwrap();
        assert_eq!(pressed["wants_input"], false, "{pressed}");

        let hud = call(&mut reg, "ui_open", json!({ "screen": "hud" })).unwrap();
        assert_eq!(hud["wants_input"], false);
        let text = call(&mut reg, "ui_text", json!({ "selector": "#status" })).unwrap();
        assert_eq!(text["texts"][0]["text"], "Checkpoint reached");

        assert!(call(&mut reg, "ui_press", json!({ "key": "jump" })).is_err());
        assert!(call(&mut reg, "ui_press", json!({ "key": "up", "times": 0 })).is_err());
        assert!(call(&mut reg, "ui_focus", json!({ "selector": "#nope" })).is_err());
        assert!(call(&mut reg, "ui_open", json!({ "screen": "inventory" })).is_err());
    }

    #[test]
    fn ui_a11y_audit_reads_the_sample_screens_clean() {
        let mut reg = Registry::new(Grants::only([Permission::WorldRead]));
        reg.register(UiSurface::new()).unwrap();
        let menu = call(&mut reg, "ui_a11y_audit", json!({})).unwrap();
        assert_eq!(menu["screen"], "menu");
        assert_eq!(menu["issues"], json!([]), "{menu}");
        // The window, the screen, the panel, the title, three buttons and the toggle.
        assert_eq!(menu["nodes"], 8, "{menu}");
        assert_eq!(menu["focusable"], 4, "{menu}");
        assert!(call(&mut reg, "ui_a11y_audit", json!({ "extra": 1 })).is_err());
    }

    #[test]
    fn readers_cannot_press_or_focus() {
        let mut reg = Registry::new(Grants::only([Permission::WorldRead]));
        reg.register(UiSurface::new()).unwrap();
        assert!(call(&mut reg, "ui_dump", json!({})).is_ok());
        assert!(call(&mut reg, "ui_text", json!({ "selector": "Button" })).is_ok());
        assert!(call(&mut reg, "ui_press", json!({ "key": "down" })).is_err());
        assert!(call(&mut reg, "ui_focus", json!({ "selector": "#play" })).is_err());
        assert!(call(&mut reg, "ui_open", json!({})).is_err());
    }
}
