//! Material parameters: declarations, values, the packed GPU layout and parameter blocks.
//!
//! Scalars and vectors pack into 16-byte rows in declaration order, first fit: a `Float` takes
//! one component, a `Vec2` an aligned half row, a `Vec3` or `Vec4` a whole row. Adding a
//! parameter never moves an earlier one, so instances keep their values when a graph grows.
//! Textures and samplers get their own binding slots in declaration order; virtual textures
//! (REND-39) get theirs after them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::MaterialError;

/// What a parameter holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamType {
    Float,
    Vec2,
    Vec3,
    Vec4,
    /// A linear RGBA colour, stored like `Vec4`. Editors show a colour picker.
    Color,
    Texture2D,
    Sampler,
    /// A virtual texture by the name it was added under (`euc_renderer_vt`), sampled with
    /// `material.virtual_texture_sample` (REND-39).
    VirtualTexture,
}

impl ParamType {
    /// Components in the parameter buffer, or `None` for textures and samplers.
    pub fn components(self) -> Option<u32> {
        match self {
            ParamType::Float => Some(1),
            ParamType::Vec2 => Some(2),
            ParamType::Vec3 => Some(3),
            ParamType::Vec4 | ParamType::Color => Some(4),
            ParamType::Texture2D | ParamType::Sampler | ParamType::VirtualTexture => None,
        }
    }
}

/// Built-in textures every material can use without loading anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BuiltinTexture {
    White,
    Black,
    /// `(0.5, 0.5, 1.0)`: a tangent-space normal map that changes nothing.
    FlatNormal,
}

/// A texture a parameter points at.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TextureRef {
    Builtin(BuiltinTexture),
    /// A texture added to the runtime under this name (an asset path, usually).
    Named(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SamplerFilter {
    Nearest,
    #[default]
    Linear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SamplerAddress {
    #[default]
    Repeat,
    Clamp,
    Mirror,
}

/// A sampler parameter's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SamplerValue {
    pub filter: SamplerFilter,
    pub address: SamplerAddress,
    /// 1 turns anisotropy off.
    pub anisotropy: u8,
}

impl Default for SamplerValue {
    fn default() -> Self {
        Self {
            filter: SamplerFilter::Linear,
            address: SamplerAddress::Repeat,
            anisotropy: 1,
        }
    }
}

/// A parameter value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParameterValue {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Texture(TextureRef),
    Sampler(SamplerValue),
    /// The name a virtual texture was added under; one that is not added (yet) samples a
    /// placeholder of the fallback colour (REND-39).
    VirtualTexture(String),
}

impl ParameterValue {
    /// Whether this value fits a parameter of type `ty`.
    pub fn fits(&self, ty: ParamType) -> bool {
        matches!(
            (self, ty),
            (ParameterValue::Float(_), ParamType::Float)
                | (ParameterValue::Vec2(_), ParamType::Vec2)
                | (ParameterValue::Vec3(_), ParamType::Vec3)
                | (ParameterValue::Vec4(_), ParamType::Vec4 | ParamType::Color)
                | (ParameterValue::Texture(_), ParamType::Texture2D)
                | (ParameterValue::Sampler(_), ParamType::Sampler)
                | (ParameterValue::VirtualTexture(_), ParamType::VirtualTexture)
        )
    }

    /// The numeric components, padded with zeros to four. Textures and samplers have none.
    pub fn components(&self) -> Option<[f32; 4]> {
        match self {
            ParameterValue::Float(v) => Some([*v, 0.0, 0.0, 0.0]),
            ParameterValue::Vec2(v) => Some([v[0], v[1], 0.0, 0.0]),
            ParameterValue::Vec3(v) => Some([v[0], v[1], v[2], 0.0]),
            ParameterValue::Vec4(v) => Some(*v),
            ParameterValue::Texture(_)
            | ParameterValue::Sampler(_)
            | ParameterValue::VirtualTexture(_) => None,
        }
    }

    fn is_finite(&self) -> bool {
        self.components()
            .is_none_or(|c| c.iter().all(|v| v.is_finite()))
    }
}

/// A parameter a material graph exposes to instances.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParameterDecl {
    pub name: String,
    pub ty: ParamType,
    pub default: ParameterValue,
    /// Slider range for editors. Values outside it are allowed.
    #[serde(default)]
    pub range: Option<[f32; 2]>,
    /// Inspector group.
    #[serde(default)]
    pub group: String,
}

impl ParameterDecl {
    pub fn new(name: impl Into<String>, ty: ParamType, default: ParameterValue) -> Self {
        Self {
            name: name.into(),
            ty,
            default,
            range: None,
            group: String::new(),
        }
    }

    pub fn float(name: impl Into<String>, value: f32) -> Self {
        Self::new(name, ParamType::Float, ParameterValue::Float(value))
    }

