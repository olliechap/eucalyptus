//! Crash reports: finding the local reports diagnostics writes, the upload record,
//! symbolication from the symbol store (TELE-06), and the crash-free session figure.
//!
//! Diagnostics owns the one crash format (`euc_diagnostics::CrashReport`, JSON in a folder per
//! session) and its reader; this module only maps a report to an upload. The build id and
//! session come from the report.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use euc_diagnostics::symbols::{self, ModuleId, ModuleRef, SymbolTable};
use euc_diagnostics::CrashReport;
use serde::{Deserialize, Serialize};

use crate::event::{looks_personal_value, SessionId};
use crate::TelemetryError;

/// The longest message an upload carries, in bytes.
pub const MAX_MESSAGE: usize = 1024;
/// The recent span names an upload carries at most.
pub const MAX_SPANS: usize = 50;
/// The modules an upload names at most.
pub const MAX_MODULES: usize = 64;
/// The largest symbol table ingest reads from a store, in bytes, before it is decompressed.
pub const MAX_SYMBOL_TABLE_BYTES: u64 = 256 * 1024 * 1024;
/// The largest debuginfo file ingest reads from a store for file and line, in bytes (TELE-20).
/// A larger one gives names without lines.
#[cfg(feature = "debuginfo")]
pub const MAX_DEBUGINFO_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Finds every crash report under `dir` (a `crashes` folder, one folder per session), oldest
/// first, with its path. Files that are not reports are skipped.
pub fn find_reports(dir: &Path) -> Result<Vec<(PathBuf, CrashReport)>, TelemetryError> {
    euc_diagnostics::find_crash_reports(dir).map_err(|e| TelemetryError::Io {
        path: dir.display().to_string(),
        message: e.to_string(),
    })
}

/// What a crash upload carries. Built from a local report; the dump itself (platform's) is not
/// read yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrashUpload {
    pub build_id: String,
    pub session: Option<u64>,
    pub gpu: String,
    pub message: String,
    /// Innermost first. A frame inside a module is `m<index>+0x<offset>`: the index into
    /// `modules` and the offset from that module's link base, worked out on the device, so the
    /// address the module was loaded at never leaves it. Any other frame is as the report had
    /// it.
    pub frames: Vec<String>,
    pub recent_spans: Vec<String>,
    /// The binaries the frames point into, by GNU build-id (TELE-06). A typed field: the id is
    /// 40 hex digits, which the value lint would take for a token in a string. Absent from
    /// uploads by older builds, whose frames are then passed through as they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ModuleRef>,
}

impl CrashUpload {
    /// The upload for a report, with the GPU name and the recent span names the game kept.
    /// Frames are rebased here ([`symbols::rebase`]). The message is reduced to its shape
    /// before it is cut to [`MAX_MESSAGE`] (PLAT-30): the device's home folder becomes `~` and
    /// IP and email addresses `<redacted>` ([`euc_diagnostics::redact_text`]), and so are any
    /// frames that are not module offsets. A hang report goes the same way. The message as
    /// written is opt-in: [`CrashUpload::from_report_full_message`].
    pub fn from_report(report: &CrashReport, gpu: &str, recent_spans: &[&str]) -> CrashUpload {
        Self::from_report_with_home(
            report,
            gpu,
            recent_spans,
            euc_diagnostics::home_dir().as_deref(),
        )
    }

    /// [`CrashUpload::from_report`] with the home folder given, for a test or a tool that reads
    /// reports from another account.
    pub fn from_report_with_home(
        report: &CrashReport,
        gpu: &str,
        recent_spans: &[&str],
        home: Option<&str>,
    ) -> CrashUpload {
        let mut upload = Self::build(
            report,
            gpu,
            recent_spans,
            euc_diagnostics::redact_text(&report.message, home),
        );
        for frame in &mut upload.frames {
            if symbols::parse_module_frame(frame).is_none() {
                *frame = euc_diagnostics::redact_text(frame, home);
            }
        }
        upload
    }

    /// The upload with the report's message as written, only cut to [`MAX_MESSAGE`]: for a
    /// player who chose to send the full message (PLAT-30). Frames are redacted as
    /// [`CrashUpload::from_report`] redacts them.
    pub fn from_report_full_message(
        report: &CrashReport,
        gpu: &str,
        recent_spans: &[&str],
    ) -> CrashUpload {
        let home = euc_diagnostics::home_dir();
        let redacted = Self::from_report_with_home(report, gpu, recent_spans, home.as_deref());
        CrashUpload {
            message: Self::build(report, gpu, recent_spans, report.message.clone()).message,
            ..redacted
        }
    }

