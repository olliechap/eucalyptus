//! The browser's gamepad backend (PLAT-25): the page's Gamepad API, polled once a frame from
//! [`crate::RawInput::pump`] on the page's one thread. `pad_web_map` turns what each poll reads
//! into the same messages the SDL backend hands over.
//!
//! Only pads with the standard mapping are read; a pad without it is left out. Chrome lists a
//! pad only after one of its buttons is pressed while the page is open. Rumble goes through the
//! pad's `vibrationActuator` where the browser has one; its promise is never waited on.

use std::collections::BTreeMap;

use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::js_sys::{Array, Function, Object, Promise, Reflect};
use web_sys::{Gamepad, GamepadButton, GamepadMappingType};

use crate::input::{now_ns, DeviceDesc, DeviceKind, HapticsCommand, PadMake};
use crate::pad_map::{PadMsg, PollClock};
use crate::pad_web_map::{
    ms_to_ns, web_haptics, web_serial, WebHaptics, WebPadMapper, WebPadSnapshot,
};

pub(crate) struct WebPads {
    mapper: WebPadMapper,
    snapshots: Vec<WebPadSnapshot>,
    /// This poll's messages, drained by `RawInput`.
    pub(crate) msgs: Vec<PadMsg>,
    /// Descriptions of the pads that connected in this poll, by index.
    descs: BTreeMap<u32, DeviceDesc>,
}

thread_local! {
    /// One no-op rejection handler for every rumble promise, kept here so `WebPads` (and so
    /// `RawInput`) holds no JavaScript value and stays `Send`.
    static IGNORE: Closure<dyn FnMut(JsValue)> = Closure::new(|_: JsValue| {});
}

impl WebPads {
    /// Fails when the page may not read gamepads (no `navigator.getGamepads`, or a permissions
    /// policy that forbids it).
    pub(crate) fn start() -> Result<Self, String> {
        let window = web_sys::window().ok_or("browser gamepads: the page has no window")?;
        window
            .navigator()
            .get_gamepads()
            .map_err(|e| format!("browser gamepads: the page may not read them ({e:?})"))?;
        Ok(Self {
            mapper: WebPadMapper::default(),
            snapshots: Vec::with_capacity(4),
            msgs: Vec::with_capacity(64),
            descs: BTreeMap::new(),
        })
    }

    /// Reads every pad once into `msgs`.
    pub(crate) fn poll(&mut self) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let list = window
            .navigator()
            .get_gamepads()
            .unwrap_or_else(|_| Array::new());
        let perf_now = window.performance().map_or(0.0, |p| p.now());
        let clock = PollClock {
            sdl_now: ms_to_ns(perf_now),
            read_ns: now_ns(),
        };
        self.snapshots.clear();
        for slot in list.iter() {
            let Ok(pad) = slot.dyn_into::<Gamepad>() else {
                continue;
            };
            if pad.connected() && pad.mapping() == GamepadMappingType::Standard {
                self.snapshots.push(snapshot(&pad));
            }
        }
        let (msgs, descs) = (&mut self.msgs, &mut self.descs);
        self.mapper.poll(&self.snapshots, clock, &mut |msg| {
            if let PadMsg::Connected { pad } = msg
                && let Some(gamepad) = find(&list, pad)
            {
                descs.insert(pad, describe(&gamepad));
            }
            msgs.push(msg);
        });
    }

    /// The description of a pad that connected in the last poll.
    pub(crate) fn take_desc(&mut self, pad: u32) -> Option<DeviceDesc> {
        self.descs.remove(&pad)
    }

    /// Plays `cmd` on the pad in slot `pad`, if it is there and has an actuator. Never waits.
    pub(crate) fn send_haptics(&self, pad: u32, cmd: HapticsCommand) {
        let Some(call) = web_haptics(cmd) else {
            return;
        };
        let Some(actuator) = web_sys::window()
            .and_then(|w| w.navigator().get_gamepads().ok())
            .and_then(|list| find(&list, pad))
            .and_then(|gamepad| actuator(&gamepad))
        else {
            return;
        };
        let result = match call {
            WebHaptics::DualRumble {
                strong,
                weak,
                duration_ms,
            } => dual_rumble(&actuator, strong, weak, duration_ms),
            WebHaptics::Reset => method(&actuator, "reset").and_then(|f| f.call0(&actuator)),
        };
        if let Ok(promise) = result.and_then(JsCast::dyn_into::<Promise>) {
            IGNORE.with(|ignore| {
                let _ = promise.catch(ignore);
            });
        }
    }
}

