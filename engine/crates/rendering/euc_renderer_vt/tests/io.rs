//! Streaming through the IO service (REND-04): a cooked virtual texture packed as an asset,
//! opened and paged through `Io::inline`, which serves each read on the thread that asks, so
//! the test is the same on every machine.

mod common;

use std::sync::Arc;

use common::cook;
use euc_asset_db::AssetId;
use euc_io::{
    Io, IoConfig, MemoryMount, PackageAsset, PackageMount, PackageReader, PackageWriter,
    ResidencyManager, VerifyMode, Vfs,
};
use euc_renderer_vt::{
    pack_feedback, IoPageSource, PageKey, VirtualTextureSystem, VtCookDesc, VtIndex, VtOpen,
    VtSettings,
};

const TEXTURE: AssetId = AssetId(0x7e57);

/// An inline IO service over a zstd package holding `cooked` as `TEXTURE`.
fn io_with(cooked: &[u8]) -> Arc<Io> {
    let mut writer = PackageWriter::new(3, 0);
    writer.set_zstd_level(3).unwrap();
    writer
        .add(PackageAsset {
            id: TEXTURE,
            type_name: "euc.virtual_texture".into(),
            path: Some("ground.mvtx".into()),
            locality: 0,
            levels: vec![cooked.to_vec()],
        })
        .unwrap();
    let bytes: Arc<[u8]> = writer.finish().unwrap().into();
    let reader = PackageReader::from_shared("vt.mpak", bytes, VerifyMode::FirstRead).unwrap();
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(PackageMount::new(reader)), euc_io::priority::BASE);
    Arc::new(Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    ))
}

fn open(io: &Io, asset: AssetId) -> Result<VtIndex, euc_renderer_vt::VtError> {
    let mut open = VtOpen::start(io, asset);
    for _ in 0..4 {
        if let Some(result) = open.poll(io) {
            return result;
        }
    }
    panic!("an inline open did not finish");
}

#[test]
fn pages_stream_through_euc_io() {
    let cooked = cook(1024, 512, &VtCookDesc::default());
    let io = io_with(&cooked);
    let index = open(&io, TEXTURE).unwrap();
    assert_eq!(index, VtIndex::decode(&cooked).unwrap());
    let settings = VtSettings {
        atlas_size: 2048,
        ..VtSettings::default()
    };
    let mut system = VirtualTextureSystem::new(settings, index.header.format);
    let id = system.add(&index.header).unwrap();
    let mut source = IoPageSource::new(Arc::clone(&io));
    source.insert(id, TEXTURE, index.clone());
    let mut uploaded = Vec::new();
    for frame in 0..6 {
        let mut words = Vec::new();
        for (x, y) in [(0, 0), (7, 3), (3, 2)] {
            words.extend(pack_feedback(id, 0, x, y));
        }
        system.submit_feedback(frame, &words);
        uploaded.extend(system.update(frame, &mut source).uploads.clone());
    }
    // Each page uploaded is the cooked page's bytes.
    assert!(!uploaded.is_empty());
    for upload in &uploaded {
        let k = upload.key;
        let (offset, len) = index.page_range(k.mip, k.x.into(), k.y.into()).unwrap();
        assert_eq!(
            upload.bytes,
            &cooked[offset as usize..(offset + u64::from(len)) as usize]
        );
    }
    for (x, y) in [(0, 0), (7, 3), (3, 2)] {
        assert!(system.slot(PageKey::new(id, 0, x, y)).is_some());
    }
    assert_eq!(source.in_flight(), 0);
    let stats = io.stats();
    assert!(stats.submitted >= uploaded.len() as u64 + 2, "{stats:?}");
}

#[test]
fn a_failed_read_is_counted_not_fatal() {
    let cooked = cook(512, 512, &VtCookDesc::default());
    let index = VtIndex::decode(&cooked).unwrap();
    // The mount holds a cut-down file: the header and index read, the pages past it fail.
    let mount = MemoryMount::new("short");
    let prefix = index.header.prefix_len() as usize;
    mount.insert_asset(
        TEXTURE,
        0,
        cooked[..prefix + index.header.layout.page_bytes()].to_vec(),
    );
    let vfs = Arc::new(Vfs::new());
    vfs.mount(Box::new(mount), euc_io::priority::BASE);
    let io = Arc::new(Io::inline(
        vfs,
        Arc::new(ResidencyManager::new([1 << 40; 7])),
        IoConfig::default(),
    ));
    let index = open(&io, TEXTURE).unwrap();
    let mut system = VirtualTextureSystem::new(
        VtSettings {
            atlas_size: 2048,
            ..VtSettings::default()
        },
        index.header.format,
    );
    let id = system.add(&index.header).unwrap();
    let mut source = IoPageSource::new(Arc::clone(&io));
    source.insert(id, TEXTURE, index);
    for frame in 0..4 {
        system.submit_feedback(frame, &pack_feedback(id, 0, 3, 3));
        system.update(frame, &mut source);
    }
    // The first page (mip 0, 0, 0) is in the file but nothing asked for it; the rest fail.
    assert!(system.stats().failed_total >= 3, "{:?}", system.stats());
    assert_eq!(system.stats().resident, 0);
    // An asset that is not there fails to open with an error.
    assert!(open(&io, AssetId(1)).is_err());
}
