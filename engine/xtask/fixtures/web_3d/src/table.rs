//! What the 3D fixture's page is judged by (VER-32). It needs nothing but `core`: the fixture
//! uses it and `xtask` includes the same file, so the browser smoke and the native test that
//! keeps the table true read one copy.

/// Frames timed after the check (the ruling on VER-32, Q5: enough for a trend). The nightly
/// step's limit is checked against it (`xtask/src/web_3d.rs`).
pub const TIMED_FRAMES: usize = 30;

/// The window's size in a page's smoke, in pixels.
pub const SIZE: (u32, u32) = (640, 360);

/// The points the frame check reads, as fractions of the window's width and height: each
/// object, the sphere's highlight, the ground and the sky.
pub const CHECK_POINTS: [(&str, [f32; 2]); 7] = [
    ("sky", [0.5, 0.08]),
    ("ground", [0.5, 0.92]),
    ("red_box", [0.32, 0.57]),
    ("blue_sphere", [0.68, 0.55]),
    ("sphere_highlight", [0.6984, 0.5194]),
    ("green_box", [0.44, 0.38]),
    ("character", [0.5, 0.62]),
];

/// Each check point's colour natively on lavapipe at [`SIZE`], red first: what a page must draw
/// within [`COLOUR_TOLERANCE`] on every channel. `tests/scene.rs` fails when the native frame
/// drifts from it, naming the new colours.
pub const NATIVE_COLOURS: [(&str, [u8; 3]); 7] = [
    ("sky", [134, 134, 142]),
    ("ground", [123, 122, 119]),
    ("red_box", [201, 108, 98]),
    ("blue_sphere", [95, 122, 179]),
    ("sphere_highlight", [181, 199, 232]),
    ("green_box", [165, 178, 157]),
    ("character", [182, 167, 158]),
];

/// How far a page's colour may be from [`NATIVE_COLOURS`] on any channel.
pub const COLOUR_TOLERANCE: u8 = 8;

/// Points known to draw wrong on a page, each with the work package that fixes it: reported by
/// the smoke, not failed, and a listed point that comes out right fails until its entry goes
/// (`reviews/ver32-webgpu-bug-ruling.md`). POST-30: the brightest channel of the brightest
/// pixels collapses on WebGPU (SwiftShader).
pub const KNOWN_BAD: &[(&str, &str)] = &[("red_box", "POST-30"), ("sphere_highlight", "POST-30")];
