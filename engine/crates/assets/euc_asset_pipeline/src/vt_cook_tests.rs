//! APIPE-43: textures marked virtual cook to `MVTX` pages through the cooker.

use std::path::Path;

use euc_asset_db::{types, AssetDb, AssetId, DbSettings, ImporterMeta, MetaFile};
use euc_kernel::JobSystem;
use euc_reflect::settings::{SettingValue, Values};
use euc_verify_harness::{scratch_dir, ScratchDir};

use crate::cook::{CookMode, CookReport, CookTarget, Cooker};
use crate::vt::{VtAddress, VtHeader, VtIndex, VtPageFormat};
use crate::{
    cook_virtual_texture, encode_png, virtual_texture_id, Bc7Quality, CookedTexture,
    PipelineSettings, VtCookDesc, VtCookSettings,
};

struct Project(ScratchDir);

impl Project {
    fn new(name: &str) -> Self {
        let dir = scratch_dir(&format!("vt-cook-{name}"));
        std::fs::create_dir_all(dir.path().join("content")).unwrap();
        Self(dir)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let full = self.root().join("content").join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }

    /// Writes `path`'s `.meta` with these importer settings, keeping the asset's id.
    fn meta(&self, path: &str, importer: &str, settings: &[(&str, SettingValue)]) {
        let mut meta = ImporterMeta {
            name: importer.into(),
            version: 1,
            ..Default::default()
        };
        for (key, value) in settings {
            meta.settings.insert((*key).into(), value.clone());
        }
        let meta_path = self.root().join("content").join(format!("{path}.meta"));
        let id = std::fs::read_to_string(&meta_path)
            .ok()
            .map(|text| MetaFile::parse(&text, path).unwrap().id)
            .unwrap_or_else(AssetId::new_v7);
        MetaFile::new(id, types::TEXTURE, meta)
            .write(&meta_path)
            .unwrap();
    }

    fn cooker(&self, settings: PipelineSettings) -> Cooker {
        Cooker::with_settings(self.root(), &self.root().join("content"), settings).unwrap()
    }

    fn cook(&self, cooker: &Cooker, target: &CookTarget) -> CookReport {
        let mut db = AssetDb::open(&self.root().join("content"), DbSettings::default()).unwrap();
        cooker
            .cook(&mut db, target, CookMode::Development, None)
            .unwrap()
    }
}

fn settings(workers: u32) -> PipelineSettings {
    PipelineSettings {
        local_parallelism: workers,
        hot_reload_debounce_ms: 0,
        ddc_local_max_gb: 1,
        ..PipelineSettings::default()
    }
}

fn on() -> (&'static str, SettingValue) {
    ("virtual", SettingValue::Bool(true))
}

fn text(key: &'static str, value: &str) -> (&'static str, SettingValue) {
    (key, SettingValue::Text(value.into()))
}

/// A smooth colour image with some detail, `w` × `h` RGBA8.
fn image(w: u32, h: u32) -> Vec<u8> {
    (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            [
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x ^ y) & 0x3f) as u8 * 4,
                255,
            ]
        })
        .collect()
}

/// The source's main artifact and its virtual texture, if any.
fn outputs<'a>(
    report: &'a CookReport,
    path: &str,
) -> (&'a crate::Artifact, Option<&'a crate::Artifact>) {
    let source = report
        .sources
        .iter()
        .find(|s| s.path == path)
        .unwrap_or_else(|| panic!("{path} was not cooked"));
    assert_eq!(source.error, None, "{path}");
    let main = source.artifacts.iter().find(|a| a.id == source.id).unwrap();
    let pages = source
        .artifacts
        .iter()
        .find(|a| a.type_id == types::VIRTUAL_TEXTURE);
    (main, pages)
}

fn error(report: &CookReport, path: &str) -> String {
    let source = report.sources.iter().find(|s| s.path == path).unwrap();
    source
        .error
        .clone()
        .unwrap_or_else(|| panic!("{path} cooked"))
}

fn header(bytes: &[u8]) -> VtHeader {
    VtIndex::decode(&bytes[..VtIndex::prefix_len(bytes).unwrap() as usize])
        .unwrap()
        .header
}

