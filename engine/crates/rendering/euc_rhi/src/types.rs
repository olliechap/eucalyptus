//! Plain descriptions: formats, usages, buffer, texture and sampler descriptions.
//!
//! These are data only, so the render graph, agents and the studio can store, compare and print
//! them. Nothing here touches the GPU.

use std::ops::{BitAnd, BitOr, BitOrAssign};

macro_rules! flags {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $flag:ident = $bit:expr,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub struct $name(u32);

        impl $name {
            $($(#[$fmeta])* pub const $flag: Self = Self(1 << $bit);)*

            pub const fn empty() -> Self {
                Self(0)
            }

            pub const fn bits(self) -> u32 {
                self.0
            }

            pub const fn from_bits_truncate(bits: u32) -> Self {
                Self(bits & (0 $(| (1 << $bit))*))
            }

            pub const fn contains(self, other: Self) -> bool {
                self.0 & other.0 == other.0
            }

            pub const fn intersects(self, other: Self) -> bool {
                self.0 & other.0 != 0
            }

            pub const fn is_empty(self) -> bool {
                self.0 == 0
            }

            pub const fn union(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }

            /// Names of the set flags, for reports.
            pub fn names(self) -> Vec<&'static str> {
                let mut out = Vec::new();
                $(if self.contains(Self::$flag) { out.push(stringify!($flag)); })*
                out
            }
        }

        impl BitOr for $name {
            type Output = Self;
            fn bitor(self, other: Self) -> Self {
                Self(self.0 | other.0)
            }
        }

        impl BitOrAssign for $name {
            fn bitor_assign(&mut self, other: Self) {
                self.0 |= other.0;
            }
        }

        impl BitAnd for $name {
            type Output = Self;
            fn bitand(self, other: Self) -> Self {
                Self(self.0 & other.0)
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}({})", stringify!($name), self.names().join(" | "))
            }
        }
    };
}

flags! {
    /// How a buffer may be used.
    BufferUsage {
        VERTEX = 0,
        INDEX = 1,
        STORAGE = 2,
        UNIFORM = 3,
        INDIRECT = 4,
        COPY_SRC = 5,
        COPY_DST = 6,
        /// Target of timestamp query resolves.
        QUERY_RESOLVE = 7,
    }
}

flags! {
    /// How a texture may be used.
    TextureUsage {
        SAMPLED = 0,
        STORAGE = 1,
        COLOR_TARGET = 2,
        DEPTH_STENCIL = 3,
        COPY_SRC = 4,
        COPY_DST = 5,
    }
}

flags! {
    /// Shader stages a binding is visible to.
    ShaderStages {
        VERTEX = 0,
        FRAGMENT = 1,
        COMPUTE = 2,
    }
}

impl ShaderStages {
    pub const VERTEX_FRAGMENT: Self = Self(0b011);
    pub const ALL: Self = Self(0b111);

    pub(crate) fn to_wgpu(self) -> wgpu::ShaderStages {
        let mut out = wgpu::ShaderStages::empty();
        if self.contains(Self::VERTEX) {
            out |= wgpu::ShaderStages::VERTEX;
        }
        if self.contains(Self::FRAGMENT) {
            out |= wgpu::ShaderStages::FRAGMENT;
        }
        if self.contains(Self::COMPUTE) {
            out |= wgpu::ShaderStages::COMPUTE;
        }
        out
    }
}

impl BufferUsage {
    pub(crate) fn to_wgpu(self) -> wgpu::BufferUsages {
        let pairs = [
            (Self::VERTEX, wgpu::BufferUsages::VERTEX),
            (Self::INDEX, wgpu::BufferUsages::INDEX),
            (Self::STORAGE, wgpu::BufferUsages::STORAGE),
            (Self::UNIFORM, wgpu::BufferUsages::UNIFORM),
            (Self::INDIRECT, wgpu::BufferUsages::INDIRECT),
            (Self::COPY_SRC, wgpu::BufferUsages::COPY_SRC),
            (Self::COPY_DST, wgpu::BufferUsages::COPY_DST),
            (Self::QUERY_RESOLVE, wgpu::BufferUsages::QUERY_RESOLVE),
        ];
        pairs
            .into_iter()
            .filter(|(ours, _)| self.contains(*ours))
            .fold(wgpu::BufferUsages::empty(), |acc, (_, theirs)| acc | theirs)
    }
}