fn find(list: &Array, pad: u32) -> Option<Gamepad> {
    list.iter()
        .filter_map(|slot| slot.dyn_into::<Gamepad>().ok())
        .find(|g| g.index() == pad && g.connected())
}

fn snapshot(pad: &Gamepad) -> WebPadSnapshot {
    let mut s = WebPadSnapshot {
        index: pad.index(),
        timestamp_ms: pad.timestamp(),
        ..WebPadSnapshot::default()
    };
    for (i, button) in pad.buttons().iter().take(s.pressed.len()).enumerate() {
        if let Ok(button) = button.dyn_into::<GamepadButton>() {
            s.pressed[i] = button.pressed();
            s.values[i] = button.value() as f32;
        }
    }
    for (i, axis) in pad.axes().iter().take(s.axes.len()).enumerate() {
        s.axes[i] = axis.as_f64().unwrap_or(0.0) as f32;
    }
    s
}

fn describe(pad: &Gamepad) -> DeviceDesc {
    let id = pad.id();
    DeviceDesc {
        name: if id.is_empty() {
            "Gamepad".into()
        } else {
            id.clone()
        },
        kind: DeviceKind::Gamepad,
        serial: web_serial(pad.index(), &id),
        virtual_device: false,
        rumble: actuator(pad).is_some_and(|a| offers_dual_rumble(&a)),
        motion: false,
        handheld: false,
        make: PadMake::from_name(&id),
    }
}

/// The pad's `vibrationActuator`, where the browser has one (web-sys marks it unstable).
fn actuator(pad: &Gamepad) -> Option<JsValue> {
    Reflect::get(pad, &"vibrationActuator".into())
        .ok()
        .filter(|a| a.is_object())
}

/// Whether the actuator offers `dual-rumble`: in its `effects` list, or as its older `type`.
fn offers_dual_rumble(actuator: &JsValue) -> bool {
    if let Ok(effects) = Reflect::get(actuator, &"effects".into())
        && Array::is_array(&effects)
    {
        return Array::from(&effects)
            .iter()
            .any(|e| e.as_string().as_deref() == Some("dual-rumble"));
    }
    Reflect::get(actuator, &"type".into())
        .ok()
        .and_then(|t| t.as_string())
        .is_some_and(|t| t == "dual-rumble")
}

/// `actuator.playEffect("dual-rumble", { duration, startDelay, strongMagnitude, weakMagnitude })`.
fn dual_rumble(
    actuator: &JsValue,
    strong: f64,
    weak: f64,
    duration_ms: u32,
) -> Result<JsValue, JsValue> {
    let params = Object::new();
    Reflect::set(&params, &"duration".into(), &f64::from(duration_ms).into())?;
    Reflect::set(&params, &"startDelay".into(), &0.0.into())?;
    Reflect::set(&params, &"strongMagnitude".into(), &strong.into())?;
    Reflect::set(&params, &"weakMagnitude".into(), &weak.into())?;
    method(actuator, "playEffect")?.call2(actuator, &"dual-rumble".into(), &params)
}

fn method(target: &JsValue, name: &str) -> Result<Function, JsValue> {
    Reflect::get(target, &name.into())?.dyn_into::<Function>()
}
