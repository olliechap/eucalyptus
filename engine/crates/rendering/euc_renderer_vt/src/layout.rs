//! The shape of a virtual texture: its size, its mips and the pages each mip is cut into. The
//! layout lives in `euc_asset_format::vt` beside the cooked format (APIPE-43); the handles a
//! running system keys pages by are here.

pub use euc_asset_format::vt::{VtLayout, VT_BORDER, VT_MAX_MIPS, VT_MAX_PAGES_PER_SIDE};

/// A virtual texture's handle in a [`crate::VirtualTextureSystem`].
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct VirtualTextureId(pub u32);

/// One page: a virtual texture, a mip and a page in it. Ordered by texture, mip, row, column,
/// which is the order every residency decision breaks its ties in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PageKey {
    pub vt: VirtualTextureId,
    pub mip: u8,
    pub y: u16,
    pub x: u16,
}

impl PageKey {
    pub fn new(vt: VirtualTextureId, mip: u8, x: u32, y: u32) -> Self {
        Self {
            vt,
            mip,
            y: y as u16,
            x: x as u16,
        }
    }

    /// The page one mip up that covers this one.
    pub fn parent(self) -> Self {
        Self {
            vt: self.vt,
            mip: self.mip + 1,
            y: self.y / 2,
            x: self.x / 2,
        }
    }
}

/// Whether `key` is a page of `layout` (its texture is not checked).
pub fn layout_contains(layout: &VtLayout, key: PageKey) -> bool {
    layout
        .page_index(key.mip, u32::from(key.x), u32::from(key.y))
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_halve_the_page() {
        let key = PageKey::new(VirtualTextureId(3), 0, 5, 6);
        assert_eq!(key.parent(), PageKey::new(VirtualTextureId(3), 1, 2, 3));
    }

    #[test]
    fn keys_inside_the_layout() {
        let wide = VtLayout::new(1024, 128, 128, 4).unwrap();
        assert!(layout_contains(
            &wide,
            PageKey::new(VirtualTextureId(0), 2, 1, 0)
        ));
        assert!(!layout_contains(
            &wide,
            PageKey::new(VirtualTextureId(0), 2, 2, 0)
        ));
    }
}