impl TextureUsage {
    /// Whether a view of the texture may be made: Vulkan needs a sampled, storage or attachment
    /// usage for one (VUID-VkImageViewCreateInfo-image-04441), so a copy-only texture gets none
    /// (POST-32).
    pub fn has_view_usage(self) -> bool {
        [
            Self::SAMPLED,
            Self::STORAGE,
            Self::COLOR_TARGET,
            Self::DEPTH_STENCIL,
        ]
        .into_iter()
        .any(|usage| self.contains(usage))
    }

    pub(crate) fn to_wgpu(self) -> wgpu::TextureUsages {
        let pairs = [
            (Self::SAMPLED, wgpu::TextureUsages::TEXTURE_BINDING),
            (Self::STORAGE, wgpu::TextureUsages::STORAGE_BINDING),
            (Self::COLOR_TARGET, wgpu::TextureUsages::RENDER_ATTACHMENT),
            (Self::DEPTH_STENCIL, wgpu::TextureUsages::RENDER_ATTACHMENT),
            (Self::COPY_SRC, wgpu::TextureUsages::COPY_SRC),
            (Self::COPY_DST, wgpu::TextureUsages::COPY_DST),
        ];
        pairs
            .into_iter()
            .filter(|(ours, _)| self.contains(*ours))
            .fold(wgpu::TextureUsages::empty(), |acc, (_, theirs)| {
                acc | theirs
            })
    }
}

/// Where a buffer's memory lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum MemoryLocation {
    /// GPU memory; written with [`crate::Device::write_buffer`] or by GPU work.
    #[default]
    DeviceLocal,
    /// Written by the CPU every frame (uniforms, staging).
    Upload,
    /// Read back by the CPU. Only `COPY_DST` usage is allowed; [`crate::Device::read_buffer`] and
    /// `read_buffer_async` map it in place.
    Readback,
    /// GPU memory the CPU writes directly where the platform allows it (ReBAR); same as
    /// `DeviceLocal` on `wgpu`.
    DeviceUpload,
}

/// Queue ownership of a resource. `wgpu` has one queue, so this is recorded only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SharingMode {
    #[default]
    Exclusive,
    Concurrent,
}

/// A buffer description.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BufferDesc {
    pub label: String,
    pub size: u64,
    pub usage: BufferUsage,
    pub memory: MemoryLocation,
    pub sharing: SharingMode,
}

impl BufferDesc {
    /// A device-local buffer the CPU can write with uploads.
    pub fn new(label: impl Into<String>, size: u64, usage: BufferUsage) -> Self {
        Self {
            label: label.into(),
            size,
            usage,
            memory: MemoryLocation::DeviceLocal,
            sharing: SharingMode::Exclusive,
        }
    }