#[test]
fn a_virtual_colour_texture_cooks_bc7_pages_and_a_small_fallback() {
    let project = Project::new("colour");
    let rgba = image(512, 256);
    project.write("ground/albedo.png", &encode_png(512, 256, &rgba).unwrap());
    project.meta("ground/albedo.png", "png", &[on()]);
    project.write(
        "ground/plain.png",
        &encode_png(64, 64, &image(64, 64)).unwrap(),
    );
    let report = project.cook(&project.cooker(settings(2)), &CookTarget::pc_client());

    let (main, pages) = outputs(&report, "ground/albedo.png");
    let pages = pages.expect("a virtual texture");
    assert_eq!(pages.id, virtual_texture_id(main.id));
    assert_eq!(pages.sub_path.as_deref(), Some("virtual"));
    // The pages are the renderer's cook of the image's texels, as BC7 sRGB at the default
    // page size and BC7 quality.
    let desc = VtCookDesc {
        page_texels: 128,
        format: VtPageFormat::Bc7Srgb,
        address: VtAddress::Clamp,
        bc7_quality: Bc7Quality::Balanced,
    };
    let expected = cook_virtual_texture(512, 256, &rgba, &desc, &JobSystem::new(0)).unwrap();
    assert!(pages.bytes == expected, "the cooked pages differ");
    let h = header(&pages.bytes);
    assert_eq!((h.layout.width, h.layout.height), (512, 256));
    // The main artifact is an ordinary BC7 texture no larger than `cook.vt_fallback_px`.
    let fallback = CookedTexture::decode(&main.bytes).unwrap();
    assert_eq!((fallback.width, fallback.height), (256, 128));
    assert_eq!(fallback.format, crate::TextureFormat::Bc7Srgb);
    assert!(fallback.mips.len() > 1);
    // A texture that is not virtual cooks as before, with no pages.
    let (plain, none) = outputs(&report, "ground/plain.png");
    assert!(none.is_none());
    assert_eq!(CookedTexture::decode(&plain.bytes).unwrap().width, 64);
}

#[test]
fn each_usage_cooks_its_page_format() {
    let project = Project::new("formats");
    let rgba = image(256, 256);
    let png = encode_png(256, 256, &rgba).unwrap();
    for path in [
        "a/colour.png",
        "a/rough.png",
        "a/ground_n.png",
        "a/tiled.png",
    ] {
        project.write(path, &png);
    }
    project.meta("a/colour.png", "png", &[on()]);
    project.meta("a/rough.png", "png", &[on(), text("usage", "linear")]);
    project.meta("a/ground_n.png", "png", &[on()]);
    project.meta(
        "a/tiled.png",
        "png",
        &[on(), text("virtual_address", "wrap")],
    );
    let opaque: Vec<f32> = (0..128 * 128)
        .flat_map(|i| [(i % 128) as f32 / 16.0, 1.5, 0.25, 1.0])
        .collect();
    let mut alpha = opaque.clone();
    alpha[3] = 0.5;
    project.write(
        "a/sky.exr",
        &crate::encode_exr(128, 128, &opaque, true).unwrap(),
    );
    project.write(
        "a/glass.exr",
        &crate::encode_exr(128, 128, &alpha, true).unwrap(),
    );
    for path in ["a/sky.exr", "a/glass.exr"] {
        project.meta(path, "exr", &[on()]);
    }
    let cooker = project.cooker(settings(2));
    let block = project.cook(&cooker, &CookTarget::pc_client());
    let format = |report: &CookReport, path| header(&outputs(report, path).1.unwrap().bytes);
    assert_eq!(format(&block, "a/colour.png").format, VtPageFormat::Bc7Srgb);
    assert_eq!(format(&block, "a/rough.png").format, VtPageFormat::Bc7Unorm);
    assert_eq!(
        format(&block, "a/ground_n.png").format,
        VtPageFormat::Bc5Unorm
    );
    assert_eq!(format(&block, "a/sky.exr").format, VtPageFormat::Bc6hUfloat);
    // BC6H holds no alpha, so an HDR image that uses it keeps RGBA16F.
    assert_eq!(
        format(&block, "a/glass.exr").format,
        VtPageFormat::Rgba16Float
    );
    assert_eq!(format(&block, "a/colour.png").address, VtAddress::Clamp);
    assert_eq!(format(&block, "a/tiled.png").address, VtAddress::Wrap);
    // A target that does not block-compress keeps RGBA8 and RGBA16F.
    let plain = project.cook(&cooker, &CookTarget::editor());
    assert_eq!(
        format(&plain, "a/colour.png").format,
        VtPageFormat::Rgba8Srgb
    );
    assert_eq!(
        format(&plain, "a/rough.png").format,
        VtPageFormat::Rgba8Unorm
    );
    assert_eq!(
        format(&plain, "a/ground_n.png").format,
        VtPageFormat::Rgba8Unorm
    );
    assert_eq!(
        format(&plain, "a/sky.exr").format,
        VtPageFormat::Rgba16Float
    );
    // The fallback of an HDR texture is HDR too.
    let sky = CookedTexture::decode(&outputs(&block, "a/sky.exr").0.bytes).unwrap();
    assert_eq!((sky.width, sky.format), (128, crate::TextureFormat::Bc6h));
    // `web-client-etc2` (APIPE-50c): ETC2 RGBA8, EAC RG11, and RGB9E5 where BC6H would hold
    // the image; each decodes within a few steps of the BC cook's source.
    let etc2 = project.cook(&cooker, &CookTarget::web_client_etc2());
    for (path, want) in [
        ("a/colour.png", VtPageFormat::Etc2Rgba8Srgb),
        ("a/rough.png", VtPageFormat::Etc2Rgba8Unorm),
        ("a/ground_n.png", VtPageFormat::EacRg11Unorm),
        ("a/sky.exr", VtPageFormat::Rgb9e5Ufloat),
        ("a/glass.exr", VtPageFormat::Rgba16Float),
    ] {
        let bytes = &outputs(&etc2, path).1.unwrap().bytes;
        let h = header(bytes);
        assert_eq!(h.format, want, "{path}");
        assert_eq!(bytes.len() as u64, h.total_bytes);
    }
    // A colour page reads back near the RGBA8 cook's page.
    let index = |r: &CookReport| {
        euc_asset_format::vt::VtIndex::decode(&outputs(r, "a/colour.png").1.unwrap().bytes).unwrap()
    };
    let (etc2_index, plain_index) = (index(&etc2), index(&plain));
    let page = |r: &CookReport, i: &euc_asset_format::vt::VtIndex| {
        let bytes = outputs(r, "a/colour.png").1.unwrap().bytes.clone();
        let (offset, length) = i.page_range(0, 0, 0).unwrap();
        bytes[offset as usize..offset as usize + length as usize].to_vec()
    };
    let slot = etc2_index.header.layout.slot_texels();
    let decoded = euc_asset_format::vt::decode_page(
        VtPageFormat::Etc2Rgba8Srgb,
        slot,
        &page(&etc2, &etc2_index),
    )
    .unwrap();
    let db = crate::psnr(&decoded, &page(&plain, &plain_index));
    assert!(db > 35.0, "ETC2 colour page {db:.1} dB");
}

