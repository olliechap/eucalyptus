//! The impostor step (GEOM-05): cached, keyed on everything it reads, and the same bytes for
//! any worker count. Meshes and textures are generated here.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::ddc::{DerivedDataCache, StepRunner};
use euc_asset_pipeline::impostor_cook::{
    impostor_asset_id, ImpostorAssets, ImpostorCookError, ImpostorCookSettings, ImpostorCooker,
    ImpostorMaterial, ImpostorSource, ImpostorTexture, IMPOSTOR_ATLAS_KEY, IMPOSTOR_VIEWS_KEY,
};
use euc_asset_pipeline::ir::{AlphaMode, MaterialIr, Pixels, Submesh, TextureRef};
use euc_asset_pipeline::{
    bc4_decode_block, bc7_decode_block, cook_texture, encode_cooked_mesh, optimize_mesh, psnr,
    Compression, MemoryGate, MeshIr, TextureIr, TextureUsage,
};
use euc_geometry_build::impostor::{bake_memory_estimate, ImpostorSettings};
use euc_geometry_format::impostor::{Impostor, ImpostorLayout, PlaneFormat};
use euc_reflect::settings::Values;

const BOX: AssetId = AssetId(100);
const SHEET: AssetId = AssetId(101);
const CHECKER: AssetId = AssetId(200);
const STRIPES: AssetId = AssetId(201);

/// A scratch folder for one test's cache.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("euc-impostor-cook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn runner(&self) -> StepRunner {
        StepRunner::new(Arc::new(DerivedDataCache::open(&self.0, 1 << 30).unwrap()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Cooked assets by id, counting what is read.
#[derive(Default)]
struct Library {
    assets: BTreeMap<AssetId, Vec<u8>>,
    reads: AtomicU32,
}

impl Library {
    fn hash(&self, asset: AssetId) -> ContentHash {
        ContentHash::of(&self.assets[&asset])
    }

    fn texture(&self, asset: AssetId) -> ImpostorTexture {
        ImpostorTexture {
            asset,
            hash: self.hash(asset),
        }
    }

    fn take_reads(&self) -> u32 {
        self.reads.swap(0, Ordering::Relaxed)
    }
}

impl ImpostorAssets for Library {
    fn cooked_mesh(&self, mesh: AssetId) -> Result<Vec<u8>, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.assets.cooked_mesh(mesh)
    }

    fn cooked_texture(&self, texture: AssetId) -> Result<Vec<u8>, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.assets.cooked_texture(texture)
    }
}

/// A box with a vertex per face corner; its top face is a second submesh with material 1 and
/// its bottom a third with none.
fn box_mesh(half: [f32; 3]) -> MeshIr {
    let mut mesh = MeshIr {
        name: "box".into(),
        ..MeshIr::default()
    };
    let faces = [
        (0, 1.0),
        (0, -1.0),
        (2, 1.0),
        (2, -1.0),
        (1, 1.0),
        (1, -1.0),
    ];
    for (axis, sign) in faces {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut normal = [0.0f32; 3];
        normal[axis] = sign;
        let base = mesh.positions.len() as u32;
        for (du, dv) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let mut p = [0.0f32; 3];
            p[axis] = sign * half[axis];
            p[u] = du * half[u];
            p[v] = dv * half[v];
            mesh.positions.push(p);
            mesh.normals.push(normal);
            mesh.uv0.push([du * 0.5 + 0.5, dv * 0.5 + 0.5]);
        }
        let quad = if sign > 0.0 {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        mesh.indices.extend(quad.iter().map(|i| base + i));
    }
    mesh.submeshes = vec![
        Submesh {
            first_index: 0,
            index_count: 24,
            material: Some(0),
        },
        Submesh {
            first_index: 24,
            index_count: 6,
            material: Some(1),
        },
        Submesh {
            first_index: 30,
            index_count: 6,
            material: None,
        },
    ];
    mesh
}

