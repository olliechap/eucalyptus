//! The render features every game client draws with, and the handles a game drives them by.
//! A 3D game (the `deferred` pipeline) gets the world features; a 2D game (`forward2d`) gets
//! the pixel canvas; a game with both views gets the world features and the canvas over them.
//! All get the UI on top.
//!
//! The world features need the `world` feature (on by default). A client built without it is a
//! 2D client: it links only the canvas and the UI, and refuses the 3D pipelines (KERN-16).

#[cfg(feature = "world")]
use std::time::Duration;

#[cfg(feature = "world")]
use euc_char_render::{CharacterFeature, Characters, Crowds};
#[cfg(feature = "world")]
use euc_env_render::{EnvironmentFeature, EnvironmentHandle};
#[cfg(feature = "world")]
use euc_lighting::{GiMethod, LightingDebug, LightingFeature, LightingHandle};
#[cfg(feature = "world")]
use euc_materials::{
    leaf_shading_model, standard_material, MaterialDomain, MaterialFeature, MaterialRuntime,
    MaterialSettings, SharedRuntime,
};
#[cfg(feature = "world")]
use euc_post::{PostFeature, PostHandle};
use euc_renderer::{Canvas2d, Canvas2dFeature, PipelineKind, Renderer};
#[cfg(feature = "world")]
use euc_renderer::{CardFeature, Cards, ShadingModelDesc};
use euc_ui::{UiFeature, UiFrameHandle};
#[cfg(feature = "world")]
use euc_vfx::{Vfx, VfxFeature};

/// The most effects a game may spawn in one frame: the hard limit of "Spawn requests per
/// frame" in the VFX spec's budget table. The client sizes the effect pool for it once, at
/// start.
#[cfg(feature = "world")]
const VFX_SPAWNS_PER_FRAME_LIMIT: u32 = 8_000;

/// What a 2D client (built without the `world` feature) says when asked for the 3D pipelines or
/// features.
pub const NO_WORLD: &str = "this client was built without the `world` feature of euc_client; \
                             it draws only the 2D pipeline (forward2d)";

/// The shading models besides the standard one that the world features register, for lighting
/// to evaluate and material graphs to name: the skin, eye and teeth models characters write
/// (CHAR-02, CHAR-03).
#[cfg(feature = "world")]
pub fn shading_models() -> Vec<ShadingModelDesc> {
    euc_char_render::shading_models()
}

/// The names of the features [`Features::add`] adds on the `deferred` pipeline, in the order
/// it adds them.
#[cfg(feature = "world")]
pub const FEATURES: [&str; 8] = [
    CharacterFeature::NAME,
    MaterialFeature::NAME,
    LightingFeature::NAME,
    EnvironmentFeature::NAME,
    VfxFeature::NAME,
    CardFeature::NAME,
    PostFeature::NAME,
    UiFeature::NAME,
];

/// The names of the features [`Features::add`] adds on the `forward2d` pipeline.
pub const FEATURES_2D: [&str; 2] = [Canvas2dFeature::NAME, UiFeature::NAME];

/// The names of the features [`Features::add`] adds on the `deferred` pipeline with the canvas
/// over the world, in the order it adds them.
#[cfg(feature = "world")]
pub const FEATURES_WORLD_2D: [&str; 9] = [
    CharacterFeature::NAME,
    MaterialFeature::NAME,
    LightingFeature::NAME,
    EnvironmentFeature::NAME,
    VfxFeature::NAME,
    CardFeature::NAME,
    PostFeature::NAME,
    Canvas2dFeature::NAME,
    UiFeature::NAME,
];

/// Handles to a 3D game's render features. A game builds its scene with them and sets its look
/// through them; each reads its own settings from the module settings files when the client
/// applies the player's settings.
#[cfg(feature = "world")]
#[derive(Clone)]
pub struct WorldFeatures {
    /// Skinned characters, drawn into the G-buffer (`euc_char_render`).
    pub characters: Characters,
    /// Crowd bodies drawn from animation textures, in the same feature (`euc_char_render`,
    /// CHAR-07).
    pub crowds: Crowds,
    /// The material runtime, with the standard opaque, masked and translucent materials (`euc_materials`).
    pub materials: SharedRuntime,
    /// Lights, shadows and GI (`euc_lighting`).
    pub lighting: LightingHandle,
    /// The analytic sky and height fog on the lit image, which hand lighting the sky's ambient
    /// (`euc_env_render`).
    pub environment: EnvironmentHandle,
    /// Particles (`euc_vfx`).
    pub vfx: Vfx,
    /// A frame's list of small textured cards, for effects the game moves itself
    /// (`euc_renderer::cards`, REND-64).
    pub cards: Cards,
    /// Auto exposure, TAA, bloom and the AgX tonemap, from the lit image to the screen
    /// (`euc_post`).
    pub post: PostHandle,
}

