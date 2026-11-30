//! APIPE-43: a texture asset marked virtual, cooked by the asset pipeline into a package, and
//! streamed from it by the VT runtime. The cook is the pipeline's; this crate only loads it.

use std::path::Path;
use std::sync::Arc;

use euc_asset_db::{types, AssetDb, AssetId, DbSettings, ImporterMeta, MetaFile};
use euc_asset_pipeline::{
    encode_png, Content, ContentSource, CookMode, CookTarget, Cooker, PipelineSettings,
};
use euc_io::{Io, IoConfig, PackageMount, PackageReader, ResidencyManager, VerifyMode, Vfs};
use euc_reflect::settings::SettingValue;
use euc_renderer_vt::{
    decode_page, pack_feedback, IoPageSource, PageKey, VirtualTextureSystem, VtIndex, VtOpen,
    VtPageFormat, VtSettings,
};
use euc_verify_harness::scratch_dir;

/// A smooth image with detail, `w` × `h` RGBA8.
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

fn write_texture(content: &Path, path: &str, w: u32, h: u32, virtual_on: bool) {
    let full = content.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, encode_png(w, h, &image(w, h)).unwrap()).unwrap();
    let mut importer = ImporterMeta {
        name: "png".into(),
        version: 1,
        ..Default::default()
    };
    if virtual_on {
        importer
            .settings
            .insert("virtual".into(), SettingValue::Bool(true));
    }
    MetaFile::new(AssetId::new_v7(), types::TEXTURE, importer)
        .write(&content.join(format!("{path}.meta")))
        .unwrap();
}

fn open(io: &Io, asset: AssetId) -> VtIndex {
    let mut open = VtOpen::start(io, asset);
    for _ in 0..4 {
        if let Some(result) = open.poll(io) {
            return result.unwrap();
        }
    }
    panic!("an inline open did not finish");
}

/// Streams every page of `mip` of the texture `asset` into a system until all are resident,
/// and checks each landed page against the same page of the cooked bytes.
fn stream_mip(io: &Arc<Io>, asset: AssetId, cooked: &[u8], mip: u8) -> VtPageFormat {
    let index = open(io, asset);
    assert_eq!(&index, &VtIndex::decode(cooked).unwrap());
    let format = index.header.format;
    let settings = VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    };
    let mut system = VirtualTextureSystem::new(settings, format);
    let id = system.add(&index.header).unwrap();
    let mut source = IoPageSource::new(Arc::clone(io));
    source.insert(id, asset, index.clone());
    let (px, py) = index.header.layout.pages(mip);
    let mut landed = 0;
    for frame in 0..32 {
        let mut words = Vec::new();
        for y in 0..py {
            for x in 0..px {
                words.extend(pack_feedback(id, mip, x, y));
            }
        }
        system.submit_feedback(frame, &words);
        for upload in &system.update(frame, &mut source).uploads {
            let k = upload.key;
            let (offset, len) = index.page_range(k.mip, k.x.into(), k.y.into()).unwrap();
            assert_eq!(
                upload.bytes,
                &cooked[offset as usize..(offset + u64::from(len)) as usize]
            );
            // Every page decodes as the runtime decodes it on a device without BC.
            decode_page(format, index.header.layout.slot_texels(), &upload.bytes).unwrap();
            landed += 1;
        }
        let resident = (0..py)
            .flat_map(|y| (0..px).map(move |x| (x, y)))
            .all(|(x, y)| system.slot(PageKey::new(id, mip, x, y)).is_some());
        if resident {
            assert!(landed >= (px * py) as usize);
            return format;
        }
    }
    panic!("mip {mip} did not become resident");
}

#[test]
fn a_texture_marked_virtual_cooks_into_a_package_and_streams() {
    let dir = scratch_dir("vt-pipeline");
    let content = dir.path().join("content");
    write_texture(&content, "ground/albedo.png", 512, 256, true);
    write_texture(&content, "ground/detail_n.png", 256, 256, true);
    write_texture(&content, "ui/icon.png", 64, 64, false);
    let settings = PipelineSettings {
        local_parallelism: 2,
        ddc_local_max_gb: 1,
        ..PipelineSettings::default()
    };
    let cooker = Cooker::with_settings(dir.path(), &content, settings).unwrap();
    let mut db = AssetDb::open(&content, DbSettings::default()).unwrap();
    let report = cooker
        .cook(&mut db, &CookTarget::pc_client(), CookMode::Playtest, None)
        .unwrap();
    let package = report
        .package
        .clone()
        .expect("a playtest cook writes a package");

    // The game finds the pages by the texture's path.
    let game = Content::open(ContentSource::at(&package)).unwrap();
    let albedo = game.virtual_texture("ground/albedo.png").unwrap();
    let detail = game.virtual_texture("ground/detail_n.png").unwrap();
    let e = game.virtual_texture("ui/icon.png").unwrap_err().to_string();
    assert!(e.contains("no virtual texture"), "{e}");
    // The texture's own path still loads its small ordinary fallback.
    assert!(game.cooked_texture("ground/albedo.png").unwrap().width <= 256);

    // The renderer streams the pages from the package by byte range.
    let reader = PackageReader::open(&package, VerifyMode::FirstRead).unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), euc_io::priority::BASE);
    let io = Arc::new(Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    ));
    let cooked = |id: AssetId| {
        report
            .artifacts()
            .find(|a| a.id == id)
            .map(|a| a.bytes.clone())
            .unwrap()
    };
    assert_eq!(
        stream_mip(&io, albedo, &cooked(albedo), 0),
        VtPageFormat::Bc7Srgb
    );
    assert_eq!(
        stream_mip(&io, detail, &cooked(detail), 0),
        VtPageFormat::Bc5Unorm
    );
}
