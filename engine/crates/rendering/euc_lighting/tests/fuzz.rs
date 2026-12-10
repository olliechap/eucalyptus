//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.

use euc_asset_format::{CookedTexture, TextureFormat, TextureUsage};
use euc_lighting::{
    BakedAtlasLayout, BakedCellLighting, BakedChannelLight, BakedKeyLighting, BakedProbeGrid,
    BakedReceiver, CaptureBox, CaptureDesc, CaptureLight, CaptureTerms, CardAxis, Lightmap,
    MeshCard, MeshCards, MeshSdf, ProbeVolume, ReflectionCapture, ShL2, StreamedCapture,
    StreamedCaptures,
};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocBound, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn texture(format: TextureFormat, side: u32) -> CookedTexture {
    CookedTexture {
        name: "t".into(),
        format,
        usage: TextureUsage::Linear,
        width: side,
        height: side,
        mips: vec![vec![7; (side * side) as usize]],
    }
}

fn lightmap(rects: Vec<[u32; 3]>, shadow_sun: bool, shadow_points: u32) -> Lightmap {
    Lightmap {
        width: 8,
        height: 8,
        rects,
        shadow_sun,
        shadow_points,
        irradiance: texture(TextureFormat::Bc6h, 8),
        direction: texture(TextureFormat::Bc7, 8),
        shadow: texture(TextureFormat::Bc7, 8),
    }
}

fn lightmaps() -> Vec<Lightmap> {
    vec![
        lightmap(Vec::new(), false, 0),
        lightmap(vec![[0, 0, 4], [4, 4, 4]], true, 2),
    ]
}

/// A volume as `MPRB` holds it, with or without shadow channels.
fn volume(dims: [u32; 3], channels: bool) -> ProbeVolume {
    let mut v = ProbeVolume::new(at(1.5, -2.0, 3.0), 2.0, dims);
    for (i, p) in v.probes.iter_mut().enumerate() {
        *p = ShL2 {
            coeffs: [[i as f32, 0.5, 0.25]; 9],
        };
    }
    if v.len() > 1 {
        v.valid[1] = false;
    }
    if channels {
        v.shadow_sun = true;
        v.shadow_points = 1;
        v.shadow = vec![[0.5, 0.25, 0.0, 0.0]; v.len()];
    }
    ProbeVolume::from_bytes(&v.to_bytes()).unwrap()
}

fn volumes() -> Vec<ProbeVolume> {
    vec![
        volume([1, 1, 1], false),
        volume([2, 3, 2], false),
        volume([2, 2, 1], true),
    ]
}

fn cards() -> Vec<MeshCards> {
    let full = MeshCards {
        mesh_min: [-1.0, 0.0, -1.0],
        mesh_max: [1.0, 2.0, 1.0],
        coverage: 0.875,
        sdf_fallback: false,
        cards: vec![
            MeshCard {
                axis: CardAxis::PosX,
                obb_min: [0.5, 0.0, -1.0],
                obb_max: [1.0, 2.0, 1.0],
                resolution_log2: [5, 4],
            },
            MeshCard {
                axis: CardAxis::NegY,
                obb_min: [-1.0, 0.0, -1.0],
                obb_max: [1.0, 0.0, 1.0],
                resolution_log2: [4, 4],
            },
        ],
    };
    let empty = MeshCards {
        coverage: 0.0,
        sdf_fallback: true,
        cards: Vec::new(),
        ..full.clone()
    };
    vec![empty, full]
}

fn cell(probes: bool, atlas: bool) -> BakedCellLighting {
    let layout = BakedAtlasLayout::of(&lightmap(vec![[0, 0, 4], [4, 0, 4]], true, 1));
    BakedCellLighting {
        keys: vec![Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.6, 0.8, 0.0)],
        key_assets: vec![7, 0xabcd_ef01_2345_6789_0000_1111_2222_3333],
        probes: probes.then(|| BakedProbeGrid::of(&volume([2, 2, 3], true))),
        lightmap: atlas.then_some(layout),
        receivers: if atlas {
            vec![
                BakedReceiver {
                    instance: 3,
                    rect: 0,
                },
                BakedReceiver {
                    instance: 5,
                    rect: 1,
                },
            ]
        } else {
            Vec::new()
        },
        casters: if atlas { vec![0, 1, 2, 4] } else { Vec::new() },
        channel_lights: if probes || atlas {
            vec![BakedChannelLight {
                cell: 0x0123_4567,
                index: 2,
                position: at(3.0, 4.5, -2.25),
            }]
        } else {
            Vec::new()
        },
    }
}

fn keys() -> Vec<BakedKeyLighting> {
    vec![
        BakedKeyLighting {
            key: 0,
            probes: None,
            lightmap: None,
        },
        BakedKeyLighting {
            key: 1,
            probes: Some(volume([2, 2, 1], true)),
            lightmap: Some(lightmap(vec![[0, 0, 4]], true, 1)),
        },
    ]
}

