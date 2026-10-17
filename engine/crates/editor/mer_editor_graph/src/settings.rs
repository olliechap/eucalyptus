//! The keys of graph tools' settings (`graph-tools.settings.ron`). The studio's Graphs page reads
//! them; the values come from the settings catalogue.

/// Below this zoom nodes draw as blocks with titles only.
pub const LOD_ZOOM_THRESHOLD: &str = "graph.lod_zoom_threshold";
/// The most wires the canvas draws at once.
pub const MAX_VISIBLE_WIRES: &str = "graph.max_visible_wires";
/// How long the preview waits after an edit before it updates.
pub const PREVIEW_DEBOUNCE_MS: &str = "graph.preview_debounce_ms";
/// The mesh the material preview draws: `sphere`, `plane` or `cube`.
pub const PREVIEW_MATERIAL_SHAPE: &str = "graph.preview.material_shape";

/// Crossing-reduction passes auto-layout makes.
pub const AUTOLAYOUT_SWEEPS: &str = "graph.autolayout_sweeps";

/// Every key this crate's users read today.
pub const SETTING_KEYS: [&str; 5] = [
    AUTOLAYOUT_SWEEPS,
    LOD_ZOOM_THRESHOLD,
    MAX_VISIBLE_WIRES,
    PREVIEW_DEBOUNCE_MS,
    PREVIEW_MATERIAL_SHAPE,
];
