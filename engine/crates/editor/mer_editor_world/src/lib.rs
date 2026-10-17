//! The world editor (`mer_editor_world`): levels as one file per actor, the component
//! registry, prefabs with overrides as patches, and the query world for placement.
//!
//! The level document ([`WorldDocument`]) is a [`mer_editor_core::TxStore`], so every edit is a
//! shell transaction with undo and redo. The studio's World page draws it; agents reach it
//! through the `world_editor_*` tools.

#![forbid(unsafe_code)]

pub mod actor;
pub mod agent;
pub mod camera;
pub mod component;
pub mod document;
pub mod edit;
pub mod error;
pub mod gizmo;
mod legacy;
pub mod math;
pub mod meshes;
pub mod outliner;
pub mod overlay;
pub mod physics;
pub mod picking;
pub mod placement;
pub mod prefab;
pub mod ron_value;
pub mod sample;
pub mod settings;
pub mod viewport;

pub use actor::{fresh_guid, guid_text, parse_guid, Actor, MemberOf, Override, PrefabLink};
pub use camera::{Camera, FlyInput};
pub use component::{
    Collider, ColliderShape, ComponentRegistry, ComponentType, Light, LightKind, Marker,
    MaterialTint, MeshShape, StaticMesh, Transform, COLLIDER, LIGHT, MARKER, MATERIAL_TINT,
    STATIC_MESH, TAGS, TRANSFORM,
};
pub use document::{
    find_levels, CellId, LevelPath, SaveReport, WorldDocument, WorldSnapshot, ACTOR_META,
    DEFAULT_CELL_SIZE_M, MEMBER_LINK, PREFAB_LINK,
};
pub use edit::WorldEdit;
pub use error::WorldEditorError;
pub use legacy::{
    lights_at, move_light, move_unit_box_light, place_on_surface, project_top, snap,
    unit_box_light, PreviewLight,
};
pub use math::{Quatd, Ray, Vec3d, Xform};
pub use physics::{LevelPhysics, QueryOptions, SurfaceHit};
pub use prefab::Prefab;
pub use settings::{SnapSettings, Units, WorldEditorSettings};
pub use viewport::{Frame, LevelViewport, LightingPreview, LitBy, ViewMode, ViewportOptions};
