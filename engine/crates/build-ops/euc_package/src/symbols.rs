//! The symbol store's publish step (TELE-06): a binary's function table goes into a store
//! keyed by the binary's own GNU build-id, and only then is the binary stripped for shipping.
//!
//! The store is a folder of static files in the debuginfod layout:
//!
//! - `buildid/<gnu id>/symbols`: the binary's [`SymbolTable`], one zstd frame;
//! - `buildid/<gnu id>/debuginfo`: the unstripped binary, only when asked for;
//! - `builds/<package build id>.json`: the binaries of one release ([`ReleaseSymbols`]).
//!
//! The order is fixed, and [`prepare_executable`] is the one place that runs it: read the id
//! from the unstripped file, publish, strip with `llvm-objcopy --strip-all`, then check the
//! stripped file still has that id and has no symbol table or debug section left. Stripping at
//! link time gives a binary another id, so a build that was stripped by the linker has no
//! table to publish and is refused.
//!
//! The table format and the lookup are diagnostics' ([`euc_diagnostics::symbols`]); this
//! module only makes the rows from an ELF file and reads and writes the store's files.

use std::path::{Path, PathBuf};

use euc_diagnostics::symbols::{self as format, ModuleId, SymbolRow, SymbolTable, MAX_SYMBOL_NAME};
use euc_diagnostics::CrashReport;
use serde::{Deserialize, Serialize};

use crate::elf::ElfFile;
use crate::manifest::SymbolsRecord;
use crate::{write_atomic, BuildId, PackageError};

/// The zstd level of a stored table.
const TABLE_ZSTD_LEVEL: u8 = 9;
/// The largest table read back from a store, in bytes.
const MAX_TABLE_BYTES: u64 = 1 << 30;
/// The layout version of `builds/<id>.json`.
pub const RELEASE_FORMAT: u32 = 1;
/// The message a shipping pack without a symbols choice is refused with.
pub const NO_SYMBOLS_REFUSAL: &str = "a shipping build publishes its symbols before it is \
     stripped: pass --symbols <store folder>, or --no-symbols to ship a build whose crashes \
     cannot be read";

/// What a pack does about symbols.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SymbolsPolicy {
    /// Nothing was chosen. A dev pack copies the binary as it is; a shipping pack of a target
    /// whose symbols can be published is refused.
    #[default]
    Unset,
    /// `--no-symbols`: strip without publishing. The manifest records it.
    Declined,
    /// `--symbols <store>`: publish into the store, then strip.
    Publish {
        store: PathBuf,
        /// `--debuginfo`: also keep the unstripped file in the store.
        debuginfo: bool,
    },
}

impl SymbolsPolicy {
    /// `--symbols <store>` as a pack gives it (PKG-30): a shipping pack also keeps the
    /// unstripped file (its line tables give crash reports file and line) unless `no_debuginfo`;
    /// any other pack only with `debuginfo`.
    pub fn publish(store: PathBuf, shipping: bool, debuginfo: bool, no_debuginfo: bool) -> Self {
        SymbolsPolicy::Publish {
            store,
            debuginfo: if shipping { !no_debuginfo } else { debuginfo },
        }
    }
}

/// A binary ready for an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedExecutable {
    /// The bytes to ship: stripped, unless the policy was unset.
    pub bytes: Vec<u8>,
    /// What the manifest says about its symbols; `None` for a dev pack that chose nothing.
    pub record: Option<SymbolsRecord>,
    /// The id the symbols were published under.
    pub id: Option<ModuleId>,
}

/// One binary of a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseBinary {
    /// The file's name in the package.
    pub name: String,
    /// Its GNU build-id, which its symbols are stored under.
    pub id: ModuleId,
}

/// `builds/<package build id>.json`: from a release to the ids of its binaries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSymbols {
    pub format: u32,
    /// Packaging's build id, as hex.
    pub build_id: String,
    pub binaries: Vec<ReleaseBinary>,
}