    fn build(
        report: &CrashReport,
        gpu: &str,
        recent_spans: &[&str],
        mut message: String,
    ) -> CrashUpload {
        if message.len() > MAX_MESSAGE {
            let mut cut = MAX_MESSAGE;
            while !message.is_char_boundary(cut) {
                cut -= 1;
            }
            message.truncate(cut);
        }
        let skip = recent_spans.len().saturating_sub(MAX_SPANS);
        // Only the modules the stack touched: a report lists every loaded library (PLAT-17),
        // and an upload need not carry which system libraries a player has.
        let (modules, frames) = symbols::rebase_used(&report.frames, &report.modules, MAX_MODULES);
        CrashUpload {
            build_id: report.build_id.clone(),
            session: report.session.parse().ok(),
            gpu: gpu.to_string(),
            message,
            frames,
            recent_spans: recent_spans[skip..].iter().map(|s| s.to_string()).collect(),
            modules,
        }
    }
}

impl CrashUpload {
    /// The minimal upload sent before the player chooses (TELE-14): the build id, the GPU name,
    /// the frames and the recent span names, with no message (the panic note is free text) and
    /// no session (it joins to the session's events). A frame or span name that looks personal
    /// ([`looks_personal_value`]) is dropped. There is never an account id.
    pub fn minimal(report: &CrashReport, gpu: &str, recent_spans: &[&str]) -> CrashUpload {
        // Built from the report's own frames, not the redacted ones: a frame that looks
        // personal is dropped whole here, never sent as `<redacted>` (PLAT-30 keeps this as it
        // was).
        let mut upload = CrashUpload::build(report, gpu, recent_spans, String::new());
        upload.message.clear();
        upload.session = None;
        upload.frames.retain(|f| !looks_personal_value(f));
        upload.recent_spans.retain(|s| !looks_personal_value(s));
        upload
    }

    /// Whether this is a minimal upload: no message, no session, and no frame or span name that
    /// looks personal. Ingest refuses an `unasked` crash that is not one (400). Modules do not
    /// count against it.
    pub fn is_minimal(&self) -> bool {
        self.message.is_empty()
            && self.session.is_none()
            && !self
                .frames
                .iter()
                .chain(&self.recent_spans)
                .any(|s| looks_personal_value(s))
    }
}

impl CrashUpload {
    /// Whether the modules and the frames agree: at most `MAX_MODULES` modules, and every
    /// `m<index>+0x<offset>` frame names a module the upload lists. Ingest refuses an upload
    /// that fails this (400). A module id that is not hex of a valid length never parses.
    pub fn modules_are_valid(&self) -> bool {
        self.modules.len() <= MAX_MODULES
            && self.frames.iter().all(|frame| {
                symbols::parse_module_frame(frame)
                    .is_none_or(|(module, _)| module < self.modules.len())
            })
    }
}

/// A crash after the ingest side symbolicated it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SymbolicatedCrash {
    pub upload: CrashUpload,
    /// The frames with addresses replaced by symbol names where the build's index has them.
    pub frames: Vec<String>,
    /// False when no symbols were published for the build.
    pub symbolicated: bool,
}

/// The symbols ingest symbolicates with: tables by the binary's GNU build-id, from a symbol
/// store on disk (the folder packaging publishes into) and from tables added by hand. A
/// rebased frame resolves to the function that holds it, written `name+0xoffset`; the format
/// and the lookup are diagnostics' ([`euc_diagnostics::symbols`]). An upload with no modules
/// (an older build's, or another platform's) is passed through as it is.
///
/// With the `debuginfo` feature, a module whose store also holds its unstripped file
/// (`buildid/<id>/debuginfo`, published with `--debuginfo`) gets file and line too:
/// `name+0xoffset at crates/x/src/lib.rs:42` (TELE-20). A missing, oversized, malformed or
/// other build's file gives names without lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SymbolIndex {
    tables: BTreeMap<ModuleId, SymbolTable>,
    store: Option<PathBuf>,
}

