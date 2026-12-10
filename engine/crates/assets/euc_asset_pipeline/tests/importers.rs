//! JPEG, KTX2 and OBJ import over fixtures the tests write, and random bytes that must never
//! panic an importer.

use std::path::Path;

use euc_asset_pipeline::ir::{AlphaMode, TextureSource};
use euc_asset_pipeline::{
    cook_texture, decode_jpeg_texture, decode_ktx2, decode_texture, encode_jpeg, encode_ktx2,
    import_obj, is_ktx2, AssetError, AssetFormat, Compression, CookedTexture, Pixels,
    TextureFormat, TextureIr, TextureUsage,
};

fn gradient(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [(x * 255 / w) as u8, (y * 255 / h) as u8, 96, 255]
        })
        .collect()
}

fn rgba(texture: &TextureIr) -> &[u8] {
    match &texture.pixels {
        Pixels::Rgba8(p) => p,
        Pixels::RgbaF32(_) => panic!("expected 8-bit pixels"),
    }
}

#[test]
fn jpeg_decodes_fixture() {
    let (w, h) = (32, 16);
    let source = gradient(w, h);
    let bytes = encode_jpeg(w, h, &source, 95).unwrap();
    let texture = decode_jpeg_texture(&bytes).unwrap();
    assert_eq!((texture.width, texture.height), (w, h));
    assert!(texture.srgb);
    let worst = rgba(&texture)
        .iter()
        .zip(&source)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(worst <= 24, "worst channel error {worst}");
    assert_eq!(decode_texture(&bytes).unwrap(), texture, "sniffed as JPEG");
    assert_eq!(
        AssetFormat::of(Path::new("a/b.JPEG")),
        Some(AssetFormat::Jpeg)
    );
    assert_eq!(
        AssetFormat::of(Path::new("a/b.jpg")),
        Some(AssetFormat::Jpeg)
    );
    assert!(decode_jpeg_texture(&bytes[..bytes.len() / 3]).is_err());
}

#[test]
fn ktx2_bc7_levels_round_trip() {
    let (w, h) = (32, 16);
    let texture = TextureIr {
        name: "bricks".into(),
        width: w,
        height: h,
        pixels: Pixels::Rgba8(gradient(w, h)),
        srgb: true,
    };
    for (usage, compression, format) in [
        (
            TextureUsage::Color,
            Compression::Block,
            TextureFormat::Bc7Srgb,
        ),
        (TextureUsage::Linear, Compression::Block, TextureFormat::Bc7),
        (
            TextureUsage::Color,
            Compression::Uncompressed,
            TextureFormat::Rgba8Srgb,
        ),
    ] {
        let cooked = cook_texture(&texture, usage, compression, true).unwrap();
        assert_eq!(cooked.format, format);
        assert!(cooked.mips.len() > 1);
        let file = encode_ktx2(&cooked).unwrap();
        assert!(is_ktx2(&file));
        let back = decode_ktx2(&file).unwrap();
        assert_eq!(back.format, cooked.format);
        assert_eq!(back.usage, usage);
        assert_eq!((back.width, back.height), (w, h));
        assert_eq!(back.mips, cooked.mips, "{format:?}: every level as written");
        let top = decode_texture(&file).unwrap();
        assert_eq!(rgba(&top), &cooked.level_rgba8(0).unwrap()[..]);
    }
}

#[test]
fn ktx2_refuses_what_it_does_not_read() {
    let cooked = CookedTexture {
        name: String::new(),
        format: TextureFormat::Rgba8,
        usage: TextureUsage::Linear,
        width: 4,
        height: 4,
        mips: vec![vec![7; 64]],
    };
    let good = encode_ktx2(&cooked).unwrap();
    assert_eq!(decode_ktx2(&good).unwrap(), cooked);
    let patched = |at: usize, value: u32| {
        let mut bytes = good.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        bytes
    };
    let message = |bytes: &[u8]| match decode_ktx2(bytes) {
        Err(AssetError::Texture(m)) => m,
        other => panic!("{other:?}"),
    };
    assert!(message(&patched(12, 131)).contains("format 131"), "BC1");
    assert!(message(&patched(44, 1)).contains("supercompressed"));
    assert!(message(&patched(36, 6)).contains("cube"));
    assert!(message(&patched(20, u32::MAX)).contains("larger than"));
    assert!(decode_ktx2(&good[..good.len() - 40]).is_err());
}

