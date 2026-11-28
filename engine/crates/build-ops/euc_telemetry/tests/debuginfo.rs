//! TELE-20: ingest names the file and line of a frame when the store holds the build's
//! debuginfo file, and only the function when it does not.
//!
//! A fixture compiled at test time the way a shipping profile builds (line tables, PKG-15's
//! remap, a build-id) is published by hand into a store: its table (one row for the function,
//! as the packer would write it) and its unstripped file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use euc_diagnostics::debuginfo::module_id;
use euc_diagnostics::symbols::{self, CrashModule, ModuleId, SymbolRow, SymbolTable};
use euc_diagnostics::{CrashKind, CrashReport};
use euc_telemetry::{
    BuildId, Consent, CrashUpload, EventRegistry, HttpTransport, IngestServer, SessionId,
    SymbolIndex, TelemetryClient, TelemetrySettings, Uploader,
};

/// `crash_here` spans lines 4 to 7.
const FIXTURE: &str = r#"use std::io::Write;

#[inline(never)]
fn crash_here(x: u64) -> u64 {
    let y = (x * 3) ^ (x >> 7);
    y + 1
}

fn bias() -> usize {
    let exe = std::env::current_exe().unwrap();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    for line in maps.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 6 && fields[2] == "00000000" && std::path::Path::new(fields[5]) == exe {
            let start = fields[0].split('-').next().unwrap();
            return usize::from_str_radix(start, 16).unwrap();
        }
    }
    panic!("the executable is not in /proc/self/maps");
}

fn main() {
    let f = crash_here as fn(u64) -> u64 as usize;
    let mut out = std::io::stdout();
    writeln!(out, "{:x} {}", f - bias(), crash_here(std::hint::black_box(4))).unwrap();
}
"#;

