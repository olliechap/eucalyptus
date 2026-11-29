//! The cook: a texture cut into pages with borders, every mip, as an `MVTX` file.
//!
//! Mips are 2 × 2 box filters. sRGB colour is averaged in linear light through a fixed
//! 16-bit table and rounded back to the nearest sRGB code, all in integers, so a cook gives the
//! same bytes on every machine. Mips are filtered in bands of rows and pages are cut one job a
//! page, each into its own place, so the bytes do not depend on the worker count either.

use std::sync::{Mutex, OnceLock};

use euc_kernel::JobSystem;

use crate::format::{VtAddress, VtHeader, VtIndex, VtPageFormat};
use crate::layout::{VtLayout, VT_BORDER};
use crate::VtError;

/// How to cook a virtual texture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VtCookDesc {
    /// Texels a page side, before its border: `r.vt.page_size`.
    pub page_texels: u32,
    pub format: VtPageFormat,
    pub address: VtAddress,
}

impl Default for VtCookDesc {
    fn default() -> Self {
        Self {
            page_texels: 128,
            format: VtPageFormat::Rgba8Srgb,
            address: VtAddress::Clamp,
        }
    }
}

/// Linear light of each sRGB code, scaled to 0..=65535 and rounded. Fixed here rather than
/// computed, so no platform's `powf` changes a cooked byte.
#[rustfmt::skip]
const SRGB_TO_LINEAR16: [u16; 256] = [
    0, 20, 40, 60, 80, 99, 119, 139, 159, 179, 199, 219, 241, 264, 288, 313,
    340, 367, 396, 427, 458, 491, 526, 562, 599, 637, 677, 718, 761, 805, 851, 898,
    947, 997, 1048, 1101, 1156, 1212, 1270, 1330, 1391, 1453, 1517, 1583, 1651, 1720, 1790, 1863,
    1937, 2013, 2090, 2170, 2250, 2333, 2418, 2504, 2592, 2681, 2773, 2866, 2961, 3058, 3157, 3258,
    3360, 3464, 3570, 3678, 3788, 3900, 4014, 4129, 4247, 4366, 4488, 4611, 4736, 4864, 4993, 5124,
    5257, 5392, 5530, 5669, 5810, 5953, 6099, 6246, 6395, 6547, 6700, 6856, 7014, 7174, 7335, 7500,
    7666, 7834, 8004, 8177, 8352, 8528, 8708, 8889, 9072, 9258, 9445, 9635, 9828, 10022, 10219, 10417,
    10619, 10822, 11028, 11235, 11446, 11658, 11873, 12090, 12309, 12530, 12754, 12980, 13209, 13440, 13673, 13909,
    14146, 14387, 14629, 14874, 15122, 15371, 15623, 15878, 16135, 16394, 16656, 16920, 17187, 17456, 17727, 18001,
    18277, 18556, 18837, 19121, 19407, 19696, 19987, 20281, 20577, 20876, 21177, 21481, 21787, 22096, 22407, 22721,
    23038, 23357, 23678, 24002, 24329, 24658, 24990, 25325, 25662, 26001, 26344, 26688, 27036, 27386, 27739, 28094,
    28452, 28813, 29176, 29542, 29911, 30282, 30656, 31033, 31412, 31794, 32179, 32567, 32957, 33350, 33745, 34143,
    34544, 34948, 35355, 35764, 36176, 36591, 37008, 37429, 37852, 38278, 38706, 39138, 39572, 40009, 40449, 40891,
    41337, 41785, 42236, 42690, 43147, 43606, 44069, 44534, 45002, 45473, 45947, 46423, 46903, 47385, 47871, 48359,
    48850, 49344, 49841, 50341, 50844, 51349, 51858, 52369, 52884, 53401, 53921, 54445, 54971, 55500, 56032, 56567,
    57105, 57646, 58190, 58737, 59287, 59840, 60396, 60955, 61517, 62082, 62650, 63221, 63795, 64372, 64952, 65535,
];

/// Linear light of an sRGB code, from 0 to 1: the table the sampler's CPU twin decodes with.
pub fn srgb_to_linear(code: u8) -> f32 {
    f32::from(SRGB_TO_LINEAR16[usize::from(code)]) / 65535.0
}

/// The sRGB code nearest to a linear value on the 16-bit scale; a tie goes to the lower code.
fn linear16_to_srgb(value: u32) -> u8 {
    let at = SRGB_TO_LINEAR16.partition_point(|&v| u32::from(v) < value);
    if at == 0 {
        return 0;
    }
    if at == 256 {
        return 255;
    }
    let above = u32::from(SRGB_TO_LINEAR16[at]) - value;
    let below = value - u32::from(SRGB_TO_LINEAR16[at - 1]);
    if below <= above {
        (at - 1) as u8
    } else {
        at as u8
    }
}

/// The mean of four texels.
fn average(format: VtPageFormat, t: [&[u8]; 4]) -> [u8; 4] {
    let mut out = [0u8; 4];
    for c in 0..4 {
        out[c] = if format == VtPageFormat::Rgba8Srgb && c < 3 {
            let sum: u32 = t
                .iter()
                .map(|p| u32::from(SRGB_TO_LINEAR16[usize::from(p[c])]))
                .sum();
            linear16_to_srgb((sum + 2) / 4)
        } else {
            let sum: u32 = t.iter().map(|p| u32::from(p[c])).sum();
            ((sum + 2) / 4) as u8
        };
    }
    out
}

/// Rows of a mip filtered in one job.
const BAND_ROWS: usize = 32;

