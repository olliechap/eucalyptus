//! Helpers shared by the tests: a generated texture, its cook, the reference mips read back
//! out of the cooked pages, and page sources that deliver on a script.
#![allow(dead_code)]

use std::collections::BTreeMap;

use euc_io::IoPriority;
use euc_kernel::JobSystem;
use euc_renderer_vt::{
    cook_virtual_texture, PageArrival, PageKey, PageSource, VtCookDesc, VtIndex, VtLayout,
    VtPageFormat,
};

/// A texture with gradients, a checker and a hash, so every page and mip differs.
pub fn pattern(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let h = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) >> 7;
            let checker = if (x / 16 + y / 16) % 2 == 0 { 40 } else { 0 };
            out.push(((x * 255) / width.max(1)) as u8 ^ (h as u8 & 0x0f));
            out.push(((y * 255) / height.max(1)) as u8);
            out.push((checker + (h % 160)) as u8);
            out.push(255 - (h as u8 & 0x3f));
        }
    }
    out
}

pub fn cook(width: u32, height: u32, desc: &VtCookDesc) -> Vec<u8> {
    cook_virtual_texture(
        width,
        height,
        &pattern(width, height),
        desc,
        &JobSystem::new(2),
    )
    .expect("the pattern cooks")
}

/// A cooked page's bytes (with its border).
pub fn page<'a>(cooked: &'a [u8], index: &VtIndex, mip: u8, x: u32, y: u32) -> &'a [u8] {
    let (offset, len) = index.page_range(mip, x, y).expect("a page");
    &cooked[offset as usize..offset as usize + len as usize]
}

/// Every mip of a cooked texture as an image, put back together from its pages' insides.
pub fn reference_mips(cooked: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let index = VtIndex::decode(cooked).unwrap();
    let l = index.header.layout;
    let side = l.slot_texels() as usize;
    (0..l.mips())
        .map(|m| {
            let (w, h) = l.mip_size(m);
            let mut img = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let (px, py) = (x / l.page_texels, y / l.page_texels);
                    let bytes = page(cooked, &index, m, px, py);
                    let lx = (x % l.page_texels + l.border) as usize;
                    let ly = (y % l.page_texels + l.border) as usize;
                    let from = (ly * side + lx) * 4;
                    let to = ((y * w + x) * 4) as usize;
                    img[to..to + 4].copy_from_slice(&bytes[from..from + 4]);
                }
            }
            (w, h, img)
        })
        .collect()
}

/// A page source over one cooked texture per id that delivers each page `latency` frames
/// after it is asked for, in the order `order` gives (ascending key, or reversed).
pub struct ScriptedSource {
    pub cooked: BTreeMap<u32, (Vec<u8>, VtIndex)>,
    pub latency: u64,
    pub frame: u64,
    pub reverse: bool,
    pub fail: Vec<PageKey>,
    pub pending: BTreeMap<PageKey, u64>,
    pub asked: Vec<(PageKey, IoPriority, u32)>,
    pub cancelled: Vec<PageKey>,
    pub hold: bool,
}

impl ScriptedSource {
    pub fn new(latency: u64) -> Self {
        Self {
            cooked: BTreeMap::new(),
            latency,
            frame: 0,
            reverse: false,
            fail: Vec::new(),
            pending: BTreeMap::new(),
            asked: Vec::new(),
            cancelled: Vec::new(),
            hold: false,
        }
    }

    pub fn with(mut self, id: u32, cooked: Vec<u8>) -> Self {
        let index = VtIndex::decode(&cooked).unwrap();
        self.cooked.insert(id, (cooked, index));
        self
    }
}

impl PageSource for ScriptedSource {
    fn request(&mut self, key: PageKey, priority: IoPriority, deadline_frames: u32) {
        self.asked.push((key, priority, deadline_frames));
        self.pending.insert(key, self.frame + self.latency);
    }

    fn cancel(&mut self, key: PageKey) {
        self.pending.remove(&key);
        self.cancelled.push(key);
    }

    fn poll(&mut self, out: &mut Vec<PageArrival>) {
        if self.hold {
            return;
        }
        let mut due: Vec<PageKey> = self
            .pending
            .iter()
            .filter(|(_, at)| **at <= self.frame)
            .map(|(k, _)| *k)
            .collect();
        if self.reverse {
            due.reverse();
        }
        for key in due {
            self.pending.remove(&key);
            let bytes = if self.fail.contains(&key) {
                Err(euc_renderer_vt::VtError::Io("scripted failure".into()))
            } else {
                let (cooked, index) = &self.cooked[&key.vt.0];
                Ok(page(cooked, index, key.mip, key.x.into(), key.y.into()).to_vec())
            };
            out.push(PageArrival { key, bytes });
        }
    }
}

/// Default cook description with linear pages, so references compare exactly.
pub fn unorm() -> VtCookDesc {
    VtCookDesc {
        format: VtPageFormat::Rgba8Unorm,
        ..VtCookDesc::default()
    }
}

/// Feedback words asking for every page of `mip` of texture `vt` once.
pub fn ask_mip(layout: &VtLayout, vt: u32, mip: u8) -> Vec<u32> {
    let (px, py) = layout.pages(mip);
    let mut words = Vec::new();
    for y in 0..py {
        for x in 0..px {
            words.extend(euc_renderer_vt::pack_feedback(
                euc_renderer_vt::VirtualTextureId(vt),
                mip,
                x,
                y,
            ));
        }
    }
    words
}

/// A texture of smooth gradients and soft-edged discs (REND-40): what block formats are for,
/// unlike [`pattern`]'s hash noise.
pub fn smooth(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let (cx, cy) = ((u * 4.0).fract() - 0.5, (v * 4.0).fract() - 0.5);
            let disc = (1.0 - ((cx * cx + cy * cy).sqrt() * 2.5)).clamp(0.0, 1.0);
            out.push((u * 200.0 + disc * 55.0) as u8);
            out.push((v * 180.0 + 40.0) as u8);
            out.push((disc * 230.0 + 10.0) as u8);
            out.push((255.0 - u * v * 120.0) as u8);
        }
    }
    out
}

/// An HDR texture as half floats (REND-40): an exponential ramp from 1/64 to 1024 across, a
/// hue that turns down the side, and a soft highlight, with alpha 1.
pub fn hdr(width: u32, height: u32) -> Vec<u16> {
    let mut out = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let level = (u * 16.0 - 6.0).exp2();
            let (cx, cy) = (u - 0.6, v - 0.4);
            let glow = 40.0 * (-(cx * cx + cy * cy) * 60.0).exp();
            out.push(euc_asset_format::f32_to_f16(level * (0.2 + 0.8 * v) + glow));
            out.push(euc_asset_format::f32_to_f16(level * 0.6 + glow * 0.5));
            out.push(euc_asset_format::f32_to_f16(level * (1.0 - 0.8 * v)));
            out.push(euc_asset_format::f32_to_f16(1.0));
        }
    }
    out
}