/// Handles to the client's render features.
#[derive(Clone)]
pub struct Features {
    /// The 3D features, on the `deferred` pipeline.
    #[cfg(feature = "world")]
    pub world: Option<WorldFeatures>,
    /// The pixel canvas (`euc_renderer::canvas`): the frame on `forward2d`, or drawn after
    /// post over the world when the client asks for both.
    pub canvas: Option<Canvas2d>,
    /// The game's UI, drawn last at output resolution (`euc_ui`). Submit a tree each frame
    /// with [`UiFrameHandle::submit`].
    pub ui: UiFrameHandle,
}

/// Whether this build draws `pipeline`: a client without the `world` feature draws only
/// `forward2d`. The client checks before it opens a window, so a 2D build asked for a 3D client
/// fails at once with [`NO_WORLD`].
pub(crate) fn check_pipeline(pipeline: PipelineKind) -> Result<(), String> {
    if cfg!(feature = "world") || pipeline == PipelineKind::Forward2d {
        Ok(())
    } else {
        Err(NO_WORLD.to_string())
    }
}

impl Features {
    /// Adds the features of `pipeline` to `renderer`, then the UI. On `deferred` and
    /// `visbuffer`: characters,
    /// materials with the standard surface material, lighting, the sky and fog, particles and
    /// post, and with `canvas` the pixel canvas over them. On `forward2d`: the pixel canvas.
    /// The renderer orders them by the resources they share; features that share nothing keep
    /// this order. Without the `world` feature, `deferred` and `visbuffer` are an error
    /// ([`NO_WORLD`]).
    pub fn add(
        renderer: &mut Renderer,
        pipeline: PipelineKind,
        canvas: bool,
    ) -> Result<Self, String> {
        Self::add_with(renderer, pipeline, canvas, None)
    }

    /// [`Features::add`], drawing the canvas through `existing` when there is one, so a game's
    /// handle survives a new device (KERN-17).
    pub(crate) fn add_with(
        renderer: &mut Renderer,
        pipeline: PipelineKind,
        canvas: bool,
        existing: Option<Canvas2d>,
    ) -> Result<Self, String> {
        let err = |e: euc_renderer::RenderError| e.to_string();
        check_pipeline(pipeline)?;
        let two_d = pipeline == PipelineKind::Forward2d;
        #[cfg(feature = "world")]
        let world = if two_d {
            None
        } else {
            Some(WorldFeatures::add(renderer)?)
        };
        let canvas = if two_d || canvas {
            let feature = match (two_d, existing) {
                (true, None) => Canvas2dFeature::new(),
                (true, Some(handle)) => Canvas2dFeature::with_canvas(handle),
                (false, None) => Canvas2dFeature::over_world(),
                (false, Some(handle)) => Canvas2dFeature::over_world_with(handle),
            };
            let handle = feature.canvas();
            renderer.add_feature(Box::new(feature)).map_err(err)?;
            Some(handle)
        } else {
            None
        };
        let ui_feature = UiFeature::new();
        let ui = ui_feature.handle();
        renderer.add_feature(Box::new(ui_feature)).map_err(err)?;
        Ok(Self {
            #[cfg(feature = "world")]
            world,
            canvas,
            ui,
        })
    }

    /// The 3D features, or an error naming what needs them.
    #[cfg(feature = "world")]
    pub fn world(&self) -> Result<&WorldFeatures, String> {
        self.world
            .as_ref()
            .ok_or_else(|| "this client draws 2D (forward2d); it has no 3D features".to_string())
    }

    /// The pixel canvas, or an error naming what needs it.
    pub fn canvas(&self) -> Result<&Canvas2d, String> {
        self.canvas.as_ref().ok_or_else(|| {
            "this client draws 3D (deferred) with no pixel canvas; ask for one with \
                 ClientDesc::two_d_with_world"
                .to_string()
        })
    }

    /// Waits for every material pipeline to compile, up to five minutes, so a capture shows
    /// each material rather than its fallback. A 2D client has none to wait for.
    pub fn wait_for_materials(&self) {
        #[cfg(feature = "world")]
        if let Some(world) = &self.world {
            world.wait_for_materials();
        }
    }
}