/// A one-sided square facing +Z.
fn sheet_mesh() -> MeshIr {
    MeshIr {
        name: "sheet".into(),
        positions: vec![
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uv0: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..MeshIr::default()
    }
}

fn cook_mesh(mesh: &MeshIr) -> Vec<u8> {
    encode_cooked_mesh(&optimize_mesh(mesh).unwrap().0).unwrap()
}

/// A 32x32 colour texture: cells of two colours, or stripes.
fn texture(stripes: bool) -> Vec<u8> {
    let mut rgba = Vec::new();
    for y in 0..32u32 {
        for x in 0..32u32 {
            let on = if stripes {
                (x / 4).is_multiple_of(2)
            } else {
                (x / 8 + y / 8).is_multiple_of(2)
            };
            rgba.extend(if on {
                [230, 60, 40, 255]
            } else {
                [40, 90, 220, 255]
            });
        }
    }
    let ir = TextureIr {
        name: "cells".into(),
        width: 32,
        height: 32,
        pixels: Pixels::Rgba8(rgba),
        srgb: true,
    };
    cook_texture(&ir, TextureUsage::Color, Compression::Uncompressed, true)
        .unwrap()
        .encode()
}

fn library() -> Library {
    Library {
        assets: BTreeMap::from([
            (BOX, cook_mesh(&box_mesh([0.5, 1.0, 0.25]))),
            (SHEET, cook_mesh(&sheet_mesh())),
            (CHECKER, texture(false)),
            (STRIPES, texture(true)),
        ]),
        reads: AtomicU32::new(0),
    }
}

fn box_source(library: &Library) -> ImpostorSource {
    ImpostorSource {
        mesh: BOX,
        mesh_hash: library.hash(BOX),
        materials: vec![
            ImpostorMaterial {
                base_color: [1.0, 1.0, 1.0, 1.0],
                metallic: 0.0,
                roughness: 0.6,
                base_color_texture: Some(library.texture(CHECKER)),
                ..ImpostorMaterial::default()
            },
            ImpostorMaterial {
                base_color: [0.1, 0.8, 0.2, 1.0],
                metallic: 0.5,
                roughness: 0.3,
                ..ImpostorMaterial::default()
            },
        ],
    }
}

fn small() -> ImpostorCookSettings {
    ImpostorCookSettings {
        bake: ImpostorSettings {
            layout: ImpostorLayout::Hemisphere,
            frames: 4,
            atlas_px: 128,
            supersample: 2,
            dilate_px: 4,
        },
        compression: Compression::Uncompressed,
    }
}

fn cooker<'a>(
    runner: &'a StepRunner,
    library: &'a Library,
    settings: ImpostorCookSettings,
) -> ImpostorCooker<'a> {
    ImpostorCooker {
        runner,
        assets: library,
        settings,
        gate: None,
    }
}

#[test]
fn an_impostor_cooks_once_and_then_hits() {
    let scratch = Scratch::new("hits");
    let runner = scratch.runner();
    let library = library();
    let source = box_source(&library);
    let first = cooker(&runner, &library, small()).cook(&source).unwrap();
    assert!(!first.cache_hit);
    assert_eq!(first.asset, impostor_asset_id(BOX));
    // The mesh and the one texture, each once.
    assert_eq!(library.take_reads(), 2);
    let impostor = Impostor::decode(&first.bytes).unwrap();
    assert_eq!((impostor.frames, impostor.frame_px), (4, 32));
    assert_eq!(impostor.layout, ImpostorLayout::Hemisphere);
    assert_eq!(impostor.albedo.format, PlaneFormat::Rgba8);
    assert_eq!(first.stats.frames, 16);
    assert_eq!(first.stats.atlas_px, 128);
    assert_eq!(first.stats.levels, 4);
    assert_eq!(first.stats.triangles, 12);
    assert_eq!(first.stats.empty_frames, 0);
    assert!(first.stats.coverage > 0.15 && first.stats.coverage < 0.6);
    assert!(first.warnings.is_empty());
    // The box's sphere, with a texel's margin.
    let radius = (0.25f32 + 1.0 + 0.0625).sqrt() * (1.0 + 2.0 / 32.0);
    assert!((impostor.bounds.radius - radius).abs() < 1e-3);
    // The top face's material is in the frame that looks straight down: the middle of a
    // hemisphere's grid is between four frames, so look for its colour anywhere.
    let green = impostor.albedo.levels[0]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|t| t[3] == 255 && t[1] > 200 && t[0] < 120 && t[2] < 140)
        .count();
    assert!(green > 200, "{green} texels of the top face");

    // Again: the cache answers, with the same bytes, and nothing is read.
    let again = cooker(&runner, &library, small()).cook(&source).unwrap();
    assert!(again.cache_hit);
    assert_eq!(again.bytes, first.bytes);
    assert_eq!(again.stats, first.stats);
    assert_eq!(library.take_reads(), 0);
    let stats = runner.stats();
    assert_eq!((stats.cooked, stats.cached), (1, 1));
}