/// The next mip down of a `w` × `h` image.
fn half(jobs: &JobSystem, format: VtPageFormat, src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let (w, nw) = (w as usize, nw as usize);
    let bands: Vec<OnceLock<Vec<u8>>> = (0..(nh as usize).div_ceil(BAND_ROWS))
        .map(|_| OnceLock::new())
        .collect();
    jobs.parallel_for(0..bands.len(), 1, |band| {
        let rows = band * BAND_ROWS..((band + 1) * BAND_ROWS).min(nh as usize);
        let mut out = Vec::with_capacity(rows.len() * nw * 4);
        for y in rows {
            let y0 = (2 * y).min(h as usize - 1);
            let y1 = (2 * y + 1).min(h as usize - 1);
            for x in 0..nw {
                let x0 = (2 * x).min(w - 1);
                let x1 = (2 * x + 1).min(w - 1);
                let at = |x: usize, y: usize| &src[(y * w + x) * 4..(y * w + x) * 4 + 4];
                out.extend_from_slice(&average(
                    format,
                    [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)],
                ));
            }
        }
        bands[band].set(out).expect("each band is filtered once");
    });
    bands
        .into_iter()
        .flat_map(|band| band.into_inner().expect("every band was filtered"))
        .collect()
}

/// Cooks `rgba` (`width` × `height` RGBA8 texels, rows in order) into an `MVTX` file.
pub fn cook_virtual_texture(
    width: u32,
    height: u32,
    rgba: &[u8],
    desc: &VtCookDesc,
    jobs: &JobSystem,
) -> Result<Vec<u8>, VtError> {
    let layout = VtLayout::new(width, height, desc.page_texels, VT_BORDER)?;
    let expected = width as usize * height as usize * 4;
    if rgba.len() != expected {
        return Err(VtError::Layout(format!(
            "{width}x{height} needs {expected} bytes of RGBA8, got {}",
            rgba.len()
        )));
    }

    // Every mip, then the fallback: the top mip filtered down to one texel.
    let mut mips = vec![rgba.to_vec()];
    for m in 1..layout.mips() {
        let (w, h) = layout.mip_size(m - 1);
        let next = half(jobs, desc.format, &mips[m as usize - 1], w, h);
        mips.push(next);
    }
    let (mut w, mut h) = layout.mip_size(layout.top_mip());
    let mut top = mips.last().expect("at least one mip").clone();
    while w > 1 || h > 1 {
        top = half(jobs, desc.format, &top, w, h);
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
    }
    let fallback = [top[0], top[1], top[2], top[3]];

    let page_bytes = layout.page_bytes();
    let count = layout.page_count() as usize;
    let prefix = VtIndex::HEADER_BYTES as u64 + count as u64 * 12;
    let total_bytes = prefix + (count * page_bytes) as u64;
    let header = VtHeader {
        layout,
        format: desc.format,
        address: desc.address,
        fallback,
        total_bytes,
    };
    let ranges: Vec<(u64, u32)> = (0..count)
        .map(|i| (prefix + (i * page_bytes) as u64, page_bytes as u32))
        .collect();
    let mut out = VtIndex::from_parts(header, ranges).encode();
    debug_assert_eq!(out.len() as u64, prefix);

    // Pages, in index order, each cut by its own job into its own place.
    let mut pages = vec![0u8; count * page_bytes];
    let mut keys = Vec::with_capacity(count);
    for m in 0..layout.mips() {
        let (px, py) = layout.pages(m);
        for y in 0..py {
            for x in 0..px {
                keys.push((m, x, y));
            }
        }
    }
    let slots: Vec<Mutex<&mut [u8]>> = pages.chunks_exact_mut(page_bytes).map(Mutex::new).collect();
    let side = layout.slot_texels() as usize;
    let border = i64::from(layout.border);
    let page = i64::from(layout.page_texels);
    jobs.parallel_for(0..count, 4, |i| {
        let (m, x, y) = keys[i];
        let (w, h) = layout.mip_size(m);
        let src = &mips[m as usize];
        let mut slot = slots[i].lock().unwrap_or_else(|p| p.into_inner());
        for j in 0..side {
            let sy = desc
                .address
                .apply(i64::from(y) * page + j as i64 - border, h) as usize;
            for k in 0..side {
                let sx = desc
                    .address
                    .apply(i64::from(x) * page + k as i64 - border, w)
                    as usize;
                let from = (sy * w as usize + sx) * 4;
                let to = (j * side + k) * 4;
                slot[to..to + 4].copy_from_slice(&src[from..from + 4]);
            }
        }
    });
    drop(slots);
    out.extend_from_slice(&pages);
    debug_assert_eq!(out.len() as u64, total_bytes);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_srgb_table_round_trips_every_code() {
        for code in 0..=255u8 {
            assert_eq!(
                linear16_to_srgb(u32::from(SRGB_TO_LINEAR16[usize::from(code)])),
                code
            );
        }
        assert_eq!(linear16_to_srgb(65535), 255);
        assert_eq!(linear16_to_srgb(0), 0);
    }

    #[test]
    fn srgb_is_averaged_in_linear_light() {
        let black = [0u8, 0, 0, 0];
        let white = [255u8, 255, 255, 255];
        let mixed = average(VtPageFormat::Rgba8Srgb, [&black, &white, &black, &white]);
        // Half of full linear light is sRGB 188, not 128; alpha averages as it is.
        assert_eq!(mixed, [188, 188, 188, 128]);
        let plain = average(VtPageFormat::Rgba8Unorm, [&black, &white, &black, &white]);
        assert_eq!(plain, [128, 128, 128, 128]);
    }
}
