//! Colour-vision study materials (POST-33): the stimuli and trial orders a person needs to run
//! POST-29, the test of the colour-vision correction with people who have each kind of colour
//! vision.
//!
//! Every image is drawn in code from flat shapes in a few sRGB colours (no game content), then
//! filtered pixel by pixel through [`ColorFilter::apply`], the CPU reference POST-28 holds the
//! GPU's tonemap pass to: each sRGB value is decoded to linear display RGB, filtered (the
//! correction, then the range step) and encoded back to 8-bit sRGB. So no GPU is needed and the
//! images are what the tonemap pass shows for those display colours. Nothing here changes a
//! filter, a default or a claim; it only renders what the filters do now.
//!
//! The materials ([`materials`]):
//! - `stimuli/<scene>/<condition>.png`: the packet's clip 1 (a red, green, brown and orange
//!   palette), clip 2 (blue against purple, yellow against pink) and a HUD-like panel, with the
//!   filter off and with each correction at 0.25, 0.5 and 1 ([`Condition::all`]).
//! - `clip5/<type>.png`: the packet's clip 5, one sheet per correction: clips 1 and 2 side by
//!   side, off then 0.25, 0.5 and 1 from top to bottom.
//! - `pairs/<pair>/<condition>.png`: two patches on a mid grey for the same/different trials
//!   ([`PAIRS`]): eight pairs a person with that vision may confuse and eight of one colour with
//!   itself.
//! - `reference/<scene>/<condition>-seen-<type>.png`: for the person running the study, not a
//!   stimulus: each of that type's conditions through Machado's (protan, deutan) or Brettel's
//!   (tritan) simulation at full severity, as the packet's clip 1 asks.
//! - `trials-<type>.csv`: each pair under each of that type's four conditions once, in an order
//!   shuffled from the seed, with the answer key.
//! - `README.txt`: the seed, the conditions and the layout.

use crate::access::{AccessSettings, ColorFilter, ColorVision};
use crate::color::{srgb_decode, srgb_encode};

/// The seed the materials' trial orders are shuffled from unless another is given.
pub const STUDY_SEED: u64 = 33;

/// The correction strengths POST-29 tests, besides the filter off.
pub const STRENGTHS: [f32; 3] = [0.25, 0.5, 1.0];

/// The kinds of colour vision POST-29 tests, each with its own correction.
pub const TYPES: [ColorVision; 3] = [
    ColorVision::Protan,
    ColorVision::Deutan,
    ColorVision::Tritan,
];

/// The command that writes the materials, from `engine/`.
pub const COMMAND: &str = "cargo run --release -p euc_post --example colour_vision_study";

/// What a stimulus is shown with: the filter off, or one correction at a strength. No
/// simulation: the participants' own vision is the point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Condition {
    pub correction: ColorVision,
    pub strength: f32,
}

impl Condition {
    /// The filter off.
    pub const OFF: Condition = Condition {
        correction: ColorVision::Off,
        strength: 0.0,
    };

    /// The filter off, then each correction at each of [`STRENGTHS`]: ten conditions.
    pub fn all() -> Vec<Condition> {
        let mut all = vec![Condition::OFF];
        for t in TYPES {
            all.extend_from_slice(&Condition::for_type(t)[1..]);
        }
        all
    }

    /// The four conditions a participant with `vision` sees: off, then its correction at 0.25,
    /// 0.5 and 1.
    pub fn for_type(vision: ColorVision) -> [Condition; 4] {
        let at = |strength| Condition {
            correction: vision,
            strength,
        };
        [
            Condition::OFF,
            at(STRENGTHS[0]),
            at(STRENGTHS[1]),
            at(STRENGTHS[2]),
        ]
    }

    /// `off`, or the correction and its strength, such as `deutan-0.50`.
    pub fn name(&self) -> String {
        match self.correction {
            ColorVision::Off => "off".into(),
            t => format!("{}-{:.2}", vision_name(t), self.strength),
        }
    }

    /// The settings the post stack would carry for this condition.
    pub fn settings(&self) -> AccessSettings {
        AccessSettings {
            filter: self.correction,
            filter_strength: self.strength,
            ..AccessSettings::default()
        }
    }

    /// The filter the tonemap pass applies for this condition.
    pub fn filter(&self) -> ColorFilter {
        self.settings().color_filter()
    }
}

