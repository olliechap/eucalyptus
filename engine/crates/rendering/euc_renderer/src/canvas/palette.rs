//! Palettes for indexed canvas textures, and the colour cycle.

use std::ops::Range;
use std::sync::Arc;

use super::{check_bytes, Canvas2d, CanvasTexture};

/// A palette of up to 256 colours the canvas keeps on the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CanvasPalette(pub u32);

/// The most entries a palette holds.
pub const PALETTE_ENTRIES: usize = 256;

/// `colours` as the palette texture's 1024 bytes, padded with transparent entries.
pub(super) fn palette_bytes(colours: &[[u8; 4]]) -> Result<Vec<u8>, String> {
    if colours.len() > PALETTE_ENTRIES {
        return Err(format!(
            "a canvas palette holds at most {PALETTE_ENTRIES} colours, got {}",
            colours.len()
        ));
    }
    let mut entries = [[0u8; 4]; PALETTE_ENTRIES];
    entries[..colours.len()].copy_from_slice(colours);
    Ok(entries.concat())
}

impl Canvas2d {
    /// Adds a palette: sRGB RGBA8 colours, straight alpha; entry `i` is index `i`. Indices past
    /// the end are transparent.
    pub fn add_palette(&self, colours: &[[u8; 4]]) -> Result<CanvasPalette, String> {
        let bytes = palette_bytes(colours)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        let id = s.next_palette;
        s.next_palette += 1;
        s.palettes.insert(id, Arc::new(bytes));
        s.palette_uploads.push(id);
        Ok(CanvasPalette(id))
    }

    /// Writes a palette in place: its texture is kept and only its 1 KB of texels change.
    pub fn update_palette(
        &self,
        palette: CanvasPalette,
        colours: &[[u8; 4]],
    ) -> Result<(), String> {
        let bytes = palette_bytes(colours)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        if !s.palettes.contains_key(&palette.0) {
            return Err(format!("canvas palette {} does not exist", palette.0));
        }
        s.palettes.insert(palette.0, Arc::new(bytes));
        if !s.palette_uploads.contains(&palette.0) {
            s.palette_uploads.push(palette.0);
        }
        Ok(())
    }

    /// Frees a palette. Quads still drawn with it are skipped, as quads of a missing texture
    /// are.
    pub fn remove_palette(&self, palette: CanvasPalette) {
        if let Ok(mut s) = self.0.lock()
            && s.palettes.remove(&palette.0).is_some()
        {
            s.palette_uploads.retain(|&id| id != palette.0);
            s.palettes_removed.push(palette.0);
        }
    }

    /// Adds a texture of palette indices, one byte a texel, drawn with `palette` unless a quad
    /// names another. Ink stamps and emissive masks skip it.
    pub fn add_indexed_texture(
        &self,
        width: u32,
        height: u32,
        indices: Vec<u8>,
        palette: CanvasPalette,
    ) -> Result<CanvasTexture, String> {
        check_bytes(width, height, &indices, 1)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        if !s.palettes.contains_key(&palette.0) {
            return Err(format!("canvas palette {} does not exist", palette.0));
        }
        let id = s.next;
        s.next += 1;
        s.sizes.insert(id, (width, height));
        s.copies.insert(id, Arc::new(indices));
        s.indexed.insert(id, palette.0);
        s.uploads.push(id);
        Ok(CanvasTexture(id))
    }

    /// Replaces an indexed texture's indices, at the same or a new size; it keeps its palette.
    pub fn update_indexed_texture(
        &self,
        texture: CanvasTexture,
        width: u32,
        height: u32,
        indices: Vec<u8>,
    ) -> Result<(), String> {
        check_bytes(width, height, &indices, 1)?;
        let mut s = self
            .0
            .lock()
            .map_err(|_| "canvas lock poisoned".to_string())?;
        if !s.indexed.contains_key(&texture.0) {
            return Err(format!(
                "canvas texture {} is not an indexed texture",
                texture.0
            ));
        }
        s.sizes.insert(texture.0, (width, height));
        s.copies.insert(texture.0, Arc::new(indices));
        if !s.uploads.contains(&texture.0) {
            s.uploads.push(texture.0);
        }
        Ok(())
    }
}