impl SymbolIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// An index over the store at `root`. A table is read when an upload first names its
    /// module, and again each time: the store is the cache.
    pub fn from_store(root: impl Into<PathBuf>) -> Self {
        Self {
            tables: BTreeMap::new(),
            store: Some(root.into()),
        }
    }

    /// Adds a table, replacing any for the same module.
    pub fn add_table(&mut self, table: SymbolTable) {
        self.tables.insert(table.module().clone(), table);
    }

    /// Whether symbols exist for a module.
    pub fn has(&self, module: &ModuleId) -> bool {
        self.tables.contains_key(module) || self.read_store(module).is_some()
    }

    /// The store's table for `module`: one zstd frame around the encoded table. A missing,
    /// oversized or malformed file, or a table that names another module, is no table.
    fn read_store(&self, module: &ModuleId) -> Option<SymbolTable> {
        let path = self
            .store
            .as_ref()?
            .join(symbols::store_symbols_path(module));
        if std::fs::metadata(&path).ok()?.len() > MAX_SYMBOL_TABLE_BYTES {
            return None;
        }
        let frame = std::fs::read(path).ok()?;
        let size = euc_compress::zstd_frame_content_size(&frame).ok()?;
        if size > MAX_SYMBOL_TABLE_BYTES {
            return None;
        }
        let mut bytes = vec![0u8; size as usize];
        euc_compress::BlockDecoder::new()
            .ok()?
            .decompress_zstd(&frame, &mut bytes, None)
            .ok()?;
        let table = SymbolTable::decode(&bytes).ok()?;
        (table.module() == module).then_some(table)
    }

    /// Symbolicates an upload's frames. `symbolicated` is true when a table was found for at
    /// least one of the upload's modules.
    pub fn symbolicate(&self, upload: &CrashUpload) -> SymbolicatedCrash {
        let loaded: Vec<Option<SymbolTable>> = upload
            .modules
            .iter()
            .take(MAX_MODULES)
            .map(|module| match self.tables.get(&module.id) {
                Some(table) => Some(table.clone()),
                None => self.read_store(&module.id),
            })
            .collect();
        let lines = self.locate(upload, &loaded);
        let (frames, _) = symbols::symbolicate_located(
            &upload.frames,
            |i| loaded.get(i).and_then(Option::as_ref),
            |module, offset| {
                lines
                    .iter()
                    .find(|(m, o, _)| *m == module && *o == offset)
                    .map(|(_, _, location)| location.clone())
            },
        );
        SymbolicatedCrash {
            upload: upload.clone(),
            frames,
            symbolicated: loaded.iter().any(Option::is_some),
        }
    }
}

impl SymbolIndex {
    /// The source location of each frame of `upload` inside a module whose table is loaded
    /// and whose store holds its debuginfo file, as `(module, offset, location)`. Each file is
    /// read once, for all of its module's frames.
    #[cfg(feature = "debuginfo")]
    fn locate(
        &self,
        upload: &CrashUpload,
        loaded: &[Option<SymbolTable>],
    ) -> Vec<(usize, u64, symbols::SourceLocation)> {
        let mut found = Vec::new();
        let Some(store) = self.store.as_ref() else {
            return found;
        };
        for (module, table) in loaded.iter().enumerate() {
            let Some(table) = table else {
                continue;
            };
            let offsets: Vec<u64> = upload
                .frames
                .iter()
                .filter_map(|frame| symbols::parse_module_frame(frame))
                .filter(|&(m, _)| m == module)
                .map(|(_, offset)| offset)
                .collect();
            if offsets.is_empty() {
                continue;
            }
            let path = store.join(symbols::store_debuginfo_path(table.module()));
            let Some(bytes) = std::fs::metadata(&path)
                .ok()
                .filter(|meta| meta.len() <= MAX_DEBUGINFO_BYTES)
                .and_then(|_| std::fs::read(&path).ok())
            else {
                continue;
            };
            let Ok(tables) = euc_diagnostics::debuginfo::LineTables::parse(&bytes, table.module())
            else {
                continue;
            };
            let Ok(locations) = tables.locate_return_addresses(&offsets) else {
                continue;
            };
            for (offset, location) in offsets.into_iter().zip(locations) {
                if let Some(location) = location {
                    found.push((module, offset, location));
                }
            }
        }
        found
    }

    /// Without the `debuginfo` feature there are no lines.
    #[cfg(not(feature = "debuginfo"))]
    fn locate(
        &self,
        _upload: &CrashUpload,
        _loaded: &[Option<SymbolTable>],
    ) -> Vec<(usize, u64, symbols::SourceLocation)> {
        Vec::new()
    }
}

