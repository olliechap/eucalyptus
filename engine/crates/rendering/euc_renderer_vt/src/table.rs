//! The page table: for every page of every mip, the atlas slot to sample and the mip it holds.
//!
//! A resident page points at its own slot. A page that is not resident points at its nearest
//! resident ancestor's slot and mip, so the sampler always finds texels, a mip or more coarser
//! than it asked for; until even the top mip is resident the entry is not valid and the sampler
//! returns the texture's fallback colour. This is the indirection texture's content, a mip of
//! the table per mip of the texture.

use crate::layout::VtLayout;

/// Set in an entry that points at a slot.
pub const ENTRY_VALID: u32 = 1 << 24;

/// An entry packed for the GPU: slot in bits 0 to 15, resolved mip in 16 to 23, valid in 24.
pub fn pack_entry(slot: u16, mip: u8) -> u32 {
    ENTRY_VALID | (u32::from(mip) << 16) | u32::from(slot)
}

/// A table entry, unpacked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TableEntry {
    pub slot: u16,
    /// The mip the slot holds: the page's own, or an ancestor's.
    pub mip: u8,
}

impl TableEntry {
    pub fn unpack(word: u32) -> Option<Self> {
        (word & ENTRY_VALID != 0).then_some(Self {
            slot: (word & 0xffff) as u16,
            mip: ((word >> 16) & 0xff) as u8,
        })
    }
}

/// A rectangle of one mip of the table whose entries changed since the last
/// [`PageTable::take_dirty`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DirtyRect {
    pub mip: u8,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug)]
struct Mip {
    width: u32,
    height: u32,
    /// The resolved, packed entry of every page.
    entries: Vec<u32>,
    /// The page's own slot, or `u32::MAX`.
    own: Vec<u32>,
    /// Changed `(x0, y0, x1, y1)`, exclusive ends.
    dirty: Option<(u32, u32, u32, u32)>,
}

/// One virtual texture's page table.
#[derive(Clone, Debug)]
pub struct PageTable {
    layout: VtLayout,
    mips: Vec<Mip>,
}

impl PageTable {
    /// A table with nothing resident: every entry is not valid.
    pub fn new(layout: VtLayout) -> Self {
        let mips = (0..layout.mips())
            .map(|m| {
                let (width, height) = layout.pages(m);
                let n = (width * height) as usize;
                Mip {
                    width,
                    height,
                    entries: vec![0; n],
                    own: vec![u32::MAX; n],
                    dirty: Some((0, 0, width, height)),
                }
            })
            .collect();
        Self { layout, mips }
    }

    pub fn layout(&self) -> &VtLayout {
        &self.layout
    }

    /// The packed entry of a page. Out-of-range pages read as not valid.
    pub fn word(&self, mip: u8, x: u32, y: u32) -> u32 {
        self.mips
            .get(usize::from(mip))
            .filter(|m| x < m.width && y < m.height)
            .map_or(0, |m| m.entries[(y * m.width + x) as usize])
    }

    pub fn entry(&self, mip: u8, x: u32, y: u32) -> Option<TableEntry> {
        TableEntry::unpack(self.word(mip, x, y))
    }

    /// The mip a page would be sampled from now: its own when resident, an ancestor's, or one
    /// past the top mip when nothing over it is resident.
    pub fn resolved_mip(&self, mip: u8, x: u32, y: u32) -> u8 {
        self.entry(mip, x, y).map_or(self.layout.mips(), |e| e.mip)
    }

    /// Every packed entry of one mip, rows in order.
    pub fn mip_words(&self, mip: u8) -> &[u32] {
        &self.mips[usize::from(mip)].entries
    }