#[test]
fn the_double_cook_agrees_for_any_worker_count() {
    let library = library();
    let source = box_source(&library);
    let mut bytes = Vec::new();
    for (name, workers) in [("one", 1usize), ("five", 5)] {
        for compression in [Compression::Uncompressed, Compression::Block] {
            let scratch = Scratch::new(&format!("double-{name}-{compression:?}"));
            let runner = scratch.runner().with_workers(workers);
            let settings = ImpostorCookSettings {
                compression,
                ..small()
            };
            let cooker = cooker(&runner, &library, settings);
            assert!(cooker.double_cook(&source).unwrap());
            bytes.push((compression, cooker.cook(&source).unwrap().bytes));
        }
    }
    // One worker and five give the same impostor.
    assert_eq!(bytes[0], bytes[2]);
    assert_eq!(bytes[1], bytes[3]);
    assert_ne!(bytes[0].1, bytes[1].1);
    // With the sample at 100% every cook is checked against a second.
    let scratch = Scratch::new("double-sampled");
    let runner = scratch.runner().with_workers(3).with_verify_pct(100);
    let cooked = cooker(&runner, &library, small()).cook(&source).unwrap();
    assert_eq!(cooked.verified, Some(true));
    assert_eq!(cooked.bytes, bytes[0].1);
}

#[test]
fn an_edit_to_any_input_changes_the_key() {
    let scratch = Scratch::new("edits");
    let runner = scratch.runner();
    let mut library = library();
    let base = box_source(&library);
    let first = cooker(&runner, &library, small()).cook(&base).unwrap();
    let cook = |library: &Library, source: &ImpostorSource, settings: ImpostorCookSettings| {
        cooker(&runner, library, settings).cook(source).unwrap()
    };
    let mut seen = vec![first.bytes.clone()];
    let mut differs = |cooked: euc_asset_pipeline::impostor_cook::CookedImpostor, what: &str| {
        assert!(!cooked.cache_hit, "{what} was served from the cache");
        assert!(!seen.contains(&cooked.bytes), "{what} changed nothing");
        seen.push(cooked.bytes);
    };

    // A material's factor, its alpha mode, its sidedness, a texture slot.
    let mut edit = base.clone();
    edit.materials[1].base_color = [0.9, 0.8, 0.2, 1.0];
    differs(cook(&library, &edit, small()), "a base colour");
    let mut edit = base.clone();
    edit.materials[0].roughness = 0.1;
    differs(cook(&library, &edit, small()), "a roughness");
    let mut edit = base.clone();
    edit.materials[0].base_color_texture = Some(library.texture(STRIPES));
    differs(cook(&library, &edit, small()), "another texture");
    let mut edit = base.clone();
    edit.materials[0].base_color_texture = None;
    differs(cook(&library, &edit, small()), "no texture");
    // Each setting.
    for (what, change) in [
        (
            "the layout",
            (|s| s.bake.layout = ImpostorLayout::Sphere) as fn(&mut ImpostorCookSettings),
        ),
        ("the views", |s| s.bake.frames = 5),
        ("the atlas", |s| s.bake.atlas_px = 256),
        ("the samples", |s| s.bake.supersample = 3),
        ("the dilation", |s| s.bake.dilate_px = 1),
        ("the compression", |s| s.compression = Compression::Block),
    ] {
        let mut settings = small();
        change(&mut settings);
        differs(cook(&library, &base, settings), what);
    }
    // The texture's bytes, under the same id.
    library.assets.insert(CHECKER, texture(true));
    // (The picture is the one the stripes texture gave above; the key is its own.)
    let swapped = cook(&library, &box_source(&library), small());
    assert!(
        !swapped.cache_hit,
        "new texture bytes were served from the cache"
    );
    // The mesh's bytes, under the same id.
    library
        .assets
        .insert(BOX, cook_mesh(&box_mesh([0.5, 0.75, 0.25])));
    differs(
        cook(&library, &box_source(&library), small()),
        "new mesh bytes",
    );
    // And what did not change is still a hit: an alpha cutoff nothing reaches aside, the
    // first source again.
    library.assets.insert(CHECKER, texture(false));
    library
        .assets
        .insert(BOX, cook_mesh(&box_mesh([0.5, 1.0, 0.25])));
    let back = cook(&library, &box_source(&library), small());
    assert!(back.cache_hit);
    assert_eq!(back.bytes, first.bytes);
    // An edit the picture does not show still has its own key.
    let mut edit = base.clone();
    edit.materials[1].alpha_mode = AlphaMode::Mask(0.25);
    let masked = cook(&library, &edit, small());
    assert!(!masked.cache_hit);
    assert_eq!(masked.bytes, first.bytes);
}

