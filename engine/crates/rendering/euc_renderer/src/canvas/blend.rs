//! How a canvas quad's colour combines with the canvas under it.

/// How a quad's colour combines with the canvas under it.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    euc_reflect::Reflect,
)]
pub enum CanvasBlend {
    /// Straight alpha over (today's behaviour).
    #[default]
    Alpha,
    /// Adds `colour * alpha` and keeps the canvas's alpha: glows, flashes, sparks. On an overlay
    /// frame it brightens the world below too, as light does.
    Additive,
    /// Multiplies by `mix(1, colour, alpha)`: darkening. A transparent texel leaves the canvas as
    /// it was; on an overlay frame it never darkens the world below.
    Multiply,
}