    pub fn with_memory(mut self, memory: MemoryLocation) -> Self {
        self.memory = memory;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextureDimension {
    D1,
    #[default]
    D2,
    D3,
    /// Six array layers seen as a cube.
    Cube,
}

/// Texel formats. The names follow the usual `wgpu`/Vulkan spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    R8Unorm,
    Rg8Unorm,
    Rgba8Unorm,
    Rgba8UnormSrgb,
    Bgra8Unorm,
    Bgra8UnormSrgb,
    R16Uint,
    R16Float,
    Rg16Float,
    Rgba16Float,
    R32Uint,
    Rg32Uint,
    Rgba32Uint,
    R32Float,
    Rg32Float,
    Rgba32Float,
    Rgb10a2Unorm,
    Rg11b10Ufloat,
    Depth16Unorm,
    Depth32Float,
    Depth24PlusStencil8,
    Bc1RgbaUnorm,
    Bc1RgbaUnormSrgb,
    Bc3RgbaUnorm,
    Bc3RgbaUnormSrgb,
    Bc4RUnorm,
    Bc5RgUnorm,
    Bc6hRgbUfloat,
    Bc7RgbaUnorm,
    Bc7RgbaUnormSrgb,
    /// ETC2 and EAC (`texture-compression-etc2`; APIPE-50b): 4x4 blocks of 8 bytes (RGB8) or
    /// 16 (RGBA8 with EAC alpha, and EAC RG11).
    Etc2Rgb8Unorm,
    Etc2Rgb8UnormSrgb,
    Etc2Rgba8Unorm,
    Etc2Rgba8UnormSrgb,
    EacRg11Unorm,
    /// Shared-exponent RGB (`rgb9e5ufloat`): core, filterable, not renderable.
    Rgb9e5Ufloat,
}

/// The optional feature a compressed format needs (APIPE-50 C4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureCompression {
    /// `texture-compression-bc`.
    Bc,
    /// `texture-compression-etc2`.
    Etc2,
}

/// How texel values read back: as normalised bytes, floats or integers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatClass {
    Unorm8,
    Float16,
    Float32,
    Uint,
    Packed,
    Depth,
    Compressed,
}

impl Format {
    pub(crate) fn to_wgpu(self) -> wgpu::TextureFormat {
        use wgpu::TextureFormat as T;
        match self {
            Format::R8Unorm => T::R8Unorm,
            Format::Rg8Unorm => T::Rg8Unorm,
            Format::Rgba8Unorm => T::Rgba8Unorm,
            Format::Rgba8UnormSrgb => T::Rgba8UnormSrgb,
            Format::Bgra8Unorm => T::Bgra8Unorm,
            Format::Bgra8UnormSrgb => T::Bgra8UnormSrgb,
            Format::R16Uint => T::R16Uint,
            Format::R16Float => T::R16Float,
            Format::Rg16Float => T::Rg16Float,
            Format::Rgba16Float => T::Rgba16Float,
            Format::R32Uint => T::R32Uint,
            Format::Rg32Uint => T::Rg32Uint,
            Format::Rgba32Uint => T::Rgba32Uint,
            Format::R32Float => T::R32Float,
            Format::Rg32Float => T::Rg32Float,
            Format::Rgba32Float => T::Rgba32Float,
            Format::Rgb10a2Unorm => T::Rgb10a2Unorm,
            Format::Rg11b10Ufloat => T::Rg11b10Ufloat,
            Format::Depth16Unorm => T::Depth16Unorm,
            Format::Depth32Float => T::Depth32Float,
            Format::Depth24PlusStencil8 => T::Depth24PlusStencil8,
            Format::Bc1RgbaUnorm => T::Bc1RgbaUnorm,
            Format::Bc1RgbaUnormSrgb => T::Bc1RgbaUnormSrgb,
            Format::Bc3RgbaUnorm => T::Bc3RgbaUnorm,
            Format::Bc3RgbaUnormSrgb => T::Bc3RgbaUnormSrgb,
            Format::Bc4RUnorm => T::Bc4RUnorm,
            Format::Bc5RgUnorm => T::Bc5RgUnorm,
            Format::Bc6hRgbUfloat => T::Bc6hRgbUfloat,
            Format::Bc7RgbaUnorm => T::Bc7RgbaUnorm,
            Format::Bc7RgbaUnormSrgb => T::Bc7RgbaUnormSrgb,
            Format::Etc2Rgb8Unorm => T::Etc2Rgb8Unorm,
            Format::Etc2Rgb8UnormSrgb => T::Etc2Rgb8UnormSrgb,
            Format::Etc2Rgba8Unorm => T::Etc2Rgba8Unorm,
            Format::Etc2Rgba8UnormSrgb => T::Etc2Rgba8UnormSrgb,
            Format::EacRg11Unorm => T::EacRg11Unorm,
            Format::Rgb9e5Ufloat => T::Rgb9e5Ufloat,
        }
    }