#[test]
fn bytes_that_do_not_match_the_recipe_are_refused() {
    let scratch = Scratch::new("refused");
    let runner = scratch.runner();
    let library = library();
    let base = box_source(&library);
    let reason = |source: &ImpostorSource| match cooker(&runner, &library, small())
        .cook(source)
        .unwrap_err()
    {
        ImpostorCookError::Step { mesh, reason } => {
            assert_eq!(mesh, source.mesh);
            reason
        }
        other => panic!("{other}"),
    };
    let mut wrong = base.clone();
    wrong.mesh_hash = ContentHash::of(b"another mesh");
    assert!(reason(&wrong).contains("the mesh is not the bytes the recipe names"));
    let mut wrong = base.clone();
    wrong.materials[0].base_color_texture = Some(ImpostorTexture {
        asset: CHECKER,
        hash: library.hash(STRIPES),
    });
    assert!(reason(&wrong).contains("is not the bytes the recipe names"));
    let mut wrong = base.clone();
    wrong.mesh = AssetId(7);
    assert!(reason(&wrong).contains("no such mesh"));
    let mut wrong = base.clone();
    wrong.materials[0].normal_texture = Some(ImpostorTexture {
        asset: AssetId(8),
        hash: ContentHash::of(b""),
    });
    assert!(reason(&wrong).contains("no such texture"));
    // A mesh is not a texture.
    let mut wrong = base.clone();
    wrong.materials[0].base_color_texture = Some(library.texture(SHEET));
    assert!(reason(&wrong).contains("texture"));
    // A submesh names a material that was not given.
    let mut wrong = base.clone();
    wrong.materials.pop();
    assert!(reason(&wrong).contains("names material 1 and 1 were given"));
    // Settings the baker refuses.
    let mut settings = small();
    settings.bake.atlas_px = 32;
    let error = cooker(&runner, &library, settings).cook(&base).unwrap_err();
    assert!(error.to_string().contains("too small"), "{error}");
    // Nothing that failed was cached.
    assert_eq!(runner.stats().cooked, 0);
    assert_eq!(runner.ddc().stats().entries, 0);
}

#[test]
fn a_sheet_seen_from_behind_warns_on_every_cook() {
    let scratch = Scratch::new("warns");
    let runner = scratch.runner();
    let library = library();
    let source = ImpostorSource {
        mesh: SHEET,
        mesh_hash: library.hash(SHEET),
        // No materials: the sheet's one submesh has none and bakes with the default.
        materials: Vec::new(),
    };
    let mut settings = small();
    settings.bake.layout = ImpostorLayout::Sphere;
    let cooked = cooker(&runner, &library, settings).cook(&source).unwrap();
    assert!(cooked.stats.empty_frames >= 6, "{:?}", cooked.stats);
    assert_eq!(cooked.warnings.len(), 1);
    assert!(cooked.warnings[0].contains("of 16 frames are empty"));
    // The default material is white, fully rough and metallic.
    let impostor = Impostor::decode(&cooked.bytes).unwrap();
    let lit = impostor.albedo.levels[0]
        .as_chunks::<4>()
        .0
        .iter()
        .position(|t| t[3] == 255)
        .unwrap();
    assert_eq!(impostor.albedo.levels[0][lit * 4..lit * 4 + 3], [255; 3]);
    assert_eq!(
        impostor.surface.levels[0][lit * 4 + 1..lit * 4 + 3],
        [255; 2]
    );
    let hit = cooker(&runner, &library, settings).cook(&source).unwrap();
    assert!(hit.cache_hit);
    assert_eq!(hit.warnings, cooked.warnings);
}

