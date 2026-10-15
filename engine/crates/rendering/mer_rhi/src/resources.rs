//! Headless buffers, textures, and pipelines a plugin can create without a window.

use super::sprites::headless_device;
use super::RhiError;

pub struct GpuResources {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

pub struct GpuBuffer {
    pub label: String,
    pub size: u64,
}

pub struct GpuTexture {
    pub label: String,
    pub width: u32,
    pub height: u32,
}

pub struct GpuPipeline {
    pub label: String,
}

impl GpuResources {
    pub fn headless() -> Result<Self, RhiError> {
        let (device, queue) = headless_device()?;
        Ok(Self { device, queue })
    }

    pub fn create_buffer(&self, label: &str, size: u64) -> Result<GpuBuffer, RhiError> {
        let size = size.max(4);
        let _buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let _ = &self.queue;
        Ok(GpuBuffer {
            label: label.to_string(),
            size,
        })
    }

    pub fn create_texture(
        &self,
        label: &str,
        width: u32,
        height: u32,
    ) -> Result<GpuTexture, RhiError> {
        let width = width.max(1);
        let height = height.max(1);
        let _texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Ok(GpuTexture {
            label: label.to_string(),
            width,
            height,
        })
    }

    pub fn create_pipeline(&self, label: &str, wgsl: &str) -> Result<GpuPipeline, RhiError> {
        let shader = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(wgsl)),
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[],
                immediate_size: 0,
            });
        let _pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        Ok(GpuPipeline {
            label: label.to_string(),
        })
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
        match GpuResources::headless() {
            Ok(gpu) => {
                let buffer = gpu.create_buffer("bytes", 16).unwrap();
                assert_eq!(buffer.size, 16);
                let texture = gpu.create_texture("color", 2, 2).unwrap();
                assert_eq!((texture.width, texture.height), (2, 2));
                let pipeline = gpu.create_pipeline("solid", SHADER).unwrap();
                assert_eq!(pipeline.label, "solid");
            }
            Err(crate::RhiError::NoAdapter) => {}
            Err(err) => panic!("adapter: {err}"),
        }
    }
}