/// Rotates `colours[range]` by `steps` (positive moves each colour to a higher index, wrapping):
/// the classic colour cycle. A range past the end is cut to the slice.
pub fn cycle_palette(colours: &mut [[u8; 4]], range: Range<usize>, steps: i32) {
    let end = range.end.min(colours.len());
    let Some(cycle) = colours.get_mut(range.start.min(end)..end) else {
        return;
    };
    if cycle.is_empty() {
        return;
    }
    let shift = steps.rem_euclid(cycle.len() as i32) as usize;
    cycle.rotate_right(shift);
}

/// Indexed quads: the texel from the interpolated UV (inset inside the quad's `src` on the CPU,
/// so a turned quad stays on its texels) and the palette entry, both by `textureLoad`, so the
/// read is nearest by construction.
pub(super) const PALETTE_SHADER: &str = r#"
struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
}
struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) tint: vec4<f32>,
}
@vertex
fn vs(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.tint = in.tint;
    return out;
}
@group(0) @binding(0) var indices: texture_2d<f32>;
@group(0) @binding(1) var palette: texture_2d<f32>;
fn indexed(in: VsOut) -> vec4<f32> {
    let size = vec2<i32>(textureDimensions(indices));
    let texel = clamp(vec2<i32>(floor(in.uv * vec2<f32>(size))), vec2<i32>(0), size - vec2<i32>(1));
    let index = i32(round(textureLoad(indices, texel, 0).r * 255.0));
    return textureLoad(palette, vec2<i32>(index, 0), 0) * in.tint;
}
@fragment
fn fs_indexed(in: VsOut) -> @location(0) vec4<f32> {
    return indexed(in);
}
@fragment
fn fs_indexed_premultiplied(in: VsOut) -> @location(0) vec4<f32> {
    let c = indexed(in);
    return vec4<f32>(c.rgb * c.a, c.a);
}
@fragment
fn fs_indexed_add(in: VsOut) -> @location(0) vec4<f32> {
    let c = indexed(in);
    return vec4<f32>(c.rgb * c.a, 0.0);
}
@fragment
fn fs_indexed_mul(in: VsOut) -> @location(0) vec4<f32> {
    let c = indexed(in);
    return vec4<f32>(mix(vec3<f32>(1.0), c.rgb, c.a), 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_palette_rotates_a_range() {
        let base: Vec<[u8; 4]> = (0..6).map(|i| [i; 4]).collect();
        let at = |c: &[[u8; 4]]| c.iter().map(|e| e[0]).collect::<Vec<_>>();
        let mut up = base.clone();
        cycle_palette(&mut up, 1..5, 1);
        assert_eq!(at(&up), [0, 4, 1, 2, 3, 5]);
        let mut down = base.clone();
        cycle_palette(&mut down, 1..5, -1);
        assert_eq!(at(&down), [0, 2, 3, 4, 1, 5]);
        // Whole turns wrap to where they started; a range past the end is cut.
        let mut round = base.clone();
        cycle_palette(&mut round, 1..5, 8);
        assert_eq!(round, base);
        let mut wide = base.clone();
        cycle_palette(&mut wide, 4..10, 1);
        assert_eq!(at(&wide), [0, 1, 2, 3, 5, 4]);
    }

    #[test]
    fn palette_bytes_pad_with_transparent_entries() {
        let bytes = palette_bytes(&[[1, 2, 3, 4]]).unwrap();
        assert_eq!(bytes.len(), 1024);
        assert_eq!(bytes[..4], [1, 2, 3, 4]);
        assert!(bytes[4..].iter().all(|&b| b == 0));
        assert!(palette_bytes(&[[0; 4]; 257]).is_err());
    }
}