/// A block-compressed square level as RGBA8.
fn decode_blocks(data: &[u8], px: usize, block: impl Fn(&[u8]) -> [[u8; 4]; 16]) -> Vec<u8> {
    let mut out = vec![0u8; px * px * 4];
    for (index, bytes) in data.as_chunks::<16>().0.iter().enumerate() {
        let (bx, by) = (index % (px / 4), index / (px / 4));
        for (i, texel) in block(bytes).iter().enumerate() {
            let at = ((by * 4 + i / 4) * px + bx * 4 + i % 4) * 4;
            out[at..at + 4].copy_from_slice(texel);
        }
    }
    out
}

#[test]
fn block_cooks_stay_close_to_plain_ones() {
    block_cook_stays_close(Compression::Block);
}

/// APIPE-50c: a `web-client-etc2` cook's planes are ETC2 RGBA8 and EAC RG11, a quarter of the
/// bytes, and stay as close to the plain cook as BC7's (the bounds are the BC7 test's).
#[test]
fn etc2_cooks_stay_close_to_plain_ones() {
    block_cook_stays_close(Compression::Etc2);
}

/// A block level's 16-byte block as texels, by plane format; normals as x, y, 0, 0.
fn block_texels(format: PlaneFormat, b: &[u8]) -> [[u8; 4]; 16] {
    use euc_asset_format::etc::{
        eac11_decode_block, eac11_to_u8, eac_decode_block, etc2_rgb_decode_block,
    };
    let half = |at: usize| -> &[u8; 8] { b[at..at + 8].try_into().unwrap() };
    match format {
        PlaneFormat::Bc7 => bc7_decode_block(b.try_into().unwrap()).unwrap(),
        PlaneFormat::Bc5 => {
            let (x, y) = (bc4_decode_block(half(0)), bc4_decode_block(half(8)));
            std::array::from_fn(|i| [x[i], y[i], 0, 0])
        }
        PlaneFormat::Etc2Rgba8 => {
            let (alpha, mut colour) = (eac_decode_block(half(0)), etc2_rgb_decode_block(half(8)));
            for (t, a) in colour.iter_mut().zip(alpha) {
                t[3] = a;
            }
            colour
        }
        PlaneFormat::EacRg11 => {
            let (x, y) = (eac11_decode_block(half(0)), eac11_decode_block(half(8)));
            std::array::from_fn(|i| [eac11_to_u8(x[i]), eac11_to_u8(y[i]), 0, 0])
        }
        PlaneFormat::Rgba8 => unreachable!("not a block format"),
    }
}

