//! The list data the mission HUD widgets take through [`PropValue::Hud`]. It lives beside the
//! property type so the tree and widget trait need no HUD widget; the widgets are in `euc_ui`.
//!
//! [`PropValue::Hud`]: crate::widget::PropValue::Hud

use crate::draw::{ImageId, Occluder};
use crate::geom::Color;
use crate::widget::TextSource;

/// List data for the HUD widgets, carried by `PropValue::Hud`. More are added over time.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HudData {
    Kills(Vec<KillEntry>),
    Objectives(Vec<Objective>),
    Damage(Vec<DamageArc>),
    Map(MapView),
    Markers(Vec<ScreenMarker>),
    /// The touch controls as they stand (`euc_ui`'s `TouchOverlay`, UI-23).
    Touch(euc_input::TouchView),
    /// How the touch layout's buttons look, in its order (`TouchOverlay`'s `buttons`, UI-24).
    TouchButtons(Vec<TouchButtonLook>),
    /// Numbers popping out of the world (`euc_ui`'s `FloatingNumbers`, UI-41).
    Pops(Vec<ScreenPop>),
    /// The strip of a `Reel` (UI-43).
    Reel(Vec<ReelItem>),
}

/// A number that popped out of a world point, placed on the screen (UI-41).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenPop {
    /// The world point's pixel.
    pub x: f32,
    pub y: f32,
    /// How far it has risen and drifted from there, in UI pixels.
    pub offset: (f32, f32),
    /// The sum so far, unrounded.
    pub amount: f64,
    /// The message it is shown in, given the whole number as `n`; `None` shows the number.
    pub message: Option<euc_reflect::LocKey>,
    /// Which of the game's looks it has. Without a `color`, look 0 takes the style's `color`
    /// and the others its `alert-color`.
    pub look: usize,
    pub color: Option<Color>,
    /// Times the style's `font-size`.
    pub size: f32,
    /// The pop: times its size, for this frame.
    pub scale: f32,
    pub alpha: f32,
    /// Set to hide it behind the scene, on `ScreenLayer::World`.
    pub occluder: Option<Occluder>,
}

/// One item on a `Reel`'s strip (UI-43): an image, a label or both, on a tile.
#[derive(Clone, Debug, PartialEq)]
pub struct ReelItem {
    pub label: TextSource,
    pub image: Option<ImageId>,
    /// The tile's colour; `None` takes the style's `accent-color`.
    pub color: Option<Color>,
}

impl ReelItem {
    pub fn new(label: impl Into<TextSource>) -> Self {
        Self {
            label: label.into(),
            image: None,
            color: None,
        }
    }
}

/// How a button of the touch layout looks: its label, and whether the game aims with it
/// (`Control::TouchAim`), so its drag is drawn (`euc_ui`'s `TouchOverlay`, UI-23).
#[derive(Clone, Debug, PartialEq)]
pub struct TouchButtonLook {
    pub label: TextSource,
    pub aims: bool,
}

impl TouchButtonLook {
    /// A button that only presses.
    pub fn new(label: impl Into<TextSource>) -> Self {
        Self {
            label: label.into(),
            aims: false,
        }
    }

    /// A button whose drag aims.
    pub fn aiming(label: impl Into<TextSource>) -> Self {
        Self {
            label: label.into(),
            aims: true,
        }
    }
}

/// One damage indicator: where the damage came from, in degrees clockwise from straight ahead,
/// and how strongly it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageArc {
    pub bearing: f32,
    pub alpha: f32,
}

/// One kill feed row.
#[derive(Clone, Debug, PartialEq)]
pub struct KillEntry {
    pub killer: TextSource,
    pub weapon: TextSource,
    pub victim: TextSource,
    /// The local player is involved: the row gets the style's background.
    pub highlight: bool,
    pub alpha: f32,
}

/// Where an objective stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectiveState {
    Active,
    Done,
    Failed,
}

/// One objective row: its text, its state and an optional count (`2/5`).
#[derive(Clone, Debug, PartialEq)]
pub struct Objective {
    pub text: TextSource,
    pub state: ObjectiveState,
    pub progress: Option<(u32, u32)>,
}

impl Objective {
    pub fn active(text: TextSource) -> Self {
        Self {
            text,
            state: ObjectiveState::Active,
            progress: None,
        }
    }
}

/// How a map marker is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkerShape {
    Dot,
    Square,
    /// A chevron pointing along a heading in degrees clockwise from north.
    Arrow(f32),
    Icon(ImageId),
}

/// A marker on the minimap at a world `(x, z)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapMarker {
    pub x: f64,
    pub z: f64,
    pub shape: MarkerShape,
    /// `None` draws in the style's `accent-color`.
    pub color: Option<Color>,
    /// Kept on the map's edge when out of range (objectives); otherwise hidden.
    pub clamp: bool,
}

/// What the minimap shows this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MapView {
    pub player: (f64, f64),
    /// Degrees clockwise from north.
    pub heading: f32,
    /// Metres from the centre to the edge.
    pub range_m: f64,
    pub markers: Vec<MapMarker>,
}

impl Default for MapView {
    fn default() -> Self {
        Self {
            player: (0.0, 0.0),
            heading: 0.0,
            range_m: 50.0,
            markers: Vec::new(),
        }
    }
}

/// What a world marker is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldMarkerKind {
    /// Always shown: on screen at its point with its distance, off screen as an arrow on the
    /// edge pointing at it.
    Waypoint,
    /// Shown only on screen and in range, fading with distance, decluttered and capped.
    Nameplate,
}

/// A marker placed on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenMarker {
    pub kind: WorldMarkerKind,
    pub x: f32,
    pub y: f32,
    /// Metres from the camera.
    pub distance: f32,
    pub label: TextSource,
    pub color: Option<Color>,
    pub health: Option<f32>,
    pub alpha: f32,
    /// A waypoint clamped to the edge; `angle` is the direction to it, degrees clockwise from
    /// screen up.
    pub offscreen: bool,
    pub angle: f32,
    /// The world point a nameplate stands for, so a renderer can hide it behind the scene.
    pub occluder: Option<Occluder>,
}
