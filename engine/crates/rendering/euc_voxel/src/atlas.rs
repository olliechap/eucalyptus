//! Several images packed into one texture, so a map and its neighbours share one material.

use crate::{PixelImage, UvMap, VoxelError};

/// Pixels of each image's edge repeated around it, so nearest sampling that lands just outside a
/// rectangle (a wall's half-pixel offset, a mip or a rounding step) reads the image's own edge
/// rather than its neighbour.
pub const ATLAS_PADDING: u32 = 2;

/// The largest atlas side [`Atlas::pack`] makes: the WebGPU default for a 2D texture. A device
/// that allows more can pass its own limit to [`Atlas::pack_within`].
pub const DEFAULT_MAX_ATLAS_SIDE: u32 = 8192;

/// An RGBA8 texture holding several images, each padded by [`ATLAS_PADDING`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atlas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Each image's x, y, width and height in the atlas, in the order given, without padding.
    pub rects: Vec<[u32; 4]>,
}

impl Atlas {
    /// Packs `images` into an atlas no larger than [`DEFAULT_MAX_ATLAS_SIDE`] a side, with a
    /// [`UvMap`] per image that places a field covering that image in its rectangle.
    pub fn pack(images: &[PixelImage<'_>]) -> Result<(Atlas, Vec<UvMap>), VoxelError> {
        Self::pack_within(images, DEFAULT_MAX_ATLAS_SIDE)
    }

    /// As [`Atlas::pack`], with the device's largest texture side. Fails when the images do not
    /// fit in a square of that side.
    ///
    /// Images go onto shelves tallest first (ties in the order given), in the narrowest
    /// power-of-two width they fit, so the same images always give the same atlas.
    pub fn pack_within(
        images: &[PixelImage<'_>],
        max_side: u32,
    ) -> Result<(Atlas, Vec<UvMap>), VoxelError> {
        if images.is_empty() {
            return Err(VoxelError::Image(
                "an atlas needs at least one image".into(),
            ));
        }
        let pad = ATLAS_PADDING;
        let sizes: Vec<[u64; 2]> = images
            .iter()
            .map(|i| [u64::from(i.width + 2 * pad), u64::from(i.height + 2 * pad)])
            .collect();
        let mut order: Vec<usize> = (0..images.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(sizes[i][1]));
        let area: u64 = sizes.iter().map(|s| s[0] * s[1]).sum();
        let widest = sizes.iter().map(|s| s[0]).max().unwrap_or(1);
        let mut width = widest
            .max((area as f64).sqrt().ceil() as u64)
            .next_power_of_two();
        let max = u64::from(max_side);
        // Widen until the shelves are no taller than the atlas is wide, or the width is at
        // the limit.
        let (width, height, places) = loop {
            let (places, used) = shelves(&sizes, &order, width);
            let height = used.next_power_of_two();
            if width <= max && height <= max && (height <= width || width == max) {
                break (width, height, places);
            }
            if width >= max {
                return Err(VoxelError::Image(format!(
                    "{} images need more than a {max_side}x{max_side} atlas",
                    images.len()
                )));
            }
            width *= 2;
        };
        let (width, height) = (width as u32, height as u32);
        let mut rgba = vec![0u8; width as usize * height as usize * 4];
        let mut rects = Vec::with_capacity(images.len());
        let mut uvs = Vec::with_capacity(images.len());
        for (image, [px, py]) in images.iter().zip(&places) {
            let (x, y) = (*px as u32 + pad, *py as u32 + pad);
            write_padded(&mut rgba, width, [x, y], image);
            rects.push([x, y, image.width, image.height]);
            uvs.push(UvMap {
                texture: [width, height],
                origin: [x, y],
            });
        }
        Ok((
            Atlas {
                width,
                height,
                rgba,
                rects,
            },
            uvs,
        ))
    }

    /// Replaces image `index` with `image`, which must be its size, and repeats its edge into the
    /// padding again. Returns the rectangle written, padding included, to upload.
    pub fn write_image(
        &mut self,
        index: usize,
        image: &PixelImage<'_>,
    ) -> Result<[u32; 4], VoxelError> {
        let Some(&[x, y, w, h]) = self.rects.get(index) else {
            return Err(VoxelError::Image(format!(
                "the atlas has {} images, not {}",
                self.rects.len(),
                index + 1
            )));
        };
        if [image.width, image.height] != [w, h] {
            return Err(VoxelError::Image(format!(
                "image {index} is {w}x{h}; got {}x{}",
                image.width, image.height
            )));
        }
        write_padded(&mut self.rgba, self.width, [x, y], image);
        let pad = ATLAS_PADDING;
        Ok([x - pad, y - pad, w + 2 * pad, h + 2 * pad])
    }

    /// Writes `rgba` (row by row, `rect`'s size) over `rect` (x, y, width, height) of image
    /// `index`, in the image's own pixels, and repeats the image's edge into the padding where
    /// `rect` reaches it. Returns the atlas rectangle written, padding included, to upload.
    pub fn write_region(
        &mut self,
        index: usize,
        rect: [u32; 4],
        rgba: &[u8],
    ) -> Result<[u32; 4], VoxelError> {
        let Some(&[ix, iy, iw, ih]) = self.rects.get(index) else {
            return Err(VoxelError::Image(format!(
                "the atlas has {} images, not {}",
                self.rects.len(),
                index + 1
            )));
        };
        let [x, y, w, h] = rect;
        let fits = u64::from(x) + u64::from(w) <= u64::from(iw)
            && u64::from(y) + u64::from(h) <= u64::from(ih);
        if w == 0 || h == 0 || !fits || rgba.len() != w as usize * h as usize * 4 {
            return Err(VoxelError::Image(format!(
                "region {rect:?} with {} bytes does not fit image {index} ({iw}x{ih})",
                rgba.len()
            )));
        }
        let stride = self.width as usize * 4;
        for row in 0..h as usize {
            let at = (iy as usize + y as usize + row) * stride + (ix + x) as usize * 4;
            let from = row * w as usize * 4;
            self.rgba[at..at + w as usize * 4].copy_from_slice(&rgba[from..from + w as usize * 4]);
        }
        // The padding beside each side the region reaches repeats the image's edge, which now
        // holds the region's texels.
        let pad = ATLAS_PADDING;
        let grow = |start: u32, len: u32, side: u32| {
            let lo = if start == 0 { pad } else { 0 };
            let hi = if start + len == side { pad } else { 0 };
            (start + pad - lo, len + lo + hi)
        };
        let (px, pw) = grow(x, w, iw);
        let (py, ph) = grow(y, h, ih);
        // In padded image space: (px, py) from the padded image's corner.
        let (ox, oy) = (ix - pad, iy - pad);
        for ay in py..py + ph {
            for ax in px..px + pw {
                let sx = ax.saturating_sub(pad).min(iw - 1);
                let sy = ay.saturating_sub(pad).min(ih - 1);
                if (sx, sy) == (ax.wrapping_sub(pad), ay.wrapping_sub(pad)) {
                    continue;
                }
                let src = ((iy + sy) as usize * self.width as usize + (ix + sx) as usize) * 4;
                let dst = ((oy + ay) as usize * self.width as usize + (ox + ax) as usize) * 4;
                self.rgba.copy_within(src..src + 4, dst);
            }
        }
        Ok([ox + px, oy + py, pw, ph])
    }

    /// The texels of `rect` (x, y, width, height), row by row.
    pub fn texels(&self, rect: [u32; 4]) -> Vec<u8> {
        let [x, y, w, h] = rect;
        let mut out = Vec::with_capacity(w as usize * h as usize * 4);
        for row in y..y + h {
            let start = (row as usize * self.width as usize + x as usize) * 4;
            out.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
        }
        out
    }

    /// Uploads `rects` of the atlas into `texture`, the atlas's texture on `device`: only those
    /// texels move.
    pub fn upload_rects(
        &self,
        device: &euc_rhi::Device,
        texture: euc_rhi::Texture,
        rects: &[[u32; 4]],
    ) -> Result<(), VoxelError> {
        for &rect in rects {
            let [x, y, w, h] = rect;
            let region = euc_rhi::TextureRegion {
                origin: [x, y, 0],
                extent: [w, h, 1],
                ..euc_rhi::TextureRegion::full(self.width, self.height)
            };
            device
                .write_texture(texture, &region, &self.texels(rect), None)
                .map_err(|e| VoxelError::Render(e.to_string()))?;
        }
        Ok(())
    }

    /// The atlas as an image, to upload as a texture.
    pub fn image(&self) -> PixelImage<'_> {
        PixelImage {
            width: self.width,
            height: self.height,
            rgba: &self.rgba,
        }
    }
}

/// Writes `image` with its top-left pixel at `at` in an RGBA atlas `width` wide, and its
/// padding: every padded pixel copies the nearest edge pixel.
fn write_padded(rgba: &mut [u8], width: u32, at: [u32; 2], image: &PixelImage<'_>) {
    let pad = ATLAS_PADDING;
    let (px, py) = (at[0] - pad, at[1] - pad);
    for ay in 0..image.height + 2 * pad {
        for ax in 0..image.width + 2 * pad {
            let sx = ax.saturating_sub(pad).min(image.width - 1);
            let sy = ay.saturating_sub(pad).min(image.height - 1);
            let i = ((py + ay) as usize * width as usize + (px + ax) as usize) * 4;
            rgba[i..i + 4].copy_from_slice(&image.pixel(sx, sy));
        }
    }
}

/// Places padded `sizes` on shelves `width` wide in `order`: each one's top-left corner, by
/// index, and the height used.
fn shelves(sizes: &[[u64; 2]], order: &[usize], width: u64) -> (Vec<[u64; 2]>, u64) {
    let mut places = vec![[0, 0]; sizes.len()];
    let (mut x, mut y, mut shelf) = (0u64, 0u64, 0u64);
    for &i in order {
        let [w, h] = sizes[i];
        if x + w > width {
            y += shelf;
            x = 0;
            shelf = 0;
        }
        places[i] = [x, y];
        x += w;
        shelf = shelf.max(h);
    }
    (places, y + shelf)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of one flat colour with a different colour on its right column and bottom row.
    fn image(w: u32, h: u32, colour: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let edge = x == w - 1 || y == h - 1;
                out.extend([colour, if edge { 255 } else { 0 }, x as u8, 255]);
            }
        }
        out
    }

    fn images(sizes: &[(u32, u32)]) -> Vec<Vec<u8>> {
        sizes
            .iter()
            .enumerate()
            .map(|(i, &(w, h))| image(w, h, 10 + i as u8 * 20))
            .collect()
    }

    fn views<'a>(sizes: &[(u32, u32)], data: &'a [Vec<u8>]) -> Vec<PixelImage<'a>> {
        sizes
            .iter()
            .zip(data)
            .map(|(&(w, h), d)| PixelImage::new(w, h, d).unwrap())
            .collect()
    }

    /// The texel nearest sampling reads at `uv`.
    fn sample(atlas: &Atlas, uv: [f32; 2]) -> [u8; 4] {
        let x = (uv[0] * atlas.width as f32).floor() as u32;
        let y = (uv[1] * atlas.height as f32).floor() as u32;
        atlas.image().pixel(x, y)
    }

    #[test]
    fn atlas_rects_do_not_overlap() {
        let sizes = [(40, 30), (64, 16), (8, 8), (33, 47), (20, 20), (64, 64)];
        let data = images(&sizes);
        let (atlas, uvs) = Atlas::pack(&views(&sizes, &data)).unwrap();
        assert!(atlas.width.is_power_of_two() && atlas.height.is_power_of_two());
        let pad = ATLAS_PADDING;
        for (i, a) in atlas.rects.iter().enumerate() {
            assert_eq!([a[2], a[3]], [sizes[i].0, sizes[i].1]);
            assert_eq!(uvs[i].origin, [a[0], a[1]]);
            assert_eq!(uvs[i].texture, [atlas.width, atlas.height]);
            assert!(a[0] >= pad && a[1] >= pad);
            assert!(a[0] + a[2] + pad <= atlas.width && a[1] + a[3] + pad <= atlas.height);
            for b in &atlas.rects[i + 1..] {
                // Padded rectangles are apart.
                let apart = a[0] + a[2] + pad <= b[0] - pad
                    || b[0] + b[2] + pad <= a[0] - pad
                    || a[1] + a[3] + pad <= b[1] - pad
                    || b[1] + b[3] + pad <= a[1] - pad;
                assert!(apart, "{a:?} and {b:?} overlap");
            }
            // Each image's pixels are where its rectangle says.
            let img = PixelImage::new(sizes[i].0, sizes[i].1, &data[i]).unwrap();
            for (x, y) in [(0, 0), (a[2] - 1, a[3] - 1), (a[2] / 2, a[3] / 3)] {
                assert_eq!(atlas.image().pixel(a[0] + x, a[1] + y), img.pixel(x, y));
            }
        }
        // The same images give the same atlas.
        assert_eq!(Atlas::pack(&views(&sizes, &data)).unwrap().0, atlas);
    }

    #[test]
    fn padding_prevents_bleed() {
        let sizes = [(16, 16), (16, 16), (16, 16), (16, 16)];
        let data = images(&sizes);
        let (atlas, uvs) = Atlas::pack(&views(&sizes, &data)).unwrap();
        let (tw, th) = (atlas.width as f32, atlas.height as f32);
        for (i, uv) in uvs.iter().enumerate() {
            let img = PixelImage::new(16, 16, &data[i]).unwrap();
            let [ox, oy] = uv.origin.map(|v| v as f32);
            // Up to a pixel and a half outside each edge, nearest sampling still reads that
            // image's edge pixel.
            for d in [0.0, 0.5, 1.5] {
                let left = sample(&atlas, [(ox - d) / tw, (oy + 8.5) / th]);
                assert_eq!(left, img.pixel(0, 8), "image {i}, {d} left");
                let right = sample(&atlas, [(ox + 16.0 + d - 0.01) / tw, (oy + 8.5) / th]);
                assert_eq!(right, img.pixel(15, 8), "image {i}, {d} right");
                let top = sample(&atlas, [(ox + 3.5) / tw, (oy - d) / th]);
                assert_eq!(top, img.pixel(3, 0), "image {i}, {d} top");
                let bottom = sample(&atlas, [(ox + 3.5) / tw, (oy + 16.0 + d - 0.01) / th]);
                assert_eq!(bottom, img.pixel(3, 15), "image {i}, {d} bottom");
            }
        }
    }

    #[test]
    fn an_atlas_too_big_for_the_device_is_an_error() {
        let sizes = [(60, 60), (60, 60), (60, 60)];
        let data = images(&sizes);
        assert!(Atlas::pack_within(&views(&sizes, &data), 64).is_err());
        let (atlas, _) = Atlas::pack_within(&views(&sizes, &data), 128).unwrap();
        assert_eq!((atlas.width, atlas.height), (128, 128));
        assert!(Atlas::pack(&[]).is_err());
    }
}