/// The share of sessions that did not crash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrashFree {
    pub sessions: u64,
    pub crashed: u64,
}

impl CrashFree {
    /// From the sessions that started and the sessions a returned crash report names. A crashed
    /// session with no start record still counts as a session.
    pub fn from_sessions(
        started: impl IntoIterator<Item = SessionId>,
        crashed: impl IntoIterator<Item = SessionId>,
    ) -> CrashFree {
        let mut sessions: BTreeSet<SessionId> = started.into_iter().collect();
        let crashed: BTreeSet<SessionId> = crashed.into_iter().collect();
        sessions.extend(crashed.iter().copied());
        CrashFree {
            sessions: sessions.len() as u64,
            crashed: crashed.len() as u64,
        }
    }

    /// From a closed playtest: the number of sessions played and the local reports the players
    /// returned (one report per crashed session).
    pub fn from_reports(sessions: u64, reports: &[CrashReport]) -> CrashFree {
        let crashed = reports.len() as u64;
        CrashFree {
            sessions: sessions.max(crashed),
            crashed,
        }
    }

    /// Crash-free sessions as a fraction, or `None` with no sessions.
    pub fn rate(&self) -> Option<f64> {
        (self.sessions > 0).then(|| 1.0 - self.crashed as f64 / self.sessions as f64)
    }