const BOX_OBJ: &str = "\
# Two groups, two materials.
mtllib box.mtl
o box
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 0 0 1
vt 0 0
vt 1 0
vt 1 1
vt 0 1
vn 0 0 1
g front
usemtl red
f 1/1/1 2/2/1 3/3/1 4/4/1
g back
usemtl glass
f -5/1/1 -4/2/1 -1/4/1
";

const BOX_MTL: &str = "\
newmtl red
Kd 1 0 0
map_Kd -s 1 1 1 tex/red.png
newmtl glass
Kd 0.8 0.9 1
d 0.25
";

fn read_box(rel: &str, _limit: usize) -> Result<Vec<u8>, AssetError> {
    match rel {
        "props/box.mtl" => Ok(BOX_MTL.as_bytes().to_vec()),
        other => Err(AssetError::Mesh(format!("{other} is not here"))),
    }
}

#[test]
fn obj_with_groups_makes_submeshes() {
    let scene = import_obj("props/box.obj", BOX_OBJ.as_bytes(), &mut read_box).unwrap();
    assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
    assert_eq!(scene.meshes.len(), 1);
    let mesh = &scene.meshes[0];
    assert_eq!(mesh.triangle_count(), 3, "a quad fans into two");
    assert_eq!(mesh.submeshes.len(), 2);
    assert_eq!(mesh.submeshes[0].index_count, 6);
    assert_eq!(mesh.submeshes[1].index_count, 3);
    let names: Vec<&str> = mesh
        .submeshes
        .iter()
        .map(|s| scene.materials[s.material.unwrap() as usize].name.as_str())
        .collect();
    assert_eq!(names, ["red", "glass"]);
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    assert_eq!(mesh.tangents.len(), mesh.positions.len());
    assert!(
        mesh.uv0.contains(&[0.0, 1.0]),
        "v is flipped to a top-left origin"
    );

    let red = &scene.materials[0];
    assert_eq!(red.base_color, [1.0, 0.0, 0.0, 1.0]);
    let texture = &scene.textures[red.base_color_texture.unwrap().texture as usize];
    assert_eq!(
        texture.source,
        TextureSource::External("props/tex/red.png".into())
    );
    let glass = &scene.materials[1];
    assert_eq!(glass.alpha_mode, AlphaMode::Blend);
    assert_eq!(glass.base_color[3], 0.25);
    assert_eq!(scene.references, ["props/box.mtl", "props/tex/red.png"]);
    assert_eq!(scene.roots, [0]);
}

#[test]
fn obj_rejects_out_of_range_index() {
    let none = &mut |_: &str, _: usize| Ok(Vec::new());
    for face in ["f 1 2 9", "f 1 2 0", "f 1 2 -9", "f 1/5 2 3", "f 1//2 2 3"] {
        let text = format!("v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvn 0 0 1\n{face}\n");
        let e = import_obj("a.obj", text.as_bytes(), none).unwrap_err();
        assert!(e.to_string().contains("out of range"), "{face}: {e}");
    }
    let e = import_obj("a.obj", b"v 0 0 zero\n", none).unwrap_err();
    assert!(e.to_string().contains("line 1"), "{e}");
    assert!(import_obj("a.obj", b"v 0 0 0\n", none).is_err(), "no faces");
    // A missing material file is a warning, not a failure.
    let scene = import_obj(
        "a.obj",
        b"mtllib gone.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl x\nf 1 2 3\n",
        &mut |_, _| Err(AssetError::Mesh("missing".into())),
    )
    .unwrap();
    assert_eq!(scene.warnings.len(), 2, "{:?}", scene.warnings);
    assert_eq!(scene.meshes[0].submeshes[0].material, None);
}

/// A small xorshift generator: fixed seeds, so a failure replays.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

const CASES: usize = 10_000;

