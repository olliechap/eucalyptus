//! Shared fixtures: generated images (no game's content), scratch folders and runners.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};

pub const COLOUR: &str = "maps/field.png";
pub const HEIGHTS: &str = "maps/field_h.png";
pub const W: u32 = 70;
pub const H: u32 = 45;

pub fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir()
        .join("euc_voxel_bake_tests")
        .join(format!("{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

pub fn runner(name: &str, workers: usize) -> StepRunner {
    let ddc = Arc::new(DerivedDataCache::open(&scratch(name), 1 << 30).expect("opens"));
    StepRunner::new(ddc).with_workers(workers)
}

/// A colour for every pixel, with clear pixels in diagonal bands (holes under `Alpha`).
pub fn colour_rgba(salt: u8) -> Vec<u8> {
    (0..H)
        .flat_map(|y| {
            (0..W).flat_map(move |x| {
                let clear = (x / 7 + y / 5) % 9 == 4;
                [
                    (x as u8).wrapping_mul(3) ^ salt,
                    (y as u8).wrapping_mul(5),
                    (x ^ y) as u8,
                    if clear { 0 } else { 255 },
                ]
            })
        })
        .collect()
}

/// Heights in the green channel (0 to 6), 9 where a hole is.
pub fn height_rgba() -> Vec<u8> {
    (0..H)
        .flat_map(|y| {
            (0..W).flat_map(move |x| {
                let g = if (x + 2 * y) % 23 == 0 {
                    9
                } else {
                    ((x / 6 + y / 4) % 7) as u8
                };
                [200, g, 17, 255]
            })
        })
        .collect()
}

pub fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    euc_asset_pipeline::encode_png(w, h, rgba).expect("encodes")
}

/// The content files a bake reads.
pub fn files(salt: u8) -> BTreeMap<String, Vec<u8>> {
    BTreeMap::from([
        (COLOUR.to_string(), png(W, H, &colour_rgba(salt))),
        (HEIGHTS.to_string(), png(W, H, &height_rgba())),
    ])
}

pub fn reader(files: &BTreeMap<String, Vec<u8>>) -> impl Fn(&str) -> Result<Vec<u8>, String> + '_ {
    move |path| {
        files
            .get(path)
            .cloned()
            .ok_or_else(|| format!("no file {path}"))
    }
}