fn room(face: u32) -> CaptureDesc {
    CaptureDesc::new(
        WorldPos::ORIGIN,
        CaptureBox::axis_aligned(WorldPos::ORIGIN, Vec3::new(2.0, 1.5, 3.0)),
    )
    .with_face_size(face)
    .with_blend(0.5)
}

/// A capture of halves: one flat colour per face, every mip the same.
fn halves(face: u32, tint: f32) -> ReflectionCapture {
    let desc = room(face);
    let levels = (0..desc.mips())
        .map(|m| {
            let s = (face >> m) as usize;
            (0..6 * s * s)
                .map(|t| [tint + (t / (s * s)) as f32 * 0.25, 0.5, 0.125])
                .collect()
        })
        .collect();
    ReflectionCapture::from_levels(desc, levels).unwrap()
}

/// A mode 11 BC6H block of one colour (both endpoints its top 10 bits of each half).
fn flat_bc6h(c: [u16; 3]) -> [u8; 16] {
    let e = c.map(|v| u64::from(v >> 6) & 0x3ff);
    let mut bits: u128 = 0b00011;
    let mut at = 5;
    for v in e.iter().chain(&e) {
        bits |= u128::from(*v) << at;
        at += 10;
    }
    bits.to_le_bytes()
}

fn bc6h(face: u32) -> ReflectionCapture {
    let desc = room(face);
    let levels = (0..desc.mips())
        .map(|m| {
            let across = ((face >> m) as usize).div_ceil(4);
            (0..6 * across * across)
                .flat_map(|b| flat_bc6h([0x3c00, 0x3800 + b as u16, 0x3000]))
                .collect()
        })
        .collect();
    ReflectionCapture::from_bc6h(desc, levels).unwrap()
}

fn captures() -> Vec<ReflectionCapture> {
    let keys = [Vec3::new(0.6, 0.8, 0.0)];
    let relit = halves(8, 0.1)
        .with_terms(CaptureTerms {
            bake_light: CaptureLight {
                sun_direction: Some(Vec3::new(0.0, -1.0, 0.0)),
                sun: [3.0, 2.0, 1.0],
                sky: [0.3; 3],
                sky_lower: [0.1; 3],
            },
            sun_keys: keys.to_vec(),
            terms: (0..4).map(|k| halves(8, 0.05 * k as f32)).collect(),
        })
        .unwrap();
    vec![halves(8, 1.0), bc6h(8), relit]
}

fn sdfs() -> Vec<MeshSdf> {
    let mut data = vec![0i8; 512];
    for z in 0..8 {
        for y in 0..8 {
            for x in 0..8 {
                let d = (x as f32 - 3.5) / 4.0;
                data[x + 8 * (y + 8 * z)] = (d.clamp(-1.0, 1.0) * 127.0).round() as i8;
            }
        }
    }
    let plane = MeshSdf {
        mesh_min: [3.5, 0.0, 0.0],
        mesh_max: [3.5, 7.0, 7.0],
        lattice_min: [0.0; 3],
        voxel: 1.0,
        band_voxels: 4.0,
        two_sided: false,
        bricks: [2, 1, 1],
        index: vec![0, euc_lighting::mesh_sdf::MESH_SDF_EMPTY | 3],
        data,
    };
    let empty = MeshSdf {
        two_sided: true,
        bricks: [1, 1, 1],
        index: vec![
            euc_lighting::mesh_sdf::MESH_SDF_EMPTY | euc_lighting::mesh_sdf::MESH_SDF_INSIDE | 2,
        ],
        data: Vec::new(),
        ..plane.clone()
    };
    vec![empty, plane]
}

/// Streamed capture indexes (LGT-27): empty, one plain capture, and relit captures over keys.
fn streamed() -> Vec<StreamedCaptures> {
    let desc = CaptureDesc::new(
        at(4.0, 1.5, -2.0),
        CaptureBox::axis_aligned(at(4.0, 2.0, -2.0), Vec3::new(3.0, 2.0, 3.0)),
    )
    .with_face_size(16);
    let plain = StreamedCapture {
        index: 0,
        desc,
        encoding: euc_lighting::CaptureEncoding::Bc6h,
        relit: false,
        base_asset: 0x10,
        key_assets: Vec::new(),
    };
    let relit = StreamedCapture {
        index: 2,
        relit: true,
        base_asset: 0x20,
        key_assets: vec![0x21, 0x22],
        ..plain.clone()
    };
    vec![
        StreamedCaptures::default(),
        StreamedCaptures {
            sun_keys: Vec::new(),
            captures: vec![plain.clone()],
        },
        StreamedCaptures {
            sun_keys: vec![Vec3::Y, Vec3::new(0.6, 0.8, 0.0)],
            captures: vec![plain, relit],
        },
    ]
}

fn encoded<T>(values: Vec<T>, encode: impl Fn(&T) -> Vec<u8>) -> Vec<Vec<u8>> {
    values.iter().map(encode).collect()
}