fn block_cook_stays_close(compression: Compression) {
    let scratch = Scratch::new(&format!("blocks-{compression:?}"));
    let runner = scratch.runner();
    let library = library();
    // Flat colours in frames of 64 texels. (The texture cook's BC7 encoder fits one line of
    // colours a block, so a block that holds a hard edge between two colours and a
    // silhouette as well is where it does worst; the bounds below are with such blocks in.)
    let mut source = box_source(&library);
    source.materials[0].base_color_texture = None;
    source.materials[0].base_color = [0.8, 0.3, 0.2, 1.0];
    let mut settings = small();
    settings.bake.atlas_px = 256;
    let plain = cooker(&runner, &library, settings).cook(&source).unwrap();
    let block = cooker(
        &runner,
        &library,
        ImpostorCookSettings {
            compression,
            ..settings
        },
    )
    .cook(&source)
    .unwrap();
    assert_eq!(block.stats, plain.stats);
    let plain = Impostor::decode(&plain.bytes).unwrap();
    let packed = Impostor::decode(&block.bytes).unwrap();
    let (colour, normal) = if compression == Compression::Etc2 {
        (PlaneFormat::Etc2Rgba8, PlaneFormat::EacRg11)
    } else {
        (PlaneFormat::Bc7, PlaneFormat::Bc5)
    };
    assert_eq!(packed.albedo.format, colour);
    assert_eq!(packed.normal.format, normal);
    assert_eq!(packed.surface.format, colour);
    assert_eq!(packed.bounds, plain.bounds);
    assert_eq!(packed.level_count(), plain.level_count());
    // A quarter of the bytes, past the header.
    assert_eq!((block.bytes.len() - 32) * 4, plain.encode().len() - 32);
    // Compare what shows: colour and surface where the object is, alpha everywhere.
    let shown = |bytes: &[u8], alpha: &[u8], channels: std::ops::Range<usize>| -> Vec<u8> {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .zip(alpha.as_chunks::<4>().0)
            .filter(|(_, a)| a[3] > 0)
            .flat_map(|(t, _)| t[channels.clone()].to_vec())
            .collect()
    };
    for level in 0..plain.level_count() {
        let px = plain.atlas_px(level) as usize;
        let bc7 = |b: &[u8]| block_texels(colour, b);
        let reference = &plain.albedo.levels[level];
        // The first level is what is drawn up close; the last has frames of one block.
        let floor = |first: f64, rest: f64| if level == 0 { first } else { rest };
        let albedo = decode_blocks(&packed.albedo.levels[level], px, bc7);
        let quality = psnr(
            &shown(&albedo, reference, 0..3),
            &shown(reference, reference, 0..3),
        );
        eprintln!("{compression:?} albedo level {level}: {quality:.2} dB");
        assert!(
            quality > floor(38.0, 24.0),
            "albedo level {level}: {quality} dB"
        );
        let alpha =
            |bytes: &[u8]| -> Vec<u8> { bytes.iter().skip(3).step_by(4).copied().collect() };
        let quality = psnr(&alpha(&albedo), &alpha(reference));
        eprintln!("{compression:?} alpha level {level}: {quality:.2} dB");
        assert!(
            quality > floor(45.0, 22.0),
            "alpha level {level}: {quality} dB"
        );
        let surface = decode_blocks(&packed.surface.levels[level], px, bc7);
        let quality = psnr(
            &shown(&surface, reference, 0..3),
            &shown(&plain.surface.levels[level], reference, 0..3),
        );
        eprintln!("{compression:?} surface level {level}: {quality:.2} dB");
        assert!(
            quality > floor(45.0, 28.0),
            "surface level {level}: {quality} dB"
        );
        // The normal's x and y, each a BC4 block; z is rebuilt by the reader.
        let normal = decode_blocks(&packed.normal.levels[level], px, |b| {
            block_texels(normal, b)
        });
        let worst = normal
            .as_chunks::<4>()
            .0
            .iter()
            .zip(plain.normal.levels[level].as_chunks::<4>().0)
            .map(|(a, b)| a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])))
            .max()
            .unwrap();
        eprintln!("{compression:?} normal level {level}: worst {worst}");
        assert!(worst <= 14, "normal level {level}: off by {worst}");
    }
}

#[test]
fn settings_come_from_the_project() {
    assert_eq!(IMPOSTOR_VIEWS_KEY, "geo.build.imposter_views");
    assert_eq!(IMPOSTOR_ATLAS_KEY, "geo.build.imposter_atlas_px");
    let defaults = ImpostorCookSettings::default();
    assert_eq!((defaults.bake.frames, defaults.bake.atlas_px), (12, 2048));
    assert_eq!(defaults.bake.layout, ImpostorLayout::Hemisphere);
    assert_eq!(defaults.compression, Compression::Uncompressed);
    let values = Values::from_ron(
        r#"{ "geo.build.imposter_views": 8, "geo.build.imposter_atlas_px": 1024 }"#,
    )
    .unwrap();
    let settings = ImpostorCookSettings::from_values(&values);
    assert_eq!((settings.bake.frames, settings.bake.atlas_px), (8, 1024));
    // Out of range is clamped to the declared range; other keys are left alone.
    let values = Values::from_ron(
        r#"{ "geo.build.imposter_views": 100, "geo.build.imposter_atlas_px": 16, "geo.pool_mb": 512 }"#,
    )
    .unwrap();
    let settings = ImpostorCookSettings::from_values(&values);
    assert_eq!((settings.bake.frames, settings.bake.atlas_px), (32, 256));
    assert_eq!(
        ImpostorCookSettings::from_values(&Values::from_ron("{}").unwrap()),
        defaults
    );
    // A project folder: the file, no file, and a file that is not RON.
    let scratch = Scratch::new("settings");
    assert_eq!(ImpostorCookSettings::load(&scratch.0).unwrap(), defaults);
    let path = scratch.0.join(ImpostorCookSettings::CONFIG_PATH);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{ "geo.build.imposter_views": 6 }"#).unwrap();
    assert_eq!(
        ImpostorCookSettings::load(&scratch.0).unwrap().bake.frames,
        6
    );
    std::fs::write(&path, "not ron").unwrap();
    assert!(ImpostorCookSettings::load(&scratch.0).is_err());
    // The defaults bake: 12 views in 2,048 texels are frames of 160.
    assert_eq!(euc_geometry_format::impostor::frame_px_for(2048, 12), 160);
}

