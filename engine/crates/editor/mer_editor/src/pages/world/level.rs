//! The level open in World: its document, camera, view and the GPU viewport that draws it.

use std::collections::BTreeSet;
use std::path::Path;

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use mer_editor_core::{DocumentId, SelectionItem};
use mer_editor_world::overlay::local_bounds;
use mer_editor_world::physics::{LevelPhysics, QueryOptions};
use mer_editor_world::picking::{self, PickRules};
use mer_editor_world::placement::{PaintSettings, Source};
use mer_editor_world::{
    Camera, ComponentRegistry, Frame, LevelPath, LevelViewport, LightingPreview, Vec3d, ViewMode,
    ViewportOptions, WorldDocument, WorldEditorSettings,
};
use mer_reflect::settings::Scope;

use crate::studio::Studio;

/// The GPU viewport, once the studio's device is known.
pub enum Gpu {
    /// Not tried yet, or no device (tests, or a studio without a window).
    None,
    Ready(Box<LevelViewport>),
    Failed(String),
}

/// What the last frame was drawn from, so an unchanged view is not drawn again.
#[derive(Clone, Debug, PartialEq)]
struct RenderKey {
    generation: u64,
    camera: Camera,
    size: [u32; 2],
    mode: ViewMode,
    options: ViewportOptions,
}

/// The transform tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Move,
    Rotate,
    Scale,
    /// Click or paint new actors onto surfaces.
    Place,
}

/// How the Place tool adds actors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaceMode {
    /// One where the click lands.
    #[default]
    Click,
    /// Many, scattered under a brush.
    Paint,
}

/// The Place tool's choices.
#[derive(Clone, Debug)]
pub struct Placing {
    pub mode: PlaceMode,
    pub source: Source,
    pub paint: PaintSettings,
}

impl Default for Placing {
    fn default() -> Self {
        Self {
            mode: PlaceMode::Click,
            source: Source::Primitive(mer_editor_world::MeshShape::Box),
            paint: PaintSettings::default(),
        }
    }
}

/// An open level.
pub struct Level {
    pub doc: WorldDocument,
    /// The document its edits and undo belong to.
    pub id: DocumentId,
    pub camera: Camera,
    pub mode: ViewMode,
    pub preview: LightingPreview,
    /// Hidden in the outliner: not drawn, not picked.
    pub hidden: BTreeSet<u64>,
    /// Locked in the outliner: drawn, not picked or moved.
    pub locked: BTreeSet<u64>,
    /// Only these (and their children) are drawn, while isolating.
    pub isolated: Option<BTreeSet<u64>>,
    pub tool: Tool,
    /// The prefab instance open for editing in place: the rest of the level is dimmed and its
    /// parts pick one by one.
    pub open_prefab: Option<u64>,
    /// Gizmo in the actor's own axes rather than the world's.
    pub local: bool,
    /// Grid, angle and scale snapping (Ctrl inverts it while dragging).
    pub snapping: bool,
    /// Surface snap and align to normal, switched here; `None` follows the setting.
    pub surface: Option<bool>,
    pub align: Option<bool>,
    pub place: Placing,
    pub gpu: Gpu,
    pub frame: Option<Frame>,
    pub texture: Option<TextureHandle>,
    rendered: Option<RenderKey>,
    physics: Option<LevelPhysics>,
    /// The last thing that went wrong drawing, shown on the viewport.
    pub error: Option<String>,
}

impl Level {
    fn with_doc(doc: WorldDocument, serial: u64) -> Self {
        let id = match &doc.path {
            Some(path) => DocumentId::new(format!("{}#{serial}", path.document().as_str())),
            None => DocumentId::new(format!("level:new#{serial}")),
        };
        let mut level = Self {
            doc,
            id,
            camera: Camera::default(),
            mode: ViewMode::Lit,
            preview: LightingPreview::default(),
            hidden: BTreeSet::new(),
            locked: BTreeSet::new(),
            isolated: None,
            tool: Tool::Select,
            open_prefab: None,
            local: false,
            snapping: true,
            surface: None,
            align: None,
            place: Placing::default(),
            gpu: Gpu::None,
            frame: None,
            texture: None,
            rendered: None,
            physics: None,
            error: None,
        };
        level.frame_all();
        level
    }