    pub(crate) fn from_wgpu(format: wgpu::TextureFormat) -> Option<Self> {
        use wgpu::TextureFormat as T;
        Some(match format {
            T::R8Unorm => Format::R8Unorm,
            T::Rg8Unorm => Format::Rg8Unorm,
            T::Rgba8Unorm => Format::Rgba8Unorm,
            T::Rgba8UnormSrgb => Format::Rgba8UnormSrgb,
            T::Bgra8Unorm => Format::Bgra8Unorm,
            T::Bgra8UnormSrgb => Format::Bgra8UnormSrgb,
            T::Rgba16Float => Format::Rgba16Float,
            T::Rgb10a2Unorm => Format::Rgb10a2Unorm,
            _ => return None,
        })
    }

    pub fn is_depth(self) -> bool {
        matches!(
            self,
            Format::Depth16Unorm | Format::Depth32Float | Format::Depth24PlusStencil8
        )
    }

    pub fn has_stencil(self) -> bool {
        self == Format::Depth24PlusStencil8
    }

    pub fn is_srgb(self) -> bool {
        matches!(
            self,
            Format::Rgba8UnormSrgb
                | Format::Bgra8UnormSrgb
                | Format::Bc1RgbaUnormSrgb
                | Format::Bc3RgbaUnormSrgb
                | Format::Bc7RgbaUnormSrgb
                | Format::Etc2Rgb8UnormSrgb
                | Format::Etc2Rgba8UnormSrgb
        )
    }

    pub fn is_compressed(self) -> bool {
        self.block_dims().0 > 1
    }

    /// The compression feature the format needs, `None` for a format every device has.
    pub fn compression(self) -> Option<TextureCompression> {
        match self {
            Format::Bc1RgbaUnorm
            | Format::Bc1RgbaUnormSrgb
            | Format::Bc3RgbaUnorm
            | Format::Bc3RgbaUnormSrgb
            | Format::Bc4RUnorm
            | Format::Bc5RgUnorm
            | Format::Bc6hRgbUfloat
            | Format::Bc7RgbaUnorm
            | Format::Bc7RgbaUnormSrgb => Some(TextureCompression::Bc),
            Format::Etc2Rgb8Unorm
            | Format::Etc2Rgb8UnormSrgb
            | Format::Etc2Rgba8Unorm
            | Format::Etc2Rgba8UnormSrgb
            | Format::EacRg11Unorm => Some(TextureCompression::Etc2),
            _ => None,
        }
    }

    /// Texel block width, height and bytes: `(4, 4, 16)` for BC7, `(1, 1, 4)` for RGBA8.
    pub fn block_size(self) -> (u32, u32, u32) {
        let (w, h) = self.block_dims();
        (w, h, self.block_bytes())
    }

    fn block_dims(self) -> (u32, u32) {
        match self {
            Format::Bc1RgbaUnorm
            | Format::Bc1RgbaUnormSrgb
            | Format::Bc3RgbaUnorm
            | Format::Bc3RgbaUnormSrgb
            | Format::Bc4RUnorm
            | Format::Bc5RgUnorm
            | Format::Bc6hRgbUfloat
            | Format::Bc7RgbaUnorm
            | Format::Bc7RgbaUnormSrgb
            | Format::Etc2Rgb8Unorm
            | Format::Etc2Rgb8UnormSrgb
            | Format::Etc2Rgba8Unorm
            | Format::Etc2Rgba8UnormSrgb
            | Format::EacRg11Unorm => (4, 4),
            _ => (1, 1),
        }
    }

