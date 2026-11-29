//! The shape of a virtual texture: its size, its mips and the pages each mip is cut into.

use crate::VtError;

/// Texels of border around every page, taken from its neighbours, so bilinear filtering inside
/// a page never reads another page's slot.
pub const VT_BORDER: u32 = 4;

/// The most mips a virtual texture has: feedback packs the mip in 4 bits.
pub const VT_MAX_MIPS: u8 = 15;

/// The most pages a mip has along a side: feedback packs each page coordinate in 14 bits.
pub const VT_MAX_PAGES_PER_SIDE: u32 = 1 << 14;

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

/// The size and paging of a virtual texture. Width and height are powers of two and the larger
/// is at least a page. Mip `m` is `max(1, side >> m)` texels a side; its pages are that size
/// divided by the page size, rounded up. The top mip is the first that fits in one page along
/// both sides, so mip `m` has `max(1, pages(0) >> m)` pages a side, which is the indirection
/// texture's own mip chain.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct VtLayout {
    pub width: u32,
    pub height: u32,
    pub page_texels: u32,
    pub border: u32,
}

impl VtLayout {
    pub fn new(width: u32, height: u32, page_texels: u32, border: u32) -> Result<Self, VtError> {
        let bad = |why: String| Err(VtError::Layout(why));
        if !width.is_power_of_two() || !height.is_power_of_two() {
            return bad(format!("{width}x{height} is not a power of two on both sides"));
        }
        if !page_texels.is_power_of_two() || !(16..=1024).contains(&page_texels) {
            return bad(format!(
                "a page of {page_texels} texels (a power of two from 16 to 1024)"
            ));
        }
        if border == 0 || border * 2 >= page_texels {
            return bad(format!("a border of {border} texels on {page_texels}"));
        }
        if width.max(height) < page_texels {
            return bad(format!(
                "{width}x{height} is smaller than one page of {page_texels}"
            ));
        }
        let layout = Self {
            width,
            height,
            page_texels,
            border,
        };
        let (px, py) = layout.pages(0);
        if px > VT_MAX_PAGES_PER_SIDE || py > VT_MAX_PAGES_PER_SIDE {
            return bad(format!(
                "{px}x{py} pages; at most {VT_MAX_PAGES_PER_SIDE} a side"
            ));
        }
        if layout.mips_unchecked() > u32::from(VT_MAX_MIPS) {
            return bad(format!(
                "{} mips; at most {VT_MAX_MIPS}",
                layout.mips_unchecked()
            ));
        }
        Ok(layout)
    }

    fn mips_unchecked(&self) -> u32 {
        let side = self.width.max(self.height) / self.page_texels;
        side.trailing_zeros() + 1
    }

    /// Mips from 0 to the top mip.
    pub fn mips(&self) -> u8 {
        self.mips_unchecked() as u8
    }

    pub fn top_mip(&self) -> u8 {
        self.mips() - 1
    }

    /// Texels of mip `mip`.
    pub fn mip_size(&self, mip: u8) -> (u32, u32) {
        (
            (self.width >> mip).max(1),
            (self.height >> mip).max(1),
        )
    }

    /// Pages of mip `mip` along each side.
    pub fn pages(&self, mip: u8) -> (u32, u32) {
        let (w, h) = self.mip_size(mip);
        (
            w.div_ceil(self.page_texels),
            h.div_ceil(self.page_texels),
        )
    }

    /// Pages in every mip.
    pub fn page_count(&self) -> u32 {
        (0..self.mips())
            .map(|m| {
                let (x, y) = self.pages(m);
                x * y
            })
            .sum()
    }

    /// The position of a page in the cooked index: mip 0 first, rows in order.
    pub fn page_index(&self, mip: u8, x: u32, y: u32) -> Option<u32> {
        if mip >= self.mips() {
            return None;
        }
        let (px, py) = self.pages(mip);
        if x >= px || y >= py {
            return None;
        }
        let before: u32 = (0..mip)
            .map(|m| {
                let (a, b) = self.pages(m);
                a * b
            })
            .sum();
        Some(before + y * px + x)
    }

    /// Whether `key` is a page of this layout (its texture is not checked).
    pub fn contains(&self, key: PageKey) -> bool {
        self.page_index(key.mip, u32::from(key.x), u32::from(key.y))
            .is_some()
    }

    /// Texels a page takes in the atlas: the page and its border on both sides.
    pub fn slot_texels(&self) -> u32 {
        self.page_texels + 2 * self.border
    }

    /// Bytes of one RGBA8 page with its border.
    pub fn page_bytes(&self) -> usize {
        let side = self.slot_texels() as usize;
        side * side * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mips_and_pages_follow_the_larger_side() {
        let square = VtLayout::new(1024, 1024, 128, 4).unwrap();
        assert_eq!(square.mips(), 4);
        assert_eq!(square.pages(0), (8, 8));
        assert_eq!(square.pages(3), (1, 1));
        assert_eq!(square.page_count(), 64 + 16 + 4 + 1);
        assert_eq!(square.slot_texels(), 136);

        let wide = VtLayout::new(1024, 128, 128, 4).unwrap();
        assert_eq!(wide.mips(), 4);
        assert_eq!(wide.pages(0), (8, 1));
        assert_eq!(wide.pages(1), (4, 1));
        assert_eq!(wide.mip_size(3), (128, 16));
        assert_eq!(wide.page_count(), 8 + 4 + 2 + 1);
        assert_eq!(wide.page_index(2, 1, 0), Some(13));
        assert_eq!(wide.page_index(2, 2, 0), None);
        assert_eq!(wide.page_index(4, 0, 0), None);

        let one = VtLayout::new(128, 128, 128, 4).unwrap();
        assert_eq!(one.mips(), 1);
        assert_eq!(one.page_count(), 1);
    }

    #[test]
    fn layouts_that_do_not_hold_are_refused() {
        assert!(VtLayout::new(1000, 1024, 128, 4).is_err());
        assert!(VtLayout::new(64, 64, 128, 4).is_err());
        assert!(VtLayout::new(1024, 1024, 100, 4).is_err());
        assert!(VtLayout::new(1024, 1024, 128, 0).is_err());
        assert!(VtLayout::new(1024, 1024, 16, 8).is_err());
        // 2^22 texels at 128 is 2^15 pages a side, past the 14 bits feedback keeps.
        assert!(VtLayout::new(1 << 22, 1 << 22, 128, 4).is_err());
        assert!(VtLayout::new(1 << 21, 1 << 21, 128, 4).is_ok());
    }

    #[test]
    fn parents_halve_the_page() {
        let key = PageKey::new(VirtualTextureId(3), 0, 5, 6);
        assert_eq!(key.parent(), PageKey::new(VirtualTextureId(3), 1, 2, 3));
    }
}
