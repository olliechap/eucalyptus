//! The symbol store, end to end (TELE-06). This test binary crashes a copy of itself, publishes
//! its own symbols, and reads the crash by name: from the report, from a stripped copy, and
//! through a crash upload to the local ingest. It also pins the table and release formats on
//! an ELF file built here byte by byte, mutates ELF files and tables by the thousand, and packs
//! a shipping build to check the order: publish, strip, then sign.

#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use euc_diagnostics::symbols::{ModuleId, SymbolTable};
use euc_diagnostics::{CrashKind, CrashReport};
use euc_package::codesign::CodeSignConfig;
use euc_package::elf::ElfFile;
use euc_package::machine_paths::MachinePaths;
use euc_package::notices::{CrateNotice, Notices};
use euc_package::pack::{PackRequest, Packager};
use euc_package::settings::PackageSettings;
use euc_package::sign::SigningKey;
use euc_package::symbols::{
    build_id, check_stripped, prepare_executable, publish_release, publish_symbols, read_release,
    read_table, strip, symbol_table, symbolicate_report, unstripped_reason, ReleaseBinary,
    SymbolsPolicy, NO_SYMBOLS_REFUSAL,
};
use euc_package::{
    Arch, BuildId, Digest, KeyKind, PackageError, PcOs, PcStore, PlatformTarget, SymbolsRecord,
};
use euc_platform::CrashHook;

const CHILD_ENV: &str = "EUC_PACKAGE_SYMBOLS_CHILD";
const DIR_ENV: &str = "EUC_PACKAGE_SYMBOLS_DIR";

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_package_symbols_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn own_bytes() -> Vec<u8> {
    std::fs::read(std::env::current_exe().unwrap()).unwrap()
}

// ---------- the crashing child ----------

/// Dies of a signal. Never inlined, so it is a function of its own in the table. This crate
/// forbids `unsafe`, so the signal is `abort`'s SIGABRT; the write through a null pointer is
/// in `euc_platform/tests/crash.rs`, which checks the faulting frame's offset.
#[inline(never)]
fn fixture_aborts(code: u32) {
    if std::hint::black_box(code) == 7 {
        std::process::abort();
    }
}

/// Panics, and never returns.
#[inline(never)]
fn fixture_never_returns(code: u32) -> ! {
    panic!("fixture panic {code}");
}

/// Calls a function that never returns as the last thing it does.
#[inline(never)]
fn fixture_calls_never_returns(code: u32) {
    fixture_never_returns(std::hint::black_box(code))
}

/// In the child: install the handler, then run `crash`. In the parent, nothing.
fn as_child(name: &str, crash: impl FnOnce() + Send + 'static) {
    if std::env::var(CHILD_ENV).as_deref() != Ok(name) {
        return;
    }
    let dir = PathBuf::from(std::env::var(DIR_ENV).unwrap());
    let _hook = CrashHook::install(dir, "dev").unwrap();
    std::thread::Builder::new()
        .name("crashing".into())
        .spawn(crash)
        .unwrap()
        .join()
        .ok();
}

#[test]
fn child_aborts() {
    as_child("child_aborts", || fixture_aborts(7));
}

#[test]
fn child_panics_in_a_function_that_never_returns() {
    as_child("child_panics_in_a_function_that_never_returns", || {
        fixture_calls_never_returns(7);
    });
}

/// Runs `child` from the executable at `exe` and returns its one report.
fn crash(exe: &Path, child: &str, reports: &Path) -> (std::process::ExitStatus, CrashReport) {
    let _ = std::fs::remove_dir_all(reports);
    // A copy this test has just written can be briefly "busy" (ETXTBSY): another test thread
    // that forked while the copy's write descriptor was open holds it until that child execs.
    // The descriptor closes on its own within moments, so the spawn is tried again.
    let mut tries = 0;
    let status = loop {
        let spawned = Command::new(exe)
            .args(["--exact", child, "--nocapture", "--test-threads", "1"])
            .env(CHILD_ENV, child)
            .env(DIR_ENV, reports)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match spawned {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 100 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => break other.unwrap(),
        }
    };
    let found = euc_diagnostics::find_crash_reports(reports).unwrap();
    assert_eq!(found.len(), 1, "one report in {}", reports.display());
    (status, found.into_iter().next().unwrap().1)
}

/// The frames that name a function, with the `+0x…` cut off.
fn names(frames: &[String]) -> Vec<&str> {
    frames
        .iter()
        .filter(|frame| !frame.starts_with("0x") && !frame.starts_with('m'))
        .map(|frame| {
            frame
                .rsplit_once("+0x")
                .map_or(frame.as_str(), |(name, _)| name)
        })
        .collect()
}

/// The first frame in this test's own code: the function that crashed. The frames above it
/// are the handler's, libc's and std's.
fn crashing_frame(named: &[String]) -> &str {
    named
        .iter()
        .map(String::as_str)
        .find(|frame| frame.starts_with("symbols::"))
        .unwrap_or_else(|| panic!("a frame is in the test's code: {named:?}"))
}

fn aslr_is_on() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/randomize_va_space")
        .is_ok_and(|text| text.trim() != "0")
}

