//! Headless buffers, textures, and pipelines a plugin can create without a window.
//!
//! A thin layer over [`Device`] kept for older callers. Each returned value holds the real
//! RHI handle; the resources live until [`GpuResources`] destroys them or is dropped.

use crate::pipeline::{
    ColorTarget, GraphicsPipelineDesc, PipelineDesc, PipelineHandle, PipelineStatus, ShaderLibrary,
};
use crate::types::{BufferDesc, BufferUsage, Format, TextureDesc, TextureUsage};
use crate::{Buffer, Device, RhiError, Texture};

pub struct GpuResources {
    device: Device,
    shaders: ShaderLibrary,
}

pub struct GpuBuffer {
    pub label: String,
    pub size: u64,
    pub buffer: Buffer,
}

pub struct GpuTexture {
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub texture: Texture,
}

pub struct GpuPipeline {
    pub label: String,
    pub pipeline: PipelineHandle,
}

impl GpuResources {
    pub fn headless() -> Result<Self, RhiError> {
        Ok(Self::new(Device::headless()?))
    }

    pub fn new(device: Device) -> Self {
        Self {
            device,
            shaders: ShaderLibrary::new(),
        }
    }

    pub fn device(&self) -> &Device {
        &self.device
    }

    /// A storage buffer the CPU can upload to and copy from.
    pub fn create_buffer(&self, label: &str, size: u64) -> Result<GpuBuffer, RhiError> {
        let size = size.max(4);
        let buffer = self.device.create_buffer(&BufferDesc::new(
            label,
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))?;
        Ok(GpuBuffer {
            label: label.to_string(),
            size,
            buffer,
        })
    }

    /// An RGBA8 texture that shaders sample and the CPU uploads to.
    pub fn create_texture(
        &self,
        label: &str,
        width: u32,
        height: u32,
    ) -> Result<GpuTexture, RhiError> {
        let width = width.max(1);
        let height = height.max(1);
        let texture = self.device.create_texture(&TextureDesc::d2(
            label,
            width,
            height,
            Format::Rgba8Unorm,
            TextureUsage::COPY_DST | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        ))?;
        Ok(GpuTexture {
            label: label.to_string(),
            width,
            height,
            texture,
        })
    }

    /// A raster pipeline from WGSL with entry points `vs` and `fs`, drawing into RGBA8.
    pub fn create_pipeline(&self, label: &str, wgsl: &str) -> Result<GpuPipeline, RhiError> {
        let mut desc = GraphicsPipelineDesc::new(label, self.shaders.stage(wgsl, "vs"));
        desc.fragment = Some(self.shaders.stage(wgsl, "fs"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
        let cache = self.device.pipeline_cache();
        let pipeline = cache.get_or_create_blocking(&PipelineDesc::Graphics(desc), &self.shaders);
        // On a WebGPU page a new pipeline is `Pending` until a later poll reads its error
        // scopes (RHI-34); only `Failed` is an error here.
        match cache.status(pipeline) {
            PipelineStatus::Ready | PipelineStatus::Pending => Ok(GpuPipeline {
                label: label.to_string(),
                pipeline,
            }),
            _ => Err(RhiError::Pipeline(
                cache.error(pipeline).unwrap_or_else(|| label.to_string()),
            )),
        }
    }

    pub fn destroy_buffer(&self, buffer: GpuBuffer) {
        self.device.destroy_buffer(buffer.buffer);
    }

    pub fn destroy_texture(&self, texture: GpuTexture) {
        self.device.destroy_texture(texture.texture);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHADER: &str = r#"
@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 1.0, 1.0, 1.0);
}
"#;

    #[test]
    fn headless_buffer_texture_and_pipeline() {
        if let Some(gpu) = crate::Device::headless_for_test().map(GpuResources::new) {
            let buffer = gpu.create_buffer("bytes", 16).unwrap();
            assert_eq!(buffer.size, 16);
            assert!(gpu.device().buffer_desc(buffer.buffer).is_some());
            let texture = gpu.create_texture("color", 2, 2).unwrap();
            assert_eq!((texture.width, texture.height), (2, 2));
            assert!(gpu.device().texture_desc(texture.texture).is_some());
            let pipeline = gpu.create_pipeline("solid", SHADER).unwrap();
            assert_eq!(pipeline.label, "solid");
            assert!(gpu.create_pipeline("broken", "fn nope(").is_err());
            let report = gpu.device().memory_report();
            assert_eq!((report.buffers, report.textures), (1, 1));
        }
    }
}
