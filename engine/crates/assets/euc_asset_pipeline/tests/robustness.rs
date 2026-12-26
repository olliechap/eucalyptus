//! Mutation runs for every importer: bit flips, byte overwrites, truncations and repeated
//! chunks of a valid fixture. No input may panic an importer or make it ask for more than
//! 64 MiB in one allocation. `cargo test` runs a few cases per importer; the ignored
//! `long_robustness_runs` runs many more (`cargo test -p euc_asset_pipeline --test robustness
//! -- --ignored`). Seeds are fixed and printed with any failure.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;

use euc_asset_pipeline::{
    cook_texture, decode_exr, decode_heightmap, decode_jpeg_texture, decode_ktx2, decode_png,
    decode_sound, decode_texture, decode_wav, encode_base64, encode_exr, encode_jpeg, encode_ktx2,
    encode_png, import_gltf_scene, import_obj, import_sheet_manifest, import_sprite_sheet,
    make_glb, AssetError, AssetFormat, Compression, CookedTexture, FbxWorker, Pixels, SceneIr,
    SheetFrame, SpriteSheetIr, TextureIr, TextureUsage,
};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// The largest single allocation one input may cause.
const MAX_ALLOCATION: u64 = 64 * 1024 * 1024;

/// Cases per importer in `cargo test`, and in the long run.
const SHORT: usize = 500;
const LONG: usize = 50_000;
/// FBX runs in a worker process per input, so it gets fewer.
const FBX_SHORT: usize = 20;
const FBX_LONG: usize = 2_000;

/// One importer at a time, so the allocation peak is this input's.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// xorshift64*: fixed seeds give the same inputs on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// A mutated copy of `valid`.
fn mutate(valid: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut bytes = valid.to_vec();
    for _ in 0..1 + rng.below(4) {
        if bytes.is_empty() {
            break;
        }
        let at = rng.below(bytes.len());
        match rng.below(5) {
            0 | 1 => bytes[at] ^= 1 << rng.below(8),
            2 => bytes[at] = rng.next() as u8,
            // Bytes that read as large lengths or counts.
            3 => {
                for b in bytes.iter_mut().skip(at).take(4) {
                    *b = 0xff;
                }
            }
            _ => {
                let len = 1 + rng.below(64);
                let chunk: Vec<u8> = bytes.iter().skip(at).take(len).copied().collect();
                bytes.splice(at..at, chunk);
            }
        }
    }
    if rng.below(3) == 0 {
        bytes.truncate(rng.below(bytes.len() + 1));
    }
    bytes
}

/// Runs `import` over `cases` mutations of `valid`, failing on a panic or an allocation over
/// [`MAX_ALLOCATION`] with the seed and case to reproduce it.
fn run(name: &str, seed: u64, cases: usize, valid: &[u8], import: impl Fn(&[u8])) {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    import(valid);
    let mut rng = Rng(seed);
    for case in 0..cases {
        let bytes = mutate(valid, &mut rng);
        GLOBAL.reset_largest();
        let outcome = catch_unwind(AssertUnwindSafe(|| import(&bytes)));
        let largest = GLOBAL.largest_allocation();
        assert!(
            outcome.is_ok(),
            "{name} panicked: seed {seed:#x} case {case} ({} bytes)",
            bytes.len()
        );
        assert!(
            largest <= MAX_ALLOCATION,
            "{name} allocated {largest} bytes at once: seed {seed:#x} case {case}"
        );
    }
    println!("{name}: {cases} cases from seed {seed:#x}");
}

fn gradient(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| [(i % w * 31) as u8, (i / w * 17) as u8, 96, 255])
        .collect()
}

fn no_files(path: &str) -> Result<Vec<u8>, AssetError> {
    Err(AssetError::Gltf(format!(
        "no file {path} in a robustness run"
    )))
}

