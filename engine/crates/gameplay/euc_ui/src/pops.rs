//! Numbers that pop out of the world (UI-41): damage, healing, a score, a pickup.
//!
//! [`NumberPops`] is the pool: the game adds an amount at a world point, quick hits on one
//! target add up into one number, and each number pops, rises and fades. [`FloatingNumbers`]
//! draws it. The engine reads no damage event and knows no rule: what a target, an amount and a
//! look mean is the game's.

use std::any::Any;

use euc_math::WorldPos;
use euc_reflect::settings::SettingValue;
use euc_reflect::LocKey;

use crate::draw::{DrawCmd, Occluder, Placement};
use crate::geom::{Color, Rect};
use crate::mission::{Projected, ProjectionDesc};
use crate::moving::number_text;
use crate::reactive::{ReactiveCx, Signal};
use crate::style::{Easing, TextAlign};
use crate::tree::{UiNodeId, UiTree};
use crate::widgets::{A11yRole, PaintCx, PropValue, Widget};
use crate::UiError;

pub use euc_ui_core::hud_data::{HudData, ScreenPop};

macro_rules! any_impl {
    () => {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
    };
}

/// How one kind of number looks: a normal hit, a critical, healing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopLook {
    /// `None` takes the style's `color` for look 0 and `alert-color` for the others.
    pub color: Option<Color>,
    /// Times the style's `font-size`.
    pub size: f32,
    /// Only looks of the same group add up, so healing never joins damage.
    pub group: u8,
    /// A message given the whole number as `n`, such as `+{$n :integer}`. It need not use `n`:
    /// "Blocked" works too. `None` shows the number in the locale's digits.
    pub message: Option<LocKey>,
}

impl Default for PopLook {
    fn default() -> Self {
        Self {
            color: None,
            size: 1.0,
            group: 0,
            message: None,
        }
    }
}

/// How the numbers move and add up. Lengths are UI pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct PopDesc {
    /// The kinds of number, least important first: when two add up, the higher index wins.
    pub looks: Vec<PopLook>,
    /// Seconds a number lives after its last hit, the fade included.
    pub life_s: f32,
    pub fade_s: f32,
    /// Each hit draws it at `pop_scale` times its size, back to its size over `pop_s`.
    pub pop_s: f32,
    pub pop_scale: f32,
    /// How far it rises over its life.
    pub rise: f32,
    /// The furthest it drifts to either side, so numbers on one spot come apart.
    pub spread: f32,
    /// A hit joins the target's number when its last hit was less than this ago; 0 never joins.
    pub merge_s: f32,
    /// The most numbers at once (`ui.numbers.max`); 0 shows none.
    pub max: usize,
    /// Hide a number behind the scene. It needs the widget on [`crate::ScreenLayer::World`],
    /// and does nothing on WebGL2.
    pub occluded: bool,
}

impl Default for PopDesc {
    /// A look for normal hits and one half as big again for criticals.
    fn default() -> Self {
        Self {
            looks: vec![
                PopLook::default(),
                PopLook {
                    size: 1.5,
                    ..PopLook::default()
                },
            ],
            life_s: 0.9,
            fade_s: 0.3,
            pop_s: 0.15,
            pop_scale: 1.6,
            rise: 40.0,
            spread: 14.0,
            merge_s: 0.25,
            max: 64,
            occluded: false,
        }
    }
}

impl PopDesc {
    /// The cap on numbers shown at once.
    pub const NUMBERS_MAX: &'static str = "ui.numbers.max";

    /// Reads `ui.numbers.max` by key.
    pub fn with_settings(mut self, get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        if let Some(v) = get(Self::NUMBERS_MAX).and_then(|v| v.as_f64()) {
            self.max = v.clamp(0.0, 256.0) as usize;
        }
        self
    }
}

#[derive(Clone, Copy, Debug)]
struct Pop {
    target: u64,
    pos: WorldPos,
    amount: f64,
    look: usize,
    /// -1 to 1: which way and how far it drifts.
    side: f32,
    /// Seconds since it appeared: its rise, which a new hit does not restart.
    age: f32,
    /// Seconds since its last hit: its pop and its life.
    since: f32,
}

