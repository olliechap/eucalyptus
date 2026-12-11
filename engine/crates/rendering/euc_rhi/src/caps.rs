//! Adapters and what a device can do.
//!
//! Engine features ask [`DeviceCaps`], never vendor ids. Player settings use [`crate::probe`] to
//! list the machine's adapters for their GPU probe.

/// Position of an adapter in [`crate::Instance::adapters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AdapterId(pub u32);

/// Who made the GPU, from its PCI vendor id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Arm,
    Qualcomm,
    /// A CPU rasteriser such as lavapipe or WARP.
    Software,
    Other(u32),
}

impl GpuVendor {
    pub fn from_pci(vendor: u32, device_type: DeviceType) -> Self {
        if device_type == DeviceType::Cpu {
            return GpuVendor::Software;
        }
        match vendor {
            0x10de => GpuVendor::Nvidia,
            0x1002 | 0x1022 => GpuVendor::Amd,
            0x8086 => GpuVendor::Intel,
            0x106b => GpuVendor::Apple,
            0x13b5 => GpuVendor::Arm,
            0x5143 => GpuVendor::Qualcomm,
            0x10005 => GpuVendor::Software,
            other => GpuVendor::Other(other),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            GpuVendor::Nvidia => "nvidia",
            GpuVendor::Amd => "amd",
            GpuVendor::Intel => "intel",
            GpuVendor::Apple => "apple",
            GpuVendor::Arm => "arm",
            GpuVendor::Qualcomm => "qualcomm",
            GpuVendor::Software => "software",
            GpuVendor::Other(_) => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceType {
    Discrete,
    Integrated,
    Virtual,
    Cpu,
    Other,
}

impl DeviceType {
    pub(crate) fn from_wgpu(ty: wgpu::DeviceType) -> Self {
        match ty {
            wgpu::DeviceType::DiscreteGpu => DeviceType::Discrete,
            wgpu::DeviceType::IntegratedGpu => DeviceType::Integrated,
            wgpu::DeviceType::VirtualGpu => DeviceType::Virtual,
            wgpu::DeviceType::Cpu => DeviceType::Cpu,
            wgpu::DeviceType::Other => DeviceType::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            DeviceType::Discrete => "discrete",
            DeviceType::Integrated => "integrated",
            DeviceType::Virtual => "virtual",
            DeviceType::Cpu => "cpu",
            DeviceType::Other => "other",
        }
    }
}

/// The native API under `wgpu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackendKind {
    Vulkan,
    Dx12,
    Metal,
    Gl,
    WebGpu,
    Noop,
}

impl BackendKind {
    pub(crate) fn from_wgpu(backend: wgpu::Backend) -> Self {
        match backend {
            wgpu::Backend::Vulkan => BackendKind::Vulkan,
            wgpu::Backend::Dx12 => BackendKind::Dx12,
            wgpu::Backend::Metal => BackendKind::Metal,
            wgpu::Backend::Gl => BackendKind::Gl,
            wgpu::Backend::BrowserWebGpu => BackendKind::WebGpu,
            _ => BackendKind::Noop,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Vulkan => "vulkan",
            BackendKind::Dx12 => "d3d12",
            BackendKind::Metal => "metal",
            BackendKind::Gl => "gl",
            BackendKind::WebGpu => "webgpu",
            BackendKind::Noop => "noop",
        }
    }
}

/// Spec feature tiers. T0: compute and bindless sampled textures. T1 adds mesh shaders, 64-bit
/// atomics and ray query. T2 adds ray-tracing pipelines and work graphs. The `wgpu` backend turns
/// mesh shaders and ray tracing off, so it reports T0 at most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FeatureTier {
    T0,
    T1,
    T2,
}

/// Which low-latency provider a device would use. `wgpu` exposes no vendor SDK, so it is always
/// the vendor-neutral fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LatencyBackend {
    Reflex,
    AntiLag2,
    XeLL,
    Fallback,
}