    pub fn color(name: impl Into<String>, rgba: [f32; 4]) -> Self {
        Self::new(name, ParamType::Color, ParameterValue::Vec4(rgba))
    }

    pub fn vec3(name: impl Into<String>, value: [f32; 3]) -> Self {
        Self::new(name, ParamType::Vec3, ParameterValue::Vec3(value))
    }

    pub fn texture(name: impl Into<String>, texture: TextureRef) -> Self {
        Self::new(name, ParamType::Texture2D, ParameterValue::Texture(texture))
    }

    pub fn sampler(name: impl Into<String>, sampler: SamplerValue) -> Self {
        Self::new(name, ParamType::Sampler, ParameterValue::Sampler(sampler))
    }

    /// A virtual texture parameter naming `texture` by default (REND-39).
    pub fn virtual_texture(name: impl Into<String>, texture: impl Into<String>) -> Self {
        Self::new(
            name,
            ParamType::VirtualTexture,
            ParameterValue::VirtualTexture(texture.into()),
        )
    }
}

/// Where a parameter lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParamSlot {
    /// `rows[row]` starting at `component` (0 = x).
    Row { row: u32, component: u32 },
    /// The `index`th texture binding.
    Texture(u32),
    /// The `index`th sampler binding.
    Sampler(u32),
    /// The `index`th virtual texture's bindings (REND-39).
    VirtualTexture(u32),
}

/// One parameter in a layout.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutEntry {
    pub name: String,
    pub ty: ParamType,
    pub slot: ParamSlot,
}

/// Where every parameter of a graph lives on the GPU. Deterministic for a list of declarations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParameterLayout {
    pub entries: Vec<LayoutEntry>,
    /// 16-byte rows of scalars and vectors.
    pub rows: u32,
    pub textures: u32,
    pub samplers: u32,
    /// Virtual texture parameters (REND-39): each binds its parameters, indirection texture
    /// and atlas after the samplers.
    pub virtual_textures: u32,
}

impl ParameterLayout {
    /// Packs `decls` in order. Duplicate names are an error.
    pub fn new(decls: &[ParameterDecl]) -> Result<Self, MaterialError> {
        let mut layout = Self::default();
        // Free components per row, as a bit mask (bit c = component c used).
        let mut used: Vec<u8> = Vec::new();
        for decl in decls {
            if layout.entry(&decl.name).is_some() {
                return Err(MaterialError::DuplicateParameter(decl.name.clone()));
            }
            let slot = match decl.ty.components() {
                Some(n) => {
                    let (mask, starts): (u8, &[u32]) = match n {
                        1 => (0b0001, &[0, 1, 2, 3]),
                        2 => (0b0011, &[0, 2]),
                        3 => (0b0111, &[0]),
                        _ => (0b1111, &[0]),
                    };
                    let found = used.iter().enumerate().find_map(|(row, bits)| {
                        starts
                            .iter()
                            .find(|start| bits & (mask << **start) == 0)
                            .map(|start| (row, *start))
                    });
                    let (row, start) = found.unwrap_or_else(|| {
                        used.push(0);
                        (used.len() - 1, 0)
                    });
                    used[row] |= mask << start;
                    ParamSlot::Row {
                        row: row as u32,
                        component: start,
                    }
                }
                None if decl.ty == ParamType::Texture2D => {
                    layout.textures += 1;
                    ParamSlot::Texture(layout.textures - 1)
                }
                None if decl.ty == ParamType::VirtualTexture => {
                    layout.virtual_textures += 1;
                    ParamSlot::VirtualTexture(layout.virtual_textures - 1)
                }
                None => {
                    layout.samplers += 1;
                    ParamSlot::Sampler(layout.samplers - 1)
                }
            };
            layout.entries.push(LayoutEntry {
                name: decl.name.clone(),
                ty: decl.ty,
                slot,
            });
        }
        layout.rows = used.len() as u32;
        Ok(layout)
    }

    pub fn entry(&self, name: &str) -> Option<&LayoutEntry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// The parameter rows as little-endian bytes (`rows * 16`, at least 16).
    pub fn pack(&self, values: &ParameterBlock) -> Vec<u8> {
        let mut rows = vec![[0f32; 4]; self.rows.max(1) as usize];
        for entry in &self.entries {
            let (ParamSlot::Row { row, component }, Some(n)) = (entry.slot, entry.ty.components())
            else {
                continue;
            };
            let Some(c) = values.get(&entry.name).and_then(ParameterValue::components) else {
                continue;
            };
            for i in 0..n as usize {
                rows[row as usize][component as usize + i] = c[i];
            }
        }
        rows.iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect()
    }

    /// Texture parameters in binding order.
    pub fn texture_names(&self) -> Vec<&str> {
        self.slot_names(|slot| matches!(slot, ParamSlot::Texture(_)))
    }

    /// Sampler parameters in binding order.
    pub fn sampler_names(&self) -> Vec<&str> {
        self.slot_names(|slot| matches!(slot, ParamSlot::Sampler(_)))
    }