/// The numbers in the air. Call [`Self::add`] on a hit, then [`Self::tick`] and [`Self::show`]
/// once a frame before the tree's update.
#[derive(Debug)]
pub struct NumberPops {
    desc: PopDesc,
    pops: Vec<Pop>,
    made: u32,
    shown: Signal<Vec<ScreenPop>>,
    /// The widget has numbers to clear.
    showing: bool,
}

impl NumberPops {
    pub fn new(cx: &mut ReactiveCx, desc: PopDesc) -> Self {
        Self {
            pops: Vec::with_capacity(desc.max),
            desc,
            made: 0,
            shown: cx.signal(Vec::new()),
            showing: false,
        }
    }

    pub fn desc(&self) -> &PopDesc {
        &self.desc
    }

    /// Changes the cap, as `ui.numbers.max` does; a lower one drops the numbers longest since
    /// their last hit.
    pub fn set_max(&mut self, max: usize) {
        self.desc.max = max;
        while self.pops.len() > max {
            self.drop_stalest();
        }
        self.pops.reserve_exact(max - self.pops.len());
    }

    fn drop_stalest(&mut self) {
        let mut stalest = 0;
        for (i, p) in self.pops.iter().enumerate() {
            if p.since > self.pops[stalest].since {
                stalest = i;
            }
        }
        if !self.pops.is_empty() {
            self.pops.remove(stalest);
        }
    }

    /// Shows `amount` at `pos`, or adds it to the number `target` already has. `target` is any
    /// id of the game's; `look` indexes [`PopDesc::looks`] (0 when out of range). Give a steady
    /// point on the target, not where the shot landed, so a number that adds up stays put.
    pub fn add(&mut self, target: u64, pos: WorldPos, amount: f64, look: usize) {
        if self.desc.max == 0 || !amount.is_finite() {
            return;
        }
        let look = if look < self.desc.looks.len() {
            look
        } else {
            0
        };
        let group = self.look(look).group;
        let merge_s = self.desc.merge_s;
        let joined = (0..self.pops.len()).rev().find(|&i| {
            let p = &self.pops[i];
            p.target == target && p.since < merge_s && self.look(p.look).group == group
        });
        if let Some(i) = joined {
            let p = &mut self.pops[i];
            p.amount += amount;
            p.pos = pos;
            p.look = p.look.max(look);
            p.since = 0.0;
            return;
        }
        if self.pops.len() >= self.desc.max {
            self.drop_stalest();
        }
        // Steps of the golden ratio: neighbours land far apart, the same way on every run.
        let step = (f64::from(self.made) * 0.618_033_988_749_895).fract();
        self.made = self.made.wrapping_add(1);
        self.pops.push(Pop {
            target,
            pos,
            amount,
            look,
            side: (step * 2.0 - 1.0) as f32,
            age: 0.0,
            since: 0.0,
        });
    }

    fn look(&self, i: usize) -> PopLook {
        self.desc.looks.get(i).copied().unwrap_or_default()
    }

    /// Moves `target`'s numbers to `pos`, for a target that moves.
    pub fn follow(&mut self, target: u64, pos: WorldPos) {
        for p in self.pops.iter_mut().filter(|p| p.target == target) {
            p.pos = pos;
        }
    }

