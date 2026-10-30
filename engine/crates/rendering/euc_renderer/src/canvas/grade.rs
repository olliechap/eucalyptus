//! The canvas's grade: a multiply, then an add, before the HUD quads.

/// Multiplies, then adds, the canvas's colour in linear RGB before the HUD quads draw. On an
/// overlay frame only `multiply` applies: an add cannot be kept to the canvas's own pixels. On an
/// 8-bit target a `multiply` above 1 and the add clamp at white; on a float (scRGB) output they do
/// not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasGrade {
    pub multiply: [f32; 3],
    pub add: [f32; 3],
}

impl CanvasGrade {
    /// Multiplies by one and adds nothing.
    pub const IDENTITY: Self = Self {
        multiply: [1.0; 3],
        add: [0.0; 3],
    };
}