#[test]
fn random_bytes_never_panic_the_jpeg_importer() {
    let seed = 0x4a50_4547;
    let mut rng = Rng(seed);
    let valid = encode_jpeg(8, 8, &gradient(8, 8), 80).unwrap();
    for case in 0..CASES {
        let mut bytes = if case % 2 == 0 {
            let mut b = valid.clone();
            for _ in 0..1 + rng.next() % 8 {
                let at = (rng.next() as usize) % b.len();
                b[at] = rng.next() as u8;
            }
            b.truncate(1 + (rng.next() as usize) % b.len());
            b
        } else {
            let len = (rng.next() % 256) as usize;
            let mut b = vec![0xff, 0xd8, 0xff];
            b.extend(rng.bytes(len));
            b
        };
        bytes.truncate(4096);
        let _ = decode_jpeg_texture(&bytes);
    }
    println!("jpeg robustness seed {seed:#x}");
}

#[test]
fn random_bytes_never_panic_the_ktx2_importer() {
    let seed = 0x4b54_5832;
    let mut rng = Rng(seed);
    let cooked = cook_texture(
        &TextureIr {
            name: String::new(),
            width: 8,
            height: 8,
            pixels: Pixels::Rgba8(gradient(8, 8)),
            srgb: false,
        },
        TextureUsage::Linear,
        Compression::Block,
        true,
    )
    .unwrap();
    let valid = encode_ktx2(&cooked).unwrap();
    for case in 0..CASES {
        let bytes = if case % 2 == 0 {
            let mut b = valid.clone();
            for _ in 0..1 + rng.next() % 4 {
                let at = (rng.next() as usize) % b.len();
                b[at] = rng.next() as u8;
            }
            b.truncate(1 + (rng.next() as usize) % b.len());
            b
        } else {
            let mut b = valid[..12].to_vec();
            let len = (rng.next() % 300) as usize;
            b.extend(rng.bytes(len));
            b
        };
        let _ = decode_ktx2(&bytes);
        let _ = decode_texture(&bytes);
    }
    println!("ktx2 robustness seed {seed:#x}");
}

#[test]
fn random_text_never_panics_the_obj_importer() {
    let seed = 0x4f42_4a21;
    let mut rng = Rng(seed);
    let words = [
        "v",
        "vt",
        "vn",
        "f",
        "g",
        "o",
        "usemtl",
        "mtllib",
        "0",
        "1",
        "-1",
        "2",
        "-3",
        "1.5",
        "nan",
        "1e40",
        "1/1",
        "1//1",
        "1/1/1",
        "-1/-1/-1",
        "/",
        "//",
        "a.mtl",
        "m",
        "\n",
        "\n",
        "\n",
        "#",
        "99999999999",
    ];
    let mtl = b"newmtl m\nKd 1 1 1\nd\nmap_Kd\nmap_Kd ../x.png\nTr 2\n".to_vec();
    for _ in 0..CASES {
        let mut text = String::new();
        for _ in 0..rng.next() % 80 {
            text.push_str(words[(rng.next() as usize) % words.len()]);
            text.push(' ');
        }
        let _ = import_obj("p/a.obj", text.as_bytes(), &mut |_, _| Ok(mtl.clone()));
    }
    for _ in 0..CASES / 10 {
        let len = (rng.next() % 512) as usize;
        let _ = import_obj("a.obj", &rng.bytes(len), &mut |_, _| Ok(Vec::new()));
    }
    println!("obj robustness seed {seed:#x}");
}

/// A glTF whose material uses three embedded images, each the data URI `uri`.
fn three_image_gltf(uri: &str) -> String {
    format!(
        r#"{{
  "asset": {{"version": "2.0"}},
  "materials": [{{
    "name": "panel",
    "pbrMetallicRoughness": {{"baseColorTexture": {{"index": 0}}}},
    "normalTexture": {{"index": 1}},
    "emissiveTexture": {{"index": 2}}}}],
  "textures": [{{"source": 0}}, {{"source": 1}}, {{"source": 2}}],
  "images": [{{"uri": "{uri}"}}, {{"uri": "{uri}"}}, {{"uri": "{uri}"}}]
}}"#
    )
}

