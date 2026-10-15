//! Phase 1 slice of `mer_renderer`: a 2D camera and a sprite batch.
//!
//! The batch becomes a [`mer_rhi::SpriteDraw`] on the existing `wgpu` device.
//! The render graph, text, and post passes are still to do.

#![forbid(unsafe_code)]

use mer_materials::SPRITE_WGSL;
use mer_math::Vec2;
use mer_rhi::{SpriteDraw, SpriteVertex};

#[derive(Clone, Copy, Debug)]
pub struct Camera2d {
    pub center: Vec2,
    pub height: f32,
    pub viewport: (u32, u32),
}

impl Camera2d {
    pub fn world_to_ndc(self, point: Vec2) -> Vec2 {
        let aspect = self.viewport.0.max(1) as f32 / self.viewport.1.max(1) as f32;
        let half_h = self.height.max(f32::EPSILON) * 0.5;
        let half_w = half_h * aspect;
        Vec2::new(
            (point.x - self.center.x) / half_w,
            (point.y - self.center.y) / half_h,
        )
    }
}

#[derive(Clone, Debug)]
pub struct Sprite {
    pub pos: Vec2,
    pub size: Vec2,
    pub uv: [f32; 4],
    pub color: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct SpriteBatch {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub sprites: Vec<Sprite>,
}

impl SpriteBatch {
    pub fn to_draw(&self, camera: Camera2d) -> SpriteDraw {
        let mut vertices = Vec::with_capacity(self.sprites.len() * 6);
        for sprite in &self.sprites {
            let half = sprite.size * 0.5;
            let corners = [
                Vec2::new(sprite.pos.x - half.x, sprite.pos.y - half.y),
                Vec2::new(sprite.pos.x + half.x, sprite.pos.y - half.y),
                Vec2::new(sprite.pos.x + half.x, sprite.pos.y + half.y),
                Vec2::new(sprite.pos.x - half.x, sprite.pos.y + half.y),
            ];
            let uvs = [
                [sprite.uv[0], sprite.uv[3]],
                [sprite.uv[2], sprite.uv[3]],
                [sprite.uv[2], sprite.uv[1]],
                [sprite.uv[0], sprite.uv[1]],
            ];
            let ndc: Vec<Vec2> = corners
                .into_iter()
                .map(|corner| camera.world_to_ndc(corner))
                .collect();
            let tri = [0, 1, 2, 0, 2, 3];
            for index in tri {
                vertices.push(SpriteVertex {
                    pos: [ndc[index].x, ndc[index].y],
                    uv: uvs[index],
                    color: sprite.color,
                });
            }
        }
        SpriteDraw {
            width: self.width,
            height: self.height,
            rgba: self.rgba.clone(),
            vertices,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphPass {
    Sprite,
    Text,
    Post,
    Geometry,
    Lighting,
}

#[derive(Clone, Debug)]
pub struct RenderGraph {
    passes: Vec<GraphPass>,
}

impl RenderGraph {
    pub fn standard_2d() -> Self {
        Self {
            passes: vec![GraphPass::Sprite, GraphPass::Text, GraphPass::Post],
        }
    }

    pub fn deferred() -> Self {
        Self {
            passes: vec![GraphPass::Geometry, GraphPass::Lighting, GraphPass::Post],
        }
    }

    pub fn passes(&self) -> &[GraphPass] {
        &self.passes
    }

    pub fn sprite_shader(&self) -> &'static str {
        SPRITE_WGSL
    }

    pub fn run_post(&self, pixels: &mut [u8], width: u32, height: u32) {
        if self.passes.contains(&GraphPass::Post) {
            mer_post::glow(pixels, width, height, 1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Transient {
    pub name: &'static str,
    pub bytes: u64,
    pub first_pass: u32,
    pub last_pass: u32,
}

/// Assigns a slot to each transient. Ranges that do not overlap share a slot.
pub fn alias_slots(resources: &[Transient]) -> Vec<u32> {
    let mut slots: Vec<(u32, u32, u32)> = Vec::new();
    let mut assigned = Vec::with_capacity(resources.len());
    for resource in resources {
        let slot = slots.iter().position(|(_, first, last)| {
            resource.last_pass < *first || resource.first_pass > *last
        });
        let index = match slot {
            Some(index) => {
                let entry = &mut slots[index];
                entry.1 = entry.1.min(resource.first_pass);
                entry.2 = entry.2.max(resource.last_pass);
                index as u32
            }
            None => {
                let index = slots.len() as u32;
                slots.push((index, resource.first_pass, resource.last_pass));
                index
            }
        };
        assigned.push(index);
    }
    assigned
}

pub fn layout_text(text: &str, origin: Vec2, scale: f32) -> Vec<Sprite> {
    text.chars()
        .enumerate()
        .map(|(index, _)| Sprite {
            pos: Vec2::new(origin.x + index as f32 * scale, origin.y),
            size: Vec2::new(scale, scale),
            uv: [0.0, 0.0, 1.0, 1.0],
            color: [1.0, 1.0, 1.0, 1.0],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_maps_the_center_and_a_full_frame_sprite_covers_ndc() {
        let camera = Camera2d {
            center: Vec2::ZERO,
            height: 2.0,
            viewport: (2, 2),
        };
        let origin = camera.world_to_ndc(Vec2::ZERO);
        assert!(origin.x.abs() < 1e-5 && origin.y.abs() < 1e-5);
        let batch = SpriteBatch {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 255, 255],
            sprites: vec![Sprite {
                pos: Vec2::ZERO,
                size: Vec2::new(2.0, 2.0),
                uv: [0.0, 0.0, 1.0, 1.0],
                color: [1.0, 1.0, 1.0, 1.0],
            }],
        };
        let draw = batch.to_draw(camera);
        assert_eq!(draw.vertices.len(), 6);
        assert!(draw
            .vertices
            .iter()
            .all(|vertex| vertex.pos[0].abs() <= 1.0 + 1e-4));
        match mer_rhi::render_sprites_offscreen(&draw, 4, 4) {
            Ok(pixels) => assert_eq!(&pixels[0..4], &[255, 255, 255, 255]),
            Err(mer_rhi::RhiError::NoAdapter) => {}
            Err(err) => panic!("sprite pass: {err}"),
        }
    }

    #[test]
    fn graph_orders_text_and_aliases_transients() {
        let graph = RenderGraph::standard_2d();
        assert_eq!(
            graph.passes(),
            &[GraphPass::Sprite, GraphPass::Text, GraphPass::Post]
        );
        assert!(graph.sprite_shader().contains("fn vs"));
        let quads = layout_text("ab", Vec2::ZERO, 8.0);
        assert_eq!(quads.len(), 2);
        assert!((quads[1].pos.x - 8.0).abs() < 1e-4);
        let mut pixels = vec![0, 0, 0, 255, 255, 0, 0, 255];
        graph.run_post(&mut pixels, 2, 1);
        assert!(pixels[0] > 0);
        let slots = alias_slots(&[
            Transient {
                name: "a",
                bytes: 4,
                first_pass: 0,
                last_pass: 1,
            },
            Transient {
                name: "b",
                bytes: 4,
                first_pass: 2,
                last_pass: 3,
            },
            Transient {
                name: "c",
                bytes: 4,
                first_pass: 1,
                last_pass: 2,
            },
        ]);
        assert_eq!(slots[0], slots[1]);
        assert_ne!(slots[0], slots[2]);
        assert!(RenderGraph::deferred()
            .passes()
            .contains(&GraphPass::Lighting));
    }
}