    /// Crash-free sessions as a percentage, or `None` with no sessions.
    pub fn percent(&self) -> Option<f64> {
        self.rate().map(|r| r * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuildId;

    fn module_id(byte: u8) -> ModuleId {
        ModuleId::from_bytes(&[byte; 20]).unwrap()
    }

    fn table(byte: u8) -> SymbolTable {
        let row = |offset, size, name: &str| symbols::SymbolRow {
            offset,
            size,
            name: name.into(),
        };
        SymbolTable::new(
            module_id(byte),
            vec![
                row(0x1000, 0x100, "euc_kernel::step"),
                row(0x2000, 0x100, "game::tick"),
            ],
        )
    }

    fn report_with_module() -> CrashReport {
        let mut report = CrashReport::new(
            euc_diagnostics::CrashKind::Signal(11),
            "SIGSEGV: invalid memory access",
            vec![
                "0x555500002010".into(),
                "0x555500001004".into(),
                "main".into(),
                "0x7f0000000010".into(),
            ],
        );
        // Fixed, not the process's own: a random session number can hold any digits, and
        // `an_upload_carries_no_load_address_and_no_module_name` searches the JSON for some.
        report.build_id = BuildId(0xb1).to_string();
        report.session = "12".into();
        report.modules = vec![euc_diagnostics::CrashModule {
            name: "game".into(),
            id: module_id(0xb1),
            base: 0x5555_0000_0000,
            start: 0x1000,
            size: 0x2000,
        }];
        report
    }

    #[test]
    fn symbolication_resolves_rebased_frames_by_module() {
        let mut index = SymbolIndex::new();
        index.add_table(table(0xb1));
        assert!(index.has(&module_id(0xb1)));
        let upload = CrashUpload::from_report(&report_with_module(), "test", &[]);
        assert_eq!(
            upload.frames,
            ["m0+0x2010", "m0+0x1004", "main", "0x7f0000000010"]
        );
        let s = index.symbolicate(&upload);
        assert!(s.symbolicated);
        assert_eq!(
            s.frames,
            [
                "game::tick+0x10",
                "euc_kernel::step+0x4",
                "main",
                "0x7f0000000010"
            ]
        );
        // Another build of the same game has another id, and its table is not this one.
        let mut other = upload.clone();
        other.modules[0].id = module_id(0xb2);
        let s = index.symbolicate(&other);
        assert!(!s.symbolicated);
        assert_eq!(s.frames, other.frames);
        // An upload from before modules parses and is passed through.
        let old: CrashUpload = serde_json::from_str(
            r#"{"build_id":"00000000000000b1","session":null,"gpu":"g","message":"",
                "frames":["0x2010"],"recent_spans":[]}"#,
        )
        .unwrap();
        assert!(old.modules.is_empty() && old.modules_are_valid());
        let s = index.symbolicate(&old);
        assert!(!s.symbolicated);
        assert_eq!(s.frames, ["0x2010"]);
    }

    /// PLAT-17: a frame inside a shared library is named from that library's table, and an
    /// upload lists only the modules its frames are in.
    #[test]
    fn a_frame_in_a_shared_library_is_named_from_its_own_table() {
        let mut report = report_with_module();
        let library = |byte: u8, base: u64| euc_diagnostics::CrashModule {
            name: format!("lib{byte:x}.so"),
            id: module_id(byte),
            base,
            start: 0x1000,
            size: 0x2000,
        };
        // A library no frame is in, and a plugin the innermost frame is in.
        report.modules.push(library(0xb2, 0x7e00_0000_0000));
        report.modules.push(library(0xb3, 0x7f10_0000_0000));
        report.frames.insert(0, "0x7f1000001008".into());
        let mut index = SymbolIndex::new();
        index.add_table(table(0xb1));
        index.add_table(SymbolTable::new(
            module_id(0xb3),
            vec![symbols::SymbolRow {
                offset: 0x1000,
                size: 0x100,
                name: "plugin::update".into(),
            }],
        ));
        let upload = CrashUpload::from_report(&report, "test", &[]);
        assert_eq!(
            upload
                .modules
                .iter()
                .map(|m| m.id.clone())
                .collect::<Vec<_>>(),
            [module_id(0xb3), module_id(0xb1)],
            "the unused library is not uploaded"
        );
        assert!(upload.modules_are_valid());
        assert_eq!(upload.frames[0], "m0+0x1008");
        let s = index.symbolicate(&upload);
        assert_eq!(
            s.frames,
            [
                "plugin::update+0x8",
                "game::tick+0x10",
                "euc_kernel::step+0x4",
                "main",
                "0x7f0000000010"
            ]
        );
    }

    /// PLAT-30: the message is reduced to its shape before it is cut, frames that are not
    /// module offsets are redacted too, the full message is opt-in, and the minimal upload is
    /// as it was.
    #[test]
    fn an_upload_carries_no_home_path_address_or_email() {
        let home = Some("/home/jo_doe");
        let mut report = report_with_module();
        report.message = "could not open /home/jo_doe/saves/a.sav from 203.0.113.9:7777, \
            tell player@example.test"
            .into();
        report.frames.push("/home/jo_doe/src/game.rs:12".into());
        let upload = CrashUpload::from_report_with_home(&report, "gpu", &[], home);
        assert_eq!(
            upload.message,
            "could not open ~/saves/a.sav from <redacted>, tell <redacted>"
        );
        let json = serde_json::to_string(&upload).unwrap();
        for leak in ["jo_doe", "203.0.113", "example.test"] {
            assert!(!json.contains(leak), "{leak} in {json}");
        }
        assert_eq!(upload.frames.last().unwrap(), "~/src/game.rs:12");

        // An address across the cut is redacted whole: nothing of it is left at the end.
        let mut long = report_with_module();
        let pad = "x ".repeat((MAX_MESSAGE - 6) / 2);
        long.message = format!("{pad}198.51.100.250 and more");
        assert!(long.message.len() > MAX_MESSAGE);
        let cut = CrashUpload::from_report_with_home(&long, "gpu", &[], home);
        assert!(cut.message.len() <= MAX_MESSAGE);
        assert!(cut.message.starts_with(&pad));
        assert_eq!(&cut.message[pad.len()..], "<redac");
        assert!(!cut.message.contains("198"));

        // The full message is opt-in, and still cut to length.
        let full = CrashUpload::from_report_full_message(&report, "gpu", &[]);
        assert_eq!(full.message, report.message);

        // The minimal upload still carries no message and no session.
        let minimal = CrashUpload::minimal(&report, "gpu", &[]);
        assert!(minimal.message.is_empty() && minimal.session.is_none());
        assert!(minimal.is_minimal());
        assert_eq!(
            CrashUpload::minimal(&report_with_module(), "gpu", &[]).frames,
            ["m0+0x2010", "m0+0x1004", "main", "0x7f0000000010"]
        );
    }

    #[test]
    fn an_upload_carries_no_load_address_and_no_module_name() {
        let report = report_with_module();
        for upload in [
            CrashUpload::from_report(&report, "gpu", &[]),
            CrashUpload::minimal(&report, "gpu", &[]),
        ] {
            let json = serde_json::to_string(&upload).unwrap();
            assert!(
                !json.contains("5555"),
                "no address inside the module: {json}"
            );
            assert!(!json.contains("\"base\""), "{json}");
            assert!(!json.contains("\"name\""), "{json}");
            assert!(!json.contains("game"), "{json}");
            // 0x5555_0000_0000 in decimal, in case a number carried it.
            assert!(!json.contains("93820"), "{json}");
            assert_eq!(upload.modules.len(), 1);
            assert_eq!(upload.modules[0].id, module_id(0xb1));
            assert!(upload.modules_are_valid());
        }
        let minimal = CrashUpload::minimal(&report, "gpu", &[]);
        assert!(
            minimal.is_minimal(),
            "the id and the rebased frames are minimal"
        );
        assert_eq!(minimal.frames[0], "m0+0x2010", "a rebased frame is kept");
        // The id as a string would be taken for a token; that is why it is a typed field.
        assert!(looks_personal_value(&module_id(0xb1).to_string()));
    }

    #[test]
    fn frames_must_name_listed_modules() {
        let mut upload = CrashUpload::from_report(&report_with_module(), "gpu", &[]);
        upload.frames.push("m1+0x10".into());
        assert!(!upload.modules_are_valid());
        upload.frames.pop();
        upload.modules = vec![upload.modules[0].clone(); MAX_MODULES + 1];
        assert!(!upload.modules_are_valid());
        for bad in [
            r#"[{"id":"zz","size":1}]"#,
            r#"[{"id":"abcd","size":1}]"#,
            r#"[{"id":"ABABABABABABABABABAB","size":1}]"#,
            r#"[{"id":"abababababababababab"}]"#,
            r#"[{"size":1}]"#,
        ] {
            let json = format!(
                r#"{{"build_id":"dev","session":null,"gpu":"g","message":"","frames":[],"recent_spans":[],"modules":{bad}}}"#
            );
            assert!(serde_json::from_str::<CrashUpload>(&json).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_store_on_disk_is_read_and_a_bad_file_is_no_table() {
        let root = std::env::temp_dir().join(format!("euc_tele_symstore_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |id: &ModuleId, bytes: &[u8]| {
            let path = root.join(symbols::store_symbols_path(id));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut frame = Vec::new();
            euc_compress::compress_zstd(bytes, 3, None, &mut frame).unwrap();
            std::fs::write(path, frame).unwrap();
        };
        write(&module_id(0xb1), &table(0xb1).encode());
        // Filed under one id, but the table says another.
        write(&module_id(0xb3), &table(0xb1).encode());
        write(&module_id(0xb4), b"not a table");
        let path = root.join(symbols::store_symbols_path(&module_id(0xb5)));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"not zstd").unwrap();
        let index = SymbolIndex::from_store(&root);
        assert!(index.has(&module_id(0xb1)));
        for bad in [0xb2, 0xb3, 0xb4, 0xb5] {
            assert!(!index.has(&module_id(bad)), "{bad:x}");
        }
        let upload = CrashUpload::from_report(&report_with_module(), "gpu", &[]);
        let s = index.symbolicate(&upload);
        assert!(s.symbolicated);
        assert_eq!(s.frames[0], "game::tick+0x10");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fixture_report_found_with_build_id() {
        let dir = std::env::temp_dir().join(format!("euc_tele_fixture_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut report = CrashReport::new(
            euc_diagnostics::CrashKind::Exception(0xc000_0005),
            "access violation",
            vec!["0x1004".into()],
        );
        report.build_id = BuildId(0xb1).to_string();
        report.session = "12".into();
        let path = report.write(&dir.join("12")).unwrap();
        let found = find_reports(&dir).unwrap();
        assert_eq!(found, [(path, report.clone())]);
        let upload = CrashUpload::from_report(&found[0].1, "gpu", &[]);
        assert_eq!(BuildId::parse(&upload.build_id), Some(BuildId(0xb1)));
        assert_eq!(upload.session, Some(12));
        assert_eq!(upload.frames, ["0x1004"]);
        assert!(
            upload.modules.is_empty(),
            "a report without modules has none"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn crash_free_counts_sessions() {
        let cf = CrashFree::from_sessions(
            (1..=200).map(SessionId),
            [SessionId(3), SessionId(3), SessionId(500)],
        );
        assert_eq!(
            cf,
            CrashFree {
                sessions: 201,
                crashed: 2
            }
        );
        assert!((cf.percent().unwrap() - (199.0 / 201.0 * 100.0)).abs() < 1e-9);
        assert_eq!(CrashFree::default().rate(), None);
    }
}