#[test]
fn a_crash_is_read_by_name_from_the_store() {
    let dir = temp("e2e");
    let store = dir.join("store");
    let exe = std::env::current_exe().unwrap();
    let binary = own_bytes();
    let table = publish_symbols(&store, &binary, false).unwrap();
    let id = table.module().clone();
    assert_eq!(id, build_id(&binary).unwrap());
    assert!(table.rows().len() > 100, "a real binary has many functions");
    assert!(
        !store.join(format!("buildid/{id}/debuginfo")).exists(),
        "the unstripped file is stored only when asked for"
    );
    // Publishing again is a no-op.
    assert_eq!(publish_symbols(&store, &binary, false).unwrap(), table);

    // A signal, read from the report.
    let (status, report) = crash(&exe, "child_aborts", &dir.join("r1"));
    assert_eq!(status.signal(), Some(SIGABRT), "{status}");
    assert_eq!(report.kind, CrashKind::Signal(SIGABRT));
    // The executable first, then the shared libraries it loaded (PLAT-17).
    assert_eq!(
        report.modules[0].id, id,
        "the loaded image has the file's id"
    );
    assert!(!report.modules[0].name.contains('/'));
    let (named, count) = symbolicate_report(&store, &report).unwrap();
    assert!(count > 0);
    let fault = crashing_frame(&named);
    assert!(
        fault.starts_with("symbols::fixture_aborts+0x"),
        "the crashing frame is the fixture: {fault} in {named:?}"
    );

    // A second run symbolicates the same, wherever it was loaded.
    let (_, again) = crash(&exe, "child_aborts", &dir.join("r2"));
    let (named_again, _) = symbolicate_report(&store, &again).unwrap();
    assert_eq!(crashing_frame(&named_again), fault);
    if aslr_is_on() {
        assert_ne!(
            report.modules[0].base, again.modules[0].base,
            "two runs load at different addresses"
        );
    } else {
        eprintln!("address space randomisation is off: the two bases were not compared");
    }

    // A panic in a function that never returns, called last by its caller.
    let (_, panic) = crash(
        &exe,
        "child_panics_in_a_function_that_never_returns",
        &dir.join("r3"),
    );
    assert_eq!(panic.kind, CrashKind::Panic);
    let (named, _) = symbolicate_report(&store, &panic).unwrap();
    let names = names(&named);
    let inner = names
        .iter()
        .position(|name| *name == "symbols::fixture_never_returns")
        .unwrap_or_else(|| panic!("the panicking function is named: {named:?}"));
    assert_eq!(
        names[inner + 1],
        "symbols::fixture_calls_never_returns",
        "and its caller is the frame under it: {named:?}"
    );

    // The same crash from a stripped copy: the same id, the same names.
    let stripped = strip(&binary, Some(&id)).unwrap();
    assert!(stripped.len() < binary.len());
    assert_eq!(build_id(&stripped).unwrap(), id);
    assert_eq!(unstripped_reason(&stripped).unwrap(), None);
    assert!(ElfFile::parse(&stripped)
        .unwrap()
        .functions()
        .unwrap()
        .is_empty());
    let shipped = dir.join("shipped").join("game");
    std::fs::create_dir_all(shipped.parent().unwrap()).unwrap();
    std::fs::write(&shipped, &stripped).unwrap();
    std::fs::set_permissions(&shipped, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (status, report) = crash(&shipped, "child_aborts", &dir.join("r4"));
    assert_eq!(status.signal(), Some(SIGABRT), "{status}");
    assert_eq!(report.modules[0].id, id);
    assert_eq!(report.modules[0].name, "game");
    let (named, _) = symbolicate_report(&store, &report).unwrap();
    assert_eq!(crashing_frame(&named), fault);

    // And through a crash upload to the local ingest, which reads the same store.
    use euc_telemetry::{
        BuildId as TelemetryBuild, Consent, EventRegistry, HttpTransport, IngestServer, SessionId,
        SymbolIndex, TelemetryClient, TelemetrySettings, Uploader,
    };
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
        TelemetryBuild(0xb1),
        SessionId(1),
    );
    client.set_uploader(Uploader::new(
        Box::new(HttpTransport::loopback(server.addr()).unwrap()),
        None,
    ));
    let base = report.modules[0].base;
    let crashes = client
        .upload_crash_reports(&dir.join("r4"), "Test GPU", &[])
        .unwrap();
    assert_eq!(crashes.len(), 1);
    assert!(crashes[0].symbolicated);
    assert!(
        crashes[0]
            .frames
            .iter()
            .any(|frame| frame.starts_with("symbols::fixture_aborts+0x")),
        "ingest named the fixture: {:?}",
        crashes[0].frames
    );
    let sent = serde_json::to_string(&crashes[0].upload).unwrap();
    assert!(
        !sent.contains(&base.to_string()),
        "no load address was sent"
    );
    assert!(
        !sent.contains(&format!("{base:x}")),
        "no load address was sent"
    );
    assert!(!sent.contains("\"game\""), "no file name was sent");
    for frame in &crashes[0].upload.frames {
        let inside = u64::from_str_radix(frame.trim_start_matches("0x"), 16)
            .ok()
            .is_some_and(|addr| report.modules[0].offset_of(addr).is_some());
        assert!(!inside, "{frame} is an address inside the module");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const SIGABRT: i32 = 6;

// ---------- the store ----------

#[test]
fn a_store_never_changes_what_an_id_means() {
    let dir = temp("store");
    let store = dir.join("store");
    let elf = synthetic_elf(&SyntheticElf::default());
    let table = publish_symbols(&store, &elf, true).unwrap();
    let id = table.module().clone();
    assert_eq!(read_table(&store, &id).unwrap(), Some(table.clone()));
    assert_eq!(
        std::fs::read(store.join(format!("buildid/{id}/debuginfo"))).unwrap(),
        elf,
        "with debuginfo the unstripped file is kept"
    );
    // The same id with another function table: refused, and the store keeps the first.
    let other = synthetic_elf(&SyntheticElf {
        first_size: 0x30,
        ..SyntheticElf::default()
    });
    assert_eq!(build_id(&other).unwrap(), id);
    let err = publish_symbols(&store, &other, false).unwrap_err();
    assert!(
        err.to_string().contains("already has other symbols"),
        "{err}"
    );
    assert_eq!(read_table(&store, &id).unwrap(), Some(table));
    // Keyed by the binary's id, not by the release: the release file only points at it.
    let release = BuildId::from_digest(Digest::of(b"release"));
    assert!(!store.join("buildid").join(release.to_hex()).exists());
    assert_eq!(
        read_table(&store, &ModuleId::from_bytes(&[9; 20]).unwrap()).unwrap(),
        None
    );
    // A file under the wrong id is refused, not served.
    let wrong = ModuleId::from_bytes(&[7; 20]).unwrap();
    let from = store.join(format!("buildid/{id}/symbols"));
    let to = store.join(format!("buildid/{wrong}/symbols"));
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(from, to).unwrap();
    assert!(read_table(&store, &wrong).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_release_lists_its_binaries_once() {
    let dir = temp("release");
    let release = BuildId::from_digest(Digest::of(b"release"));
    let binary = |name: &str, byte: u8| ReleaseBinary {
        name: name.into(),
        id: ModuleId::from_bytes(&[byte; 20]).unwrap(),
    };
    publish_release(&dir, release, vec![binary("game", 2)]).unwrap();
    publish_release(&dir, release, vec![binary("game", 2)]).unwrap();
    // The same release packed for another architecture adds its binary.
    let both =
        publish_release(&dir, release, vec![binary("game", 1), binary("server", 3)]).unwrap();
    assert_eq!(
        both.binaries,
        [binary("game", 1), binary("game", 2), binary("server", 3)]
    );
    assert_eq!(read_release(&dir, release).unwrap(), both);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- a synthetic ELF, built byte by byte ----------

/// A section of the synthetic file: name, type, flags, address, bytes, link and entry size.
type Section = (u32, u32, u64, u64, Vec<u8>, u32, u64);

/// What varies between the synthetic files.
#[derive(Clone)]
struct SyntheticElf {
    id: [u8; 20],
    first_size: u64,
    symtab: bool,
    debug: bool,
}

impl Default for SyntheticElf {
    fn default() -> Self {
        Self {
            id: [0xab; 20],
            first_size: 0x40,
            symtab: true,
            debug: false,
        }
    }
}

/// A little-endian 64-bit ELF file with a code section, a build-id note in a `PT_NOTE`
/// segment, and a symbol table that has every kind of row the reader must keep or skip.
fn synthetic_elf(spec: &SyntheticElf) -> Vec<u8> {
    fn pad(out: &mut Vec<u8>, to: usize) {
        assert!(out.len() <= to);
        out.resize(to, 0);
    }
    // Section contents.
    let text = vec![0xccu8; 0x80];
    let mut note = Vec::new();
    note.extend_from_slice(&4u32.to_le_bytes());
    note.extend_from_slice(&20u32.to_le_bytes());
    note.extend_from_slice(&3u32.to_le_bytes());
    note.extend_from_slice(b"GNU\0");
    note.extend_from_slice(&spec.id);
    let mut strtab = vec![0u8];
    let mut name = |text: &str| {
        let at = strtab.len() as u32;
        strtab.extend_from_slice(text.as_bytes());
        strtab.push(0);
        at
    };
    // (name, info, section index, value, size)
    let rows: Vec<(u32, u8, u16, u64, u64)> = vec![
        (0, 0, 0, 0, 0),
        // Legacy mangling, with its hash.
        (
            name("_ZN4game4tick17h0123456789abcdefE"),
            0x12,
            1,
            0x1000,
            spec.first_size,
        ),
        // v0 mangling.
        (name("_RNvC4game4step"), 0x12, 1, 0x1040, 0x20),
        // Folded with `game::step`: one row, the lexically smaller name.
        (
            name("_ZN4game5zebra17h0123456789abcdefE"),
            0x12,
            1,
            0x1040,
            0x20,
        ),
        // A C name, and an indirect function.
        (name("main"), 0x12, 1, 0x1060, 0x10),
        (name("resolve_me"), 0x1a, 1, 0x1070, 0x8),
        // Skipped: data, no size, not in a code section, undefined.
        (name("a_table"), 0x11, 1, 0x1078, 0x8),
        (name("no_size"), 0x12, 1, 0x107c, 0),
        (name("in_the_note"), 0x12, 2, 0x2000, 0x10),
        (name("undefined"), 0x12, 0, 0, 0x10),
    ];
    let mut symtab = Vec::new();
    for (name, info, shndx, value, size) in &rows {
        symtab.extend_from_slice(&name.to_le_bytes());
        symtab.push(*info);
        symtab.push(0);
        symtab.extend_from_slice(&shndx.to_le_bytes());
        symtab.extend_from_slice(&value.to_le_bytes());
        symtab.extend_from_slice(&size.to_le_bytes());
    }
    let mut shstrtab = vec![0u8];
    let mut section_name = |text: &str| {
        let at = shstrtab.len() as u32;
        shstrtab.extend_from_slice(text.as_bytes());
        shstrtab.push(0);
        at
    };
    // (name, type, flags, addr, bytes, link, entsize)
    let mut sections: Vec<Section> = vec![
        (0, 0, 0, 0, Vec::new(), 0, 0),
        (section_name(".text"), 1, 0x6, 0x1000, text, 0, 0),
        (
            section_name(".note.gnu.build-id"),
            7,
            0x2,
            0x2000,
            note,
            0,
            0,
        ),
    ];
    if spec.symtab {
        let strtab_index = sections.len() as u32 + 1;
        sections.push((section_name(".symtab"), 2, 0, 0, symtab, strtab_index, 24));
        sections.push((section_name(".strtab"), 3, 0, 0, strtab, 0, 0));
    }
    if spec.debug {
        sections.push((section_name(".debug_info"), 1, 0, 0, vec![1, 2, 3, 4], 0, 0));
    }
    let shstrndx = sections.len() as u16;
    sections.push((section_name(".shstrtab"), 3, 0, 0, Vec::new(), 0, 0));
    sections.last_mut().unwrap().4 = shstrtab;

    // Layout: header, two program headers, each section's bytes, then the section headers.
    let mut out = vec![0u8; 64];
    let phoff = out.len();
    out.resize(phoff + 2 * 56, 0);
    let mut placed = Vec::new();
    for section in &sections {
        let at = out.len().next_multiple_of(8);
        pad(&mut out, at);
        out.extend_from_slice(&section.4);
        placed.push((at as u64, section.4.len() as u64));
    }
    let shoff = out.len().next_multiple_of(8);
    pad(&mut out, shoff);
    for (section, (offset, size)) in sections.iter().zip(&placed) {
        let (name, kind, flags, addr, _, link, entsize) = section;
        out.extend_from_slice(&name.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&addr.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&link.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&8u64.to_le_bytes());
        out.extend_from_slice(&entsize.to_le_bytes());
    }
    // The ELF header.
    out[..4].copy_from_slice(b"\x7fELF");
    out[4] = 2; // 64-bit
    out[5] = 1; // little-endian
    out[6] = 1;
    out[0x10..0x12].copy_from_slice(&3u16.to_le_bytes()); // a position-independent executable
    out[0x12..0x14].copy_from_slice(&62u16.to_le_bytes()); // x86_64
    out[0x14..0x18].copy_from_slice(&1u32.to_le_bytes());
    out[0x18..0x20].copy_from_slice(&0x1000u64.to_le_bytes());
    out[0x20..0x28].copy_from_slice(&(phoff as u64).to_le_bytes());
    out[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
    out[0x34..0x36].copy_from_slice(&64u16.to_le_bytes());
    out[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    out[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
    out[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
    out[0x3c..0x3e].copy_from_slice(&(sections.len() as u16).to_le_bytes());
    out[0x3e..0x40].copy_from_slice(&shstrndx.to_le_bytes());
    // PT_LOAD for the code, PT_NOTE for the note.
    let mut segment = |index: usize, kind: u32, flags: u32, section: usize| {
        let at = phoff + index * 56;
        let (offset, size) = placed[section];
        let vaddr = sections[section].3;
        out[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        out[at + 4..at + 8].copy_from_slice(&flags.to_le_bytes());
        out[at + 8..at + 16].copy_from_slice(&offset.to_le_bytes());
        out[at + 16..at + 24].copy_from_slice(&vaddr.to_le_bytes());
        out[at + 24..at + 32].copy_from_slice(&vaddr.to_le_bytes());
        out[at + 32..at + 40].copy_from_slice(&size.to_le_bytes());
        out[at + 40..at + 48].copy_from_slice(&size.to_le_bytes());
        out[at + 48..at + 56].copy_from_slice(&8u64.to_le_bytes());
    };
    segment(0, 1, 5, 1);
    segment(1, 4, 4, 2);
    out
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

/// Compares `now` with the golden file, or rewrites the file when `EUC_BLESS` is exactly `1`.
fn check_golden(name: &str, now: &str) {
    let path = golden(name);
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, now).unwrap();
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == now,
        "{name} changed. A change to the table format bumps TABLE_VERSION; review it and run \
         with EUC_BLESS=1\n{now}"
    );
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for line in bytes.chunks(32) {
        for byte in line {
            out.push_str(&format!("{byte:02x}"));
        }
        out.push('\n');
    }
    out
}

#[test]
fn the_table_of_a_synthetic_elf_matches_its_golden() {
    let elf = synthetic_elf(&SyntheticElf::default());
    let file = ElfFile::parse(&elf).unwrap();
    assert_eq!(file.build_id().unwrap().as_deref(), Some(&[0xab; 20][..]));
    assert!(file.has_symbol_table());
    assert!(file.debug_sections().is_empty());
    let table = symbol_table(&elf).unwrap();
    let rows: Vec<(u64, u64, &str)> = table
        .rows()
        .iter()
        .map(|row| (row.offset, row.size, row.name.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (0x1000, 0x40, "game::tick"),
            (0x1040, 0x20, "game::step"),
            (0x1060, 0x10, "main"),
            (0x1070, 0x8, "resolve_me"),
        ],
        "demangled without the hash, folded, sorted, and only functions with a size in code"
    );
    // The same input gives the same bytes.
    assert_eq!(table.encode(), symbol_table(&elf).unwrap().encode());
    assert_eq!(SymbolTable::decode(&table.encode()).unwrap(), table);
    check_golden("synthetic.symbols.txt", &table.dump());
    check_golden("synthetic.symbols.hex", &hex(&table.encode()));
}

#[test]
fn the_release_file_of_a_fixture_matches_its_golden() {
    let dir = temp("release_golden");
    let elf = synthetic_elf(&SyntheticElf::default());
    let release = BuildId::from_digest(Digest::of(b"a fixture release"));
    publish_release(
        &dir,
        release,
        vec![ReleaseBinary {
            name: "game".into(),
            id: build_id(&elf).unwrap(),
        }],
    )
    .unwrap();
    let path = dir.join(format!("builds/{}.json", release.to_hex()));
    check_golden("release.json", &std::fs::read_to_string(path).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- strip order ----------

#[test]
fn a_shipped_binary_must_be_stripped_and_keep_its_id() {
    let plain = synthetic_elf(&SyntheticElf::default());
    let id = build_id(&plain).unwrap();
    let no_symtab = synthetic_elf(&SyntheticElf {
        symtab: false,
        ..SyntheticElf::default()
    });
    check_stripped(&no_symtab, Some(&id)).unwrap();
    // A symbol table left in.
    let err = check_stripped(&plain, Some(&id)).unwrap_err();
    assert!(
        err.to_string().contains("still has a symbol table"),
        "{err}"
    );
    // A debug section left in.
    let debug = synthetic_elf(&SyntheticElf {
        symtab: false,
        debug: true,
        ..SyntheticElf::default()
    });
    let err = check_stripped(&debug, Some(&id)).unwrap_err();
    assert!(err.to_string().contains(".debug_info"), "{err}");
    // Stripped, but not the binary whose symbols were published.
    let other = synthetic_elf(&SyntheticElf {
        symtab: false,
        id: [0xcd; 20],
        ..SyntheticElf::default()
    });
    let err = check_stripped(&other, Some(&id)).unwrap_err();
    assert!(
        err.to_string().contains("symbols were published under"),
        "{err}"
    );
    // No id at all: nothing to key symbols by.
    let mut no_note = plain.clone();
    let at = no_note.windows(4).position(|w| w == b"GNU\0").unwrap();
    no_note[at..at + 4].copy_from_slice(b"XNU\0");
    let err = symbol_table(&no_note).unwrap_err();
    assert!(err.to_string().contains("no GNU build-id"), "{err}");
}

/// Compiles a one-line program with the toolchain running the tests.
fn compile(dir: &Path, name: &str, flags: &[&str]) -> Vec<u8> {
    let source = dir.join("fixture.rs");
    std::fs::write(
        &source,
        "#[inline(never)] fn work(n: u32) -> u32 { n.wrapping_mul(31) }\n\
         fn main() { println!(\"{}\", work(std::env::args().count() as u32)); }\n",
    )
    .unwrap();
    let out = dir.join(name);
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args(["--edition", "2021", "-O", "-C", "debuginfo=0"])
        .args(flags)
        .arg(&source)
        .arg("-o")
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success(), "rustc built the fixture");
    std::fs::read(out).unwrap()
}

/// The reason stripping moved from the linker to the packer: the linker's strip gives the
/// binary another id and leaves no table to publish. If a shipping profile strips at link
/// time again, its binary is refused here.
#[test]
fn a_binary_stripped_by_the_linker_is_refused() {
    let dir = temp("link_strip");
    let kept = compile(&dir, "kept", &["-C", "strip=none"]);
    let linker_stripped = compile(&dir, "stripped", &["-C", "strip=symbols"]);
    let id = build_id(&kept).unwrap();
    assert_ne!(
        build_id(&linker_stripped).unwrap(),
        id,
        "stripping at link time changes the build id"
    );
    let store = dir.join("store");
    let policy = SymbolsPolicy::Publish {
        store: store.clone(),
        debuginfo: false,
    };
    let err = prepare_executable(
        &linker_stripped,
        true,
        true,
        &policy,
        &MachinePaths::default(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("stripped when it was linked"),
        "{err}"
    );
    assert!(
        !store.join("buildid").exists(),
        "nothing was published for it"
    );
    // Stripped after the link, the id is the one the symbols are under.
    let prepared =
        prepare_executable(&kept, true, true, &policy, &MachinePaths::default()).unwrap();
    assert_eq!(prepared.id.as_ref(), Some(&id));
    assert_eq!(build_id(&prepared.bytes).unwrap(), id);
    assert_eq!(
        prepared.record,
        Some(SymbolsRecord::Published { id: id.to_string() })
    );
    let table = read_table(&store, &id).unwrap().unwrap();
    assert!(table.rows().iter().any(|row| row.name == "fixture::work"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The strip holds whatever debug setting runs the tests (ONLN-16 review, C5): the fixture is
/// compiled with debug info on, so rustc emits `.debug_gdb_scripts`, an allocated section that
/// `--strip-all` alone keeps. `strip` removes it too.
#[test]
fn a_binary_built_with_debug_info_strips_clean() {
    let dir = temp("debuginfo");
    // The later flag overrides `compile`'s own `debuginfo=0`.
    let debug = compile(&dir, "debug", &["-C", "debuginfo=2", "-C", "strip=none"]);
    let file = ElfFile::parse(&debug).unwrap();
    assert!(
        file.debug_sections().contains(&".debug_gdb_scripts"),
        "{:?}",
        file.debug_sections()
    );
    let id = build_id(&debug).unwrap();
    let stripped = strip(&debug, Some(&id)).unwrap();
    assert_eq!(unstripped_reason(&stripped).unwrap(), None);
    assert_eq!(build_id(&stripped).unwrap(), id);
    // `--strip-all` alone leaves the section, which `check_stripped` refuses.
    let objcopy = euc_package::symbols::find_objcopy().unwrap();
    let input = dir.join("debug");
    let only_all = dir.join("strip_all_only");
    let status = Command::new(objcopy)
        .arg("--strip-all")
        .arg(&input)
        .arg(&only_all)
        .status()
        .unwrap();
    assert!(status.success());
    let only_all = std::fs::read(&only_all).unwrap();
    let why = unstripped_reason(&only_all)
        .unwrap()
        .expect("still a debug section");
    assert!(why.contains(".debug_gdb_scripts"), "{why}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- packing ----------

fn request(dir: &Path, target: PlatformTarget, executable: &[u8]) -> PackRequest {
    let exe = dir.join("inputs/bin/game");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, executable).unwrap();
    PackRequest {
        product: "fixture".into(),
        version: "0.1.0".into(),
        target,
        profile: "client-ship".into(),
        shipping: true,
        build_id: None,
        executable: exe,
        runtime_dir: None,
        content_dir: None,
        pso_dir: None,
        notices: Notices::new(
            "fixture",
            vec![CrateNotice {
                name: "fixture".into(),
                version: "0.1.0".into(),
                licence: "MIT OR Apache-2.0".into(),
                first_party: true,
                authors: Vec::new(),
                text: None,
            }],
            Vec::new(),
        )
        .unwrap(),
        bundle_id: Some("org.example.fixture".into()),
        microphone_use: None,
        symbols: SymbolsPolicy::Unset,
    }
}

#[test]
fn a_shipping_pack_publishes_then_strips_then_signs() {
    let dir = temp("pack");
    let store = dir.join("store");
    let binary = compile(&dir, "game", &["-C", "strip=none"]);
    let id = build_id(&binary).unwrap();
    // A key made for this test from a label. Test keys are never written into the repo.
    let key = SigningKey::from_seed(KeyKind::Release, Digest::of(b"symbols test").0);
    let packer = Packager::new(&PackageSettings::default()).unwrap();
    let linux = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
    let codesign = CodeSignConfig::default();

    // No choice made: refused, and nothing is left behind.
    let unset = request(&dir, linux, &binary);
    let err = packer
        .pack(&unset, &dir.join("unset.image"), &key, &codesign)
        .unwrap_err();
    assert!(
        matches!(&err, PackageError::Invalid(why) if why == NO_SYMBOLS_REFUSAL),
        "{err}"
    );
    assert!(!dir.join("unset.image").exists());

    // Published: the store has the table, the image has the stripped binary, and the manifest
    // signs the stripped bytes and records the id.
    let mut publish = request(&dir, linux, &binary);
    publish.symbols = SymbolsPolicy::Publish {
        store: store.clone(),
        debuginfo: false,
    };
    let image = packer
        .pack(&publish, &dir.join("published.image"), &key, &codesign)
        .unwrap();
    assert_eq!(
        image.manifest.symbols,
        Some(SymbolsRecord::Published { id: id.to_string() })
    );
    let shipped = std::fs::read(image.dir.join("game")).unwrap();
    assert_eq!(unstripped_reason(&shipped).unwrap(), None);
    assert_eq!(build_id(&shipped).unwrap(), id);
    let entry = image
        .manifest
        .files
        .iter()
        .find(|file| file.path == "game")
        .unwrap();
    assert_eq!(
        entry.hash,
        Digest::of(&shipped),
        "the manifest signs what ships"
    );
    assert_eq!(entry.size, shipped.len() as u64);
    assert!(read_table(&store, &id).unwrap().is_some());
    let release = read_release(&store, image.manifest.build_id).unwrap();
    assert_eq!(
        release.binaries,
        [ReleaseBinary {
            name: "game".into(),
            id: id.clone()
        }]
    );
    // The manifest on disk says the same after a round trip.
    let read = euc_package::PackageManifest::from_bytes(&image.manifest_bytes).unwrap();
    assert_eq!(read.symbols, image.manifest.symbols);

    // Declined: still stripped, and the manifest says nothing was published.
    let mut declined = request(&dir, linux, &binary);
    declined.symbols = SymbolsPolicy::Declined;
    let image = packer
        .pack(&declined, &dir.join("declined.image"), &key, &codesign)
        .unwrap();
    assert_eq!(image.manifest.symbols, Some(SymbolsRecord::Declined));
    let shipped = std::fs::read(image.dir.join("game")).unwrap();
    assert_eq!(unstripped_reason(&shipped).unwrap(), None);

    // Windows: not refused, copied as it is, and recorded as not supported.
    let windows = PlatformTarget::pc(PcOs::Windows, Arch::X86_64, PcStore::Sideload);
    let unsupported = request(&dir, windows, b"MZ not a real program");
    let image = packer
        .pack(&unsupported, &dir.join("windows.image"), &key, &codesign)
        .unwrap();
    assert_eq!(image.manifest.symbols, Some(SymbolsRecord::Unsupported));

    // A dev pack that chose nothing is as before: the binary as built, nothing recorded.
    let mut dev = request(&dir, linux, &binary);
    dev.shipping = false;
    let dev_key = SigningKey::from_seed(KeyKind::Dev, Digest::of(b"symbols dev").0);
    let image = packer
        .pack(&dev, &dir.join("dev.image"), &dev_key, &codesign)
        .unwrap();
    assert_eq!(image.manifest.symbols, None);
    assert_eq!(std::fs::read(image.dir.join("game")).unwrap(), binary);
    assert!(!String::from_utf8_lossy(&image.manifest_bytes).contains("symbols"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Compiles a one-function shared library with the toolchain running the tests.
fn compile_library(dir: &Path, name: &str, flags: &[&str]) -> Vec<u8> {
    let source = dir.join("fixture_lib.rs");
    std::fs::write(
        &source,
        "#[no_mangle] #[inline(never)] pub extern \"C\" fn fixture_lib_work(n: u32) -> u32 { n.wrapping_mul(37) }\n",
    )
    .unwrap();
    let out = dir.join(name);
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = Command::new(rustc)
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "cdylib",
            "-O",
            "-C",
            "debuginfo=0",
        ])
        .args(flags)
        .arg(&source)
        .arg("-o")
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success(), "rustc built the fixture library");
    std::fs::read(out).unwrap()
}

/// PKG-26: a shared library a pack ships is published under its own build-id and stripped,
/// with the executable's checks, and listed in the release beside the executable; a crash
/// frame inside it is then named from its table. A library with no build-id is refused unless
/// the pack declines symbols.
#[test]
fn a_shipped_shared_library_is_published_and_stripped() {
    let dir = temp("library");
    let store = dir.join("store");
    let binary = compile(&dir, "game", &["-C", "strip=none"]);
    let library = compile_library(&dir, "libfixture.so", &["-C", "strip=none"]);
    let lib_id = build_id(&library).unwrap();
    let key = SigningKey::from_seed(KeyKind::Release, Digest::of(b"library test").0);
    let packer = Packager::new(&PackageSettings::default()).unwrap();
    let linux = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
    let codesign = CodeSignConfig::default();
    let runtime = dir.join("inputs/runtime");
    std::fs::create_dir_all(runtime.join("plugins")).unwrap();
    std::fs::write(runtime.join("plugins/libfixture.so"), &library).unwrap();
    std::fs::write(runtime.join("readme.txt"), b"not a library").unwrap();

    let mut publish = request(&dir, linux, &binary);
    publish.runtime_dir = Some(runtime.clone());
    publish.symbols = SymbolsPolicy::Publish {
        store: store.clone(),
        debuginfo: true,
    };
    let image = packer
        .pack(&publish, &dir.join("published.image"), &key, &codesign)
        .unwrap();
    let shipped = std::fs::read(image.dir.join("plugins/libfixture.so")).unwrap();
    assert_eq!(unstripped_reason(&shipped).unwrap(), None);
    assert_eq!(
        build_id(&shipped).unwrap(),
        lib_id,
        "the id survives the strip"
    );
    let entry = image
        .manifest
        .files
        .iter()
        .find(|file| file.path == "plugins/libfixture.so")
        .unwrap();
    assert_eq!(
        entry.hash,
        Digest::of(&shipped),
        "the manifest signs what ships"
    );
    assert_eq!(
        std::fs::read(image.dir.join("readme.txt")).unwrap(),
        b"not a library"
    );
    let table = read_table(&store, &lib_id).unwrap().unwrap();
    assert_eq!(
        std::fs::read(store.join(format!("buildid/{lib_id}/debuginfo"))).unwrap(),
        library,
        "with --debuginfo the unstripped library is kept"
    );
    let release = read_release(&store, image.manifest.build_id).unwrap();
    let names: Vec<&str> = release.binaries.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["game", "plugins/libfixture.so"]);

    // A crash frame inside the library, at its load address plus the function's offset, is
    // named from the library's own table.
    let work = table
        .rows()
        .iter()
        .find(|row| row.name == "fixture_lib_work")
        .expect("the library's function is in its table");
    let base = 0x7f00_0000_0000;
    let mut report = CrashReport::new(
        CrashKind::Signal(11),
        "SIGSEGV",
        vec![format!("{:#x}", base + work.offset + 4)],
    );
    report.modules = vec![euc_diagnostics::CrashModule {
        name: "libfixture.so".into(),
        id: lib_id.clone(),
        base,
        start: work.offset,
        size: work.size,
    }];
    let (named, count) = symbolicate_report(&store, &report).unwrap();
    assert_eq!(count, 1, "{named:?}");
    assert_eq!(named[0], "fixture_lib_work+0x4");

    // Declined: the library ships stripped and nothing is published.
    let mut declined = request(&dir, linux, &binary);
    declined.runtime_dir = Some(runtime.clone());
    declined.symbols = SymbolsPolicy::Declined;
    let image = packer
        .pack(&declined, &dir.join("declined.image"), &key, &codesign)
        .unwrap();
    let shipped = std::fs::read(image.dir.join("plugins/libfixture.so")).unwrap();
    assert_eq!(unstripped_reason(&shipped).unwrap(), None);

    // A library with no build-id is refused when symbols are published, by its path, and
    // ships stripped when they are declined.
    let no_id = compile_library(
        &dir,
        "libnoid.so",
        &["-C", "strip=none", "-C", "link-arg=-Wl,--build-id=none"],
    );
    assert!(build_id(&no_id).is_err());
    std::fs::write(runtime.join("plugins/libfixture.so"), &no_id).unwrap();
    let mut publish = request(&dir, linux, &binary);
    publish.runtime_dir = Some(runtime.clone());
    publish.symbols = SymbolsPolicy::Publish {
        store: dir.join("store2"),
        debuginfo: false,
    };
    let err = packer
        .pack(&publish, &dir.join("no_id.image"), &key, &codesign)
        .unwrap_err();
    assert!(err.to_string().contains("no GNU build-id"), "{err}");
    assert!(err.to_string().contains("plugins/libfixture.so"), "{err}");
    assert!(!dir.join("no_id.image").exists());
    let mut declined = request(&dir, linux, &binary);
    declined.runtime_dir = Some(runtime);
    declined.symbols = SymbolsPolicy::Declined;
    let image = packer
        .pack(
            &declined,
            &dir.join("no_id_declined.image"),
            &key,
            &codesign,
        )
        .unwrap();
    let shipped = std::fs::read(image.dir.join("plugins/libfixture.so")).unwrap();
    assert_eq!(unstripped_reason(&shipped).unwrap(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------- hostile input ----------

/// xorshift64*, seeded: the same mutations on every run.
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

/// Everything the packer reads from a file, with whatever it returns thrown away.
fn read_everything(bytes: &[u8]) {
    let _ = euc_package::server_image::elf_info(bytes);
    let _ = build_id(bytes);
    let _ = symbol_table(bytes);
    let _ = unstripped_reason(bytes);
    if let Ok(file) = ElfFile::parse(bytes) {
        let _ = file.build_id();
        let _ = file.functions();
        let _ = file.debug_sections();
    }
}

/// One mutation of `bytes`: a truncation, a few flipped bytes anywhere, or a header field
/// overwritten with an extreme value.
fn mutate(rng: &mut Rng, original: &[u8]) -> Vec<u8> {
    const EXTREMES: [u64; 8] = [
        0,
        1,
        0x7fff_ffff,
        0xffff_ffff,
        0x1_0000_0000,
        u64::MAX,
        u64::MAX - 7,
        0x8000_0000_0000_0000,
    ];
    let mut bytes = original.to_vec();
    match rng.below(4) {
        0 => bytes.truncate(rng.below(original.len() + 1)),
        1 => {
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(bytes.len());
                bytes[at] = rng.next() as u8;
            }
        }
        2 => {
            // The ELF header's offsets, sizes and counts.
            for _ in 0..1 + rng.below(3) {
                let at = 0x10 + rng.below(0x30);
                let value = EXTREMES[rng.below(EXTREMES.len())].to_le_bytes();
                let len = [1, 2, 4, 8][rng.below(4)].min(bytes.len() - at);
                bytes[at..at + len].copy_from_slice(&value[..len]);
            }
        }
        _ => {
            // A field of a program or section header, or a symbol: an aligned word anywhere.
            for _ in 0..1 + rng.below(3) {
                let at = (rng.below(bytes.len()) & !7).min(bytes.len().saturating_sub(8));
                let value = EXTREMES[rng.below(EXTREMES.len())].to_le_bytes();
                let len = [4, 8][rng.below(2)].min(bytes.len() - at);
                bytes[at..at + len].copy_from_slice(&value[..len]);
            }
        }
    }
    bytes
}

#[test]
fn no_elf_file_makes_the_reader_panic() {
    let mut rng = Rng(0x007e_1e06);
    // The synthetic file, where every byte is a header or a table: 10,000 mutations.
    let small = synthetic_elf(&SyntheticElf {
        debug: true,
        ..SyntheticElf::default()
    });
    for _ in 0..10_000 {
        read_everything(&mutate(&mut rng, &small));
    }
    // A real ELF file, the head of this test binary with its headers: its section headers sit
    // at the end of the file, so the head alone is a truncation, and mutations of the full
    // file's header fields are read against the whole file.
    let real = own_bytes();
    for _ in 0..200 {
        let cut = rng.below(real.len().min(1 << 16) + 1);
        read_everything(&real[..cut]);
    }
    let mut scratch = real.clone();
    for _ in 0..300 {
        // Overwrite header fields in place, read, and put them back.
        let at = 0x10 + rng.below(0x30);
        let saved: [u8; 8] = scratch[at..at + 8].try_into().unwrap();
        let value = rng.next().to_le_bytes();
        let len = [1, 2, 4, 8][rng.below(4)];
        scratch[at..at + len].copy_from_slice(&value[..len]);
        if let Ok(file) = ElfFile::parse(&scratch) {
            let _ = file.build_id();
            let _ = file.debug_sections();
        }
        let _ = euc_package::server_image::elf_info(&scratch);
        scratch[at..at + 8].copy_from_slice(&saved);
    }
    assert_eq!(scratch, real);
}

#[test]
fn no_table_bytes_make_the_decoder_panic() {
    let table = symbol_table(&synthetic_elf(&SyntheticElf::default())).unwrap();
    let bytes = table.encode();
    let mut rng = Rng(0x7ab1e);
    let mut accepted = 0;
    for _ in 0..10_000 {
        let mutated = mutate(&mut rng, &bytes);
        if let Ok(decoded) = SymbolTable::decode(&mutated) {
            // Whatever decodes is a table the lookup can walk.
            accepted += 1;
            let _ = decoded.resolve(rng.next());
            let _ = decoded.lookup(0x1040);
            assert_eq!(SymbolTable::decode(&decoded.encode()).unwrap(), decoded);
        }
    }
    assert!(accepted < 10_000, "most mutations are refused");
}

/// PKG-15: a panic location is an absolute source path that `strip` keeps. Built in a
/// workspace as Cargo lays it out (`<ws>/target/release/game`), a fixture without the shipping
/// profile's remap is refused by the packer, naming the workspace; with it, it packs, and the
/// shipped bytes name neither the workspace nor this machine's home.
#[test]
fn a_shipped_binary_names_no_build_machine_folder() {
    let dir = temp("machine_paths");
    let ws = std::fs::canonicalize(&dir).unwrap().join("ws");
    std::fs::create_dir_all(ws.join("src")).unwrap();
    std::fs::create_dir_all(ws.join("target/release")).unwrap();
    let source = ws.join("src/main.rs");
    std::fs::write(
        &source,
        "fn main() { let v: Vec<u8> = Vec::new(); println!(\"{}\", v[std::env::args().count()]); }\n",
    )
    .unwrap();
    let exe = ws.join("target/release/game");
    let build = |remap: bool| {
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let mut command = Command::new(rustc);
        command.args(["--edition", "2021", "-O", "-C", "strip=none"]);
        if remap {
            command.arg(format!("--remap-path-prefix={}=/build", ws.display()));
        }
        let status = command.arg(&source).arg("-o").arg(&exe).status().unwrap();
        assert!(status.success());
    };
    let key = SigningKey::from_seed(KeyKind::Release, Digest::of(b"machine paths test").0);
    let packer = Packager::new(&PackageSettings::default()).unwrap();
    let linux = PlatformTarget::pc(PcOs::Linux, Arch::X86_64, PcStore::Sideload);
    let codesign = CodeSignConfig::default();
    let pack = |name: &str| {
        let mut req = request(&dir, linux, b"");
        req.executable = exe.clone();
        req.symbols = SymbolsPolicy::Declined;
        packer.pack(&req, &dir.join(name), &key, &codesign)
    };

    build(false);
    let err = pack("plain.image").unwrap_err().to_string();
    assert!(
        err.contains(&format!("build machine's path {}", ws.display())),
        "{err}"
    );
    assert!(!dir.join("plain.image").exists());

    build(true);
    let image = pack("remapped.image").unwrap();
    let shipped = std::fs::read(image.dir.join("game")).unwrap();
    let holds = |folder: &str| {
        shipped
            .windows(folder.len())
            .any(|w| w == folder.as_bytes())
    };
    assert!(!holds(&ws.display().to_string()));
    for home in ["HOME", "CARGO_HOME"] {
        if let Some(path) = std::env::var_os(home) {
            assert!(!holds(&format!("{}/", path.to_string_lossy())), "{home}");
        }
    }
    assert!(holds("/build/src/main.rs"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program built as a shipping profile builds (line tables, a GNU build-id), which prints
/// where its own `crash_here` sits. `crash_here` spans lines 4 to 7 of `fixture.rs`.
const LINE_FIXTURE: &str = r#"use std::io::Write;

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
    writeln!(std::io::stdout(), "{:x} {}", f - bias(), crash_here(std::hint::black_box(4))).unwrap();
}
"#;

/// PKG-30: `euc-package symbolicate` (through `symbolicate_report`) gives file and line from the
/// store's debuginfo, as ingest does, and names without lines when the store has none.
#[test]
fn symbolicate_shows_file_and_line_from_the_stored_debuginfo() {
    let dir = temp("lines");
    std::fs::write(dir.join("fixture.rs"), LINE_FIXTURE).unwrap();
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let remap = format!("--remap-path-prefix={}=/build", dir.display());
    let status = Command::new(rustc)
        .current_dir(&dir)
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
            "fixture.rs",
            "-o",
            "fixture",
        ])
        .status()
        .unwrap();
    assert!(status.success(), "the fixture did not compile");
    let out = Command::new(dir.join("fixture")).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let offset = u64::from_str_radix(text.split_whitespace().next().unwrap(), 16).unwrap();
    let binary = std::fs::read(dir.join("fixture")).unwrap();

    // A report whose innermost frame returns into `crash_here`, loaded at some base.
    let base = 0x5555_0000_0000_u64;
    let report = |id: ModuleId| CrashReport {
        build_id: "dev".into(),
        session: "1".into(),
        kind: CrashKind::Panic,
        message: "boom".into(),
        thread: "main".into(),
        frames: vec![format!("0x{:x}", base + offset + 4)],
        tail: Vec::new(),
        time_unix_ms: 0,
        modules: vec![euc_diagnostics::symbols::CrashModule {
            name: "fixture".into(),
            id,
            base,
            start: 0,
            size: binary.len() as u64,
        }],
        attachments: Vec::new(),
    };

    let names_only = dir.join("names");
    let id = publish_symbols(&names_only, &binary, false)
        .unwrap()
        .module()
        .clone();
    let (frames, named) = symbolicate_report(&names_only, &report(id.clone())).unwrap();
    assert_eq!(named, 1);
    assert!(
        frames[0].starts_with("fixture::crash_here+0x"),
        "{frames:?}"
    );
    assert!(
        !frames[0].contains(" at "),
        "no debuginfo, no line: {frames:?}"
    );

    let with_lines = dir.join("lines");
    publish_symbols(&with_lines, &binary, true).unwrap();
    let (frames, named) = symbolicate_report(&with_lines, &report(id)).unwrap();
    assert_eq!(named, 1);
    let (name, location) = frames[0].split_once(" at ").expect("a file and line");
    assert!(name.starts_with("fixture::crash_here+0x"), "{frames:?}");
    let (file, line) = location.rsplit_once(':').unwrap();
    assert!(file.ends_with("fixture.rs"), "{location}");
    let line: u32 = line.parse().unwrap();
    assert!((4..=7).contains(&line), "{location}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// PKG-30: a shipping pack's `--symbols` keeps the unstripped file by default; a dev pack only
/// when asked.
#[test]
fn a_shipping_pack_stores_debuginfo_by_default() {
    let store = PathBuf::from("store");
    let debuginfo = |policy| match policy {
        SymbolsPolicy::Publish { debuginfo, .. } => debuginfo,
        other => panic!("{other:?}"),
    };
    assert!(debuginfo(SymbolsPolicy::publish(
        store.clone(),
        true,
        false,
        false
    )));
    assert!(!debuginfo(SymbolsPolicy::publish(
        store.clone(),
        true,
        false,
        true
    )));
    assert!(!debuginfo(SymbolsPolicy::publish(
        store.clone(),
        false,
        false,
        false
    )));
    assert!(debuginfo(SymbolsPolicy::publish(store, false, true, false)));
}
