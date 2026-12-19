//! The cooked runtime formats (APIPE-21): textures (`MTEX`, and `MTXL` for the mip levels of a
//! texture that streams by distance, IO-06), sprite sheets (`MSPR`) and the
//! little-endian wire codec they and the asset pipeline's other records use.
//!
//! The asset pipeline writes these records and re-exports every type here at its old path; a
//! runtime crate that reads them (the renderer, the client, simulation code) depends on this
//! crate alone, with no importer, encoder or cook code. It depends on no `euc_*` crate.

#![forbid(unsafe_code)]

#[doc(hidden)]
pub mod bc;
#[doc(hidden)]
pub mod etc;
mod half;
mod sprite_sheet;
mod texture;
mod texture_stream;
pub mod vt;
pub mod wire;

pub use bc::{bc4_decode_block, bc6h_decode_block, bc7_decode_block};
pub use etc::{
    eac11_decode_block, eac_decode_block, etc2_rgb_decode_block, rgb9e5_decode, rgb9e5_encode,
};
pub use half::{f16_to_f32, f32_to_f16};
pub use sprite_sheet::{
    check_sheet_marks, check_sheet_table, ClipEvent, ClipIr, ClipMode, MarkShape, SheetClip,
    SheetFrame, SheetLayout, SheetMark, SpriteSheetIr, MAX_SHEET_ANCHOR, MAX_SHEET_MARKS,
    MAX_SHEET_MARK_NAME, MAX_SHEET_RUN_ENTRIES, MAX_SHEET_TABLE_FRAMES,
};
pub use texture::{CookedTexture, TextureFamily, TextureFormat, TextureUsage, MAX_TEXTURE_PIXELS};
pub use texture_stream::{
    is_texture_mip_level, split_texture_levels, stream_level_sides, stream_tail_mip,
    TextureMipLevel, DEFAULT_STREAM_TAIL_PX,
};

/// Why a record or a texture level cannot be read. The asset pipeline turns it into the
/// `AssetError` variant of the same name, with the same text.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// A malformed record: bad magic, version, length or field.
    #[error("{0}")]
    Format(String),
    /// A texture level that cannot be read: a missing level, or block data of the wrong size.
    #[error("{0}")]
    Texture(String),
}