#[test]
fn what_cannot_be_virtual_is_refused_with_a_reason() {
    let project = Project::new("refusals");
    let png = |w, h| encode_png(w, h, &image(w, h)).unwrap();
    project.write("r/data.png", &png(256, 256));
    project.meta("r/data.png", "png", &[on(), text("usage", "data")]);
    project.write("r/pixel.png", &png(256, 256));
    project.meta("r/pixel.png", "png", &[on(), text("usage", "pixel")]);
    project.write("r/odd.png", &png(384, 256));
    project.meta("r/odd.png", "png", &[on()]);
    project.write("r/small.png", &png(64, 64));
    project.meta("r/small.png", "png", &[on()]);
    project.write("r/word.png", &png(256, 256));
    project.meta("r/word.png", "png", &[text("virtual", "yes")]);
    project.write("r/mirror.png", &png(256, 256));
    project.meta(
        "r/mirror.png",
        "png",
        &[on(), text("virtual_address", "mirror")],
    );
    let cooked = crate::cook_texture(
        &crate::TextureIr {
            name: "k".into(),
            width: 256,
            height: 256,
            pixels: crate::Pixels::Rgba8(image(256, 256)),
            srgb: true,
        },
        crate::TextureUsage::Color,
        crate::Compression::Block,
        true,
    )
    .unwrap();
    project.write("r/levels.ktx2", &crate::encode_ktx2(&cooked).unwrap());
    project.meta("r/levels.ktx2", "ktx2", &[on()]);
    // `virtual: false` is a texture like any other.
    project.write("r/off.png", &png(256, 256));
    project.meta(
        "r/off.png",
        "png",
        &[("virtual", SettingValue::Bool(false))],
    );

    let report = project.cook(&project.cooker(settings(2)), &CookTarget::pc_client());
    for (path, why) in [
        ("r/data.png", "data image keeps its exact texels"),
        ("r/pixel.png", "pixel image keeps its exact texels"),
        ("r/odd.png", "power"),
        ("r/small.png", "virtual texture layout"),
        ("r/word.png", "is not true or false"),
        ("r/mirror.png", "is not clamp or wrap"),
        ("r/levels.ktx2", "KTX2"),
    ] {
        let e = error(&report, path);
        assert!(e.contains(why), "{path}: {e}");
    }
    assert!(outputs(&report, "r/off.png").1.is_none());
}

