//! The cook lives in the asset pipeline (`euc_asset_pipeline::vt_cook`, APIPE-43), which cooks
//! texture assets marked virtual with it; it is re-exported here at its old paths.

pub use euc_asset_format::vt::srgb_to_linear;
pub use euc_asset_pipeline::{cook_virtual_texture, cook_virtual_texture_hdr, VtCookDesc};