/// A textured triangle with a material: positions, UVs and indices in one buffer.
fn triangle_gltf(uri: Option<&str>) -> (String, Vec<u8>) {
    let mut bin = Vec::new();
    for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend(v.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0] {
        bin.extend(v.to_le_bytes());
    }
    for i in [0u16, 1, 2, 0] {
        bin.extend(i.to_le_bytes());
    }
    let buffer = match uri {
        Some(uri) => format!(r#"{{"byteLength": {}, "uri": "{uri}"}}"#, bin.len()),
        None => format!(r#"{{"byteLength": {}}}"#, bin.len()),
    };
    let json = format!(
        r#"{{
  "asset": {{"version": "2.0"}},
  "scene": 0,
  "scenes": [{{"nodes": [0]}}],
  "nodes": [{{"name": "tri", "mesh": 0, "translation": [1, 2, 3]}}],
  "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0, "TEXCOORD_0": 1}}, "indices": 2, "material": 0}}]}}],
  "materials": [{{"name": "paint", "pbrMetallicRoughness": {{"baseColorFactor": [1, 0.5, 0.25, 1]}}}}],
  "accessors": [
    {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0,0,0], "max": [1,1,0]}},
    {{"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"}},
    {{"bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR"}}
  ],
  "bufferViews": [
    {{"buffer": 0, "byteOffset": 0, "byteLength": 36}},
    {{"buffer": 0, "byteOffset": 36, "byteLength": 24}},
    {{"buffer": 0, "byteOffset": 60, "byteLength": 6}}
  ],
  "buffers": [{buffer}]
}}"#
    );
    (json, bin)
}

fn gltf_fixture() -> Vec<u8> {
    let (_, bin) = triangle_gltf(None);
    let uri = format!(
        "data:application/octet-stream;base64,{}",
        encode_base64(&bin)
    );
    triangle_gltf(Some(&uri)).0.into_bytes()
}

fn glb_fixture() -> Vec<u8> {
    let (json, bin) = triangle_gltf(None);
    make_glb(json.as_bytes(), &bin)
}

fn png_fixture() -> Vec<u8> {
    encode_png(8, 8, &gradient(8, 8)).unwrap()
}

