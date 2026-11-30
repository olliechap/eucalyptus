//! The cooked virtual texture, `MVTX` version 2: it lives in `euc_asset_format::vt` (APIPE-43),
//! below the asset pipeline that cooks it, and is re-exported here at its old paths.

pub use euc_asset_format::vt::{
    decode_page, VtAddress, VtFormatError, VtHeader, VtIndex, VtPageFormat, VT_MAGIC, VT_VERSION,
};
