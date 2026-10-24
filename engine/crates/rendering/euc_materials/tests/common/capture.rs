//! `GBufferCapture`: copies the G-buffer's colour targets and the visibility ids into
//! persistent textures at `PostOpaque` and reads them back, as `euc_lighting`'s
//! `request_capture` does. With [`GBufferCapture::with_hdr`] it also copies `scene.hdr`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_renderer::deferred::SCENE_HDR;
use euc_renderer::{
    BuildContext, GraphTextureDesc, InsertionPoint, PassKind, RenderFeature, RenderGraph,
    ResourceUse, TextureRead, UseKind, View, ViewKind, GBUFFER_ALBEDO, GBUFFER_EMISSIVE,
    GBUFFER_IDS, GBUFFER_MOTION, GBUFFER_NORMAL, VIS_IDS,
};
use euc_rhi::{Device, Texture, TextureData, TextureDesc, TextureRegion, TextureUsage};

/// What is captured, in this order.
pub const CAPTURED: [&str; 6] = [
    GBUFFER_ALBEDO,
    GBUFFER_NORMAL,
    GBUFFER_EMISSIVE,
    GBUFFER_MOTION,
    GBUFFER_IDS,
    VIS_IDS,
];

type Captures = Arc<Mutex<BTreeMap<&'static str, (Texture, GraphTextureDesc)>>>;

#[derive(Clone, Default)]
pub struct GBufferCapture {
    captures: Captures,
    hdr: bool,
}

/// One frame's G-buffer, read back.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Stored sRGB8 RGBA bytes; alpha is the material occlusion.
    pub albedo: Vec<[u8; 4]>,
    /// Octahedral normal xy, roughness, metallic.
    pub normal: Vec<[f32; 4]>,
    pub emissive: Vec<[f32; 4]>,
    pub motion: Vec<[f32; 2]>,
    /// `(slot + 1) | lod << 28`, 0 where nothing was drawn.
    pub ids: Vec<u32>,
    /// The visibility ids, 0 where empty or not produced.
    pub vis: Vec<u32>,
    /// `scene.hdr`, with [`GBufferCapture::with_hdr`]; empty without.
    pub hdr: Vec<[f32; 4]>,
}

impl Frame {
    pub fn len(&self) -> usize {
        (self.width * self.height) as usize
    }

    /// The instance slot at pixel `i`, when one was drawn.
    pub fn slot(&self, i: usize) -> Option<u32> {
        let id = self.ids[i] & 0x0fff_ffff;
        (id != 0).then(|| id - 1)
    }
}

fn words(data: &TextureData) -> Vec<u32> {
    data.bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

impl GBufferCapture {
    pub const NAME: &'static str = "test.gbuffer_capture";

    pub fn new() -> Self {
        Self::default()
    }

    /// Also captures `scene.hdr` at `PostOpaque`.
    pub fn with_hdr(mut self) -> Self {
        self.hdr = true;
        self
    }

    fn names(&self) -> Vec<&'static str> {
        let mut names = CAPTURED.to_vec();
        if self.hdr {
            names.push(SCENE_HDR);
        }
        names
    }

    pub fn read(&self, device: &Device) -> Frame {
        let captures = self.captures.lock().unwrap();
        let read = |name: &str| {
            let (texture, _) = captures[name];
            device.read_texture(texture, 0, 0).expect("readback")
        };
        let albedo = read(GBUFFER_ALBEDO);
        let (width, height) = (albedo.width, albedo.height);
        let floats = |name: &str| read(name).to_f32().expect("float texels");
        Frame {
            width,
            height,
            albedo: albedo.bytes.as_chunks::<4>().0.to_vec(),
            normal: floats(GBUFFER_NORMAL),
            emissive: floats(GBUFFER_EMISSIVE),
            motion: floats(GBUFFER_MOTION)
                .into_iter()
                .map(|v| [v[0], v[1]])
                .collect(),
            ids: words(&read(GBUFFER_IDS)),
            vis: if captures.contains_key(VIS_IDS) {
                words(&read(VIS_IDS))
            } else {
                vec![0; (width * height) as usize]
            },
            hdr: if captures.contains_key(SCENE_HDR) {
                floats(SCENE_HDR)
            } else {
                Vec::new()
            },
        }
    }
}

impl RenderFeature for GBufferCapture {
    fn name(&self) -> &'static str {
        Self::NAME
    }

    fn uses(&self) -> Vec<ResourceUse> {
        self.names()
            .into_iter()
            .map(|name| ResourceUse::new(InsertionPoint::PostOpaque, name, UseKind::Read))
            .collect()
    }

    fn build(&mut self, view: &View, graph: &mut RenderGraph, ctx: &BuildContext<'_>) {
        if view.kind == ViewKind::Shadow {
            return;
        }
        let device = ctx.device;
        let mut targets = Vec::new();
        {
            let mut captures = self.captures.lock().unwrap();
            for name in self.names() {
                let Some(desc) = graph.texture(name).and_then(|t| graph.texture_desc(t)) else {
                    continue;
                };
                let texture = match captures.get(name).copied() {
                    Some((t, d)) if d == desc => t,
                    other => {
                        if let Some((t, _)) = other {
                            device.destroy_texture(t);
                        }
                        let t = device
                            .create_texture(&TextureDesc::d2(
                                format!("test.capture.{name}"),
                                desc.width,
                                desc.height,
                                desc.format,
                                TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
                            ))
                            .expect("capture texture");
                        captures.insert(name, (t, desc));
                        t
                    }
                };
                targets.push((name, texture, desc.width, desc.height));
            }
        }
        graph.add_pass(
            "test.capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                pass.side_effect();
                let copies: Vec<_> = targets
                    .into_iter()
                    .map(|(name, dst, w, h)| {
                        let src = pass
                            .texture(name)
                            .map(|t| pass.read_texture(t, TextureRead::Copy));
                        (src, dst, w, h)
                    })
                    .collect();
                Box::new(move |ctx| {
                    for (src, dst, w, h) in copies {
                        if let Some(src) = src.and_then(|t| ctx.texture(t)) {
                            let region = TextureRegion::full(w, h);
                            ctx.encoder.copy_texture(src, &region, dst, &region);
                        }
                    }
                })
            },
        );
    }
}