#[cfg(feature = "world")]
impl WorldFeatures {
    fn add(renderer: &mut Renderer) -> Result<Self, String> {
        let err = |e: euc_renderer::RenderError| e.to_string();
        // Skinned characters draw into the G-buffer after the deferred feature clears it.
        let character_feature = CharacterFeature::new();
        let characters = character_feature.characters();
        let crowds = character_feature.crowds();
        // Characters cast into lighting's own shadow maps (CHAR-21).
        let character_casters = character_feature.casters();
        renderer
            .add_feature(Box::new(character_feature))
            .map_err(err)?;
        let device = renderer.device().clone();
        let mut materials = MaterialRuntime::new(&device, MaterialSettings::default())
            .map_err(|e| e.to_string())?;
        // Every standard domain the deferred pipeline draws, so a `PbrMaterialData` of any
        // alpha mode adds: opaque and masked in the G-buffer (masked ones alpha-tested there and
        // in the sun's shadow views) and blended ones in the translucency pass. Foliage's
        // standard material registers itself with the first foliage stage.
        for domain in [
            MaterialDomain::Surface,
            MaterialDomain::Masked,
            MaterialDomain::Translucent,
        ] {
            materials
                .add_material(standard_material(domain))
                .map_err(|e| e.to_string())?;
        }
        for model in shading_models().into_iter().chain([leaf_shading_model()]) {
            materials
                .register_shading_model(model)
                .map_err(|e| e.to_string())?;
        }
        // Published now rather than on the first frame, so lighting makes its resolve once, for
        // these models, instead of again while the player waits for a picture (KERN-59).
        materials.shading_models().publish(renderer.scene_mut());
        let runtime = materials.shared();
        renderer
            .add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .map_err(err)?;
        let lighting_feature = LightingFeature::new().with_casters(character_casters);
        let lighting = lighting_feature.handle();
        // The analytic sky and height fog go on the lit image, so they come after lighting.
        let environment_feature = EnvironmentFeature::new().with_lighting(lighting.clone());
        let environment = environment_feature.handle();
        renderer
            .add_feature(Box::new(lighting_feature))
            .map_err(err)?;
        renderer
            .add_feature(Box::new(environment_feature))
            .map_err(err)?;
        let vfx_feature = VfxFeature::new(runtime.clone());
        let vfx = vfx_feature.vfx();
        // The pool for the hard limit of spawns in one frame (VFX-05), so a burst of effects
        // allocates no slot. Each slot's run buffer is sized for the effects loaded at the
        // time of the call, which here is none: it grows on a slot's first use and is kept.
        vfx.reserve_instances(VFX_SPAWNS_PER_FRAME_LIMIT);
        renderer.add_feature(Box::new(vfx_feature)).map_err(err)?;
        let card_feature = CardFeature::new();
        let cards = card_feature.cards();
        renderer.add_feature(Box::new(card_feature)).map_err(err)?;
        // Auto exposure, TAA, bloom and the AgX tonemap, from the lit image to the screen.
        let post_feature = PostFeature::new();
        let post = post_feature.handle();
        renderer.add_feature(Box::new(post_feature)).map_err(err)?;
        Ok(Self {
            characters,
            crowds,
            materials: runtime,
            lighting,
            environment,
            vfx,
            cards,
            post,
        })
    }

    /// Waits for every material pipeline to compile, up to five minutes, so a capture shows
    /// each material rather than its fallback.
    pub fn wait_for_materials(&self) {
        if let Ok(mut runtime) = self.materials.lock() {
            runtime.wait_idle(Duration::from_secs(300));
        }
    }

    /// Shows one lighting term, for checking screenshots: `ao`, `indirect`, `shadow`, or
    /// `baked` for sky-only ambient instead of screen-space GI.
    pub fn light_debug(&self, mode: &str) -> Result<(), String> {
        match mode {
            "ao" => self.lighting.set_debug(LightingDebug::Ao),
            "indirect" => self.lighting.set_debug(LightingDebug::DiffuseIndirect),
            "shadow" => self.lighting.set_debug(LightingDebug::SunShadow),
            "baked" => {
                let mut settings = self.lighting.settings();
                settings.gi_method = GiMethod::Baked;
                self.lighting.set_settings(settings);
            }
            other => {
                return Err(format!(
                    "unknown light debug mode {other}; expected ao, indirect, shadow or baked"
                ))
            }
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "world"))]
mod tests {
    use euc_materials::ShadingModelRegistry;
    use euc_renderer::{decode_model_word, model_word, MODEL_PARAM_BITS};

    /// Every model the client registers fits the G-buffer's model word (review note N10).
    #[test]
    fn every_registered_model_layout_fits() {
        let mut registry = ShadingModelRegistry::new();
        let models = super::shading_models();
        assert!(!models.is_empty());
        for model in models {
            assert!((1..=14).contains(&model.id), "{}", model.name);
            assert!(u32::from(model.param_bits) <= MODEL_PARAM_BITS);
            assert_eq!(model.extra_gbuffer_bytes, 0);
            // The word survives the emissive target's f16 alpha at its largest parameter.
            let word = model_word(model.id, model.max_param());
            let alpha = euc_rhi::f16_to_f32(euc_rhi::f32_to_f16(word as f32));
            assert_eq!(decode_model_word(alpha), (model.id, model.max_param()));
            registry.register(model).expect("the registry takes it");
        }
    }
}