    /// Bytes per texel block. Depth formats give the copyable depth aspect size.
    pub fn block_bytes(self) -> u32 {
        match self {
            Format::R8Unorm => 1,
            Format::Rg8Unorm | Format::R16Uint | Format::R16Float | Format::Depth16Unorm => 2,
            Format::Rgba8Unorm
            | Format::Rgba8UnormSrgb
            | Format::Bgra8Unorm
            | Format::Bgra8UnormSrgb
            | Format::Rg16Float
            | Format::R32Uint
            | Format::R32Float
            | Format::Rgb10a2Unorm
            | Format::Rg11b10Ufloat
            | Format::Rgb9e5Ufloat
            | Format::Depth32Float
            | Format::Depth24PlusStencil8 => 4,
            Format::Rgba16Float | Format::Rg32Uint | Format::Rg32Float => 8,
            Format::Rgba32Uint | Format::Rgba32Float => 16,
            Format::Bc1RgbaUnorm
            | Format::Bc1RgbaUnormSrgb
            | Format::Bc4RUnorm
            | Format::Etc2Rgb8Unorm
            | Format::Etc2Rgb8UnormSrgb => 8,
            Format::Bc3RgbaUnorm
            | Format::Bc3RgbaUnormSrgb
            | Format::Bc5RgUnorm
            | Format::Bc6hRgbUfloat
            | Format::Bc7RgbaUnorm
            | Format::Bc7RgbaUnormSrgb
            | Format::Etc2Rgba8Unorm
            | Format::Etc2Rgba8UnormSrgb
            | Format::EacRg11Unorm => 16,
        }
    }

    /// Colour channels per texel.
    pub fn channels(self) -> u32 {
        match self {
            Format::R8Unorm
            | Format::R16Uint
            | Format::R16Float
            | Format::R32Uint
            | Format::R32Float
            | Format::Depth16Unorm
            | Format::Depth32Float
            | Format::Depth24PlusStencil8
            | Format::Bc4RUnorm => 1,
            Format::Rg8Unorm
            | Format::Rg16Float
            | Format::Rg32Uint
            | Format::Rg32Float
            | Format::Bc5RgUnorm
            | Format::EacRg11Unorm => 2,
            Format::Rg11b10Ufloat
            | Format::Bc6hRgbUfloat
            | Format::Rgb9e5Ufloat
            | Format::Etc2Rgb8Unorm
            | Format::Etc2Rgb8UnormSrgb => 3,
            _ => 4,
        }
    }

    pub fn class(self) -> FormatClass {
        match self {
            Format::R8Unorm
            | Format::Rg8Unorm
            | Format::Rgba8Unorm
            | Format::Rgba8UnormSrgb
            | Format::Bgra8Unorm
            | Format::Bgra8UnormSrgb => FormatClass::Unorm8,
            Format::R16Float | Format::Rg16Float | Format::Rgba16Float => FormatClass::Float16,
            Format::R32Float | Format::Rg32Float | Format::Rgba32Float => FormatClass::Float32,
            Format::R16Uint | Format::R32Uint | Format::Rg32Uint | Format::Rgba32Uint => {
                FormatClass::Uint
            }
            Format::Rgb10a2Unorm | Format::Rg11b10Ufloat | Format::Rgb9e5Ufloat => {
                FormatClass::Packed
            }
            Format::Depth16Unorm | Format::Depth32Float | Format::Depth24PlusStencil8 => {
                FormatClass::Depth
            }
            _ => FormatClass::Compressed,
        }
    }

    /// Bytes for a `width`×`height` image of this format, tightly packed.
    pub fn image_bytes(self, width: u32, height: u32) -> u64 {
        let (bw, bh) = self.block_dims();
        u64::from(width.div_ceil(bw))
            * u64::from(height.div_ceil(bh))
            * u64::from(self.block_bytes())
    }

    /// True when a storage texture of this format can be read and written by compute shaders on
    /// every `wgpu` adapter.
    pub fn storage_capable(self) -> bool {
        matches!(
            self,
            Format::Rgba8Unorm
                | Format::Rgba16Float
                | Format::R32Uint
                | Format::Rg32Uint
                | Format::Rgba32Uint
                | Format::R32Float
                | Format::Rg32Float
                | Format::Rgba32Float
        )
    }
}

