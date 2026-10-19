//! Bind group layouts and bind groups.
//!
//! The spec's engine-wide bindless heap is emulated on `wgpu` v1: shaders get small bind groups
//! (view, scene, material, pass), and texture arrays use binding arrays where the adapter has
//! them (`DeviceCaps::bindless`). Identical layout descriptions share one layout handle, so
//! pipeline keys built from layouts stay stable.

use crate::handle::{handle_type, RawHandle};
use crate::types::{Format, ShaderStages, ViewDimension};
use crate::{Buffer, Sampler, Texture};

/// Most textures one binding array may hold.
pub const MAX_BINDLESS_TEXTURES: u32 = 16_384;

handle_type!(
    /// A bind group layout. Layouts live as long as the device.
    BindGroupLayout
);
handle_type!(
    /// A set of resources bound together at one group index.
    BindGroup
);
handle_type!(
    /// A view of some mips and layers of a texture.
    TextureView
);

impl BindGroupLayout {
    pub(crate) fn from_raw(raw: RawHandle) -> Self {
        Self(raw)
    }
}

/// How a sampled texture's texels read in a shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SampleKind {
    Float { filterable: bool },
    Depth,
    Uint,
    Sint,
}

impl SampleKind {
    fn to_wgpu(self) -> wgpu::TextureSampleType {
        match self {
            SampleKind::Float { filterable } => wgpu::TextureSampleType::Float { filterable },
            SampleKind::Depth => wgpu::TextureSampleType::Depth,
            SampleKind::Uint => wgpu::TextureSampleType::Uint,
            SampleKind::Sint => wgpu::TextureSampleType::Sint,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StorageAccess {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SamplerKind {
    Filtering,
    NonFiltering,
    Comparison,
}

/// What one binding slot holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BindingType {
    UniformBuffer,
    StorageBuffer {
        read_only: bool,
    },
    SampledTexture {
        sample: SampleKind,
        dimension: ViewDimension,
        multisampled: bool,
    },
    StorageTexture {
        format: Format,
        access: StorageAccess,
        dimension: ViewDimension,
    },
    Sampler(SamplerKind),
}

impl BindingType {
    /// A filterable float 2D texture.
    pub const TEXTURE_2D: Self = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: true },
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    /// A 2D texture read with `textureLoad` only (`f32` but not filterable, such as `R32Float`).
    pub const TEXTURE_2D_UNFILTERED: Self = BindingType::SampledTexture {
        sample: SampleKind::Float { filterable: false },
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    /// A 2D unsigned-integer texture.
    pub const TEXTURE_2D_UINT: Self = BindingType::SampledTexture {
        sample: SampleKind::Uint,
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    /// A 2D depth texture.
    pub const DEPTH_2D: Self = BindingType::SampledTexture {
        sample: SampleKind::Depth,
        dimension: ViewDimension::D2,
        multisampled: false,
    };
    pub const STORAGE_READ: Self = BindingType::StorageBuffer { read_only: true };
    pub const STORAGE_RW: Self = BindingType::StorageBuffer { read_only: false };
}

/// One slot in a layout. `count` makes it a binding array (needs `DeviceCaps::bindless`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BindGroupLayoutEntry {
    pub binding: u32,
    pub visibility: ShaderStages,
    pub ty: BindingType,
    pub count: Option<u32>,
}

impl BindGroupLayoutEntry {
    pub fn new(binding: u32, visibility: ShaderStages, ty: BindingType) -> Self {
        Self {
            binding,
            visibility,
            ty,
            count: None,
        }
    }

    pub(crate) fn to_wgpu(self) -> wgpu::BindGroupLayoutEntry {
        let ty = match self.ty {
            BindingType::UniformBuffer => wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            BindingType::StorageBuffer { read_only } => wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            BindingType::SampledTexture {
                sample,
                dimension,
                multisampled,
            } => wgpu::BindingType::Texture {
                sample_type: sample.to_wgpu(),
                view_dimension: dimension.to_wgpu(),
                multisampled,
            },
            BindingType::StorageTexture {
                format,
                access,
                dimension,
            } => wgpu::BindingType::StorageTexture {
                access: match access {
                    StorageAccess::ReadOnly => wgpu::StorageTextureAccess::ReadOnly,
                    StorageAccess::WriteOnly => wgpu::StorageTextureAccess::WriteOnly,
                    StorageAccess::ReadWrite => wgpu::StorageTextureAccess::ReadWrite,
                },
                format: format.to_wgpu(),
                view_dimension: dimension.to_wgpu(),
            },
            BindingType::Sampler(kind) => wgpu::BindingType::Sampler(match kind {
                SamplerKind::Filtering => wgpu::SamplerBindingType::Filtering,
                SamplerKind::NonFiltering => wgpu::SamplerBindingType::NonFiltering,
                SamplerKind::Comparison => wgpu::SamplerBindingType::Comparison,
            }),
        };
        wgpu::BindGroupLayoutEntry {
            binding: self.binding,
            visibility: self.visibility.to_wgpu(),
            ty,
            count: self.count.and_then(std::num::NonZeroU32::new),
        }
    }
}

/// A bind group layout description.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct BindGroupLayoutDesc {
    pub label: String,
    pub entries: Vec<BindGroupLayoutEntry>,
}

impl BindGroupLayoutDesc {
    pub fn new(label: impl Into<String>, entries: Vec<BindGroupLayoutEntry>) -> Self {
        Self {
            label: label.into(),
            entries,
        }
    }
}

/// The resource behind one binding.
#[derive(Clone, Debug, PartialEq)]
pub enum BindingResource {
    /// A buffer range; `size: None` means to the end.
    Buffer {
        buffer: Buffer,
        offset: u64,
        size: Option<u64>,
    },
    /// The whole texture. Storage bindings see mip 0; depth-stencil textures their depth.
    Texture(Texture),
    /// One mip of a texture, for storage writes and per-mip reads.
    TextureMip {
        texture: Texture,
        mip: u32,
    },
    View(TextureView),
    Sampler(Sampler),
    /// Textures for a binding array, in slot order.
    TextureArray(Vec<Texture>),
}

impl BindingResource {
    /// A whole buffer.
    pub fn buffer(buffer: Buffer) -> Self {
        BindingResource::Buffer {
            buffer,
            offset: 0,
            size: None,
        }
    }
}

/// One binding of a bind group.
#[derive(Clone, Debug, PartialEq)]
pub struct BindGroupEntry {
    pub binding: u32,
    pub resource: BindingResource,
}

/// A bind group description against a layout.
#[derive(Clone, Debug, PartialEq)]
pub struct BindGroupDesc {
    pub label: String,
    pub layout: BindGroupLayout,
    pub entries: Vec<BindGroupEntry>,
}

impl BindGroupDesc {
    /// Entries numbered 0, 1, 2... in order.
    pub fn sequential(
        label: impl Into<String>,
        layout: BindGroupLayout,
        resources: Vec<BindingResource>,
    ) -> Self {
        Self {
            label: label.into(),
            layout,
            entries: resources
                .into_iter()
                .enumerate()
                .map(|(binding, resource)| BindGroupEntry {
                    binding: binding as u32,
                    resource,
                })
                .collect(),
        }
    }
}
