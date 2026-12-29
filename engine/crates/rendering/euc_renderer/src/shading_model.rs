//! Shading models other than the standard one (CHAR-02): what a model is, as a plain
//! description, and the table of registered models the GPU scene holds for lighting to read.
//!
//! The renderer never names a model. `euc_materials` owns the registry and its rules (MAT-D6):
//! it validates each description and publishes the registered ones here with
//! [`crate::GpuScene::set_shading_models`]. The crate that owns a model (such as
//! `euc_char_render` for skin) exports its description, and the app registers it with
//! materials. Lighting reads [`crate::GpuScene::shading_models`] and dispatches on the model id
//! in the G-buffer's model word ([`crate::deferred::GBUFFER_MODEL_WGSL`]).
//!
//! # Evaluation contract
//!
//! A model's [`ShadingModelDesc::wgsl`] defines a function named
//! [`ShadingModelDesc::direct_entry`] with this signature:
//!
//! ```text
//! fn entry(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, base: vec3<f32>, roughness: f32,
//!          slot: f32, param: u32) -> vec3<f32>
//! ```
//!
//! It returns the light a surface reflects towards `v` per unit of radiance arriving from `l`,
//! times the cosine, as the standard model's `brdf_cos` does: the lighting resolve multiplies
//! it by each punctual light's colour, attenuation and shadow. `slot` is `gbuffer.normal.w` (the
//! metallic slot) and `param` the model's 7-bit parameter. The resolve also gives the module
//! `brdf_cos(n, v, l, base, roughness, metallic)`, the standard model, which a model may call
//! (for example with `base` zero for the standard dielectric specular alone). Everything else a
//! model needs it declares itself, with names prefixed by its own name. Area lights and
//! indirect light shade a model's pixels as the standard dielectric.
//!
//! Each [`ShadingModelResource`] is bound to the resolve as a `texture_2d_array<f32>` with at
//! least two layers, named [`ShadingModelResource::wgsl_name`] and read with `textureLoad`. The
//! resolve finds it in the render graph by [`ShadingModelResource::graph_name`]; where no
//! feature put it in the graph, it binds a 1 × 1 × 2 fallback of zeros, which the model detects
//! with `textureDimensions`.

use crate::deferred::{GBUFFER_METALLIC_WGSL, MODEL_PARAM_BITS, SHADING_MODEL_EXTENDED};

/// A texture a shading model reads in the lighting resolve.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShadingModelResource {
    /// The texture's name in the render graph.
    pub graph_name: String,
    /// Its variable in the model's WGSL.
    pub wgsl_name: String,
}

/// What the weather does to a shading model's surfaces (ENV-35). The environment's surface pass
/// changes their albedo and roughness only: `gbuffer.normal.w` and the model word are the
/// model's. No puddle lies on them. The default, [`ModelWeather::DRY`], changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ModelWeather {
    /// How much darker the albedo is soaked, in percent, at most 100.
    pub darkens: u8,
    /// How much lower the roughness is soaked, in percent, at most 100.
    pub smooths: u8,
    /// Snow lies on it.
    pub snow: bool,
}

impl ModelWeather {
    /// The weather leaves the model alone.
    pub const DRY: Self = Self {
        darkens: 0,
        smooths: 0,
        snow: false,
    };

    /// `(darkens, smooths, snow)`, each 0 to 1, as `gb_model_weather` gives them.
    pub(crate) fn shares(self) -> [f32; 3] {
        let percent = |v: u8| f32::from(v.min(100)) / 100.0;
        [
            percent(self.darkens),
            percent(self.smooths),
            if self.snow { 1.0 } else { 0.0 },
        ]
    }
}

/// One registered shading model: what the G-buffer encoding, the registry and the lighting
/// resolve need to know about it. Plain data; no crate but the model's own names the model.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShadingModelDesc {
    /// The id in bits 0..4 of the model word: 1 to 14. 0 is the standard model and 15 is
    /// reserved for the extended target (REND-15).
    pub id: u8,
    /// A short lowercase name, also the prefix of the model's WGSL names.
    pub name: String,
    /// The model keeps one scalar of its own in `gbuffer.normal.w` instead of metallic. Every
    /// reader that does not evaluate the model then treats the pixel's metallic as 0.
    pub uses_metallic_slot: bool,
    /// Bits of the model word's parameter the model uses, at most
    /// [`MODEL_PARAM_BITS`].
    pub param_bits: u8,
    /// The model lights a surface from behind (`n·l` below 0), as a thin leaf does. The resolve
    /// then looks up such a light's shadow from the side the light is on, so the surface does not
    /// shadow itself.
    pub lit_from_behind: bool,
    /// What rain and snow do to its surfaces.
    pub weather: ModelWeather,
    /// Bytes per pixel in the extended G-buffer target. Must be 0 until REND-15 builds it.
    pub extra_gbuffer_bytes: u8,
    /// WGSL defining [`Self::direct_entry`] (see the module docs).
    pub wgsl: String,
    /// The direct-light function `wgsl` defines.
    pub direct_entry: String,
    /// Textures the resolve binds for the model, in order.
    pub resources: Vec<ShadingModelResource>,
}