/// What a created device (or an adapter, before one is created) can do.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceCaps {
    pub tier: FeatureTier,
    /// False on `wgpu`: geometry uses compute plus indirect draws.
    pub mesh_shaders: bool,
    /// False on `wgpu`: lighting uses screen-space methods and probes.
    pub ray_query: bool,
    pub ray_pipelines: bool,
    /// False on `wgpu`: one queue; async compute passes run on it in order.
    pub async_compute: bool,
    pub atomics_64: bool,
    /// Texture slots in one bindless array, or 0 without bindless.
    pub max_bindless_resources: u32,
    /// Nanoseconds per timestamp tick, or 0 without timestamps.
    pub timestamp_period_ns: f32,
    pub low_latency: LatencyBackend,
    /// Compute shaders and storage buffers.
    pub compute: bool,
    /// Sampled-texture binding arrays with non-uniform indexing and partial binding.
    pub bindless: bool,
    /// Timestamps at the start and end of passes.
    pub timestamps: bool,
    /// Timestamps anywhere in an encoder.
    pub timestamps_in_encoders: bool,
    /// Indirect draws may set `first_instance`; GPU-driven draws need it.
    pub indirect_first_instance: bool,
    /// Indirect draws whose count comes from a GPU buffer.
    pub multi_draw_indirect_count: bool,
    /// Push-constant bytes per pipeline, 0 when unsupported.
    pub push_constant_bytes: u32,
    /// Line polygon mode, used by wireframe debug views.
    pub wireframe: bool,
    pub texture_compression_bc: bool,
    /// ETC2 and EAC formats (`texture-compression-etc2`; APIPE-50b).
    pub texture_compression_etc2: bool,
    /// ASTC LDR formats (`texture-compression-astc`). Reported only: no format uses it yet,
    /// and the web page logs it beside the other two when it picks a package.
    pub texture_compression_astc: bool,
    pub float32_filterable: bool,
    /// `Rg11b10Ufloat` can be a colour target. Optional on WebGPU; post keeps its TAA colour
    /// history in it where it can, and in `Rgba16Float` where it cannot (POST-23).
    pub rg11b10_renderable: bool,
    /// Shaders can read a depth texture's texels (`textureLoad` from `texture_depth_2d`).
    /// False on GL: naga's GLSL output cannot express it, so a pipeline that does fails to
    /// compile on WebGL2. World-anchored UI is then not hidden by the scene (RHI-34).
    pub shader_depth_loads: bool,
    pub max_texture_dimension_2d: u32,
    pub max_color_attachments: u32,
    pub max_storage_buffers_per_stage: u32,
    /// Largest range of a storage buffer one binding can see, in bytes. The WebGPU default is
    /// 128 MiB; desktop drivers usually allow far more.
    pub max_storage_buffer_binding_size: u64,
    pub max_buffer_size: u64,
}

impl DeviceCaps {
    /// Whether the device creates and samples `format`: its compression family's flag, or
    /// true for a format every device has.
    pub fn supports(&self, format: crate::Format) -> bool {
        match format.compression() {
            None => true,
            Some(crate::TextureCompression::Bc) => self.texture_compression_bc,
            Some(crate::TextureCompression::Etc2) => self.texture_compression_etc2,
        }
    }

    /// True when culling can run on the GPU and drive indirect draws.
    pub fn gpu_driven(&self) -> bool {
        self.compute && self.indirect_first_instance
    }