/// A texture description.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextureDesc {
    pub label: String,
    pub dimension: TextureDimension,
    /// Width, height and depth. For 2D arrays and cubes the depth is 1; use `array_layers`.
    pub extent: [u32; 3],
    pub mip_levels: u16,
    pub array_layers: u16,
    pub samples: u8,
    pub format: Format,
    pub usage: TextureUsage,
    pub sharing: SharingMode,
}

impl TextureDesc {
    /// How a whole texture is seen when it is bound without a view of its own.
    pub fn default_view_dimension(&self) -> ViewDimension {
        match self.dimension {
            TextureDimension::D1 => ViewDimension::D1,
            TextureDimension::D3 => ViewDimension::D3,
            TextureDimension::Cube if self.array_layers > 6 => ViewDimension::CubeArray,
            TextureDimension::Cube => ViewDimension::Cube,
            TextureDimension::D2 if self.array_layers > 1 => ViewDimension::D2Array,
            TextureDimension::D2 => ViewDimension::D2,
        }
    }

    /// A 2D texture with one mip and one layer.
    pub fn d2(
        label: impl Into<String>,
        width: u32,
        height: u32,
        format: Format,
        usage: TextureUsage,
    ) -> Self {
        Self {
            label: label.into(),
            dimension: TextureDimension::D2,
            extent: [width, height, 1],
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            format,
            usage,
            sharing: SharingMode::Exclusive,
        }
    }

    pub fn with_mips(mut self, mip_levels: u16) -> Self {
        self.mip_levels = mip_levels.max(1);
        self
    }

    pub fn with_layers(mut self, array_layers: u16) -> Self {
        self.array_layers = array_layers.max(1);
        self
    }

    /// Width and height of a mip level, at least 1.
    pub fn mip_extent(&self, mip: u32) -> [u32; 2] {
        [
            (self.extent[0] >> mip).max(1),
            (self.extent[1] >> mip).max(1),
        ]
    }

    /// Bytes this texture takes with all mips and layers.
    pub fn size_bytes(&self) -> u64 {
        let layers = u64::from(self.array_layers.max(1)) * u64::from(self.extent[2].max(1));
        let samples = u64::from(self.samples.max(1));
        let mut total = 0;
        for mip in 0..u32::from(self.mip_levels.max(1)) {
            let [w, h] = self.mip_extent(mip);
            total += self.format.image_bytes(w, h);
        }
        total * layers * samples
    }

    /// Number of mips in a full chain for this size.
    pub fn full_mip_count(width: u32, height: u32) -> u16 {
        (32 - width.max(height).max(1).leading_zeros()) as u16
    }
}

/// Which part of a texture a view sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum TextureAspect {
    #[default]
    All,
    DepthOnly,
    StencilOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum ViewDimension {
    D1,
    #[default]
    D2,
    D2Array,
    Cube,
    CubeArray,
    D3,
}

impl ViewDimension {
    pub(crate) fn to_wgpu(self) -> wgpu::TextureViewDimension {
        match self {
            ViewDimension::D1 => wgpu::TextureViewDimension::D1,
            ViewDimension::D2 => wgpu::TextureViewDimension::D2,
            ViewDimension::D2Array => wgpu::TextureViewDimension::D2Array,
            ViewDimension::Cube => wgpu::TextureViewDimension::Cube,
            ViewDimension::CubeArray => wgpu::TextureViewDimension::CubeArray,
            ViewDimension::D3 => wgpu::TextureViewDimension::D3,
        }
    }
}

/// A view of some mips and layers of a texture. `None` counts mean "to the end".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct TextureViewDesc {
    pub format: Option<Format>,
    pub dimension: Option<ViewDimension>,
    pub aspect: TextureAspect,
    pub base_mip: u32,
    pub mip_count: Option<u32>,
    pub base_layer: u32,
    pub layer_count: Option<u32>,
}