    /// Opens the level at `path`.
    pub fn open(root: &Path, path: LevelPath, serial: u64) -> Result<Self, String> {
        let doc = WorldDocument::load(root, path, ComponentRegistry::with_builtins())
            .map_err(|e| e.to_string())?;
        Ok(Self::with_doc(doc, serial))
    }

    /// A new, empty level that saves at `path`.
    pub fn create(root: &Path, path: LevelPath, serial: u64) -> Self {
        Self::with_doc(WorldDocument::create(root, path), serial)
    }

    pub fn title(&self) -> String {
        self.doc
            .path
            .as_ref()
            .map_or_else(|| "New level".into(), LevelPath::label)
    }

    /// Points the camera at the whole level.
    pub fn frame_all(&mut self) {
        let guids: Vec<u64> = self.doc.actors().map(|a| a.guid).collect();
        if let Some((centre, radius)) = self.bounds_of(&guids) {
            self.camera = Camera::looking_at(
                centre + Vec3d::new(0.6, 0.45, 0.75).normalize_or_zero() * radius.max(4.0) * 1.6,
                centre,
            );
        }
    }

    /// The middle and radius of what `guids` draw, in the world.
    pub fn bounds_of(&self, guids: &[u64]) -> Option<(Vec3d, f64)> {
        let viewport = match &self.gpu {
            Gpu::Ready(v) => Some(v.as_ref()),
            _ => None,
        };
        let mut lo = Vec3d::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = lo * -1.0;
        let mut any = false;
        for guid in guids {
            if self.doc.actor(*guid).is_none() {
                continue;
            }
            let world = self.doc.world_xform(*guid);
            let (a, b) = local_bounds(&self.doc, *guid, viewport)
                .unwrap_or((Vec3d::new(-0.5, -0.5, -0.5), Vec3d::new(0.5, 0.5, 0.5)));
            // A plane or a huge floor should not push the camera to the horizon.
            for corner in 0..8 {
                let c = Vec3d::new(
                    if corner & 1 == 0 { a.x } else { b.x },
                    if corner & 2 == 0 { a.y } else { b.y },
                    if corner & 4 == 0 { a.z } else { b.z },
                );
                let p = world.transform_point(c);
                lo = Vec3d::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Vec3d::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                any = true;
            }
        }
        any.then(|| ((lo + hi) * 0.5, (hi - lo).length() * 0.5))
    }

    /// The viewport options from the outliner's hide and isolate.
    pub fn options(&self) -> ViewportOptions {
        let mut hidden = self.hidden.clone();
        if let Some(isolated) = &self.isolated {
            let mut keep = isolated.clone();
            for guid in isolated {
                keep.extend(self.doc.descendants(*guid));
            }
            hidden.extend(
                self.doc
                    .actors()
                    .map(|a| a.guid)
                    .filter(|g| !keep.contains(g)),
            );
        }
        // Editing a prefab in place dims everything outside it.
        let dimmed = match self.open_prefab {
            Some(root) => {
                let mut keep: BTreeSet<u64> = self.doc.descendants(root).into_iter().collect();
                keep.insert(root);
                self.doc
                    .actors()
                    .map(|a| a.guid)
                    .filter(|g| !keep.contains(g))
                    .collect()
            }
            None => BTreeSet::new(),
        };
        ViewportOptions {
            mode: self.mode,
            hidden,
            dimmed,
            preview: self.preview,
        }
    }

    /// Actors that may be picked: drawn and not locked.
    pub fn pickable(&self, guid: u64) -> bool {
        !self.locked.contains(&guid) && !self.options().hidden.contains(&guid)
    }

    /// The query world for the level as it is now, built again after a change.
    pub fn physics(&mut self, skip: &BTreeSet<u64>) -> Option<&LevelPhysics> {
        let stale = self
            .physics
            .as_ref()
            .is_none_or(|p| p.generation != self.doc.generation() || !skip.is_empty());
        if stale {
            self.physics = self.query_world(skip);
        }
        self.physics.as_ref()
    }

    /// The query world [`Level::physics`] last built, if it is still current.
    pub fn physics_ref(&self) -> Option<&LevelPhysics> {
        self.physics
            .as_ref()
            .filter(|p| p.generation == self.doc.generation())
    }