    pub(crate) fn from_wgpu(
        features: wgpu::Features,
        limits: &wgpu::Limits,
        downlevel: &wgpu::DownlevelCapabilities,
        timestamp_period_ns: f32,
        backend: wgpu::Backend,
    ) -> Self {
        let has = |feature| features.contains(feature);
        let compute = downlevel
            .flags
            .contains(wgpu::DownlevelFlags::COMPUTE_SHADERS);
        let bindless = has(wgpu::Features::TEXTURE_BINDING_ARRAY)
            && has(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY)
            && has(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);
        let timestamps = has(wgpu::Features::TIMESTAMP_QUERY);
        Self {
            tier: FeatureTier::T0,
            mesh_shaders: false,
            ray_query: false,
            ray_pipelines: false,
            async_compute: false,
            atomics_64: has(wgpu::Features::SHADER_INT64_ATOMIC_MIN_MAX),
            max_bindless_resources: if bindless {
                limits
                    .max_binding_array_elements_per_shader_stage
                    .min(crate::binding::MAX_BINDLESS_TEXTURES)
            } else {
                0
            },
            timestamp_period_ns: if timestamps { timestamp_period_ns } else { 0.0 },
            low_latency: LatencyBackend::Fallback,
            compute,
            bindless,
            timestamps,
            timestamps_in_encoders: timestamps
                && has(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
            indirect_first_instance: has(wgpu::Features::INDIRECT_FIRST_INSTANCE)
                && downlevel
                    .flags
                    .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION),
            multi_draw_indirect_count: has(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT),
            push_constant_bytes: if has(wgpu::Features::IMMEDIATES) {
                limits
                    .max_immediate_size
                    .min(crate::command::MAX_PUSH_CONSTANT_BYTES)
            } else {
                0
            },
            wireframe: has(wgpu::Features::POLYGON_MODE_LINE),
            texture_compression_bc: has(wgpu::Features::TEXTURE_COMPRESSION_BC),
            texture_compression_etc2: has(wgpu::Features::TEXTURE_COMPRESSION_ETC2),
            texture_compression_astc: has(wgpu::Features::TEXTURE_COMPRESSION_ASTC),
            float32_filterable: has(wgpu::Features::FLOAT32_FILTERABLE),
            rg11b10_renderable: has(wgpu::Features::RG11B10UFLOAT_RENDERABLE),
            shader_depth_loads: backend != wgpu::Backend::Gl,
            max_texture_dimension_2d: limits.max_texture_dimension_2d,
            max_color_attachments: limits.max_color_attachments,
            max_storage_buffers_per_stage: limits.max_storage_buffers_per_shader_stage,
            max_storage_buffer_binding_size: if compute {
                limits.max_storage_buffer_binding_size
            } else {
                0
            },
            max_buffer_size: limits.max_buffer_size,
        }
    }

    /// The capability report as JSON, for crash reports, telemetry and agents.
    pub fn to_json(&self) -> String {
        let mut out = Json::object();
        out.text("tier", &format!("{:?}", self.tier));
        out.flag("mesh_shaders", self.mesh_shaders);
        out.flag("ray_query", self.ray_query);
        out.flag("ray_pipelines", self.ray_pipelines);
        out.flag("async_compute", self.async_compute);
        out.flag("atomics_64", self.atomics_64);
        out.number("max_bindless_resources", self.max_bindless_resources as f64);
        out.number("timestamp_period_ns", f64::from(self.timestamp_period_ns));
        out.text("low_latency", &format!("{:?}", self.low_latency));
        out.flag("compute", self.compute);
        out.flag("bindless", self.bindless);
        out.flag("timestamps", self.timestamps);
        out.flag("timestamps_in_encoders", self.timestamps_in_encoders);
        out.flag("indirect_first_instance", self.indirect_first_instance);
        out.flag("multi_draw_indirect_count", self.multi_draw_indirect_count);
        out.number("push_constant_bytes", self.push_constant_bytes as f64);
        out.flag("wireframe", self.wireframe);
        out.flag("texture_compression_bc", self.texture_compression_bc);
        out.flag("texture_compression_etc2", self.texture_compression_etc2);
        out.flag("texture_compression_astc", self.texture_compression_astc);
        out.flag("float32_filterable", self.float32_filterable);
        out.flag("rg11b10_renderable", self.rg11b10_renderable);
        out.flag("shader_depth_loads", self.shader_depth_loads);
        out.number(
            "max_texture_dimension_2d",
            self.max_texture_dimension_2d as f64,
        );
        out.number("max_color_attachments", self.max_color_attachments as f64);
        out.number(
            "max_storage_buffers_per_stage",
            self.max_storage_buffers_per_stage as f64,
        );
        out.number(
            "max_storage_buffer_binding_size",
            self.max_storage_buffer_binding_size as f64,
        );
        out.number("max_buffer_size", self.max_buffer_size as f64);
        out.finish()
    }
}

/// One adapter: what it is, and what a device on it can do.
#[derive(Clone, Debug, PartialEq)]
pub struct AdapterInfo {
    pub id: AdapterId,
    pub name: String,
    pub vendor: GpuVendor,
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_type: DeviceType,
    pub backend: BackendKind,
    pub driver_version: String,
    /// 0 when the backend does not say.
    pub dedicated_memory_bytes: u64,
    pub caps: DeviceCaps,
}