/// APIPE-24: a glTF's embedded images are held to a decoded-byte budget for the whole scene; a
/// scene over it fails as an error, not as skipped textures. An HDR image costs four times an
/// 8-bit one of the same size.
#[test]
fn a_gltf_over_its_embedded_image_budget_is_refused() {
    let mut read = |p: &str| -> Result<Vec<u8>, euc_asset_pipeline::AssetError> {
        panic!("nothing external: {p}")
    };
    let mut import = |json: &str, budget: u64| {
        euc_asset_pipeline::import_gltf_scene_within("p.gltf", json.as_bytes(), &mut read, budget)
    };
    let png = euc_asset_pipeline::encode_png(4, 4, &[200u8; 64]).unwrap();
    let ldr = three_image_gltf(&format!(
        "data:image/png;base64,{}",
        euc_asset_pipeline::encode_base64(&png)
    ));
    // Three 4×4 images at 8-bit RGBA are 192 bytes.
    let err = import(&ldr, 160).unwrap_err();
    assert!(err.to_string().contains("more than 160 bytes"), "{err}");
    assert_eq!(import(&ldr, 192).unwrap().textures.len(), 3);
    // At float RGBA the same three are 768 bytes: over the budget the 8-bit ones fit in.
    let exr = euc_asset_pipeline::encode_exr(4, 4, &[0.5f32; 64], false).unwrap();
    let hdr = three_image_gltf(&format!(
        "data:image/x-exr;base64,{}",
        euc_asset_pipeline::encode_base64(&exr)
    ));
    let err = import(&hdr, 192).unwrap_err();
    assert!(err.to_string().contains("more than 192 bytes"), "{err}");
    let scene = import(&hdr, 768).unwrap();
    assert_eq!(scene.textures.len(), 3);
}

/// APIPE-45: every mip of an embedded KTX2 counts against the scene's budget, not only the
/// level it decodes to. A 4×4 RGBA8 KTX2 with its 2×2 and 1×1 levels holds 84 bytes of levels
/// and decodes to 64: 148 an image, 444 for three, where the decoded images alone are 192.
#[test]
fn a_gltf_whose_ktx2_mips_pass_its_budget_is_refused() {
    use euc_asset_pipeline::{CookedTexture, TextureFormat, TextureUsage};
    let mut read = |p: &str| -> Result<Vec<u8>, euc_asset_pipeline::AssetError> {
        panic!("nothing external: {p}")
    };
    let mut import = |json: &str, budget: u64| {
        euc_asset_pipeline::import_gltf_scene_within("p.gltf", json.as_bytes(), &mut read, budget)
    };
    let ktx2 = euc_asset_pipeline::encode_ktx2(&CookedTexture {
        name: String::new(),
        format: TextureFormat::Rgba8Srgb,
        usage: TextureUsage::Color,
        width: 4,
        height: 4,
        mips: vec![vec![200u8; 64], vec![200u8; 16], vec![200u8; 4]],
    })
    .unwrap();
    let scene = three_image_gltf(&format!(
        "data:image/ktx2;base64,{}",
        euc_asset_pipeline::encode_base64(&ktx2)
    ));
    // The decoded images alone fit 192 bytes; with their levels they do not.
    let err = import(&scene, 192).unwrap_err();
    assert!(err.to_string().contains("more than 192 bytes"), "{err}");
    let err = import(&scene, 443).unwrap_err();
    assert!(err.to_string().contains("more than 443 bytes"), "{err}");
    let scene = import(&scene, 444).unwrap();
    assert_eq!(scene.textures.len(), 3);
}

/// APIPE-24 (S1 of the PR 710 review): the scene limits are constants, not settings, and these
/// are their values: 2 GiB of decoded images a scene, room for one largest 8-bit image, and a
/// worker read of the images plus one largest FBX again.
#[test]
fn the_scene_limits_are_pinned() {
    use euc_asset_pipeline::{
        MAX_FBX_BYTES, MAX_FBX_WORKER_OUTPUT, MAX_FBX_WORKER_SECS, MAX_IMAGE_PIXELS,
        MAX_SCENE_IMAGE_BYTES,
    };
    const {
        assert!(MAX_SCENE_IMAGE_BYTES == 2 << 30);
        assert!(MAX_SCENE_IMAGE_BYTES >= MAX_IMAGE_PIXELS * 4);
        assert!(MAX_FBX_WORKER_OUTPUT == MAX_SCENE_IMAGE_BYTES + MAX_FBX_BYTES);
        assert!(MAX_FBX_WORKER_OUTPUT == 4 << 30);
        // APIPE-45: ten minutes for one worker, start to exit.
        assert!(MAX_FBX_WORKER_SECS == 600);
    }
}