    /// A query world for the level as it is now, without `skip`.
    pub fn query_world(&self, skip: &BTreeSet<u64>) -> Option<LevelPhysics> {
        let mesh_bounds = match &self.gpu {
            Gpu::Ready(v) => v.mesh_bounds(),
            _ => Default::default(),
        };
        let options = QueryOptions {
            skip: skip.clone(),
            origin: Some(self.camera.pivot()),
            mesh_bounds,
            colliders_only: false,
        };
        LevelPhysics::build(&self.doc, &options).ok()
    }

    /// Draws the level if anything changed since the last frame, and puts it in `texture`.
    pub fn render(&mut self, ctx: &Context, device: Option<&mer_rhi::Device>, size: [u32; 2]) {
        if matches!(self.gpu, Gpu::None) {
            if let Some(device) = device {
                self.gpu = match LevelViewport::new(device, self.doc.root.clone()) {
                    Ok(viewport) => Gpu::Ready(Box::new(viewport)),
                    Err(error) => Gpu::Failed(error.to_string()),
                };
            }
        }
        let options = self.options();
        let Gpu::Ready(viewport) = &mut self.gpu else {
            return;
        };
        viewport.sync(&self.doc, &options);
        let key = RenderKey {
            generation: self.doc.generation(),
            camera: self.camera,
            size,
            mode: self.mode,
            options,
        };
        if self.rendered.as_ref() == Some(&key) && !viewport.settling() {
            return;
        }
        match viewport.render(&self.camera, size[0], size[1], self.mode) {
            Ok(frame) => {
                let image = ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                match &mut self.texture {
                    Some(texture) => texture.set(image, TextureOptions::LINEAR),
                    None => {
                        self.texture =
                            Some(ctx.load_texture("world_viewport", image, TextureOptions::LINEAR))
                    }
                }
                self.frame = Some(frame);
                self.error = None;
                self.rendered = Some(key);
                if viewport.settling() {
                    ctx.request_repaint();
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn rules<'a>(&'a self, hidden: &'a BTreeSet<u64>) -> PickRules<'a> {
        PickRules {
            hidden,
            locked: &self.locked,
            open_prefab: self.open_prefab,
        }
    }

    /// The actor under `point` in a view of `size` (both in points from the view's corner): by
    /// the frame's ID buffer, else by a ray through the query world.
    pub fn pick(&mut self, point: [f64; 2], size: [f64; 2]) -> Option<u64> {
        if !self.frame.as_ref().is_some_and(Frame::has_ids) {
            self.physics(&BTreeSet::new());
        }
        let hidden = self.options().hidden;
        let rules = self.rules(&hidden);
        picking::pick(
            &self.doc,
            self.frame.as_ref(),
            self.physics.as_ref(),
            &self.camera,
            point,
            size,
            &rules,
        )
    }

    /// The actors inside the rectangle from `a` to `b`.
    pub fn marquee(&self, a: [f64; 2], b: [f64; 2], size: [f64; 2]) -> Vec<u64> {
        let hidden = self.options().hidden;
        let rules = self.rules(&hidden);
        picking::marquee(
            &self.doc,
            self.frame.as_ref(),
            &self.camera,
            a,
            b,
            size,
            &rules,
        )
    }

    /// The GPU viewport, when it is running.
    pub fn viewport(&self) -> Option<&LevelViewport> {
        match &self.gpu {
            Gpu::Ready(v) => Some(v.as_ref()),
            _ => None,
        }
    }
}

/// The entities selected in the shell, in selection order.
pub fn selected(studio: &Studio) -> Vec<u64> {
    studio
        .editing
        .core
        .selection()
        .items()
        .iter()
        .filter_map(|item| match item {
            SelectionItem::Entity { entity } => Some(*entity),
            _ => None,
        })
        .collect()
}

/// The world editor's settings: saved Studio and Project values, else the declared defaults.
/// Session settings (view mode, night preview) give their default; the level keeps its own.
pub fn settings(studio: &Studio) -> WorldEditorSettings {
    WorldEditorSettings::from_lookup(&|key| {
        let setting = studio.project.settings.setting(key)?;
        let saved = match setting.scope {
            Scope::Studio => crate::editing::studio_value(&studio.settings, key),
            Scope::Project | Scope::Game => {
                studio.project.saved_values(studio.game()).get(key).cloned()
            }
            _ => None,
        };
        Some(saved.unwrap_or_else(|| setting.default.clone()))
    })
}