/// `off`, `protan`, `deutan` or `tritan`, as the settings spell them.
pub fn vision_name(v: ColorVision) -> &'static str {
    match v {
        ColorVision::Off => "off",
        ColorVision::Protan => "protan",
        ColorVision::Deutan => "deutan",
        ColorVision::Tritan => "tritan",
    }
}

/// A colour of the materials, in 8-bit sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub name: &'static str,
    pub srgb: [u8; 3],
}

const fn swatch(name: &'static str, srgb: [u8; 3]) -> Swatch {
    Swatch { name, srgb }
}

/// Clip 1's palette: health bars, map markers and team colours.
pub const RED: Swatch = swatch("red", [204, 34, 34]);
pub const GREEN: Swatch = swatch("green", [34, 160, 50]);
pub const BROWN: Swatch = swatch("brown", [128, 80, 40]);
pub const ORANGE: Swatch = swatch("orange", [240, 130, 20]);
/// Clip 2's colours, for tritan.
pub const BLUE: Swatch = swatch("blue", [30, 70, 220]);
pub const PURPLE: Swatch = swatch("purple", [130, 50, 200]);
pub const YELLOW: Swatch = swatch("yellow", [240, 215, 30]);
pub const PINK: Swatch = swatch("pink", [245, 150, 180]);

const DARK: Swatch = swatch("background", [32, 32, 36]);
const PANEL: Swatch = swatch("panel", [52, 56, 64]);
const FRAME: Swatch = swatch("frame", [150, 150, 150]);
const MAP: Swatch = swatch("map", [70, 74, 70]);
const MID_GREY: Swatch = swatch("grey", [118, 118, 118]);

/// The same/different pairs: the first eight differ in a way the packet's clips are about, the
/// last eight are one colour twice.
pub const PAIRS: [(Swatch, Swatch); 16] = [
    (RED, GREEN),
    (RED, BROWN),
    (GREEN, BROWN),
    (GREEN, ORANGE),
    (RED, ORANGE),
    (BLUE, PURPLE),
    (YELLOW, PINK),
    (PURPLE, PINK),
    (RED, RED),
    (GREEN, GREEN),
    (BROWN, BROWN),
    (ORANGE, ORANGE),
    (BLUE, BLUE),
    (PURPLE, PURPLE),
    (YELLOW, YELLOW),
    (PINK, PINK),
];

/// A pair's name, such as `red-green` or `red-red`.
pub fn pair_name(pair: (Swatch, Swatch)) -> String {
    format!("{}-{}", pair.0.name, pair.1.name)
}

/// A scene of the materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// Clip 1: red, green, brown and orange as health bars, map markers and team colours.
    Clip1,
    /// Clip 2: blue against purple and yellow against pink.
    Clip2,
    /// A HUD-like panel: bars, a minimap with markers, team chips and status squares.
    Hud,
}

impl Scene {
    pub const ALL: [Scene; 3] = [Scene::Clip1, Scene::Clip2, Scene::Hud];

    pub fn name(self) -> &'static str {
        match self {
            Scene::Clip1 => "clip1-palette",
            Scene::Clip2 => "clip2-tritan",
            Scene::Hud => "hud-panel",
        }
    }

    /// The scene before any filter.
    pub fn canvas(self) -> Canvas {
        match self {
            Scene::Clip1 => clip1(),
            Scene::Clip2 => clip2(),
            Scene::Hud => hud(),
        }
    }
}

