//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_asset_format::wire::{Reader, Writer};
use euc_asset_format::{
    ClipEvent, ClipIr, ClipMode, CookedTexture, FormatError, MarkShape, SheetFrame, SheetLayout,
    SheetMark, SpriteSheetIr, TextureFormat, TextureUsage,
};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// Bytes that look like block data: a counter mixed so every BC mode byte turns up.
fn noise(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed) ^ (i >> 3) as u8)
        .collect()
}

/// A texture with every level its format needs, filled with `noise`.
fn texture(format: TextureFormat, usage: TextureUsage, width: u32, height: u32) -> CookedTexture {
    let mut texture = CookedTexture {
        name: format.as_str().into(),
        format,
        usage,
        width,
        height,
        mips: Vec::new(),
    };
    let levels = 32 - width.max(height).leading_zeros();
    for level in 0..levels as usize {
        let (w, h) = texture.level_size(level);
        let bytes = format.level_bytes(w, h).unwrap();
        texture.mips.push(noise(bytes, level as u8));
    }
    texture
}

fn textures() -> Vec<Vec<u8>> {
    let mut bc7 = texture(TextureFormat::Bc7Srgb, TextureUsage::Color, 8, 4);
    // Mode 6 blocks (bit 6 set, bits 0 to 5 clear) always decode.
    for mip in &mut bc7.mips {
        for block in mip.chunks_mut(16) {
            block[0] = 0x40;
        }
    }
    [
        texture(TextureFormat::Rgba8, TextureUsage::Data, 1, 1),
        texture(TextureFormat::Rgba8Srgb, TextureUsage::Pixel, 3, 2),
        bc7,
        texture(TextureFormat::Bc7, TextureUsage::Linear, 4, 4),
        texture(TextureFormat::Bc5, TextureUsage::Normal, 8, 8),
        texture(TextureFormat::Rgba16F, TextureUsage::Color, 2, 2),
        texture(TextureFormat::Bc6h, TextureUsage::Color, 4, 8),
    ]
    .iter()
    .map(CookedTexture::encode)
    .collect()
}

fn idle() -> ClipIr {
    ClipIr {
        name: "idle".into(),
        durations_ms: vec![100, 200],
        mode: ClipMode::PingPong,
        repeat: Some(3),
        events: vec![ClipEvent {
            name: "step".into(),
            frame: 1,
        }],
    }
}

fn grid() -> SpriteSheetIr {
    SpriteSheetIr {
        rgba: (0..8).collect(),
        texture_size: [2, 1],
        directions: 1,
        first: 0.5,
        clockwise: true,
        layout: SheetLayout::Grid {
            frame: [1, 1],
            anchor: [-1, 2],
        },
        clips: vec![idle()],
        marks: Vec::new(),
    }
}

fn table() -> SpriteSheetIr {
    SpriteSheetIr {
        directions: 2,
        layout: SheetLayout::Table {
            frames: vec![
                SheetFrame::new([0, 0, 1, 1], [0, 1]),
                SheetFrame::new([1, 0, 1, 1], [-3, 4]),
            ],
            runs: vec![vec![vec![0, 1], vec![1, 1]], vec![vec![0], vec![1]]],
        },
        clips: vec![
            idle(),
            ClipIr {
                name: "run".into(),
                durations_ms: vec![0],
                mode: ClipMode::Reverse,
                repeat: None,
                events: Vec::new(),
            },
        ],
        ..grid()
    }
}

/// A version 1 record (a grid, its frame size before `directions`), as old cooks wrote it.
fn version_1() -> Vec<u8> {
    let mut w = Writer::with_magic(b"MSPR", 1);
    for v in [2u32, 1, 1, 1, 1, 0.25f32.to_bits()] {
        w.u32(v);
    }
    w.bool(false);
    w.u32(0);
    w.u32(0);
    w.len(0);
    w.blob(&[0; 8]);
    w.finish()
}

