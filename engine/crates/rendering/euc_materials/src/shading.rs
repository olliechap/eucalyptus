//! The shading-model registry (MAT-D6, CHAR-02): the models besides the standard one that
//! material graphs may name and lighting may evaluate.
//!
//! A model's description is the renderer's plain [`ShadingModelDesc`]; the crate that owns the
//! model exports it, and the app registers it here ([`MaterialRuntime::register_shading_model`]
//! or a [`ShadingModelRegistry`] of its own). The registry checks the id and layout rules, and
//! [`ShadingModelRegistry::publish`] hands the registered models to the GPU scene, where
//! lighting reads them. Ids are explicit constants, never assigned by registration order, so
//! pipelines, PSO keys and goldens stay stable.
//!
//! | Id | Model |
//! |---|---|
//! | 0 | [`ShadingModelId::STANDARD`], built in, never registered |
//! | 1 | assigned by CHAR-02 to `euc_char_render`'s model, which that crate names |
//! | 2..=14 | assigned by the work package that builds each model |
//! | 15 | [`ShadingModelId::EXTENDED`], reserved for the extended target (REND-15) |
//!
//! [`MaterialRuntime::register_shading_model`]: crate::MaterialRuntime::register_shading_model

use std::collections::{BTreeMap, BTreeSet};

use euc_renderer::{GpuScene, ShadingModelDesc, MODEL_PARAM_BITS, SHADING_MODEL_EXTENDED};
use thiserror::Error;

use crate::graph::ShadingModelId;

/// Why the registry refused a model.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ShadingModelError {
    #[error("shading model id 0 is the standard model, which is built in")]
    Standard,
    #[error("shading model id 15 is reserved for the extended G-buffer target")]
    Extended,
    #[error("shading model id {0} is outside 1..=14")]
    OutOfRange(u8),
    #[error("shading model id {id} is already registered as {name}")]
    Duplicate { id: u8, name: String },
    #[error("shading model {id} asks for {bits} parameter bits; the word has {MODEL_PARAM_BITS}")]
    ParamBits { id: u8, bits: u8 },
    #[error(
        "shading model {id} needs {bytes} bytes of the extended G-buffer target, which is not \
         built (REND-15)"
    )]
    ExtraBytes { id: u8, bytes: u8 },
}

/// The registered shading models.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShadingModelRegistry {
    models: BTreeMap<u8, ShadingModelDesc>,
}

impl ShadingModelRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `desc`, or refuses it: id 0, id 15, ids above 15, an id already registered,
    /// more than [`MODEL_PARAM_BITS`] parameter bits, and any extended-target bytes.
    pub fn register(
        &mut self,
        desc: ShadingModelDesc,
    ) -> Result<ShadingModelId, ShadingModelError> {
        let id = desc.id;
        match id {
            0 => return Err(ShadingModelError::Standard),
            SHADING_MODEL_EXTENDED => return Err(ShadingModelError::Extended),
            16.. => return Err(ShadingModelError::OutOfRange(id)),
            _ => {}
        }
        if let Some(existing) = self.models.get(&id) {
            return Err(ShadingModelError::Duplicate {
                id,
                name: existing.name.clone(),
            });
        }
        if u32::from(desc.param_bits) > MODEL_PARAM_BITS {
            return Err(ShadingModelError::ParamBits {
                id,
                bits: desc.param_bits,
            });
        }
        if desc.extra_gbuffer_bytes > 0 {
            return Err(ShadingModelError::ExtraBytes {
                id,
                bytes: desc.extra_gbuffer_bytes,
            });
        }
        self.models.insert(id, desc);
        Ok(ShadingModelId(id))
    }

    /// Whether a graph may name `id`: the standard model or a registered one.
    pub fn contains(&self, id: ShadingModelId) -> bool {
        id == ShadingModelId::STANDARD || self.models.contains_key(&id.0)
    }

    pub fn get(&self, id: ShadingModelId) -> Option<&ShadingModelDesc> {
        self.models.get(&id.0)
    }

    /// The registered ids, without the standard model.
    pub fn ids(&self) -> BTreeSet<ShadingModelId> {
        self.models.keys().map(|id| ShadingModelId(*id)).collect()
    }

    /// The registered descriptions, by id.
    pub fn descriptions(&self) -> impl Iterator<Item = &ShadingModelDesc> {
        self.models.values()
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// Hands the registered models to the GPU scene for lighting to dispatch on.
    pub fn publish(&self, scene: &mut GpuScene) {
        scene.set_shading_models(self.models.values().cloned().collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(id: u8) -> ShadingModelDesc {
        ShadingModelDesc {
            id,
            name: format!("test{id}"),
            uses_metallic_slot: true,
            param_bits: 4,
            lit_from_behind: false,
            weather: euc_renderer::ModelWeather::DRY,
            extra_gbuffer_bytes: 0,
            wgsl: String::new(),
            direct_entry: format!("test{id}_direct"),
            resources: Vec::new(),
        }
    }

    #[test]
    fn registry_refuses_bad_ids() {
        let mut registry = ShadingModelRegistry::new();
        assert_eq!(registry.register(desc(0)), Err(ShadingModelError::Standard));
        assert_eq!(
            registry.register(desc(15)),
            Err(ShadingModelError::Extended)
        );
        for id in [16, 17, 255] {
            assert_eq!(
                registry.register(desc(id)),
                Err(ShadingModelError::OutOfRange(id))
            );
        }
        assert_eq!(registry.register(desc(1)), Ok(ShadingModelId(1)));
        assert_eq!(
            registry.register(desc(1)),
            Err(ShadingModelError::Duplicate {
                id: 1,
                name: "test1".into()
            })
        );
        let wide = ShadingModelDesc {
            param_bits: 8,
            ..desc(2)
        };
        assert_eq!(
            registry.register(wide),
            Err(ShadingModelError::ParamBits { id: 2, bits: 8 })
        );
        let extended = ShadingModelDesc {
            extra_gbuffer_bytes: 4,
            ..desc(3)
        };
        assert_eq!(
            registry.register(extended),
            Err(ShadingModelError::ExtraBytes { id: 3, bytes: 4 })
        );
        let full = ShadingModelDesc {
            param_bits: 7,
            ..desc(14)
        };
        assert_eq!(registry.register(full), Ok(ShadingModelId(14)));
        assert_eq!(
            registry.ids().into_iter().collect::<Vec<_>>(),
            [ShadingModelId(1), ShadingModelId(14)]
        );
        assert!(registry.contains(ShadingModelId::STANDARD));
        assert!(!registry.contains(ShadingModelId(2)));
    }
}