/// An unfiltered image: an index into a few sRGB colours per pixel, so a filter is worked out
/// once a colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub palette: Vec<[u8; 3]>,
    pub pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32, background: Swatch) -> Self {
        Self {
            width,
            height,
            palette: vec![background.srgb],
            pixels: vec![0; (width * height) as usize],
        }
    }

    fn index(&mut self, s: Swatch) -> u8 {
        match self.palette.iter().position(|c| *c == s.srgb) {
            Some(i) => i as u8,
            None => {
                self.palette.push(s.srgb);
                (self.palette.len() - 1) as u8
            }
        }
    }

    /// Fills a rectangle, cut to the canvas.
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, s: Swatch) {
        let i = self.index(s);
        for py in y..(y + h).min(self.height) {
            for px in x..(x + w).min(self.width) {
                self.pixels[(py * self.width + px) as usize] = i;
            }
        }
    }

    /// Fills a disc of radius `r` around `(cx, cy)`.
    fn disc(&mut self, cx: u32, cy: u32, r: u32, s: Swatch) {
        let i = self.index(s);
        let r2 = (r * r) as i64;
        for py in cy.saturating_sub(r)..(cy + r + 1).min(self.height) {
            for px in cx.saturating_sub(r)..(cx + r + 1).min(self.width) {
                let (dx, dy) = (px as i64 - cx as i64, py as i64 - cy as i64);
                if dx * dx + dy * dy <= r2 {
                    self.pixels[(py * self.width + px) as usize] = i;
                }
            }
        }
    }

    /// A 2-pixel outline around a rectangle.
    fn frame(&mut self, x: u32, y: u32, w: u32, h: u32, s: Swatch) {
        self.rect(x, y, w, 2, s);
        self.rect(x, y + h - 2, w, 2, s);
        self.rect(x, y, 2, h, s);
        self.rect(x + w - 2, y, 2, h, s);
    }

    /// The canvas as RGBA8 sRGB with no filter.
    pub fn unfiltered(&self) -> Image {
        self.map(|c| c)
    }

    /// The canvas through `filter`, as the tonemap pass applies it to linear display RGB.
    pub fn render(&self, filter: &ColorFilter) -> Image {
        self.map(|c| encode(filter.apply(decode(c))))
    }

    fn map(&self, f: impl Fn([u8; 3]) -> [u8; 3]) -> Image {
        let colours: Vec<[u8; 3]> = self.palette.iter().map(|c| f(*c)).collect();
        let mut rgba = Vec::with_capacity(self.pixels.len() * 4);
        for p in &self.pixels {
            let c = colours[*p as usize];
            rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
        Image {
            width: self.width,
            height: self.height,
            rgba,
        }
    }
}

/// An RGBA8 sRGB image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// Stacks images of one width from top to bottom with `gap` rows of `fill` between.
    fn stack(images: &[Image], gap: u32, fill: Swatch) -> Image {
        let width = images[0].width;
        let mut rgba = Vec::new();
        for (n, image) in images.iter().enumerate() {
            assert_eq!(image.width, width);
            if n > 0 {
                for _ in 0..gap * width {
                    rgba.extend_from_slice(&[fill.srgb[0], fill.srgb[1], fill.srgb[2], 255]);
                }
            }
            rgba.extend_from_slice(&image.rgba);
        }
        let height = (rgba.len() / 4) as u32 / width;
        Image {
            width,
            height,
            rgba,
        }
    }
}

fn decode(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| srgb_decode(v as f32 / 255.0))
}