fn sheets() -> Vec<Vec<u8>> {
    let mut walk = table();
    walk.clips[0].mode = ClipMode::PingPongReverse;
    walk.clips[0].repeat = None;
    vec![
        grid().encode(),
        table().encode(),
        SpriteSheetIr {
            marks: vec![
                SheetMark {
                    frame: 0,
                    name: "hurt".into(),
                    shape: MarkShape::Rect {
                        at: [-1, -2],
                        size: [2, 2],
                    },
                },
                SheetMark {
                    frame: 1,
                    name: "muzzle".into(),
                    shape: MarkShape::Point([3, -1]),
                },
            ],
            ..table()
        }
        .encode(),
        walk.encode(),
        version_1(),
    ]
}

/// A mix of the wire codec's generic values, as the pipeline's records nest them.
#[derive(Debug)]
struct Values {
    names: Vec<String>,
    lists: Vec<Vec<u32>>,
    point: Option<[u16; 3]>,
    flags: Vec<Option<bool>>,
    tail: Vec<[f32; 2]>,
}

fn encode_values(v: &Values) -> Vec<u8> {
    let mut w = Writer::with_magic(b"WFUZ", 1);
    w.put(&v.names);
    w.put(&v.lists);
    w.put(&v.point);
    w.put(&v.flags);
    w.put(&v.tail);
    w.finish()
}

fn decode_values(bytes: &[u8]) -> Result<Values, FormatError> {
    let (mut r, _) = Reader::with_magic(bytes, b"WFUZ", 1, "wire values")?;
    let v = Values {
        names: r.get()?,
        lists: r.get()?,
        point: r.get()?,
        flags: r.get()?,
        tail: r.get()?,
    };
    r.end()?;
    Ok(v)
}

fn values() -> Vec<Vec<u8>> {
    let empty = Values {
        names: Vec::new(),
        lists: Vec::new(),
        point: None,
        flags: Vec::new(),
        tail: Vec::new(),
    };
    let rich = Values {
        names: vec!["a".into(), String::new(), "mesh/hero".into()],
        lists: vec![vec![1, 2, 3], Vec::new(), vec![u32::MAX]],
        point: Some([1, 2, 3]),
        flags: vec![None, Some(true), Some(false)],
        tail: vec![[0.5, -1.0], [3.0, 4.0]],
    };
    vec![encode_values(&empty), encode_values(&rich)]
}

#[test]
fn fuzz_decoders() {
    let textures = textures();
    let sheets = sheets();
    let values = values();
    for seed in &textures {
        assert!(CookedTexture::decode(seed).is_ok());
    }
    for seed in &sheets {
        assert!(SpriteSheetIr::decode(seed).is_ok());
    }
    for seed in &values {
        assert!(decode_values(seed).is_ok());
    }

    Fuzzer::new(Some(PROBE))
        // A reader decodes a level to RGBA next: BC7 and BC5 give 4 bytes a texel from 1 stored
        // byte a texel, and BC6H gives 8 (half-float RGBA) from 1, inside the default bound.
        .target(Target::new("asset_texture_mtex", textures, |bytes| {
            round_trip(bytes, CookedTexture::decode, CookedTexture::encode);
            if let Ok(texture) = CookedTexture::decode(bytes) {
                for level in 0..texture.mips.len().min(2) {
                    let _ = texture.level_rgba8(level);
                    let _ = texture.level_rgba16f(level);
                }
            }
        }))
        .target(Target::new("asset_sprite_sheet", sheets, |bytes| {
            round_trip(bytes, SpriteSheetIr::decode, SpriteSheetIr::encode);
            if let Ok(sheet) = SpriteSheetIr::decode(bytes) {
                for clip in &sheet.clips {
                    for t in [0, 99, 100, 1_000, u64::MAX] {
                        clip.frame_at(t);
                    }
                    clip.events_between(0, 1_000);
                    clip.events_between(u64::MAX - 1_000, u64::MAX);
                }
            }
        }))
        .target(Target::new("asset_wire_values", values, |bytes| {
            round_trip(bytes, decode_values, encode_values);
        }))
        .run_or_panic();
}