#[test]
fn fuzz_decoders() {
    let lightmap_seeds = encoded(lightmaps(), Lightmap::encode);
    let probe_seeds = encoded(volumes(), ProbeVolume::to_bytes);
    let card_seeds = encoded(cards(), MeshCards::to_bytes);
    let cell_seeds = encoded(
        vec![cell(false, false), cell(true, false), cell(true, true)],
        BakedCellLighting::encode,
    );
    let key_seeds = encoded(keys(), BakedKeyLighting::encode);
    let capture_seeds = encoded(captures(), ReflectionCapture::to_bytes);
    let mut sdf_seeds = encoded(sdfs(), MeshSdf::to_bytes);
    // Version 1, which still reads (LGT-49).
    sdf_seeds.extend(encoded(sdfs(), MeshSdf::to_bytes_v1));
    let streamed_seeds = encoded(streamed(), StreamedCaptures::encode);
    for s in &streamed_seeds {
        StreamedCaptures::decode(s).unwrap();
    }
    for s in &lightmap_seeds {
        Lightmap::decode(s).unwrap();
    }
    for s in &probe_seeds {
        ProbeVolume::from_bytes(s).unwrap();
    }
    for s in &card_seeds {
        MeshCards::from_bytes(s).unwrap();
    }
    for s in &cell_seeds {
        BakedCellLighting::decode(s).unwrap();
    }
    for s in &key_seeds {
        BakedKeyLighting::decode(s).unwrap();
    }
    for s in &capture_seeds {
        ReflectionCapture::from_bytes(s).unwrap();
    }
    for s in &sdf_seeds {
        MeshSdf::from_bytes(s).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new("lighting_lightmap", lightmap_seeds, |bytes| {
            round_trip(bytes, Lightmap::decode, Lightmap::encode);
            if let Ok(l) = Lightmap::decode(bytes) {
                for i in 0..l.rects.len() {
                    let _ = l.scale_offset(i);
                }
                let _ = l.mask_channels();
            }
        }))
        .target(Target::new("lighting_probes", probe_seeds, |bytes| {
            round_trip(bytes, ProbeVolume::from_bytes, ProbeVolume::to_bytes);
            if let Ok(v) = ProbeVolume::from_bytes(bytes) {
                let _ = v.gpu_coefficients();
                let _ = v.sample(v.origin);
                let _ = v.sample_shadow(v.origin);
            }
        }))
        .target(Target::new("lighting_mesh_cards", card_seeds, |bytes| {
            round_trip(bytes, MeshCards::from_bytes, MeshCards::to_bytes);
            if let Ok(c) = MeshCards::from_bytes(bytes) {
                let _ = c.texels();
                let _ = c.card(CardAxis::PosX);
            }
        }))
        .target(Target::new("lighting_baked_cell", cell_seeds, |bytes| {
            round_trip(bytes, BakedCellLighting::decode, BakedCellLighting::encode);
            if let Ok(BakedCellLighting {
                lightmap: Some(l), ..
            }) = BakedCellLighting::decode(bytes)
            {
                let _ = l.to_lightmap();
            }
        }))
        .target(Target::new("lighting_baked_key", key_seeds, |bytes| {
            round_trip(bytes, BakedKeyLighting::decode, BakedKeyLighting::encode);
        }))
        .target(Target::new("lighting_capture", capture_seeds, |bytes| {
            round_trip(
                bytes,
                ReflectionCapture::from_bytes,
                ReflectionCapture::to_bytes,
            );
            if let Ok(c) = ReflectionCapture::from_bytes(bytes) {
                let _ = c.sample(Vec3::new(0.3, 0.8, -0.5), 1.5);
                let _ = c.weight(WorldPos::ORIGIN);
            }
        }))
        .target(Target::new(
            "lighting_streamed_captures",
            streamed_seeds,
            |bytes| {
                round_trip(bytes, StreamedCaptures::decode, StreamedCaptures::encode);
            },
        ))
        .target(
            Target::new("lighting_mesh_sdf", sdf_seeds, |bytes| {
                round_trip(bytes, MeshSdf::from_bytes, MeshSdf::to_bytes);
                if let Ok(s) = MeshSdf::from_bytes(bytes) {
                    let _ = s.sample(s.lattice_min);
                    let _ = s.sample([1.25, 2.5, 3.75]);
                    let _ = s.sample([-1.0e3, 0.0, 1.0e3]);
                }
            })
            // A field's frames are zstd (LGT-49): a 64 KiB piece can come from a 15-byte
            // frame (an 11-byte zstd frame of one repeated byte, and its word), about 4,400
            // times its bytes, once a valid index has named the bricks. Before the index is
            // checked the decoder holds at most the index's frames, about 1 MiB at the grid's
            // cap: the floor.
            .alloc_bound(AllocBound {
                floor: 2 << 20,
                per_byte: 4400,
            }),
        )
        .run_or_panic();
}