    /// Makes a page resident in `slot`, or not resident with `None`, and resolves its subtree
    /// again: pages below it that are not resident follow it.
    pub fn set(&mut self, mip: u8, x: u32, y: u32, slot: Option<u16>) {
        let Some(level) = self.mips.get_mut(usize::from(mip)) else {
            return;
        };
        if x >= level.width || y >= level.height {
            return;
        }
        level.own[(y * level.width + x) as usize] = slot.map_or(u32::MAX, u32::from);
        for m in (0..=mip).rev() {
            let shift = mip - m;
            let (width, height) = (
                self.mips[usize::from(m)].width,
                self.mips[usize::from(m)].height,
            );
            let x0 = (x << shift).min(width);
            let y0 = (y << shift).min(height);
            let x1 = ((x + 1) << shift).min(width);
            let y1 = ((y + 1) << shift).min(height);
            let mut changed = false;
            for py in y0..y1 {
                for px in x0..x1 {
                    let i = (py * width + px) as usize;
                    let own = self.mips[usize::from(m)].own[i];
                    let word = if own != u32::MAX {
                        pack_entry(own as u16, m)
                    } else if m + 1 < self.layout.mips() {
                        let parent = &self.mips[usize::from(m) + 1];
                        parent.entries[((py / 2).min(parent.height - 1) * parent.width
                            + (px / 2).min(parent.width - 1))
                            as usize]
                    } else {
                        0
                    };
                    let level = &mut self.mips[usize::from(m)];
                    if level.entries[i] != word {
                        level.entries[i] = word;
                        changed = true;
                    }
                }
            }
            if changed {
                let level = &mut self.mips[usize::from(m)];
                level.dirty = Some(match level.dirty {
                    None => (x0, y0, x1, y1),
                    Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
                });
            }
        }
    }

    /// The rectangles that changed since the last call, one per mip at most, finest first.
    pub fn take_dirty(&mut self) -> Vec<DirtyRect> {
        self.mips
            .iter_mut()
            .enumerate()
            .filter_map(|(m, level)| {
                level.dirty.take().map(|(x0, y0, x1, y1)| DirtyRect {
                    mip: m as u8,
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                })
            })
            .collect()
    }

    /// The packed entries inside `rect`, rows in order.
    pub fn rect_words(&self, rect: &DirtyRect) -> Vec<u32> {
        let level = &self.mips[usize::from(rect.mip)];
        let mut out = Vec::with_capacity((rect.width * rect.height) as usize);
        for y in rect.y..rect.y + rect.height {
            let row = (y * level.width + rect.x) as usize;
            out.extend_from_slice(&level.entries[row..row + rect.width as usize]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_pages_point_at_their_nearest_resident_ancestor() {
        let layout = VtLayout::new(512, 512, 128, 4).unwrap();
        let mut table = PageTable::new(layout);
        assert_eq!(table.entry(0, 3, 3), None);
        assert_eq!(table.resolved_mip(0, 3, 3), 3);
        table.set(2, 0, 0, Some(7));
        assert_eq!(table.entry(0, 3, 3), Some(TableEntry { slot: 7, mip: 2 }));
        table.set(1, 1, 1, Some(9));
        assert_eq!(table.entry(0, 3, 3), Some(TableEntry { slot: 9, mip: 1 }));
        assert_eq!(table.entry(0, 0, 0), Some(TableEntry { slot: 7, mip: 2 }));
        table.set(0, 3, 3, Some(11));
        assert_eq!(table.entry(0, 3, 3), Some(TableEntry { slot: 11, mip: 0 }));
        // Taking the mip 1 page away drops its other children back to mip 2.
        table.set(1, 1, 1, None);
        assert_eq!(table.entry(0, 2, 2), Some(TableEntry { slot: 7, mip: 2 }));
        assert_eq!(table.entry(0, 3, 3), Some(TableEntry { slot: 11, mip: 0 }));
        assert_eq!(table.entry(1, 1, 1), Some(TableEntry { slot: 7, mip: 2 }));
    }

    #[test]
    fn dirty_rects_cover_what_changed() {
        let layout = VtLayout::new(512, 512, 128, 4).unwrap();
        let mut table = PageTable::new(layout);
        assert_eq!(table.take_dirty().len(), 3);
        assert!(table.take_dirty().is_empty());
        table.set(1, 1, 0, Some(1));
        let dirty = table.take_dirty();
        assert_eq!(
            dirty,
            vec![
                DirtyRect {
                    mip: 0,
                    x: 2,
                    y: 0,
                    width: 2,
                    height: 2
                },
                DirtyRect {
                    mip: 1,
                    x: 1,
                    y: 0,
                    width: 1,
                    height: 1
                },
            ]
        );
        assert_eq!(table.rect_words(&dirty[0]), vec![pack_entry(1, 1); 4]);
    }
}