/// An 8x8 16-bit greyscale PNG, built chunk by chunk with its image data stored (uncompressed)
/// in zlib, since the encoder this test links writes 8-bit RGBA only.
fn heightmap_png_fixture() -> Vec<u8> {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&8u32.to_be_bytes());
    ihdr.extend_from_slice(&8u32.to_be_bytes());
    ihdr.extend_from_slice(&[16, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let mut raw = Vec::new();
    for y in 0..8u16 {
        raw.push(0);
        for x in 0..8u16 {
            raw.extend_from_slice(&(x * 4000 + y * 300).to_be_bytes());
        }
    }
    let len = raw.len() as u16;
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend_from_slice(&len.to_le_bytes());
    z.extend_from_slice(&(!len).to_le_bytes());
    z.extend_from_slice(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn exr_fixture() -> Vec<u8> {
    let pixels: Vec<f32> = gradient(4, 4)
        .iter()
        .map(|&b| f32::from(b) / 64.0)
        .collect();
    encode_exr(4, 4, &pixels, true).unwrap()
}

fn wav_fixture() -> Vec<u8> {
    let samples: Vec<i16> = (0..64).map(|i| (i * 512 - 16_000) as i16).collect();
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(48_000u32.to_le_bytes());
    wav.extend((48_000u32 * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

fn jpeg_fixture() -> Vec<u8> {
    encode_jpeg(16, 8, &gradient(16, 8), 85).unwrap()
}

fn ktx2_fixture() -> Vec<u8> {
    let texture = TextureIr {
        name: "tile".into(),
        width: 8,
        height: 8,
        pixels: Pixels::Rgba8(gradient(8, 8)),
        srgb: true,
    };
    let cooked = cook_texture(&texture, TextureUsage::Color, Compression::Block, true).unwrap();
    encode_ktx2(&cooked).unwrap()
}

const OBJ_FIXTURE: &str = "mtllib box.mtl\no box\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n\
vt 0 0\nvt 1 0\nvt 1 1\nvn 0 0 1\ng front\nusemtl red\nf 1/1/1 2/2/1 3/3/1\nf 1/1/1 3/3/1 4/1/1\n";

/// A one-quad ASCII FBX, as the worker test uses.
const FBX_FIXTURE: &str = r#"; FBX 7.4.0 project file
FBXHeaderExtension:  {
	FBXHeaderVersion: 1003
	FBXVersion: 7400
}
GlobalSettings:  {
	Version: 1000
	Properties70:  {
		P: "UpAxis", "int", "Integer", "",2
		P: "UnitScaleFactor", "double", "Number", "",1
	}
}
Objects:  {
	Geometry: 1000, "Geometry::Quad", "Mesh" {
		Vertices: *12 {
			a: 0,0,0,100,0,0,100,0,100,0,0,100
		}
		PolygonVertexIndex: *4 {
			a: 0,1,2,-4
		}
		GeometryVersion: 124
	}
	Model: 2000, "Model::Quad", "Mesh" {
		Version: 232
	}
}
Connections:  {
	C: "OO",2000,0
	C: "OO",1000,2000
}
"#;

/// An Aseprite description of two 4x4 frames, one trimmed, in two direction rows, over
/// `png_fixture`'s 8x8 image.
/// An `.msheet` over [`png_fixture`]: a table with an offset frame and two directions.
const MSHEET_FIXTURE: &str = r#"(
    format: 1,
    image: "hero.png",
    directions: 2,
    layout: Table(
        anchor: (2, 4),
        frames: [
            (rect: (0, 0, 4, 4)),
            (rect: (4, 0, 2, 3), offset: (1, 1)),
            (rect: (0, 4, 8, 4), anchor: (4, 4)),
        ],
    ),
    clips: [
        (
            name: "hop",
            durations_ms: [100, 120],
            mode: PingPong,
            repeat: 2,
            runs: [[0, 1], [1, 2]],
            events: [(name: "land", frame: 1)],
        ),
    ],
)
"#;

const SHEET_FIXTURE: &str = r##"{ "frames": {
  "hero 0": { "frame": { "x": 0, "y": 0, "w": 4, "h": 4 }, "rotated": false, "trimmed": false,
    "spriteSourceSize": { "x": 0, "y": 0, "w": 4, "h": 4 }, "sourceSize": { "w": 4, "h": 4 },
    "duration": 100 },
  "hero 1": { "frame": { "x": 4, "y": 0, "w": 2, "h": 3 }, "rotated": false, "trimmed": true,
    "spriteSourceSize": { "x": 1, "y": 1, "w": 2, "h": 3 }, "sourceSize": { "w": 4, "h": 4 },
    "duration": 120 } },
  "meta": { "app": "https://www.aseprite.org/", "version": "1.3", "image": "hero.png",
    "frameTags": [
      { "name": "walk/0", "from": 0, "to": 0, "direction": "pingpong", "repeat": "2",
        "data": "event: step@0" },
      { "name": "walk/1", "from": 1, "to": 1, "direction": "forward" } ],
    "slices": [ { "name": "anchor", "keys": [
      { "frame": 0, "bounds": { "x": 1, "y": 0, "w": 2, "h": 4 }, "pivot": { "x": 1, "y": 4 } } ] } ] } }"##;

const FLAC_FIXTURE: &[u8] = include_bytes!("fixtures/sounds/two_tones.flac");
const OGG_FIXTURE: &[u8] = include_bytes!("fixtures/sounds/two_tones.ogg");
const MP3_FIXTURE: &[u8] = include_bytes!("fixtures/sounds/two_tones.mp3");

fn read_mtl(path: &str) -> Result<Vec<u8>, AssetError> {
    match path {
        "props/box.mtl" => Ok(b"newmtl red\nKd 1 0 0\n".to_vec()),
        other => no_files(other),
    }
}

/// Every importer once, at `scale` cases each (FBX at `fbx`).
fn every_importer(scale: usize, fbx: usize) {
    run("gltf", 0x676c_5446, scale, &gltf_fixture(), |b| {
        let _ = import_gltf_scene("props/tri.gltf", b, &mut no_files);
    });
    run("glb", 0x676c_6231, scale, &glb_fixture(), |b| {
        let _ = import_gltf_scene("props/tri.glb", b, &mut no_files);
    });
    run("png", 0x504e_4721, scale, &png_fixture(), |b| {
        let _ = decode_png(b);
        let _ = decode_texture(b);
    });
    // Heightmaps (APIPE-11): a 16-bit PNG, and a RAW with and without its size.
    run(
        "heightmap png",
        0x4847_4d31,
        scale,
        &heightmap_png_fixture(),
        |b| {
            let _ = decode_heightmap(b, None);
        },
    );
    let raw: Vec<u8> = (0..64u16).flat_map(|v| (v * 1000).to_le_bytes()).collect();
    run("heightmap raw", 0x4847_4d32, scale, &raw, |b| {
        let _ = decode_heightmap(b, None);
        let _ = decode_heightmap(b, Some((8, 8)));
    });
    run("exr", 0x4558_5221, scale, &exr_fixture(), |b| {
        let _ = decode_exr(b);
    });
    run("wav", 0x5741_5621, scale, &wav_fixture(), |b| {
        let _ = decode_wav(b);
    });
    // FLAC, Ogg Vorbis and MP3 (AUD-28).
    for (name, seed, format, fixture) in [
        ("flac", 0x664c_6143, AssetFormat::Flac, FLAC_FIXTURE),
        ("ogg", 0x4f67_6753, AssetFormat::Ogg, OGG_FIXTURE),
        ("mp3", 0x4d50_3321, AssetFormat::Mp3, MP3_FIXTURE),
    ] {
        run(name, seed, scale, fixture, |b| {
            let _ = decode_sound(format, b);
        });
    }
    run("jpeg", 0x4a50_4721, scale, &jpeg_fixture(), |b| {
        let _ = decode_jpeg_texture(b);
    });
    run("ktx2", 0x4b54_5821, scale, &ktx2_fixture(), |b| {
        let _ = decode_ktx2(b);
        let _ = decode_texture(b);
    });
    run("obj", 0x4f42_4a22, scale, OBJ_FIXTURE.as_bytes(), |b| {
        let _ = import_obj("props/box.obj", b, &mut |p, _| read_mtl(p));
    });
    // The sprite sheet importer: its description mutated over a valid image, its image mutated
    // under a valid description, and its cooked record.
    let png = png_fixture();
    run(
        "sprite sheet",
        0x5350_5231,
        scale,
        SHEET_FIXTURE.as_bytes(),
        |b| {
            let _ = import_sprite_sheet("chars/hero.sheet.json", b, None, &mut |_| Ok(png.clone()));
        },
    );
    // The manifest importer: its RON mutated over a valid image.
    run(
        "sprite sheet manifest",
        0x4d53_4854,
        scale,
        MSHEET_FIXTURE.as_bytes(),
        |b| {
            let _ = import_sheet_manifest("chars/hero.msheet", b, None, &mut |_| Ok(png.clone()));
        },
    );
    run(
        "sprite sheet image",
        0x5350_5232,
        scale,
        &png_fixture(),
        |b| {
            let _ = import_sprite_sheet(
                "chars/hero.sheet.json",
                SHEET_FIXTURE.as_bytes(),
                None,
                &mut |_| Ok(b.to_vec()),
            );
        },
    );
    let (sheet, _) = import_sprite_sheet(
        "chars/hero.sheet.json",
        SHEET_FIXTURE.as_bytes(),
        None,
        &mut |_| Ok(png_fixture()),
    )
    .unwrap();
    // The importer writes `MSPR` v2 with a frame table (APIPE-20).
    run(
        "sprite sheet record",
        0x5350_5233,
        scale,
        &sheet.encode(),
        |b| {
            let _ = SpriteSheetIr::decode(b);
        },
    );
    // A v2 grid, and a v1 record (APIPE-17's layout), which decodes as a grid.
    let grid = SpriteSheetIr {
        layout: euc_asset_pipeline::SheetLayout::Grid {
            frame: [4, 4],
            anchor: [2, 4],
        },
        clips: sheet.clips[..1].to_vec(),
        ..sheet.clone()
    };
    run(
        "sprite sheet grid record",
        0x5350_5234,
        scale,
        &grid.encode(),
        |b| {
            let _ = SpriteSheetIr::decode(b);
        },
    );
    let mut v1 = euc_asset_pipeline::wire::Writer::with_magic(b"MSPR", 1);
    for v in [8, 8, 4, 4, 2, 0] {
        v1.u32(v);
    }
    v1.bool(false);
    v1.u32(2);
    v1.u32(4);
    v1.len(1);
    v1.str("walk");
    v1.len(1);
    v1.u32(100);
    v1.u8(0);
    v1.u32(0);
    v1.len(0);
    v1.blob(&grid.rgba);
    let v1 = v1.finish();
    assert!(SpriteSheetIr::decode(&v1).is_ok(), "the v1 fixture decodes");
    run("sprite sheet v1 record", 0x5350_5235, scale, &v1, |b| {
        let _ = SpriteSheetIr::decode(b);
    });
    // The cooked texture record, read back at run time (APIPE-25): an uncompressed cook and a
    // block cook, each decoded and every level read.
    for (name, seed, compression) in [
        ("mtex", 0x4d54_4558, Compression::Uncompressed),
        ("mtex block", 0x4d54_4542, Compression::Block),
    ] {
        let texture = TextureIr {
            name: "grad".into(),
            width: 8,
            height: 8,
            pixels: Pixels::Rgba8(gradient(8, 8)),
            srgb: true,
        };
        let cooked = cook_texture(&texture, TextureUsage::Color, compression, true).unwrap();
        run(name, seed, scale, &cooked.encode(), |b| {
            if let Ok(texture) = CookedTexture::decode(b) {
                for level in 0..texture.mips.len() {
                    let _ = texture.level_rgba8(level);
                    let _ = texture.level_rgba16f(level);
                }
            }
        });
    }
    // What the FBX worker hands back is read in this process; the FBX bytes go to the worker.
    let scene = import_gltf_scene("props/tri.glb", &glb_fixture(), &mut no_files).unwrap();
    run(
        "fbx worker output",
        0x4d49_5230,
        scale,
        &scene.encode(),
        |b| {
            let _ = SceneIr::decode(b);
        },
    );
    let (sheet, warnings) = import_sheet_manifest(
        "chars/hero.msheet",
        MSHEET_FIXTURE.as_bytes(),
        None,
        &mut |path| {
            assert_eq!(path, "chars/hero.png");
            Ok(png_fixture())
        },
    )
    .unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!((sheet.texture_size, sheet.directions), ([8, 8], 2));
    let worker = FbxWorker::with_program(env!("CARGO_BIN_EXE_eucalyptus-cook"));
    run(
        "fbx worker input",
        0x4642_5821,
        fbx,
        FBX_FIXTURE.as_bytes(),
        |b| {
            let _ = worker.import(b);
        },
    );
}

#[test]
fn mutated_inputs_never_panic_or_overallocate() {
    every_importer(SHORT, FBX_SHORT);
}

#[test]
#[ignore = "long run: cargo test -p euc_asset_pipeline --test robustness -- --ignored"]
fn long_robustness_runs() {
    every_importer(LONG, FBX_LONG);
}

/// A small description with many tags spanning every frame is refused within the allocation
/// bound, before anything per frame is collected for each tag.
#[test]
fn many_wide_tags_stay_within_the_allocation_bound() {
    let mut json = String::from(r#"{ "frames": ["#);
    for i in 0..65_536 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(
            r#"{"frame":{"x":0,"y":0,"w":1,"h":1},"rotated":false,"sourceSize":{"w":1,"h":1},"duration":1}"#,
        );
    }
    json.push_str(
        r#"], "meta": { "app": "https://www.aseprite.org/", "image": "hero.png", "frameTags": ["#,
    );
    for i in 0..2000 {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(r#"{{"name":"t{i}","from":0,"to":65535}}"#));
    }
    json.push_str("] } }");
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    GLOBAL.reset_largest();
    let result = import_sprite_sheet("chars/hero.sheet.json", json.as_bytes(), None, &mut |_| {
        panic!("the image is read only after the sizes are checked")
    });
    let largest = GLOBAL.largest_allocation();
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("runs list more than 131072 frames"));
    assert!(largest <= MAX_ALLOCATION, "{largest} bytes at once");
}

/// A description just under the 16 MiB limit whose `meta` holds `body`, padded with spaces.
/// It has one frame, so only the list under test is long.
fn sheet_with_meta(body: &str, fill: impl Fn(&mut String, usize)) -> String {
    const LIMIT: usize = 16 << 20;
    let mut json = String::with_capacity(LIMIT);
    json.push_str(
        r#"{ "frames": [{"frame":{"x":0,"y":0,"w":1,"h":1},"sourceSize":{"w":1,"h":1}}], "meta": { "app": "https://www.aseprite.org/", "image": "hero.png", "#,
    );
    let (head, tail) = body.split_once("...").expect("where the list goes");
    json.push_str(head);
    let room = LIMIT - json.len() - tail.len() - 4;
    fill(&mut json, room);
    json.push_str(tail);
    json.push_str(" } }");
    assert!(
        json.len() <= LIMIT && json.len() > LIMIT - 64,
        "{}",
        json.len()
    );
    json
}

/// `item` repeated, comma separated, to fill `room` bytes.
fn repeated(item: &'static str) -> impl Fn(&mut String, usize) {
    move |json, room| {
        for i in 0..(room + 1) / (item.len() + 1) {
            if i > 0 {
                json.push(',');
            }
            json.push_str(item);
        }
    }
}

/// Lists the description sizes by its own text are refused as they are read: a file inside
/// the 16 MiB limit cannot make a vector grow past the allocation bound. Each case fills the
/// file with the smallest items the list accepts, which is the most a file can hold.
#[test]
fn long_lists_in_a_description_stay_within_the_allocation_bound() {
    let cases: [(&str, &str, &'static str, &str); 7] = [
        (
            "a repeat that is a long array",
            r#""frameTags": [{"name":"t","from":0,"to":0,"repeat":[...]}]"#,
            "0",
            "repeat is not a count",
        ),
        (
            "a repeat that is a long array of arrays",
            r#""frameTags": [{"name":"t","from":0,"to":0,"repeat":[...]}]"#,
            "[]",
            "repeat is not a count",
        ),
        (
            "a repeat that is a long object",
            r#""frameTags": [{"name":"t","from":0,"to":0,"repeat":{"a":[...]}}]"#,
            "{}",
            "repeat is not a count",
        ),
        (
            "many tags in array form",
            r#""frameTags": [...]"#,
            r#"["",0,0]"#,
            "runs list more than 131072 frames",
        ),
        (
            "many tags in object form",
            r#""frameTags": [...]"#,
            r#"{"name":"","from":0,"to":0}"#,
            "runs list more than 131072 frames",
        ),
        (
            "many slices",
            r#""slices": [...]"#,
            r#"["",[]]"#,
            "more than 65536 slices",
        ),
        (
            "many keys in one slice",
            r#""slices": [{"name":"anchor","keys":[...]}]"#,
            "[0,[0,0,0,0]]",
            "more than 65536 keys in a slice",
        ),
    ];
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    for (what, body, item, want) in cases {
        let json = sheet_with_meta(body, repeated(item));
        GLOBAL.reset_largest();
        let result =
            import_sprite_sheet("chars/hero.sheet.json", json.as_bytes(), None, &mut |_| {
                // A `repeat` is judged with its clip, after the image; the lists never get
                // that far.
                assert!(want.contains("repeat"), "{what}: the image was read");
                Ok(png_fixture())
            });
        let largest = GLOBAL.largest_allocation();
        let error = result.expect_err(what).to_string();
        assert!(error.contains(want), "{what}: {error}");
        assert!(largest <= MAX_ALLOCATION, "{what}: {largest} bytes at once");
        // Nothing near the size of the file is asked for either: the lists stop at their
        // limits, long before the file's 16 MiB of items.
        assert!(largest <= 16 << 20, "{what}: {largest} bytes at once");
    }
}

/// A manifest just under the 16 MiB limit with `body` in place of its clips, padded by `fill`.
fn manifest_with(body: &str, fill: impl Fn(&mut String, usize)) -> String {
    const LIMIT: usize = 16 << 20;
    let mut text = String::with_capacity(LIMIT);
    text.push_str(r#"(format: 1, image: "hero.png", "#);
    let (head, tail) = body.split_once("...").expect("where the list goes");
    text.push_str(head);
    let room = LIMIT - text.len() - tail.len() - 1;
    fill(&mut text, room);
    text.push_str(tail);
    text.push(')');
    assert!(
        text.len() <= LIMIT && text.len() > LIMIT - 64,
        "{}",
        text.len()
    );
    text
}

/// Every list a manifest holds is refused as it is read: frames, durations, runs and events,
/// each filling the file at the 16 MiB limit with the smallest items it accepts.
#[test]
fn long_lists_in_a_manifest_stay_within_the_allocation_bound() {
    let grid = r#"layout: Grid(frame: (1, 1)), "#;
    let table = r#"layout: Table(frames: [(rect: (0, 0, 1, 1))]), "#;
    let cases: [(&str, String, &'static str, &str); 6] = [
        (
            "many frames",
            r#"layout: Table(frames: [...]), clips: []"#.to_string(),
            "(rect:(0,0,1,1))",
            "more than 65536 frames",
        ),
        (
            "many clips",
            format!("{grid}clips: [...]"),
            r#"(name:"",durations_ms:[1])"#,
            "more than 65536 clips",
        ),
        (
            "many durations",
            format!(r#"{grid}clips: [(name: "a", durations_ms: [...])]"#),
            "1",
            "more than 131072 durations in a clip",
        ),
        (
            "many runs",
            format!(r#"{table}clips: [(name: "a", durations_ms: [1], runs: [...])]"#),
            "[]",
            "more than 16 runs in a clip",
        ),
        (
            "a long run",
            format!(r#"{table}clips: [(name: "a", durations_ms: [1], runs: [[...]])]"#),
            "0",
            "more than 131072 frames in a run",
        ),
        (
            "many events",
            format!(r#"{grid}clips: [(name: "a", durations_ms: [1], events: [...])]"#),
            r#"(name:"",frame:0)"#,
            "more than 65536 events in a clip",
        ),
    ];
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    for (what, body, item, want) in cases {
        let text = manifest_with(&body, repeated(item));
        GLOBAL.reset_largest();
        let result = import_sheet_manifest("chars/hero.msheet", text.as_bytes(), None, &mut |_| {
            panic!("{what}: the image was read")
        });
        let largest = GLOBAL.largest_allocation();
        let error = result.expect_err(what).to_string();
        assert!(error.contains(want), "{what}: {error}");
        assert!(largest <= 16 << 20, "{what}: {largest} bytes at once");
    }
}

#[test]
fn the_fixtures_import() {
    let map = decode_heightmap(&heightmap_png_fixture(), None).unwrap();
    assert_eq!((map.width, map.height), (8, 8));
    assert_eq!(map.samples[9], 4000 + 300);
    assert!(import_gltf_scene("props/tri.gltf", &gltf_fixture(), &mut no_files).is_ok());
    let scene = import_gltf_scene("props/tri.glb", &glb_fixture(), &mut no_files).unwrap();
    assert_eq!(scene.meshes.len(), 1);
    assert!(decode_png(&png_fixture()).is_ok());
    assert!(decode_exr(&exr_fixture()).is_ok());
    let wav = decode_wav(&wav_fixture()).unwrap();
    assert_eq!((wav.channels, wav.samples.len()), (2, 64));
    assert!(decode_sound(AssetFormat::Flac, FLAC_FIXTURE).is_ok());
    assert!(decode_sound(AssetFormat::Ogg, OGG_FIXTURE).is_ok());
    assert!(decode_sound(AssetFormat::Mp3, MP3_FIXTURE).is_ok());
    assert!(decode_jpeg_texture(&jpeg_fixture()).is_ok());
    assert!(decode_ktx2(&ktx2_fixture()).is_ok());
    assert!(
        import_obj("props/box.obj", OBJ_FIXTURE.as_bytes(), &mut |p, _| {
            read_mtl(p)
        })
        .is_ok()
    );
    let (sheet, warnings) = import_sprite_sheet(
        "chars/hero.sheet.json",
        SHEET_FIXTURE.as_bytes(),
        None,
        &mut |path| {
            assert_eq!(path, "chars/hero.png");
            Ok(png_fixture())
        },
    )
    .unwrap();
    assert!(warnings.is_empty());
    // The texture is the fixture's image; the trimmed frame's anchor moves by its trim.
    assert_eq!((sheet.texture_size, sheet.directions), ([8, 8], 2));
    let euc_asset_pipeline::SheetLayout::Table { frames, .. } = &sheet.layout else {
        panic!("the importer writes a table");
    };
    assert_eq!(
        frames.as_slice(),
        [
            SheetFrame::new([0, 0, 4, 4], [2, 4]),
            SheetFrame::new([4, 0, 2, 3], [1, 3]),
        ]
    );
    let worker = FbxWorker::with_program(env!("CARGO_BIN_EXE_eucalyptus-cook"));
    assert!(worker.import(FBX_FIXTURE.as_bytes()).is_ok());
}
