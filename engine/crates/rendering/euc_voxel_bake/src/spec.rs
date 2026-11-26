//! The bake file: what a voxel field is made of and how it is cut and meshed.

use serde::{Deserialize, Serialize};

use crate::VoxelBakeError;

/// The extension of a bake file.
pub const BAKE_EXTENSION: &str = "voxbake.ron";
/// The extension of the baked file the bake writes beside it.
pub const BAKED_EXTENSION: &str = "voxbaked";

/// A voxel bake (`<name>.voxbake.ron`). Every field but `name`, `image` and `heights` has the
/// default of the setting a game reads for a field it builds itself, so a bake and a built
/// field agree unless the bake file says otherwise. A bake file carries its own values rather
/// than reading the project's settings: a cook step is keyed on its inputs, and a setting read
/// inside it would be one the cache does not know.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoxelBakeSpec {
    /// The baked file's name: `<name>.voxbaked` beside the bake file. A file name, not a path.
    pub name: String,
    /// The colour image's content path (PNG or another 8-bit image): its texels colour the
    /// field, one per pixel.
    pub image: String,
    pub heights: HeightSource,
    /// The part of the images (x, y, width, height) that is the field; the whole image when
    /// absent.
    #[serde(default)]
    pub region: Option<[u32; 4]>,
    /// Metres across one pixel.
    #[serde(default = "one")]
    pub voxel_size: f32,
    /// Metres per height step.
    #[serde(default = "one")]
    pub step: f32,
    /// Closes each column's bottom, so the field is watertight.
    #[serde(default = "yes")]
    pub bottom: bool,
    /// `voxel.merge_faces`'s default.
    #[serde(default = "yes")]
    pub merge_faces: bool,
    /// `voxel.chunk_size`'s default.
    #[serde(default = "chunk_size")]
    pub chunk_size: u32,
    /// `voxel.chunk_lods`'s default.
    #[serde(default = "lod_levels")]
    pub lod_levels: u32,
}

/// Where a field's heights come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum HeightSource {
    /// `height` steps wherever the colour image is at least half opaque, holes elsewhere.
    Alpha { height: u16 },
    /// Each pixel's `channel` of the image at `image` (a content path, the colour image's size),
    /// times `scale` steps; a pixel whose value is `hole`, when given, is a hole.
    Map {
        image: String,
        channel: Channel,
        #[serde(default = "scale")]
        scale: u16,
        #[serde(default)]
        hole: Option<u8>,
    },
}

/// One channel of an RGBA image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channel {
    R,
    G,
    B,
    A,
}

impl Channel {
    pub fn index(self) -> usize {
        match self {
            Channel::R => 0,
            Channel::G => 1,
            Channel::B => 2,
            Channel::A => 3,
        }
    }
}

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn scale() -> u16 {
    1
}
/// `voxel.chunk_size`'s default (voxel.settings.ron).
fn chunk_size() -> u32 {
    32
}
/// `voxel.chunk_lods`'s default (voxel.settings.ron).
fn lod_levels() -> u32 {
    2
}

/// The largest `Map` scale: 255 times it still fits a height.
const MAX_SCALE: u16 = u16::MAX / 255;

impl VoxelBakeSpec {
    /// A bake of `image` with `heights` and every default.
    pub fn new(name: impl Into<String>, image: impl Into<String>, heights: HeightSource) -> Self {
        Self {
            name: name.into(),
            image: image.into(),
            heights,
            region: None,
            voxel_size: one(),
            step: one(),
            bottom: yes(),
            merge_faces: yes(),
            chunk_size: chunk_size(),
            lod_levels: lod_levels(),
        }
    }

    /// Reads and checks a bake file.
    pub fn from_ron(text: &str) -> Result<Self, VoxelBakeError> {
        let spec: Self = ron::from_str(text).map_err(|e| VoxelBakeError::Spec(e.to_string()))?;
        spec.check()?;
        Ok(spec)
    }

    /// The bake file in its canonical form: every field written, in one layout, so two files
    /// that say the same thing key the same cache entry.
    pub fn to_ron(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .unwrap_or_else(|e| format!("unwritable bake file: {e}"))
    }

    /// The baked file's path beside the bake file at `path`.
    pub fn baked_path(&self, path: &str) -> String {
        let dir = match path.rfind('/') {
            Some(at) => &path[..=at],
            None => "",
        };
        format!("{dir}{}.{BAKED_EXTENSION}", self.name)
    }

    /// The content paths the bake reads: the colour image, then the height image if any.
    pub fn inputs(&self) -> Vec<&str> {
        let mut out = vec![self.image.as_str()];
        if let HeightSource::Map { image, .. } = &self.heights {
            out.push(image);
        }
        out
    }

    /// Refuses what no bake can make: a name that is not a file name, an empty image path, a
    /// `Map` scale whose heights overflow, an empty region. Sizes, levels and voxel sizes are
    /// checked by the bake itself, which names the reason.
    pub fn check(&self) -> Result<(), VoxelBakeError> {
        let bad = |why: String| Err(VoxelBakeError::Spec(why));
        let name_ok = !self.name.is_empty()
            && self.name != "."
            && self.name != ".."
            && !self.name.contains(['/', '\\', ':']);
        if !name_ok {
            return bad(format!("`{}` is not a file name", self.name));
        }
        if self.inputs().iter().any(|p| p.is_empty()) {
            return bad("an image with no path".into());
        }
        if let HeightSource::Map { scale, .. } = &self.heights
            && *scale > MAX_SCALE
        {
            return bad(format!("a scale above {MAX_SCALE} overflows a height"));
        }
        if let Some([_, _, w, h]) = self.region
            && (w == 0 || h == 0)
        {
            return bad("an empty region".into());
        }
        Ok(())
    }
}