#[test]
fn the_asset_id_is_the_meshs_sub_asset() {
    assert_eq!(impostor_asset_id(BOX), AssetId::derive(BOX, "impostor"));
    assert_ne!(impostor_asset_id(BOX), impostor_asset_id(SHEET));
    assert_ne!(impostor_asset_id(BOX), BOX);
    // A material from the importer's: its slots are looked up in the scene's textures, and a
    // slot on the second UV set is left out.
    let library = library();
    let textures = [library.texture(CHECKER), library.texture(STRIPES)];
    let ir = MaterialIr {
        base_color: [0.5, 0.25, 1.0, 1.0],
        roughness: 0.4,
        metallic: 0.2,
        normal_scale: 2.0,
        alpha_mode: AlphaMode::Mask(0.3),
        double_sided: true,
        base_color_texture: Some(TextureRef {
            texture: 1,
            uv_set: 0,
        }),
        normal_texture: Some(TextureRef {
            texture: 0,
            uv_set: 1,
        }),
        metallic_roughness_texture: Some(TextureRef {
            texture: 9,
            uv_set: 0,
        }),
        ..MaterialIr::default()
    };
    let material = ImpostorMaterial::from_ir(&ir, &textures);
    assert_eq!(material.base_color, [0.5, 0.25, 1.0, 1.0]);
    assert_eq!((material.roughness, material.metallic), (0.4, 0.2));
    assert_eq!(material.normal_scale, 2.0);
    assert_eq!(material.alpha_mode, AlphaMode::Mask(0.3));
    assert!(material.double_sided);
    assert_eq!(material.base_color_texture, Some(textures[1]));
    assert_eq!(material.normal_texture, None);
    assert_eq!(material.metallic_roughness_texture, None);
}

/// GEOM-20: a bake reserves its estimated peak through the cook's memory gate before it
/// allocates, and waits while other steps hold more than the cap leaves it; a cache hit asks
/// for nothing.
#[test]
fn a_bake_waits_for_the_memory_gate() {
    let scratch = Scratch::new("gate");
    let runner = scratch.runner();
    let library = library();
    let source = box_source(&library);
    let settings = small();
    // The box has at most 24 vertices; a scratch runner bakes on one worker.
    let estimate = bake_memory_estimate(&settings.bake, 24, 1);
    assert!(estimate > 0);
    // A cap the bake fits alone, held enough of by another step that it does not fit beside.
    let gate = MemoryGate::new(estimate + 1024);
    let other = gate.acquire(2048);
    let done = AtomicU32::new(0);
    std::thread::scope(|scope| {
        let baking = scope.spawn(|| {
            let cooked = ImpostorCooker {
                gate: Some(&gate),
                ..cooker(&runner, &library, settings)
            }
            .cook(&source)
            .unwrap();
            done.store(1, Ordering::SeqCst);
            cooked
        });
        // The bake waits rather than allocating.
        for _ in 0..2000 {
            if gate.stats().waits > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(gate.stats().waits, 1);
        assert_eq!(
            done.load(Ordering::SeqCst),
            0,
            "baked while the gate was full"
        );
        drop(other);
        let cooked = baking.join().unwrap();
        assert!(!cooked.cache_hit);
    });
    let stats = gate.stats();
    assert!(stats.peak + 1024 >= estimate, "{stats:?}");
    // From the cache: nothing is reserved.
    let again = ImpostorCooker {
        gate: Some(&gate),
        ..cooker(&runner, &library, settings)
    }
    .cook(&source)
    .unwrap();
    assert!(again.cache_hit);
    assert_eq!(gate.stats(), stats);
}