impl ShadingModelDesc {
    /// The largest parameter the model's bits hold.
    pub fn max_param(&self) -> u32 {
        (1u32 << u32::from(self.param_bits).min(MODEL_PARAM_BITS)) - 1
    }
}

/// The registered shading models, as the materials registry last published them, sorted by
/// id. [`Self::generation`] changes whenever they do, so pipelines that depend on the table
/// rebuild.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShadingModelTable {
    models: Vec<ShadingModelDesc>,
    generation: u64,
}

impl ShadingModelTable {
    pub fn models(&self) -> &[ShadingModelDesc] {
        &self.models
    }

    pub fn get(&self, id: u8) -> Option<&ShadingModelDesc> {
        self.models.iter().find(|m| m.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Bumped by every change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Replaces the models; a different set bumps [`Self::generation`]. Ids outside 1..=14 are
    /// dropped: the registry refuses them, so none should arrive.
    pub(crate) fn set(&mut self, mut models: Vec<ShadingModelDesc>) {
        models.retain(|m| (1..SHADING_MODEL_EXTENDED).contains(&m.id));
        models.sort_by_key(|m| m.id);
        models.dedup_by_key(|m| m.id);
        if models != self.models {
            self.models = models;
            self.generation += 1;
        }
    }

    /// Bit `id` set where `gbuffer.normal.w` is metallic: the standard model and every
    /// registered model that does not use the slot. Unregistered ids read metallic 0.
    pub fn metallic_mask(&self) -> u32 {
        self.models
            .iter()
            .filter(|m| !m.uses_metallic_slot)
            .fold(1, |mask, m| mask | 1 << m.id)
    }

    /// [`GBUFFER_METALLIC_WGSL`] with this table's `GB_METALLIC_MODELS`.
    pub fn metallic_wgsl(&self) -> String {
        format!(
            "const GB_METALLIC_MODELS: u32 = {}u;\n{GBUFFER_METALLIC_WGSL}",
            self.metallic_mask()
        )
    }

    /// `gb_model_weather(id)`: the model's [`ModelWeather`] as `(darkens, smooths, snow)`, each 0
    /// to 1, and zeros for one that stays dry or is not registered.
    pub fn weather_wgsl(&self) -> String {
        let mut cases = String::new();
        for m in self
            .models
            .iter()
            .filter(|m| m.weather != ModelWeather::DRY)
        {
            let [darkens, smooths, snow] = m.weather.shares();
            cases += &format!(
                "        case {}u: {{ return vec3<f32>({darkens:?}, {smooths:?}, {snow:?}); }}\n",
                m.id
            );
        }
        format!(
            "fn gb_model_weather(id: u32) -> vec3<f32> {{\n    switch id {{\n{cases}        \
             default: {{ return vec3<f32>(0.0); }}\n    }}\n}}\n"
        )
    }

    /// Bit `id` set for the models lit from behind ([`ShadingModelDesc::lit_from_behind`]).
    pub fn lit_from_behind_mask(&self) -> u32 {
        self.models
            .iter()
            .filter(|m| m.lit_from_behind)
            .fold(0, |mask, m| mask | 1 << m.id)
    }

    /// Every model's resources, in id then declaration order.
    pub fn resources(&self) -> impl Iterator<Item = &ShadingModelResource> {
        self.models.iter().flat_map(|m| &m.resources)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: u8, uses_metallic_slot: bool) -> ShadingModelDesc {
        ShadingModelDesc {
            id,
            name: format!("m{id}"),
            uses_metallic_slot,
            param_bits: 4,
            lit_from_behind: false,
            weather: ModelWeather::DRY,
            extra_gbuffer_bytes: 0,
            wgsl: String::new(),
            direct_entry: format!("m{id}_direct"),
            resources: Vec::new(),
        }
    }

    #[test]
    fn the_table_sorts_bumps_and_masks() {
        let mut table = ShadingModelTable::default();
        assert_eq!(table.metallic_mask(), 1);
        table.set(vec![
            model(3, false),
            model(1, true),
            model(0, false),
            model(15, false),
        ]);
        assert_eq!(table.generation(), 1);
        assert_eq!(
            table.models().iter().map(|m| m.id).collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(table.metallic_mask(), 1 | 1 << 3);
        table.set(vec![model(1, true), model(3, false)]);
        assert_eq!(table.generation(), 1, "the same set is no change");
        assert_eq!(model(1, true).max_param(), 15);
        // A change of what the weather does alone is a change.
        assert!(!table.weather_wgsl().contains("case"));
        let leaf = ShadingModelDesc {
            weather: ModelWeather {
                darkens: 10,
                smooths: 40,
                snow: true,
            },
            ..model(3, false)
        };
        table.set(vec![model(1, true), leaf]);
        assert_eq!(table.generation(), 2);
        let wgsl = table.weather_wgsl();
        assert!(wgsl.contains("case 3u: { return vec3<f32>(0.1, 0.4, 1.0); }"));
        assert!(!wgsl.contains("case 1u"));
    }
}