    /// Advances by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        let life = self.desc.life_s;
        for p in &mut self.pops {
            p.age += dt.max(0.0);
            p.since += dt.max(0.0);
        }
        self.pops.retain(|p| p.since < life);
    }

    pub fn clear(&mut self) {
        self.pops.clear();
    }

    pub fn len(&self) -> usize {
        self.pops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pops.is_empty()
    }

    /// Places the numbers with the camera's `project` callback (as [`crate::project_markers`])
    /// and hands them to the bound widget. Those behind the camera, outside the viewport or
    /// past `view.fade_end_m` are not drawn. With `reduced_motion` a number holds still where it
    /// appeared and fades.
    pub fn show(
        &mut self,
        cx: &mut ReactiveCx,
        view: &ProjectionDesc,
        reduced_motion: bool,
        project: impl Fn(WorldPos) -> Option<Projected>,
    ) {
        if self.pops.is_empty() && !self.showing {
            return;
        }
        let d = &self.desc;
        let part = |t: f32, whole: f32| {
            if whole > 0.0 {
                (t / whole).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        let mut out = Vec::with_capacity(self.pops.len());
        for p in &self.pops {
            let distance = view.camera.distance(p.pos) as f32;
            let Some(at) = project(p.pos) else {
                continue;
            };
            if at.depth <= 0.0 || !view.viewport.contains(at.x, at.y) || distance > view.fade_end_m
            {
                continue;
            }
            let far = (view.fade_end_m - view.fade_start_m).max(1e-3);
            let near = (1.0 - (distance - view.fade_start_m) / far).clamp(0.0, 1.0);
            let gone = Easing::EaseOut.apply(part(p.age, d.life_s));
            let popped = Easing::EaseOut.apply(part(p.since, d.pop_s));
            let look = self.look(p.look);
            out.push(ScreenPop {
                x: at.x,
                y: at.y,
                offset: if reduced_motion {
                    (0.0, 0.0)
                } else {
                    (d.spread * p.side * gone, -d.rise * gone)
                },
                amount: p.amount,
                message: look.message,
                look: p.look,
                color: look.color,
                size: look.size,
                scale: if reduced_motion {
                    1.0
                } else {
                    d.pop_scale + (1.0 - d.pop_scale) * popped
                },
                alpha: near * part(d.life_s - p.since, d.fade_s),
                occluder: d.occluded.then_some(Occluder {
                    anchor: (at.x, at.y),
                    depth: at.depth,
                }),
            });
        }
        self.showing = !out.is_empty();
        self.shown.set(cx, out);
    }

    /// Binds a [`FloatingNumbers`]'s `pops` to this pool.
    pub fn bind(&self, ui: &mut UiTree, cx: &ReactiveCx, node: UiNodeId) -> Result<(), UiError> {
        let shown = self.shown;
        ui.bind(cx, node, "pops", move |cx| {
            PropValue::Hud(HudData::Pops(shown.get(cx)))
        })
    }
}

/// Draws [`ScreenPop`]s centred on their points. Give it a box that covers the screen, as the
/// default theme does. Property: `pops` ([`HudData::Pops`]). Style: `color` for look 0,
/// `alert-color` for the others, `font-size`, `font-family` and `text-shadow`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FloatingNumbers {
    pub pops: Vec<ScreenPop>,
}

impl Widget for FloatingNumbers {
    fn type_name(&self) -> &'static str {
        "FloatingNumbers"
    }
    fn paint(&self, cx: &mut PaintCx) {
        for p in &self.pops {
            if p.alpha <= 0.0 {
                continue;
            }
            let base = match (p.color, p.look) {
                (Some(c), _) => c,
                (None, 0) => cx.style.color,
                (None, _) => cx.style.alert,
            };
            let size = cx.style.font_size * cx.scale * p.size;
            let text = number_text(cx.strings, p.message, p.amount, 0);
            let w = cx.layout(&text, size, None, TextAlign::Start).width.ceil() + 2.0;
            let h = cx.line_height(size);
            let (x, y) = (p.x + p.offset.0 * cx.scale, p.y + p.offset.1 * cx.scale);
            if p.occluder.is_some() {
                cx.list.push(DrawCmd::Occlude(p.occluder));
            }
            let first = cx.list.len();
            let at = Rect::new(x - w * 0.5, y - h * 0.5, w, h);
            cx.text_px(
                &text,
                at,
                TextAlign::Center,
                false,
                base.faded(p.alpha),
                size,
            );
            // The pop scales the drawn glyphs, so it makes none of its own at each size.
            if p.scale != 1.0 {
                let grow = Placement {
                    scale: p.scale,
                    offset: (x * (1.0 - p.scale), y * (1.0 - p.scale)),
                };
                for cmd in &mut cx.list.cmds[first..] {
                    *cmd = cmd.placed(&grow);
                }
            }
            if p.occluder.is_some() {
                cx.list.push(DrawCmd::Occlude(None));
            }
        }
    }
    fn set_prop(&mut self, name: &str, value: PropValue) -> bool {
        if let ("pops", PropValue::Hud(HudData::Pops(pops))) = (name, value) {
            self.pops = pops;
        }
        false
    }
    fn role(&self) -> A11yRole {
        A11yRole::Group
    }
    any_impl!();
}