fn encode(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| (srgb_encode(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8)
}

fn clip1() -> Canvas {
    let mut c = Canvas::new(640, 360, DARK);
    let colours = [RED, GREEN, BROWN, ORANGE];
    // Four large swatches.
    for (n, s) in colours.iter().enumerate() {
        c.rect(40 + n as u32 * 145, 30, 125, 90, *s);
    }
    // Health bars: a red and a green bar in frames, as two teams' bars would sit.
    for (n, s) in [RED, GREEN].iter().enumerate() {
        let y = 150 + n as u32 * 34;
        c.frame(40, y, 270, 24, FRAME);
        c.rect(42, y + 2, 190, 20, *s);
    }
    // Team colour chips, the confusable ones next to each other.
    for (n, (a, b)) in [(RED, GREEN), (BROWN, GREEN), (ORANGE, GREEN), (RED, BROWN)]
        .iter()
        .enumerate()
    {
        let x = 40 + n as u32 * 68;
        c.rect(x, 240, 28, 28, *a);
        c.rect(x + 30, 240, 28, 28, *b);
    }
    // A map with markers of each colour.
    c.rect(350, 150, 250, 180, MAP);
    let markers = [
        (380, 180),
        (450, 200),
        (540, 175),
        (400, 260),
        (480, 290),
        (570, 250),
        (520, 220),
        (420, 310),
    ];
    for (n, (x, y)) in markers.iter().enumerate() {
        c.disc(*x, *y, 9, colours[n % 4]);
    }
    c
}

fn clip2() -> Canvas {
    let mut c = Canvas::new(640, 360, DARK);
    // Blue against purple and yellow against pink, touching.
    c.rect(40, 30, 130, 130, BLUE);
    c.rect(170, 30, 130, 130, PURPLE);
    c.rect(340, 30, 130, 130, YELLOW);
    c.rect(470, 30, 130, 130, PINK);
    // Each colour as a marker on the other's field.
    c.rect(40, 190, 260, 140, PURPLE);
    c.rect(340, 190, 260, 140, PINK);
    for (n, x) in [80u32, 140, 200, 260].iter().enumerate() {
        let y = if n % 2 == 0 { 235 } else { 285 };
        c.disc(*x, y, 14, BLUE);
        c.disc(*x + 300, y, 14, YELLOW);
    }
    c
}

fn hud() -> Canvas {
    let mut c = Canvas::new(640, 360, DARK);
    // The panel.
    c.rect(20, 20, 330, 150, PANEL);
    c.frame(20, 20, 330, 150, FRAME);
    // Health: green left, red damage right.
    c.frame(40, 40, 290, 26, FRAME);
    c.rect(42, 42, 200, 22, GREEN);
    c.rect(242, 42, 86, 22, RED);
    // A second bar in blue, and a row of orange pips.
    c.frame(40, 76, 290, 18, FRAME);
    c.rect(42, 78, 150, 14, BLUE);
    for n in 0..8 {
        c.rect(42 + n * 24, 106, 18, 18, if n < 5 { ORANGE } else { BROWN });
    }
    // Status squares.
    for (n, s) in [PINK, YELLOW, PURPLE, BROWN, RED, GREEN].iter().enumerate() {
        c.rect(42 + n as u32 * 48, 134, 30, 24, *s);
    }
    // The minimap with markers.
    c.rect(400, 20, 220, 220, MAP);
    c.frame(400, 20, 220, 220, FRAME);
    let markers = [
        (440, 60, RED),
        (500, 90, GREEN),
        (580, 70, RED),
        (460, 150, GREEN),
        (560, 180, ORANGE),
        (520, 130, YELLOW),
        (590, 215, BLUE),
        (430, 210, PURPLE),
        (480, 200, BROWN),
        (550, 50, PINK),
    ];
    for (x, y, s) in markers {
        c.disc(x, y, 8, s);
    }
    // Team chips along the bottom.
    for (n, s) in [RED, GREEN, BLUE, ORANGE, PURPLE, YELLOW]
        .iter()
        .enumerate()
    {
        c.rect(20 + n as u32 * 100, 280, 80, 50, *s);
    }
    c
}

/// The two patches of a same/different pair on a mid grey.
pub fn pair_canvas(pair: (Swatch, Swatch)) -> Canvas {
    let mut c = Canvas::new(480, 280, MID_GREY);
    c.rect(40, 40, 180, 200, pair.0);
    c.rect(260, 40, 180, 200, pair.1);
    c
}

/// The packet's clip 5 for one correction: clips 1 and 2 side by side under off, 0.25, 0.5 and
/// 1, top to bottom.
pub fn clip5_sheet(vision: ColorVision) -> Image {
    let rows: Vec<Image> = Condition::for_type(vision)
        .iter()
        .map(|cond| {
            let f = cond.filter();
            side_by_side(
                &Scene::Clip1.canvas().render(&f),
                &Scene::Clip2.canvas().render(&f),
            )
        })
        .collect();
    Image::stack(&rows, 12, FRAME)
}

fn side_by_side(a: &Image, b: &Image) -> Image {
    assert_eq!(a.height, b.height);
    let mut rgba = Vec::with_capacity(a.rgba.len() + b.rgba.len());
    let (wa, wb) = (a.width as usize * 4, b.width as usize * 4);
    for y in 0..a.height as usize {
        rgba.extend_from_slice(&a.rgba[y * wa..(y + 1) * wa]);
        rgba.extend_from_slice(&b.rgba[y * wb..(y + 1) * wb]);
    }
    Image {
        width: a.width + b.width,
        height: a.height,
        rgba,
    }
}

/// One same/different trial.
#[derive(Clone, Debug, PartialEq)]
pub struct Trial {
    pub pair: (Swatch, Swatch),
    pub condition: Condition,
}

impl Trial {
    /// Whether the two patches are the same colour before any filter.
    pub fn same(&self) -> bool {
        self.pair.0 == self.pair.1
    }

    /// The pair image this trial shows.
    pub fn file(&self) -> String {
        format!(
            "pairs/{}/{}.png",
            pair_name(self.pair),
            self.condition.name()
        )
    }
}

/// Each pair under each of `vision`'s four conditions once, shuffled from `seed`: a
/// Fisher-Yates shuffle driven by SplitMix64, seeded with `seed` and the type, so each type has
/// its own order and one seed gives the same orders on every machine.
pub fn trial_order(vision: ColorVision, seed: u64) -> Vec<Trial> {
    let mut trials: Vec<Trial> = Condition::for_type(vision)
        .iter()
        .flat_map(|condition| {
            PAIRS.iter().map(|pair| Trial {
                pair: *pair,
                condition: *condition,
            })
        })
        .collect();
    let mut rng = SplitMix64(seed ^ (vision as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    for i in (1..trials.len()).rev() {
        let j = (rng.next() % (i as u64 + 1)) as usize;
        trials.swap(i, j);
    }
    trials
}

/// SplitMix64 (Steele, Lea and Flood 2014): a small generator whose output is fixed by its seed.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// A file of the materials.
#[derive(Clone, Debug, PartialEq)]
pub enum Contents {
    /// To be written as a PNG.
    Image(Image),
    Text(String),
}

/// A file of the materials, at a path relative to the output folder.
#[derive(Clone, Debug, PartialEq)]
pub struct StudyFile {
    pub path: String,
    pub contents: Contents,
}

/// Every file of the materials, the trial orders shuffled from `seed`.
pub fn materials(seed: u64) -> Vec<StudyFile> {
    let mut files = Vec::new();
    let mut image = |path: String, image: Image| {
        files.push(StudyFile {
            path,
            contents: Contents::Image(image),
        })
    };
    for scene in Scene::ALL {
        let canvas = scene.canvas();
        for cond in Condition::all() {
            image(
                format!("stimuli/{}/{}.png", scene.name(), cond.name()),
                canvas.render(&cond.filter()),
            );
        }
        for vision in TYPES {
            for cond in Condition::for_type(vision) {
                let seen = AccessSettings {
                    simulation: vision,
                    simulation_severity: 1.0,
                    ..cond.settings()
                };
                image(
                    format!(
                        "reference/{}/{}-seen-{}.png",
                        scene.name(),
                        cond.name(),
                        vision_name(vision)
                    ),
                    canvas.render(&seen.color_filter()),
                );
            }
        }
    }
    for vision in TYPES {
        image(
            format!("clip5/{}.png", vision_name(vision)),
            clip5_sheet(vision),
        );
    }
    for pair in PAIRS {
        let canvas = pair_canvas(pair);
        for cond in Condition::all() {
            image(
                format!("pairs/{}/{}.png", pair_name(pair), cond.name()),
                canvas.render(&cond.filter()),
            );
        }
    }
    for vision in TYPES {
        let mut csv = String::from("trial,pair,condition,file,answer\n");
        for (n, t) in trial_order(vision, seed).iter().enumerate() {
            csv.push_str(&format!(
                "{},{},{},{},{}\n",
                n + 1,
                pair_name(t.pair),
                t.condition.name(),
                t.file(),
                if t.same() { "same" } else { "different" }
            ));
        }
        files.push(StudyFile {
            path: format!("trials-{}.csv", vision_name(vision)),
            contents: Contents::Text(csv),
        });
    }
    files.push(StudyFile {
        path: "README.txt".into(),
        contents: Contents::Text(readme(seed)),
    });
    files
}

fn readme(seed: u64) -> String {
    let conditions: Vec<String> = Condition::all().iter().map(Condition::name).collect();
    let pairs: Vec<String> = PAIRS.iter().map(|p| pair_name(*p)).collect();
    format!(
        "Colour-vision study materials (POST-33), for POST-29.\n\
         Written by: {COMMAND} -- --seed {seed}\n\
         Trial-order seed: {seed}\n\
         \n\
         Each image is drawn in sRGB, decoded to linear display RGB, put through the engine's\n\
         CPU colour-vision filter (ColorFilter::apply: the correction, then the range step) and\n\
         encoded back to 8-bit sRGB. Show them at 100% scale, unscaled, on the display named in\n\
         the record.\n\
         \n\
         Conditions: {}\n\
         \n\
         stimuli/<scene>/<condition>.png  clip1-palette, clip2-tritan and hud-panel\n\
         clip5/<type>.png                 clips 1 and 2; rows top to bottom: off, 0.25, 0.5, 1\n\
         pairs/<pair>/<condition>.png     same/different patches, left then right\n\
         reference/...-seen-<type>.png    for the person running the study only: the condition\n\
         {pad}through that type's simulation at full severity\n\
         trials-<type>.csv                the trial order for a participant of that type, with\n\
         {pad}the answer key; do not show it to the participant\n\
         \n\
         Pairs: {}\n",
        conditions.join(", "),
        pairs.join(", "),
        pad = " ".repeat(33),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The materials are the same bytes every time, and a seed changes only the trial orders.
    #[test]
    fn the_materials_are_deterministic() {
        let a = materials(STUDY_SEED);
        let b = materials(STUDY_SEED);
        assert_eq!(a, b);
        let c = materials(STUDY_SEED + 1);
        assert_eq!(a.len(), c.len());
        for (x, y) in a.iter().zip(&c) {
            assert_eq!(x.path, y.path);
            if x.path.starts_with("trials-") || x.path == "README.txt" {
                assert_ne!(x.contents, y.contents, "{}", x.path);
            } else {
                assert_eq!(x.contents, y.contents, "{}", x.path);
            }
        }
        // Ten conditions of three scenes, twelve references a scene, three clip 5 sheets,
        // sixteen pairs under ten conditions, three trial orders and the readme.
        assert_eq!(a.len(), 30 + 36 + 3 + 160 + 3 + 1);
        let mut paths: Vec<&str> = a.iter().map(|f| f.path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), a.len(), "every path is its own");
    }

    /// Strength 0 is the identity: each correction at 0 gives the unfiltered bytes, as the
    /// filter off does.
    #[test]
    fn strength_zero_is_the_identity() {
        for scene in Scene::ALL {
            let canvas = scene.canvas();
            let plain = canvas.unfiltered();
            assert_eq!(canvas.render(&Condition::OFF.filter()), plain);
            for vision in TYPES {
                let zero = Condition {
                    correction: vision,
                    strength: 0.0,
                };
                assert_eq!(canvas.render(&zero.filter()), plain, "{vision:?}");
            }
        }
        // And each strength the study uses changes the image.
        let canvas = Scene::Clip1.canvas();
        let plain = canvas.unfiltered();
        for cond in &Condition::all()[1..] {
            assert_ne!(canvas.render(&cond.filter()), plain, "{}", cond.name());
        }
    }

    /// Each type's order holds every pair under each of its conditions once, half of them
    /// the same colour, and the order is not the unshuffled one.
    #[test]
    fn a_trial_order_is_each_trial_once() {
        for vision in TYPES {
            let order = trial_order(vision, STUDY_SEED);
            assert_eq!(order.len(), PAIRS.len() * 4);
            for cond in Condition::for_type(vision) {
                for pair in PAIRS {
                    let n = order
                        .iter()
                        .filter(|t| t.pair == pair && t.condition == cond)
                        .count();
                    assert_eq!(n, 1, "{} {}", pair_name(pair), cond.name());
                }
            }
            assert_eq!(order.iter().filter(|t| t.same()).count(), order.len() / 2);
            assert!(order
                .iter()
                .all(|t| [ColorVision::Off, vision].contains(&t.condition.correction)));
            let unshuffled: Vec<Trial> = Condition::for_type(vision)
                .iter()
                .flat_map(|c| {
                    PAIRS.iter().map(|p| Trial {
                        pair: *p,
                        condition: *c,
                    })
                })
                .collect();
            assert_ne!(order, unshuffled);
        }
        assert_ne!(
            trial_order(ColorVision::Protan, STUDY_SEED),
            trial_order(ColorVision::Deutan, STUDY_SEED)
        );
    }

    /// A same pair's two patches stay one colour under every condition: the filter works per
    /// pixel, so it cannot tell them apart.
    #[test]
    fn a_same_pair_stays_the_same_under_every_filter() {
        for pair in PAIRS.iter().filter(|p| p.0 == p.1) {
            for cond in Condition::all() {
                let image = pair_canvas(*pair).render(&cond.filter());
                let at = |x: usize, y: usize| {
                    let i = (y * image.width as usize + x) * 4;
                    &image.rgba[i..i + 4]
                };
                assert_eq!(at(100, 100), at(350, 100));
            }
        }
    }
}
