//! Animated tiles (water, flowers) in the 3D view: each animation swaps one atlas image through
//! its frames, and only rectangles whose frame changed are rewritten and uploaded.

use crate::{Atlas, PixelImage, VoxelError};

/// The frames of one atlas image, shown in turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TileAnimation {
    /// The atlas image it animates, by its index in [`Atlas::rects`].
    pub image: usize,
    pub width: u32,
    pub height: u32,
    /// Each frame's RGBA8 pixels, `width` by `height`.
    pub frames: Vec<Vec<u8>>,
    /// Seconds each frame shows.
    pub frame_secs: f32,
}

impl TileAnimation {
    /// An animation of atlas image `image` through `frames`, all one size, `frame_secs` each.
    pub fn new(
        image: usize,
        frames: &[PixelImage<'_>],
        frame_secs: f32,
    ) -> Result<Self, VoxelError> {
        let Some(first) = frames.first() else {
            return Err(VoxelError::Params(
                "an animated tile needs at least one frame".into(),
            ));
        };
        if !(frame_secs.is_finite() && frame_secs > 0.0) {
            return Err(VoxelError::Params(format!(
                "frame time {frame_secs} must be finite and above 0"
            )));
        }
        if frames
            .iter()
            .any(|f| [f.width, f.height] != [first.width, first.height])
        {
            return Err(VoxelError::Image(
                "an animated tile's frames must be one size".into(),
            ));
        }
        Ok(Self {
            image,
            width: first.width,
            height: first.height,
            frames: frames.iter().map(|f| f.rgba.to_vec()).collect(),
            frame_secs,
        })
    }

    /// The frame showing at `time_secs`.
    pub fn frame_at(&self, time_secs: f64) -> usize {
        let step = (time_secs.max(0.0) / f64::from(self.frame_secs)).floor() as u64;
        (step % self.frames.len() as u64) as usize
    }
}

/// Plays tile animations into an atlas.
#[derive(Clone, Debug, Default)]
pub struct TileAnimator {
    animations: Vec<TileAnimation>,
    shown: Vec<Option<usize>>,
}

impl TileAnimator {
    /// Checks each animation against the atlas image it replaces.
    pub fn new(animations: Vec<TileAnimation>, atlas: &Atlas) -> Result<Self, VoxelError> {
        for anim in &animations {
            match atlas.rects.get(anim.image) {
                Some(&[_, _, w, h]) if [w, h] == [anim.width, anim.height] => {}
                Some(&[_, _, w, h]) => {
                    return Err(VoxelError::Image(format!(
                        "atlas image {} is {w}x{h}; its animation is {}x{}",
                        anim.image, anim.width, anim.height
                    )))
                }
                None => {
                    return Err(VoxelError::Image(format!(
                        "the atlas has no image {}",
                        anim.image
                    )))
                }
            }
        }
        Ok(Self {
            shown: vec![None; animations.len()],
            animations,
        })
    }

    pub fn animations(&self) -> &[TileAnimation] {
        &self.animations
    }

    /// Shows each animation's frame for `time_secs` in `atlas`, and returns the rectangles it
    /// rewrote (padding included) for [`Atlas::upload_rects`]. An animation still on the frame
    /// it showed last writes nothing.
    pub fn update(
        &mut self,
        atlas: &mut Atlas,
        time_secs: f64,
    ) -> Result<Vec<[u32; 4]>, VoxelError> {
        let mut dirty = Vec::new();
        for (anim, shown) in self.animations.iter().zip(&mut self.shown) {
            let frame = anim.frame_at(time_secs);
            if *shown == Some(frame) {
                continue;
            }
            let image = PixelImage::new(anim.width, anim.height, &anim.frames[frame])?;
            dirty.push(atlas.write_image(anim.image, &image)?);
            *shown = Some(frame);
        }
        Ok(dirty)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, colour: [u8; 4]) -> Vec<u8> {
        colour.repeat(w as usize * h as usize)
    }

    #[test]
    fn animated_tile_updates_texels() {
        let water = [flat(8, 8, [0, 0, 200, 255]), flat(8, 8, [0, 80, 255, 255])];
        let grass = flat(8, 8, [0, 160, 0, 255]);
        let images = [
            PixelImage::new(8, 8, &water[0]).unwrap(),
            PixelImage::new(8, 8, &grass).unwrap(),
        ];
        let (mut atlas, _) = Atlas::pack(&images).unwrap();
        let frames: Vec<PixelImage<'_>> = water
            .iter()
            .map(|f| PixelImage::new(8, 8, f).unwrap())
            .collect();
        let mut animator =
            TileAnimator::new(vec![TileAnimation::new(0, &frames, 0.25).unwrap()], &atlas).unwrap();
        let grass_before = atlas.texels(atlas.rects[1]);
        let first = animator.update(&mut atlas, 0.0).unwrap();
        assert_eq!(first.len(), 1, "the first update shows frame 0");
        assert!(
            animator.update(&mut atlas, 0.2).unwrap().is_empty(),
            "same frame, no write"
        );
        let changed = animator.update(&mut atlas, 0.3).unwrap();
        let [x, y, w, h] = atlas.rects[0];
        let pad = crate::ATLAS_PADDING;
        assert_eq!(changed, vec![[x - pad, y - pad, w + 2 * pad, h + 2 * pad]]);
        assert_eq!(atlas.texels(atlas.rects[0]), water[1]);
        // The padding follows the new frame, so nearest sampling at the edge reads it too.
        assert_eq!(atlas.image().pixel(x - 1, y), [0, 80, 255, 255]);
        assert_eq!(
            atlas.texels(atlas.rects[1]),
            grass_before,
            "other images untouched"
        );
        assert_eq!(animator.animations()[0].frame_at(0.5), 0, "it loops");
        assert!(TileAnimator::new(
            vec![TileAnimation::new(
                1,
                &[PixelImage::new(4, 4, &flat(4, 4, [0; 4])).unwrap()],
                1.0
            )
            .unwrap()],
            &atlas
        )
        .is_err());
    }
}