fn bad(why: impl ToString) -> PackageError {
    PackageError::format("symbols", why)
}

/// The id of an ELF file, or an error that says how to get one.
pub fn build_id(binary: &[u8]) -> Result<ModuleId, PackageError> {
    let id = ElfFile::parse(binary)?.build_id()?.ok_or_else(|| {
        PackageError::Invalid(
            "the binary has no GNU build-id note, so its symbols cannot be keyed: link it with \
             --build-id (`-C link-arg=-Wl,--build-id=sha1`)"
                .into(),
        )
    })?;
    ModuleId::from_bytes(&id).map_err(bad)
}

/// A name as a person reads it: a Rust symbol demangled in the alternate form (no hash),
/// anything else as it is, cut to [`MAX_SYMBOL_NAME`] bytes.
fn readable(name: &[u8]) -> String {
    let raw = String::from_utf8_lossy(name);
    let mut text = match rustc_demangle::try_demangle(&raw) {
        Ok(demangled) => format!("{demangled:#}"),
        Err(_) => raw.into_owned(),
    };
    if text.len() > MAX_SYMBOL_NAME {
        let mut cut = MAX_SYMBOL_NAME;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    text
}

/// The symbol table of an unstripped ELF file: every function with a size in a code section,
/// by its offset from the link base. A file with a build-id but no function symbols (it was
/// stripped by the linker) is refused.
pub fn symbol_table(binary: &[u8]) -> Result<SymbolTable, PackageError> {
    let file = ElfFile::parse(binary)?;
    let id = build_id(binary)?;
    let rows: Vec<SymbolRow> = file
        .functions()?
        .into_iter()
        .map(|function| SymbolRow {
            offset: function.value,
            size: function.size,
            name: readable(&function.name),
        })
        .collect();
    if rows.is_empty() {
        return Err(PackageError::Invalid(
            "the binary has no function symbols to publish: it was stripped when it was linked. \
             Build it with `strip = false`; the packer strips it after publishing"
                .into(),
        ));
    }
    Ok(SymbolTable::new(id, rows))
}

/// Reads a store's table for `id`. `Ok(None)` when the store has none.
pub fn read_table(store: &Path, id: &ModuleId) -> Result<Option<SymbolTable>, PackageError> {
    let path = store.join(format::store_symbols_path(id));
    let frame = match std::fs::read(&path) {
        Ok(frame) => frame,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(PackageError::io(&path, err)),
    };
    let what = || path.display().to_string();
    let size = euc_compress::zstd_frame_content_size(&frame)
        .map_err(|err| PackageError::format(what(), err))?;
    if size > MAX_TABLE_BYTES {
        return Err(PackageError::format(what(), "the table is too large"));
    }
    let mut bytes = vec![0u8; size as usize];
    euc_compress::BlockDecoder::new()
        .and_then(|mut decoder| decoder.decompress_zstd(&frame, &mut bytes, None))
        .map_err(|err| PackageError::format(what(), err))?;
    let table = SymbolTable::decode(&bytes).map_err(|err| PackageError::format(what(), err))?;
    if table.module() != id {
        return Err(PackageError::format(
            what(),
            "the table belongs to another binary",
        ));
    }
    Ok(Some(table))
}

/// Writes `bytes` at `path` unless the same bytes are already there. Different bytes at a
/// path that exists are an error: a store never changes what an id means.
fn write_once(path: &Path, bytes: &[u8]) -> Result<(), PackageError> {
    match std::fs::read(path) {
        Ok(kept) if kept == bytes => Ok(()),
        Ok(_) => Err(PackageError::Invalid(format!(
            "{} is already in the symbol store with other contents",
            path.display()
        ))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => write_atomic(path, bytes),
        Err(err) => Err(PackageError::io(path, err)),
    }
}

/// Publishes an unstripped binary's table into `store` under the binary's own id, and the
/// binary itself with `debuginfo`. Publishing the same binary again changes nothing; a
/// different table for an id the store already has is an error.
pub fn publish_symbols(
    store: &Path,
    binary: &[u8],
    debuginfo: bool,
) -> Result<SymbolTable, PackageError> {
    let table = symbol_table(binary)?;
    let id = table.module().clone();
    match read_table(store, &id)? {
        Some(kept) if kept == table => {}
        Some(_) => {
            return Err(PackageError::Invalid(format!(
                "the symbol store already has other symbols for {id}"
            )))
        }
        None => {
            let mut frame = Vec::new();
            euc_compress::compress_zstd(&table.encode(), TABLE_ZSTD_LEVEL, None, &mut frame)
                .map_err(bad)?;
            write_atomic(&store.join(format::store_symbols_path(&id)), &frame)?;
        }
    }
    if debuginfo {
        write_once(&store.join(format::store_debuginfo_path(&id)), binary)?;
    }
    Ok(table)
}

/// Adds a release's binaries to `builds/<build id>.json`. One release id covers every target
/// CI packs under it, so the file lists each `(name, id)` pair once, sorted; adding a pair it
/// already has changes nothing.
pub fn publish_release(
    store: &Path,
    build_id: BuildId,
    binaries: Vec<ReleaseBinary>,
) -> Result<ReleaseSymbols, PackageError> {
    let hex = build_id.to_hex();
    let rel =
        format::store_release_path(&hex).ok_or_else(|| bad("the build id cannot name a file"))?;
    let path = store.join(rel);
    let mut release = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<ReleaseSymbols>(&bytes)
            .map_err(|err| PackageError::format(path.display().to_string(), err))?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => ReleaseSymbols {
            format: RELEASE_FORMAT,
            build_id: hex.clone(),
            binaries: Vec::new(),
        },
        Err(err) => return Err(PackageError::io(&path, err)),
    };
    if release.format != RELEASE_FORMAT || release.build_id != hex {
        return Err(PackageError::format(
            path.display().to_string(),
            "not this release's list of binaries",
        ));
    }
    let before = release.binaries.clone();
    release.binaries.extend(binaries);
    release
        .binaries
        .sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    release.binaries.dedup();
    if release.binaries != before {
        let mut json = serde_json::to_string_pretty(&release).map_err(bad)?;
        json.push('\n');
        write_atomic(&path, json.as_bytes())?;
    }
    Ok(release)
}

/// Reads `builds/<build id>.json`.
pub fn read_release(store: &Path, build_id: BuildId) -> Result<ReleaseSymbols, PackageError> {
    let rel = format::store_release_path(&build_id.to_hex())
        .ok_or_else(|| bad("the build id cannot name a file"))?;
    let path = store.join(rel);
    let bytes = std::fs::read(&path).map_err(|err| PackageError::io(&path, err))?;
    serde_json::from_slice(&bytes)
        .map_err(|err| PackageError::format(path.display().to_string(), err))
}

/// Why a file that should be stripped is not, or `None` when it is: no symbol table and no
/// debug section.
pub fn unstripped_reason(binary: &[u8]) -> Result<Option<String>, PackageError> {
    let file = ElfFile::parse(binary)?;
    if file.has_symbol_table() {
        return Ok(Some("it still has a symbol table".into()));
    }
    let debug = file.debug_sections();
    if let Some(first) = debug.first() {
        return Ok(Some(format!("it still has the debug section {first}")));
    }
    Ok(None)
}

/// The toolchain's `llvm-objcopy`: `EUC_OBJCOPY` when set, or the `llvm-tools` component's
/// copy under rustc's sysroot (`llvm-objcopy`, or the `rust-objcopy` rustc itself ships).
pub fn find_objcopy() -> Result<PathBuf, PackageError> {
    if let Some(path) = std::env::var_os("EUC_OBJCOPY") {
        return Ok(PathBuf::from(path));
    }
    let missing = |why: String| PackageError::Tool {
        tool: "llvm-objcopy".into(),
        message: format!(
            "{why}. The packer strips with the Rust toolchain's llvm-objcopy: run `rustup \
             component add llvm-tools`, or set EUC_OBJCOPY to an llvm-objcopy"
        ),
    };
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = crate::tool::run(&rustc, &["--print", "sysroot"], None)
        .map_err(|err| missing(format!("could not ask rustc for its sysroot ({err})")))?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    let rustlib = sysroot.join("lib").join("rustlib");
    let mut hosts: Vec<PathBuf> = std::fs::read_dir(&rustlib)
        .map_err(|err| missing(format!("{}: {err}", rustlib.display())))?
        .filter_map(|entry| Some(entry.ok()?.path().join("bin")))
        .filter(|bin| bin.is_dir())
        .collect();
    hosts.sort();
    for name in ["llvm-objcopy", "rust-objcopy"] {
        for bin in &hosts {
            for file in [name.to_string(), format!("{name}.exe")] {
                let path = bin.join(file);
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
    }
    Err(missing(format!(
        "no llvm-objcopy under {}",
        rustlib.display()
    )))
}

/// A new folder in the temp dir for one strip, made by this call (never one that already
/// exists) and, on Unix, readable only by this user, so another local user cannot swap the
/// stripped file before it is read back and signed (TELE-06 review, N11).
fn private_temp_dir() -> Result<PathBuf, PackageError> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let mut last = None;
    for _ in 0..64 {
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("euc_package_strip_{}_{n}", std::process::id()));
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => last = Some((dir, err)),
            Err(err) => return Err(PackageError::io(&dir, err)),
        }
    }
    let (dir, err) = last.expect("64 attempts");
    Err(PackageError::io(&dir, err))
}