impl TextureViewDesc {
    /// One mip of one layer, for render targets and storage writes.
    pub fn single(mip: u32, layer: u32) -> Self {
        Self {
            base_mip: mip,
            mip_count: Some(1),
            base_layer: layer,
            layer_count: Some(1),
            dimension: Some(ViewDimension::D2),
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum FilterMode {
    #[default]
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AddressMode {
    #[default]
    ClampToEdge,
    Repeat,
    MirrorRepeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompareFunction {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

impl CompareFunction {
    pub(crate) fn to_wgpu(self) -> wgpu::CompareFunction {
        match self {
            CompareFunction::Never => wgpu::CompareFunction::Never,
            CompareFunction::Less => wgpu::CompareFunction::Less,
            CompareFunction::Equal => wgpu::CompareFunction::Equal,
            CompareFunction::LessEqual => wgpu::CompareFunction::LessEqual,
            CompareFunction::Greater => wgpu::CompareFunction::Greater,
            CompareFunction::NotEqual => wgpu::CompareFunction::NotEqual,
            CompareFunction::GreaterEqual => wgpu::CompareFunction::GreaterEqual,
            CompareFunction::Always => wgpu::CompareFunction::Always,
        }
    }
}

/// A sampler description.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct SamplerDesc {
    pub label: String,
    pub mag_filter: FilterMode,
    pub min_filter: FilterMode,
    pub mip_filter: FilterMode,
    pub address: AddressMode,
    /// 1 turns anisotropy off.
    pub anisotropy: u16,
    /// Set for depth comparison samplers (shadow maps).
    pub compare: Option<CompareFunction>,
}

impl SamplerDesc {
    pub fn linear(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mip_filter: FilterMode::Linear,
            anisotropy: 1,
            ..Self::default()
        }
    }

    pub fn nearest(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            anisotropy: 1,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IndexFormat {
    U16,
    U32,
}

impl IndexFormat {
    pub(crate) fn to_wgpu(self) -> wgpu::IndexFormat {
        match self {
            IndexFormat::U16 => wgpu::IndexFormat::Uint16,
            IndexFormat::U32 => wgpu::IndexFormat::Uint32,
        }
    }
}

/// What a render pass does with an attachment's old contents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoadOp<T> {
    Load,
    Clear(T),
    /// Contents are undefined; the pass overwrites every texel.
    DontCare,
}

/// Whether a render pass keeps what it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StoreOp {
    Store,
    Discard,
}

impl StoreOp {
    pub(crate) fn to_wgpu(self) -> wgpu::StoreOp {
        match self {
            StoreOp::Store => wgpu::StoreOp::Store,
            StoreOp::Discard => wgpu::StoreOp::Discard,
        }
    }
}

/// Converts IEEE half-precision bits to `f32`.
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let mantissa = f32::from(bits & 0x3ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 => {
            if mantissa == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// An unsigned small float, as `Rg11b10Ufloat` packs its channels: a 5-bit exponent (bias 15,
/// as a half float's) over `mantissa_bits` (6 for red and green, 5 for blue), no sign.
pub fn ufloat_to_f32(bits: u32, mantissa_bits: u32) -> f32 {
    let mantissa = bits & ((1 << mantissa_bits) - 1);
    let exponent = (bits >> mantissa_bits) & 0x1f;
    let scale = (1u32 << mantissa_bits) as f32;
    // 2^(e - 15) for a normal exponent, built exactly from its bits.
    let pow2 = |e: i32| f32::from_bits(((e + 127) as u32) << 23);
    match exponent {
        0 => mantissa as f32 / scale * pow2(-14),
        31 => {
            if mantissa == 0 {
                f32::INFINITY
            } else {
                f32::NAN
            }
        }
        _ => (1.0 + mantissa as f32 / scale) * pow2(exponent as i32 - 15),
    }
}

/// Converts `f32` to IEEE half-precision bits, rounding to nearest.
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    if value.is_nan() {
        return sign | 0x7e00;
    }
    let abs = value.abs();
    if abs >= 65520.0 {
        return sign | 0x7c00;
    }
    if abs < 2f32.powi(-24) * 0.5 {
        return sign;
    }
    if abs < 2f32.powi(-14) {
        let mantissa = (abs / 2f32.powi(-24)).round() as u16;
        return sign | mantissa;
    }
    let exponent = abs.log2().floor() as i32;
    let mut exponent = exponent.clamp(-14, 15);
    let mut mantissa = ((abs / 2f32.powi(exponent) - 1.0) * 1024.0).round() as u32;
    if mantissa >= 1024 {
        mantissa = 0;
        exponent += 1;
    }
    if exponent > 15 {
        return sign | 0x7c00;
    }
    sign | (((exponent + 15) as u16) << 10) | mantissa as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// POST-23: `Rg11b10Ufloat` channels decode as small floats: 1.0, the smallest and largest
    /// normal values, a denormal, a step above 1 and infinity.
    #[test]
    fn ufloat_channels_decode() {
        assert_eq!(ufloat_to_f32(15 << 6, 6), 1.0);
        assert_eq!(ufloat_to_f32(15 << 5, 5), 1.0);
        assert_eq!(ufloat_to_f32((15 << 6) | 1, 6), 1.0 + 1.0 / 64.0);
        assert_eq!(ufloat_to_f32((15 << 5) | 1, 5), 1.0 + 1.0 / 32.0);
        assert_eq!(ufloat_to_f32(1 << 6, 6), 2f32.powi(-14));
        assert_eq!(ufloat_to_f32(1, 6), 2f32.powi(-14) / 64.0);
        assert_eq!(ufloat_to_f32((30 << 6) | 63, 6), 65024.0);
        assert_eq!(ufloat_to_f32((30 << 5) | 31, 5), 64512.0);
        assert_eq!(ufloat_to_f32(31 << 6, 6), f32::INFINITY);
        assert!(ufloat_to_f32((31 << 6) | 1, 6).is_nan());
        assert_eq!(ufloat_to_f32(0, 5), 0.0);
    }

    #[test]
    fn flags_combine_and_report_names() {
        let usage = BufferUsage::VERTEX | BufferUsage::COPY_DST;
        assert!(usage.contains(BufferUsage::VERTEX));
        assert!(!usage.contains(BufferUsage::INDEX));
        assert_eq!(usage.names(), vec!["VERTEX", "COPY_DST"]);
        assert_eq!(format!("{usage:?}"), "BufferUsage(VERTEX | COPY_DST)");
        assert!(TextureUsage::from_bits_truncate(u32::MAX).contains(TextureUsage::COPY_DST));
    }

    #[test]
    fn texture_sizes_count_mips_layers_and_blocks() {
        let desc =
            TextureDesc::d2("t", 4, 4, Format::Rgba8Unorm, TextureUsage::SAMPLED).with_mips(3);
        assert_eq!(desc.size_bytes(), 64 + 16 + 4);
        assert_eq!(TextureDesc::full_mip_count(1920, 1080), 11);
        assert_eq!(TextureDesc::full_mip_count(1, 1), 1);
        assert_eq!(Format::Bc7RgbaUnorm.image_bytes(5, 4), 32);
        assert_eq!(desc.mip_extent(5), [1, 1]);
    }

    #[test]
    fn half_floats_round_trip() {
        for value in [0.0f32, 1.0, -2.5, 0.333, 1024.0, 65504.0, 6.1e-5, 1.0e-6] {
            let back = f16_to_f32(f32_to_f16(value));
            assert!(
                (back - value).abs() <= value.abs() * 1.0e-3 + 1.0e-7,
                "{value} -> {back}"
            );
        }
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert!(f16_to_f32(f32_to_f16(1.0e6)).is_infinite());
    }
}