const NAME: &str = "fixture::crash_here";
/// Where the report says the module was loaded.
const BASE: u64 = 0x5555_0000_0000;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("euc-tele20-ingest-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("src")).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture built like a shipping binary, and its function's offset.
fn build_fixture(dir: &Path) -> (Vec<u8>, u64) {
    std::fs::write(dir.join("src/fixture.rs"), FIXTURE).unwrap();
    let remap = format!("--remap-path-prefix={}=/build", dir.display());
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let status = Command::new(rustc)
        .current_dir(dir)
        .args([
            "--edition",
            "2021",
            "-C",
            "opt-level=2",
            "-C",
            "debuginfo=line-tables-only",
            "-C",
            "link-arg=-Wl,--build-id=sha1",
            &remap,
            "src/fixture.rs",
            "-o",
            "fixture",
        ])
        .status()
        .unwrap();
    assert!(status.success(), "the fixture did not compile");
    let out = Command::new(dir.join("fixture")).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let offset = text.split_whitespace().next().unwrap();
    (
        std::fs::read(dir.join("fixture")).unwrap(),
        u64::from_str_radix(offset, 16).unwrap(),
    )
}

/// Files `table` under `id` in the store at `root`, and `debuginfo` beside it when given.
fn publish(root: &Path, id: &ModuleId, table: &SymbolTable, debuginfo: Option<&[u8]>) {
    let path = root.join(symbols::store_symbols_path(id));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut frame = Vec::new();
    euc_compress::compress_zstd(&table.encode(), 3, None, &mut frame).unwrap();
    std::fs::write(path, frame).unwrap();
    if let Some(bytes) = debuginfo {
        std::fs::write(root.join(symbols::store_debuginfo_path(id)), bytes).unwrap();
    }
}

fn report(id: &ModuleId, offset: u64) -> CrashReport {
    let mut report = CrashReport::new(
        CrashKind::Panic,
        "fixture",
        vec![format!("{:#x}", BASE + offset + 2), "0x7f0000000010".into()],
    );
    report.build_id = BuildId(0xb1).to_string();
    report.session = "7".into();
    report.modules = vec![CrashModule {
        name: "fixture".into(),
        id: id.clone(),
        base: BASE,
        start: 0,
        size: 0x10_0000,
    }];
    report
}

/// Asserts `frame` is the function with a line of it.
fn assert_named_with_line(frame: &str) {
    let (name, line) = frame
        .strip_prefix(&format!("{NAME}+0x2 at src/fixture.rs:"))
        .map(|line| (NAME, line))
        .unwrap_or_else(|| panic!("not named with a line: {frame}"));
    let line: u32 = line.parse().unwrap();
    assert!((4..=7).contains(&line), "{name} at line {line}");
}

#[test]
fn ingest_names_file_and_line_when_the_store_has_the_debuginfo() {
    let dir = TempDir::new("store");
    let (elf, offset) = build_fixture(&dir.0);
    let id = module_id(&elf).unwrap();
    let table = SymbolTable::new(
        id.clone(),
        vec![SymbolRow {
            offset,
            size: 0x40,
            name: NAME.into(),
        }],
    );
    let store = dir.0.join("store");
    publish(&store, &id, &table, Some(&elf));
    let report = report(&id, offset);
    let upload = CrashUpload::from_report(&report, "gpu", &[]);

    let index = SymbolIndex::from_store(&store);
    let crash = index.symbolicate(&upload);
    assert!(crash.symbolicated);
    assert_named_with_line(&crash.frames[0]);
    assert_eq!(crash.frames[1], "0x7f0000000010");
    assert_eq!(index.symbolicate(&upload), crash, "the same twice");

    // Through a crash upload to the local ingest, which reads the same store.
    let crashes_dir = dir.0.join("crashes");
    report.write(&crashes_dir.join("7")).unwrap();
    let server = IngestServer::start(
        Arc::new(EventRegistry::engine().unwrap()),
        SymbolIndex::from_store(&store),
    )
    .unwrap();
    let mut client = TelemetryClient::new(
        EventRegistry::engine().unwrap(),
        TelemetrySettings {
            consent: Consent::Crashes,
            upload: true,
            ..TelemetrySettings::default()
        },
        BuildId(0xb1),
        SessionId(7),
    );
    client.set_uploader(Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        None,
    ));
    let crashes = client
        .upload_crash_reports(&crashes_dir, "Test GPU", &[])
        .unwrap();
    assert_eq!(crashes.len(), 1);
    assert_named_with_line(&crashes[0].frames[0]);
    // What the device sent holds no line and no path: those are found at ingest.
    let sent = serde_json::to_string(&crashes[0].upload).unwrap();
    assert!(!sent.contains("fixture.rs"), "{sent}");
}

#[test]
fn without_a_usable_debuginfo_file_a_frame_keeps_its_name_alone() {
    let dir = TempDir::new("without");
    let (elf, offset) = build_fixture(&dir.0);
    let id = module_id(&elf).unwrap();
    let row = |offset| SymbolRow {
        offset,
        size: 0x40,
        name: NAME.into(),
    };
    let named = format!("{NAME}+0x2");
    // Another build's id, whose table names the same function: its debuginfo slot holds this
    // build's file, which must not be read for it.
    let other = ModuleId::from_bytes(&[0x5a; 20]).unwrap();
    let cases: Vec<(&str, ModuleId, Option<Vec<u8>>)> = vec![
        ("no debuginfo", id.clone(), None),
        (
            "a truncated one",
            id.clone(),
            Some(elf[..elf.len() / 2].to_vec()),
        ),
        ("not an ELF file", id.clone(), Some(b"debuginfo".to_vec())),
        ("another build's", other, Some(elf.clone())),
    ];
    for (case, module, debuginfo) in cases {
        let store = dir.0.join(format!("store-{}", case.replace(' ', "-")));
        let table = SymbolTable::new(module.clone(), vec![row(offset)]);
        publish(&store, &module, &table, debuginfo.as_deref());
        let upload = CrashUpload::from_report(&report(&module, offset), "gpu", &[]);
        let crash = SymbolIndex::from_store(&store).symbolicate(&upload);
        assert!(crash.symbolicated, "{case}");
        assert_eq!(crash.frames[0], named, "{case}");
    }
}