/// `binary` with its symbol table and debug sections removed by `llvm-objcopy --strip-all`.
/// The result is read back and refused if it is not stripped, or if it does not carry `id`.
pub fn strip(binary: &[u8], id: Option<&ModuleId>) -> Result<Vec<u8>, PackageError> {
    let objcopy = find_objcopy()?;
    let dir = private_temp_dir()?;
    let input = dir.join("unstripped");
    let output = dir.join("stripped");
    let result = (|| {
        std::fs::write(&input, binary).map_err(|err| PackageError::io(&input, err))?;
        crate::tool::run(
            objcopy.as_os_str(),
            &[
                std::ffi::OsStr::new("--strip-all"),
                // rustc emits `.debug_gdb_scripts` (gdb's pretty-printer hook) as an allocated
                // section when debug info is on, and `--strip-all` keeps allocated sections.
                std::ffi::OsStr::new("--remove-section=.debug_gdb_scripts"),
                input.as_os_str(),
                output.as_os_str(),
            ],
            None,
        )?;
        std::fs::read(&output).map_err(|err| PackageError::io(&output, err))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    let stripped = result?;
    check_stripped(&stripped, id)?;
    Ok(stripped)
}

/// Refuses a binary that is about to ship if it is not stripped, or if its id is not the one
/// its symbols were published under.
pub fn check_stripped(stripped: &[u8], id: Option<&ModuleId>) -> Result<(), PackageError> {
    if let Some(why) = unstripped_reason(stripped)? {
        return Err(PackageError::Invalid(format!(
            "the binary to ship is not stripped: {why}"
        )));
    }
    if let Some(id) = id {
        let now = build_id(stripped)?;
        if now != *id {
            return Err(PackageError::Invalid(format!(
                "the stripped binary's build id is {now}, but its symbols were published under \
                 {id}: crashes from it could not be read"
            )));
        }
    }
    Ok(())
}

/// Makes an executable ready for an image under `policy`. `elf` says whether the target's
/// binaries are ELF files, the only kind whose symbols this reads; for any other target the
/// binary is copied and a shipping pack records that its symbols are not supported. A shipping
/// binary is refused first if it holds one of `machine`'s folders (PKG-15).
pub fn prepare_executable(
    binary: &[u8],
    elf: bool,
    shipping: bool,
    policy: &SymbolsPolicy,
    machine: &crate::machine_paths::MachinePaths,
) -> Result<PreparedExecutable, PackageError> {
    // PKG-15: no build-machine path ships, whatever the target.
    if shipping {
        crate::machine_paths::check_no_machine_paths(binary, machine)?;
    }
    if !elf {
        return Ok(PreparedExecutable {
            bytes: binary.to_vec(),
            record: shipping.then_some(SymbolsRecord::Unsupported),
            id: None,
        });
    }
    match policy {
        SymbolsPolicy::Unset if shipping => Err(PackageError::Invalid(NO_SYMBOLS_REFUSAL.into())),
        SymbolsPolicy::Unset => Ok(PreparedExecutable {
            bytes: binary.to_vec(),
            record: None,
            id: None,
        }),
        SymbolsPolicy::Declined => Ok(PreparedExecutable {
            bytes: strip(binary, None)?,
            record: Some(SymbolsRecord::Declined),
            id: None,
        }),
        SymbolsPolicy::Publish { store, debuginfo } => {
            // The order matters: the id and the table come from the unstripped file, and the
            // file is stripped only once they are in the store.
            let table = publish_symbols(store, binary, *debuginfo)?;
            let id = table.module().clone();
            let bytes = strip(binary, Some(&id))?;
            Ok(PreparedExecutable {
                bytes,
                record: Some(SymbolsRecord::Published { id: id.to_string() }),
                id: Some(id),
            })
        }
    }
}

/// The largest debuginfo file `symbolicate_report` reads for file and line, in bytes; a
/// larger one gives names without lines (ingest's limit, TELE-20).
pub const MAX_DEBUGINFO_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// A crash report's frames with function names from `store`, innermost first: each frame
/// inside a module whose table the store has becomes `name+0x<distance>`, and every other
/// frame is as the report had it. A module whose store also holds its unstripped file
/// (`--debuginfo`, the default for a shipping pack) gets its file and line too,
/// `name+0x<distance> at <file>:<line>`, as ingest gives them (PKG-30); a missing, oversized
/// or unreadable file gives names without lines. Also returns how many frames were named.
pub fn symbolicate_report(
    store: &Path,
    report: &CrashReport,
) -> Result<(Vec<String>, usize), PackageError> {
    let (modules, frames) = format::rebase(&report.frames, &report.modules);
    let mut tables = Vec::with_capacity(modules.len());
    for module in &modules {
        tables.push(read_table(store, &module.id)?);
    }
    let mut lines: Vec<(usize, u64, format::SourceLocation)> = Vec::new();
    for (index, table) in tables.iter().enumerate() {
        let Some(table) = table else {
            continue;
        };
        let offsets: Vec<u64> = frames
            .iter()
            .filter_map(|frame| format::parse_module_frame(frame))
            .filter(|&(module, _)| module == index)
            .map(|(_, offset)| offset)
            .collect();
        if offsets.is_empty() {
            continue;
        }
        let path = store.join(format::store_debuginfo_path(table.module()));
        let Some(bytes) = std::fs::metadata(&path)
            .ok()
            .filter(|meta| meta.len() <= MAX_DEBUGINFO_BYTES)
            .and_then(|_| std::fs::read(&path).ok())
        else {
            continue;
        };
        let Ok(line_tables) = euc_diagnostics::debuginfo::LineTables::parse(&bytes, table.module())
        else {
            continue;
        };
        let Ok(found) = line_tables.locate_return_addresses(&offsets) else {
            continue;
        };
        for (offset, location) in offsets.into_iter().zip(found) {
            if let Some(location) = location {
                lines.push((index, offset, location));
            }
        }
    }
    Ok(format::symbolicate_located(
        &frames,
        |i| tables.get(i).and_then(Option::as_ref),
        |module, offset| {
            lines
                .iter()
                .find(|(m, o, _)| *m == module && *o == offset)
                .map(|(_, _, location)| location.clone())
        },
    ))
}
