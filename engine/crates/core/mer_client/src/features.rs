//! The render features every game client draws with, and the handles a game drives them by.

use std::time::Duration;

use mer_char_render::{CharacterFeature, Characters};
use mer_env_render::{EnvironmentFeature, EnvironmentHandle};
use mer_lighting::{GiMethod, LightingDebug, LightingFeature, LightingHandle};
use mer_materials::{
    standard_material, MaterialDomain, MaterialFeature, MaterialRuntime, MaterialSettings,
    SharedRuntime,
};
use mer_post::{PostFeature, PostHandle};
use mer_renderer::Renderer;
use mer_ui::{UiFeature, UiFrameHandle};
use mer_vfx::{Vfx, VfxFeature};

/// The names of the features [`Features::add`] adds, in the order it adds them.
pub const FEATURES: [&str; 7] = [
    CharacterFeature::NAME,
    MaterialFeature::NAME,
    LightingFeature::NAME,
    EnvironmentFeature::NAME,
    VfxFeature::NAME,
    PostFeature::NAME,
    UiFeature::NAME,
];

/// Handles to the client's render features. A game builds its scene with them and sets its
/// look through them; each reads its own settings from the module settings files when the
/// client applies the player's settings.
#[derive(Clone)]
pub struct Features {
    /// Skinned characters, drawn into the G-buffer (`mer_char_render`).
    pub characters: Characters,
    /// The material runtime, with the standard opaque surface material (`mer_materials`).
    pub materials: SharedRuntime,
    /// Lights, shadows and GI (`mer_lighting`).
    pub lighting: LightingHandle,
    /// The analytic sky and height fog on the lit image, which hand lighting the sky's ambient
    /// (`mer_env_render`).
    pub environment: EnvironmentHandle,
    /// Particles (`mer_vfx`).
    pub vfx: Vfx,
    /// Auto exposure, TAA, bloom and the AgX tonemap, from the lit image to the screen
    /// (`mer_post`).
    pub post: PostHandle,
    /// The game's UI, drawn after post at output resolution (`mer_ui`). Submit a tree each
    /// frame with [`UiFrameHandle::submit`].
    pub ui: UiFrameHandle,
}

impl Features {
    /// Adds the standard features to `renderer`: characters, materials with the standard
    /// surface material, lighting, the sky and fog, particles, post and the UI. The renderer
    /// orders them by the resources they share; features that share nothing keep this order.
    pub fn add(renderer: &mut Renderer) -> Result<Self, String> {
        let err = |e: mer_renderer::RenderError| e.to_string();
        // Skinned characters draw into the G-buffer after the deferred feature clears it.
        let character_feature = CharacterFeature::new();
        let characters = character_feature.characters();
        renderer
            .add_feature(Box::new(character_feature))
            .map_err(err)?;
        let device = renderer.device().clone();
        let mut materials = MaterialRuntime::new(&device, MaterialSettings::default())
            .map_err(|e| e.to_string())?;
        materials
            .add_material(standard_material(MaterialDomain::Surface))
            .map_err(|e| e.to_string())?;
        let runtime = materials.shared();
        renderer
            .add_feature(Box::new(MaterialFeature::new(runtime.clone())))
            .map_err(err)?;
        let lighting_feature = LightingFeature::new();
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
        let vfx_feature = VfxFeature::new();
        let vfx = vfx_feature.vfx();
        renderer.add_feature(Box::new(vfx_feature)).map_err(err)?;
        // Auto exposure, TAA, bloom and the AgX tonemap, from the lit image to the screen.
        let post_feature = PostFeature::new();
        let post = post_feature.handle();
        renderer.add_feature(Box::new(post_feature)).map_err(err)?;
        let ui_feature = UiFeature::new();
        let ui = ui_feature.handle();
        renderer.add_feature(Box::new(ui_feature)).map_err(err)?;
        Ok(Self {
            characters,
            materials: runtime,
            lighting,
            environment,
            vfx,
            post,
            ui,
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