#[test]
fn virtual_settings_move_only_virtual_keys_and_hit_the_cache() {
    let project = Project::new("keys");
    project.write(
        "k/big.png",
        &encode_png(256, 256, &image(256, 256)).unwrap(),
    );
    project.meta("k/big.png", "png", &[on()]);
    project.write("k/plain.png", &encode_png(64, 64, &image(64, 64)).unwrap());
    let target = CookTarget::pc_client();
    let first = project.cook(&project.cooker(settings(2)), &target);
    assert!(first.ddc.misses >= 2);
    let again = project.cook(&project.cooker(settings(2)), &target);
    assert_eq!(again.ddc.misses, 0);
    assert!(outputs(&again, "k/big.png").1.unwrap().cache_hit);
    assert_eq!(
        outputs(&first, "k/big.png").1.unwrap().bytes,
        outputs(&again, "k/big.png").1.unwrap().bytes
    );

    // The page size moves the virtual texture's key and no other.
    let mut small_pages = project.cooker(settings(2));
    small_pages.set_vt_settings(VtCookSettings { page_texels: 64 });
    let report = project.cook(&small_pages, &target);
    assert_eq!(report.ddc.misses, 1);
    assert_eq!(
        header(&outputs(&report, "k/big.png").1.unwrap().bytes)
            .layout
            .page_texels,
        64
    );
    // So does the fallback size.
    let report = project.cook(
        &project.cooker(PipelineSettings {
            vt_fallback_px: 64,
            ..settings(2)
        }),
        &target,
    );
    assert_eq!(report.ddc.misses, 1);
    let fallback = CookedTexture::decode(&outputs(&report, "k/big.png").0.bytes).unwrap();
    assert_eq!(fallback.width, 64);
    // The BC7 quality moves both textures' keys (a plain texture keys on a quality that is not
    // the default, APIPE-14); back at the default, both hit again.
    let fast = project.cook(
        &project.cooker(PipelineSettings {
            bc7_quality: Bc7Quality::Fast,
            ..settings(2)
        }),
        &target,
    );
    assert_eq!(fast.ddc.misses, 2);
    assert_ne!(
        outputs(&fast, "k/big.png").1.unwrap().bytes,
        outputs(&first, "k/big.png").1.unwrap().bytes
    );
    assert_eq!(
        project
            .cook(&project.cooker(settings(2)), &target)
            .ddc
            .misses,
        0
    );
    // The border mode is an importer setting, so the source key holds it.
    project.meta("k/big.png", "png", &[on(), text("virtual_address", "wrap")]);
    assert_eq!(
        project
            .cook(&project.cooker(settings(2)), &target)
            .ddc
            .misses,
        1
    );
}

#[test]
fn the_cook_is_the_same_bytes_on_any_worker_count_and_passes_the_verify_sample() {
    let project = Project::new("workers");
    project.write(
        "w/big.png",
        &encode_png(512, 512, &image(512, 512)).unwrap(),
    );
    project.meta("w/big.png", "png", &[on()]);
    let target = CookTarget::pc_client();
    let one = project.cook(&project.cooker(settings(1)), &target);
    std::fs::remove_dir_all(project.root().join(".eucalyptus")).unwrap();
    let four = project.cook(
        &project.cooker(PipelineSettings {
            verify_sample_pct: 100,
            ..settings(4)
        }),
        &target,
    );
    assert_eq!(four.ddc.misses, one.ddc.misses);
    assert_eq!(
        outputs(&one, "w/big.png").1.unwrap().hash,
        outputs(&four, "w/big.png").1.unwrap().hash
    );
    let source = four.sources.iter().find(|s| s.path == "w/big.png").unwrap();
    assert_eq!(source.verified, Some(true));
}

#[test]
fn settings_are_read_as_the_runtime_reads_them() {
    let page = |v: &str| {
        VtCookSettings::from_values(
            &Values::from_ron(&format!(r#"{{"r.vt.page_size": {v}}}"#)).unwrap(),
        )
        .page_texels
    };
    assert_eq!(VtCookSettings::default().page_texels, 128);
    assert_eq!(page("64"), 64);
    assert_eq!(page("100"), 64);
    assert_eq!(page("256"), 256);
    assert_eq!(page("4096"), 256);
    assert_eq!(page("8"), 64);
    let project = Project::new("settings");
    assert_eq!(
        VtCookSettings::load(project.root()).unwrap(),
        VtCookSettings::default()
    );
    std::fs::create_dir_all(project.root().join("config")).unwrap();
    std::fs::write(
        project.root().join(VtCookSettings::CONFIG_PATH),
        r#"{"r.vt.page_size": 256}"#,
    )
    .unwrap();
    assert_eq!(
        VtCookSettings::load(project.root()).unwrap().page_texels,
        256
    );

    let fallback = |v: &str| {
        PipelineSettings::from_values(
            &Values::from_ron(&format!(r#"{{"cook.vt_fallback_px": {v}}}"#)).unwrap(),
        )
        .vt_fallback_px
    };
    assert_eq!(PipelineSettings::default().vt_fallback_px, 256);
    assert_eq!(fallback("1024"), 1024);
    assert_eq!(fallback("1"), 16);
    assert_eq!(fallback("100000"), 4096);
}