    /// Virtual texture parameters in binding order (REND-39).
    pub fn virtual_texture_names(&self) -> Vec<&str> {
        self.slot_names(|slot| matches!(slot, ParamSlot::VirtualTexture(_)))
    }

    /// The first binding of group 3 after the samplers: where virtual textures start.
    pub fn virtual_texture_binding(&self) -> u32 {
        2 + self.textures + self.samplers
    }

    fn slot_names(&self, want: impl Fn(ParamSlot) -> bool) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|e| want(e.slot))
            .map(|e| e.name.as_str())
            .collect()
    }
}

/// Parameter values by name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParameterBlock {
    pub values: BTreeMap<String, ParameterValue>,
}

impl ParameterBlock {
    /// Every declaration's default.
    pub fn defaults(decls: &[ParameterDecl]) -> Self {
        Self {
            values: decls
                .iter()
                .map(|d| (d.name.clone(), d.default.clone()))
                .collect(),
        }
    }

    pub fn get(&self, name: &str) -> Option<&ParameterValue> {
        self.values.get(name)
    }

    /// Sets a value after checking it against the declarations.
    pub fn set(
        &mut self,
        decls: &[ParameterDecl],
        name: &str,
        value: ParameterValue,
    ) -> Result<(), MaterialError> {
        let decl = decls
            .iter()
            .find(|d| d.name == name)
            .ok_or_else(|| MaterialError::UnknownParameter(name.to_string()))?;
        if !value.fits(decl.ty) {
            return Err(MaterialError::ParameterType {
                name: name.to_string(),
                expected: decl.ty,
            });
        }
        if !value.is_finite() {
            return Err(MaterialError::ParameterNotFinite(name.to_string()));
        }
        self.values.insert(name.to_string(), value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decls() -> Vec<ParameterDecl> {
        vec![
            ParameterDecl::float("roughness", 0.5),
            ParameterDecl::color("tint", [1.0, 0.5, 0.25, 1.0]),
            ParameterDecl::float("metallic", 0.0),
            ParameterDecl::texture("albedo", TextureRef::Builtin(BuiltinTexture::White)),
            ParameterDecl::new("scale", ParamType::Vec2, ParameterValue::Vec2([2.0, 3.0])),
            ParameterDecl::sampler("wrap", SamplerValue::default()),
        ]
    }

    #[test]
    fn packs_first_fit_and_appending_keeps_earlier_slots() {
        let layout = ParameterLayout::new(&decls()).unwrap();
        let slot = |name| layout.entry(name).unwrap().slot;
        assert_eq!(
            slot("roughness"),
            ParamSlot::Row {
                row: 0,
                component: 0
            }
        );
        assert_eq!(
            slot("tint"),
            ParamSlot::Row {
                row: 1,
                component: 0
            }
        );
        assert_eq!(
            slot("metallic"),
            ParamSlot::Row {
                row: 0,
                component: 1
            }
        );
        assert_eq!(
            slot("scale"),
            ParamSlot::Row {
                row: 0,
                component: 2
            }
        );
        assert_eq!(slot("albedo"), ParamSlot::Texture(0));
        assert_eq!(slot("wrap"), ParamSlot::Sampler(0));
        assert_eq!(layout.rows, 2);

        let mut grown = decls();
        grown.push(ParameterDecl::vec3("extra", [0.0; 3]));
        let bigger = ParameterLayout::new(&grown).unwrap();
        for entry in &layout.entries {
            assert_eq!(bigger.entry(&entry.name).unwrap().slot, entry.slot);
        }

        let bytes = layout.pack(&ParameterBlock::defaults(&decls()));
        let floats: Vec<f32> = bytes
            .chunks(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(floats, vec![0.5, 0.0, 2.0, 3.0, 1.0, 0.5, 0.25, 1.0]);
    }

    #[test]
    fn values_are_checked_against_declarations() {
        let decls = decls();
        let mut block = ParameterBlock::defaults(&decls);
        block
            .set(&decls, "roughness", ParameterValue::Float(0.9))
            .unwrap();
        assert!(matches!(
            block.set(&decls, "roughness", ParameterValue::Vec2([0.0; 2])),
            Err(MaterialError::ParameterType { .. })
        ));
        assert!(matches!(
            block.set(&decls, "nope", ParameterValue::Float(0.0)),
            Err(MaterialError::UnknownParameter(_))
        ));
        assert!(matches!(
            block.set(&decls, "roughness", ParameterValue::Float(f32::NAN)),
            Err(MaterialError::ParameterNotFinite(_))
        ));
        let mut twice = decls.clone();
        twice.push(ParameterDecl::float("roughness", 0.1));
        assert!(matches!(
            ParameterLayout::new(&twice),
            Err(MaterialError::DuplicateParameter(_))
        ));
    }
}