impl AdapterInfo {
    pub(crate) fn from_wgpu(id: AdapterId, adapter: &wgpu::Adapter) -> Self {
        let info = adapter.get_info();
        let device_type = DeviceType::from_wgpu(info.device_type);
        let driver_version = if info.driver_info.is_empty() {
            info.driver.clone()
        } else {
            format!("{} {}", info.driver, info.driver_info)
        };
        Self {
            id,
            name: info.name.clone(),
            vendor: GpuVendor::from_pci(info.vendor, device_type),
            vendor_id: info.vendor,
            device_id: info.device,
            device_type,
            backend: BackendKind::from_wgpu(info.backend),
            driver_version,
            dedicated_memory_bytes: 0,
            caps: DeviceCaps::from_wgpu(
                adapter.features(),
                &adapter.limits(),
                &adapter.get_downlevel_capabilities(),
                0.0,
                info.backend,
            ),
        }
    }

    /// True for CPU rasterisers such as lavapipe.
    pub fn is_software(&self) -> bool {
        self.device_type == DeviceType::Cpu || self.vendor == GpuVendor::Software
    }

    /// The adapter and its caps as JSON.
    pub fn to_json(&self) -> String {
        let mut out = Json::object();
        out.number("id", self.id.0 as f64);
        out.text("name", &self.name);
        out.text("vendor", self.vendor.name());
        out.number("vendor_id", self.vendor_id as f64);
        out.number("device_id", self.device_id as f64);
        out.text("device_type", self.device_type.name());
        out.text("backend", self.backend.name());
        out.text("driver_version", &self.driver_version);
        out.number("dedicated_memory_bytes", self.dedicated_memory_bytes as f64);
        out.raw("caps", &self.caps.to_json());
        out.finish()
    }
}

/// A tiny JSON object writer, enough for flat reports.
pub(crate) struct Json {
    text: String,
    first: bool,
}

impl Json {
    pub(crate) fn object() -> Self {
        Self {
            text: "{".into(),
            first: true,
        }
    }

    fn key(&mut self, key: &str) {
        if !self.first {
            self.text.push(',');
        }
        self.first = false;
        self.text.push_str(&quote(key));
        self.text.push(':');
    }

    pub(crate) fn text(&mut self, key: &str, value: &str) {
        self.key(key);
        self.text.push_str(&quote(value));
    }

    pub(crate) fn number(&mut self, key: &str, value: f64) {
        self.key(key);
        if value.is_finite() {
            if value.fract() == 0.0 && value.abs() < 9.0e15 {
                self.text.push_str(&format!("{}", value as i64));
            } else {
                self.text.push_str(&format!("{value}"));
            }
        } else {
            self.text.push_str("null");
        }
    }

    pub(crate) fn flag(&mut self, key: &str, value: bool) {
        self.key(key);
        self.text.push_str(if value { "true" } else { "false" });
    }

    pub(crate) fn raw(&mut self, key: &str, json: &str) {
        self.key(key);
        self.text.push_str(json);
    }

    pub(crate) fn finish(mut self) -> String {
        self.text.push('}');
        self.text
    }
}

/// `value` as a JSON string literal.
pub fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendors_come_from_pci_ids_and_cpu_adapters_are_software() {
        assert_eq!(
            GpuVendor::from_pci(0x10de, DeviceType::Discrete),
            GpuVendor::Nvidia
        );
        assert_eq!(
            GpuVendor::from_pci(0x10de, DeviceType::Cpu),
            GpuVendor::Software
        );
        assert_eq!(
            GpuVendor::from_pci(0x10005, DeviceType::Other),
            GpuVendor::Software
        );
        assert_eq!(
            GpuVendor::from_pci(7, DeviceType::Integrated),
            GpuVendor::Other(7)
        );
    }

    #[test]
    fn json_escapes_text() {
        assert_eq!(quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        let mut json = Json::object();
        json.text("name", "lavapipe");
        json.number("n", 3.0);
        json.number("x", 0.5);
        json.flag("ok", true);
        assert_eq!(
            json.finish(),
            r#"{"name":"lavapipe","n":3,"x":0.5,"ok":true}"#
        );
    }
}
