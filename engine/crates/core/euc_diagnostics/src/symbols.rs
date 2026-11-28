//! Symbols for crash reports (TELE-06): the id of a binary, the module entry a report carries,
//! the symbol table a build publishes, where a store keeps it, and the lookup that turns a
//! frame into a function name.
//!
//! One format and one lookup, shared by the packer that writes tables and by ingest and the
//! command line that read them. Nothing here reads an executable: the packer's ELF reader makes
//! the rows. Nothing here compresses either: a store file is one zstd frame that the writer and
//! the reader apply around [`SymbolTable::encode`] and [`SymbolTable::decode`].
//!
//! A table belongs to one binary, named by its GNU build-id ([`ModuleId`]). A row is a
//! function: its offset from the binary's link base (an ELF symbol's value), its size and its
//! name. A frame's address minus the module's load bias is such an offset.
//!
//! Frames are return addresses, which point just past a call. When the call is a function's
//! last instruction (a call to a function that never returns), that address is the first byte
//! of the next function, so [`SymbolTable::resolve`] looks up `offset - 1`. The one frame this
//! gets wrong is a fault at a function's very first byte (a stack overflow in its prologue),
//! which reads as no symbol or as the function before it.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The first bytes of an encoded table.
pub const TABLE_MAGIC: [u8; 8] = *b"EUCSYMT\0";
/// The table format's version. A change to the encoding bumps it.
pub const TABLE_VERSION: u32 = 1;
/// The longest name a row holds, in bytes. The packer cuts longer ones.
pub const MAX_SYMBOL_NAME: usize = 512;
/// The shortest and longest id, in bytes. A GNU build-id is 20 (sha1) or 16 (md5 or uuid); a
/// linker may be told to write others.
pub const MIN_MODULE_ID: usize = 8;
pub const MAX_MODULE_ID: usize = 64;

/// What is wrong with an id, a table or a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolError {
    /// Not 16 to 128 lower-case hex digits.
    BadId,
    /// The bytes are not a table of this version; the text says where they stop making sense.
    BadTable(&'static str),
}

impl fmt::Display for SymbolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SymbolError::BadId => write!(f, "a module id is 16 to 128 lower-case hex digits"),
            SymbolError::BadTable(why) => write!(f, "not a symbol table: {why}"),
        }
    }
}

impl std::error::Error for SymbolError {}

/// A binary's identity: its GNU build-id. Every copy of a build has the same one, and a
/// rebuild that changes the code has another. Written as lower-case hex.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleId(Vec<u8>);

impl ModuleId {
    /// From the note's bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SymbolError> {
        if (MIN_MODULE_ID..=MAX_MODULE_ID).contains(&bytes.len()) {
            Ok(Self(bytes.to_vec()))
        } else {
            Err(SymbolError::BadId)
        }
    }

    /// From lower-case hex.
    pub fn parse(hex: &str) -> Result<Self, SymbolError> {
        let text = hex.as_bytes();
        if !text.len().is_multiple_of(2) {
            return Err(SymbolError::BadId);
        }
        let nibble = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        let mut bytes = Vec::with_capacity(text.len() / 2);
        for pair in text.as_chunks::<2>().0 {
            match (nibble(pair[0]), nibble(pair[1])) {
                (Some(high), Some(low)) => bytes.push(high << 4 | low),
                _ => return Err(SymbolError::BadId),
            }
        }
        Self::from_bytes(&bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in &self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for ModuleId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ModuleId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        ModuleId::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// A loaded image in a crash report. It stays on the device: an upload carries a
/// [`ModuleRef`] and offsets instead ([`rebase`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrashModule {
    /// The file's name, never its folder.
    pub name: String,
    pub id: ModuleId,
    /// The load bias: an address minus this is an offset the symbol table knows.
    pub base: u64,
    /// The lowest offset of the image's executable segments.
    pub start: u64,
    /// The length of the executable range from `start`.
    pub size: u64,
}

impl CrashModule {
    /// `addr` as an offset into this module, when it falls in the module's code.
    pub fn offset_of(&self, addr: u64) -> Option<u64> {
        let offset = addr.checked_sub(self.base)?;
        let end = self.start.checked_add(self.size)?;
        (self.start..end).contains(&offset).then_some(offset)
    }
}

/// A module as an upload names it: no name, no load address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleRef {
    pub id: ModuleId,
    /// The length of the module's executable range.
    pub size: u64,
}

/// A frame inside a module: `m<index>+0x<offset>`.
pub fn module_frame(module: usize, offset: u64) -> String {
    format!("m{module}+0x{offset:x}")
}

/// Reads [`module_frame`]'s form.
pub fn parse_module_frame(frame: &str) -> Option<(usize, u64)> {
    let (module, offset) = frame.strip_prefix('m')?.split_once("+0x")?;
    if module.is_empty() || !module.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((module.parse().ok()?, u64::from_str_radix(offset, 16).ok()?))
}

/// Reads an absolute frame, `0x<address>`.
pub fn parse_address_frame(frame: &str) -> Option<u64> {
    u64::from_str_radix(frame.strip_prefix("0x")?, 16).ok()
}

/// A report's frames made independent of where the process was loaded: every address inside a
/// module becomes [`module_frame`], and the modules lose their name and base. A frame outside
/// every module, and one that is not an address, is kept as it is.
pub fn rebase(frames: &[String], modules: &[CrashModule]) -> (Vec<ModuleRef>, Vec<String>) {
    let refs = modules
        .iter()
        .map(|m| ModuleRef {
            id: m.id.clone(),
            size: m.size,
        })
        .collect();
    let frames = frames
        .iter()
        .map(|frame| {
            let Some(addr) = parse_address_frame(frame) else {
                return frame.clone();
            };
            modules
                .iter()
                .enumerate()
                .find_map(|(i, m)| m.offset_of(addr).map(|offset| module_frame(i, offset)))
                .unwrap_or_else(|| frame.clone())
        })
        .collect();
    (refs, frames)
}

/// [`rebase`], listing only the modules a frame points into (PLAT-17): a report lists every
/// loaded library, and an upload names only those its stack touched, in the order the frames
/// first reach them. At most `max_modules` are listed; a frame inside a module past that is
/// kept as it is, as is one outside every module.
pub fn rebase_used(
    frames: &[String],
    modules: &[CrashModule],
    max_modules: usize,
) -> (Vec<ModuleRef>, Vec<String>) {
    let mut used: Vec<usize> = Vec::new();
    let frames = frames
        .iter()
        .map(|frame| {
            let Some((module, offset)) = parse_address_frame(frame).and_then(|addr| {
                modules
                    .iter()
                    .enumerate()
                    .find_map(|(i, m)| m.offset_of(addr).map(|offset| (i, offset)))
            }) else {
                return frame.clone();
            };
            let index = match used.iter().position(|&m| m == module) {
                Some(index) => index,
                None if used.len() < max_modules => {
                    used.push(module);
                    used.len() - 1
                }
                None => return frame.clone(),
            };
            module_frame(index, offset)
        })
        .collect();
    let refs = used
        .iter()
        .map(|&m| ModuleRef {
            id: modules[m].id.clone(),
            size: modules[m].size,
        })
        .collect();
    (refs, frames)
}

/// One function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolRow {
    /// From the binary's link base.
    pub offset: u64,
    pub size: u64,
    pub name: String,
}

/// A binary's functions, sorted by offset with no two at one offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolTable {
    module: ModuleId,
    rows: Vec<SymbolRow>,
}

impl SymbolTable {
    /// A table from rows in any order. Rows at one offset (the linker folded identical
    /// functions) become one row with the lexically smallest name and the largest size; a row
    /// of size 0 or with an empty name is dropped; a name is cut to [`MAX_SYMBOL_NAME`] bytes.
    /// The same rows in any order give the same table.
    pub fn new(module: ModuleId, mut rows: Vec<SymbolRow>) -> Self {
        rows.retain(|row| row.size > 0 && !row.name.is_empty());
        for row in &mut rows {
            if row.name.len() > MAX_SYMBOL_NAME {
                let mut cut = MAX_SYMBOL_NAME;
                while !row.name.is_char_boundary(cut) {
                    cut -= 1;
                }
                row.name.truncate(cut);
            }
        }
        rows.sort_by(|a, b| a.offset.cmp(&b.offset).then_with(|| a.name.cmp(&b.name)));
        let mut merged: Vec<SymbolRow> = Vec::with_capacity(rows.len());
        for row in rows {
            match merged.last_mut() {
                Some(last) if last.offset == row.offset => last.size = last.size.max(row.size),
                _ => merged.push(row),
            }
        }
        Self {
            module,
            rows: merged,
        }
    }

    /// The binary this table belongs to.
    pub fn module(&self) -> &ModuleId {
        &self.module
    }

    pub fn rows(&self) -> &[SymbolRow] {
        &self.rows
    }

    /// The function that holds exactly `offset`.
    pub fn lookup(&self, offset: u64) -> Option<&SymbolRow> {
        let after = self.rows.partition_point(|row| row.offset <= offset);
        let row = self.rows.get(after.checked_sub(1)?)?;
        (offset - row.offset < row.size).then_some(row)
    }

    /// A frame's offset as `name+0x<distance>`. The frame is a return address, so the function
    /// is the one that holds `offset - 1` (see the module doc); the distance is from the
    /// function's start to `offset` itself.
    pub fn resolve(&self, offset: u64) -> Option<String> {
        let row = self.lookup(offset.checked_sub(1)?)?;
        Some(format!("{}+0x{:x}", row.name, offset - row.offset))
    }

    /// The table as bytes: the magic, the version, the module id, the row count, then each row
    /// as offset, size, name length and name. Integers are little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&TABLE_MAGIC);
        out.extend_from_slice(&TABLE_VERSION.to_le_bytes());
        out.push(self.module.0.len() as u8);
        out.extend_from_slice(&self.module.0);
        out.extend_from_slice(&(self.rows.len() as u64).to_le_bytes());
        for row in &self.rows {
            out.extend_from_slice(&row.offset.to_le_bytes());
            out.extend_from_slice(&row.size.to_le_bytes());
            out.extend_from_slice(&(row.name.len() as u16).to_le_bytes());
            out.extend_from_slice(row.name.as_bytes());
        }
        out
    }

    /// Reads [`SymbolTable::encode`]'s bytes. Any other bytes are an error, never a panic:
    /// every length is checked against what is left, rows must be in order, and nothing may
    /// follow the last row.
    pub fn decode(bytes: &[u8]) -> Result<Self, SymbolError> {
        /// The fixed part of a row: offset, size and name length.
        const ROW_HEAD: usize = 8 + 8 + 2;
        let mut at = 0usize;
        let mut take = |n: usize, why: &'static str| -> Result<&[u8], SymbolError> {
            let end = at.checked_add(n).ok_or(SymbolError::BadTable(why))?;
            let part = bytes.get(at..end).ok_or(SymbolError::BadTable(why))?;
            at = end;
            Ok(part)
        };
        let u64_of = |part: &[u8]| {
            let mut word = [0u8; 8];
            word.copy_from_slice(part);
            u64::from_le_bytes(word)
        };
        if take(8, "too short for the magic")? != TABLE_MAGIC {
            return Err(SymbolError::BadTable("the magic is wrong"));
        }
        let version = take(4, "too short for the version")?;
        if version != TABLE_VERSION.to_le_bytes() {
            return Err(SymbolError::BadTable("a version this build does not read"));
        }
        let id_len = usize::from(take(1, "too short for the id")?[0]);
        let module = ModuleId::from_bytes(take(id_len, "the id runs past the end")?)
            .map_err(|_| SymbolError::BadTable("the id's length is out of range"))?;
        let count = u64_of(take(8, "too short for the row count")?);
        // A row is at least its head and one byte of name, so the count is bounded by what is
        // left; a count that lies cannot make this reserve memory.
        let left = (bytes.len() - (8 + 4 + 1 + id_len + 8)) as u64;
        if count > left / (ROW_HEAD as u64 + 1) {
            return Err(SymbolError::BadTable("more rows than the bytes can hold"));
        }
        let mut rows: Vec<SymbolRow> = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let head = take(ROW_HEAD, "a row runs past the end")?;
            let offset = u64_of(&head[..8]);
            let size = u64_of(&head[8..16]);
            let name_len = usize::from(u16::from_le_bytes([head[16], head[17]]));
            if name_len == 0 || name_len > MAX_SYMBOL_NAME {
                return Err(SymbolError::BadTable("a name's length is out of range"));
            }
            let name = std::str::from_utf8(take(name_len, "a name runs past the end")?)
                .map_err(|_| SymbolError::BadTable("a name is not UTF-8"))?;
            if size == 0 {
                return Err(SymbolError::BadTable("a row has no size"));
            }
            if rows.last().is_some_and(|last| last.offset >= offset) {
                return Err(SymbolError::BadTable("the rows are out of order"));
            }
            rows.push(SymbolRow {
                offset,
                size,
                name: name.to_string(),
            });
        }
        if at != bytes.len() {
            return Err(SymbolError::BadTable("bytes after the last row"));
        }
        Ok(Self { module, rows })
    }

    /// The table as text, one `<offset> <size> <name>` per line under a line naming the
    /// module, for goldens and for reading by eye.
    pub fn dump(&self) -> String {
        let mut out = format!("module {}\n", self.module);
        for row in &self.rows {
            out.push_str(&format!("{:#x} {:#x} {}\n", row.offset, row.size, row.name));
        }
        out
    }
}

/// Where a store keeps a binary's table, relative to the store's root:
/// `buildid/<id>/symbols`, the debuginfod layout.
pub fn store_symbols_path(id: &ModuleId) -> String {
    format!("buildid/{id}/symbols")
}

/// Where a store keeps a binary's unstripped file, when it was published with it.
pub fn store_debuginfo_path(id: &ModuleId) -> String {
    format!("buildid/{id}/debuginfo")
}

/// Where a store keeps the list of a release's binaries. `release` is packaging's build id;
/// anything but ASCII letters, digits, `-` and `_` in it is refused, so it cannot name a file
/// outside the store.
pub fn store_release_path(release: &str) -> Option<String> {
    let ok = !release.is_empty()
        && release.len() <= 64
        && release
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then(|| format!("builds/{release}.json"))
}

/// Frames with names in place of offsets. `table_of` gives the table for a module index, or
/// `None` when its symbols are not in the store. A [`module_frame`] whose module has a table
/// and whose offset falls in a function becomes `name+0x<distance>`; every other frame is
/// passed through. Returns the frames and how many were resolved.
pub fn symbolicate<'t>(
    frames: &[String],
    table_of: impl Fn(usize) -> Option<&'t SymbolTable>,
) -> (Vec<String>, usize) {
    symbolicate_located(frames, table_of, |_, _| None)
}

/// [`symbolicate`] with source locations (TELE-20). `location_of(module, offset)` gives the
/// location of a frame's return address `offset`, or `None`; the caller looks up `offset - 1`,
/// as [`SymbolTable::resolve`] does. A named frame with a location becomes
/// `name+0x<distance> at <file>:<line>`. A frame with a location and no name is passed
/// through: a line is shown only with its function, so a reader can tell when the two
/// disagree. Returns the frames and how many were named.
pub fn symbolicate_located<'t>(
    frames: &[String],
    table_of: impl Fn(usize) -> Option<&'t SymbolTable>,
    location_of: impl Fn(usize, u64) -> Option<SourceLocation>,
) -> (Vec<String>, usize) {
    let mut resolved = 0;
    let frames = frames
        .iter()
        .map(|frame| {
            let Some((module, offset)) = parse_module_frame(frame) else {
                return frame.clone();
            };
            let Some(name) = table_of(module).and_then(|table| table.resolve(offset)) else {
                return frame.clone();
            };
            resolved += 1;
            match location_of(module, offset) {
                Some(location) => format!("{name} at {location}"),
                None => name,
            }
        })
        .collect();
    (frames, resolved)
}

/// Where a frame's code came from: a source file as the binary's line table names it, and a
/// line, counted from 1 (TELE-20). The file is a path PKG-15's remap made: relative to the
/// workspace, or under one of the remap's fixed names (`/build`, `/cargo`, `/rustup`, `/home`,
/// `/target`), or the toolchain's `/rustc/<commit>/`. It never names a build machine's folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceLocation {
    pub file: String,
    pub line: u32,
}

impl fmt::Display for SourceLocation {
    /// `<file>:<line>`, the file shortened by [`display_source_path`].
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", display_source_path(&self.file), self.line)
    }
}

/// A source path as a report shows it. The workspace's fixed name `/build/` is dropped, so a
/// workspace file reads as it does in a panic message (`crates/x/src/lib.rs`); so is a Cargo
/// source folder, `/cargo/registry/src/<index>/` or `/cargo/git/checkouts/<repo>/<rev>/`, so a
/// dependency's file reads `serde-1.0.219/src/de.rs` and a git dependency's
/// `engine/crates/core/euc_kernel/src/lib.rs`. These are the forms Cargo's own `trim-paths`
/// gives. Every other path, the toolchain's `/rustc/<commit>/library/...` included, is shown
/// as it is.
pub fn display_source_path(path: &str) -> &str {
    /// `path` past its first `n` components after `prefix`, when it has more than `n`.
    fn past<'p>(path: &'p str, prefix: &str, n: usize) -> Option<&'p str> {
        let mut rest = path.strip_prefix(prefix)?;
        for _ in 0..n {
            let (component, tail) = rest.split_once('/')?;
            if component.is_empty() {
                return None;
            }
            rest = tail;
        }
        (!rest.is_empty()).then_some(rest)
    }
    past(path, "/cargo/registry/src/", 1)
        .or_else(|| past(path, "/cargo/git/checkouts/", 2))
        .or_else(|| past(path, "/build/", 0))
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(byte: u8) -> ModuleId {
        ModuleId::from_bytes(&[byte; 20]).unwrap()
    }

    fn row(offset: u64, size: u64, name: &str) -> SymbolRow {
        SymbolRow {
            offset,
            size,
            name: name.into(),
        }
    }

    fn table() -> SymbolTable {
        SymbolTable::new(
            id(0xab),
            vec![
                row(0x2000, 0x40, "game::tick"),
                row(0x1000, 0x20, "kernel::step"),
                row(0x1020, 0x10, "kernel::stop"),
                // Folded with `kernel::step`: one row, the smaller name.
                row(0x1000, 0x20, "kernel::advance"),
                row(0x3000, 0, "sized_zero"),
            ],
        )
    }

    #[test]
    fn an_id_is_hex_of_a_bounded_length() {
        let text = "ab".repeat(20);
        let parsed = ModuleId::parse(&text).unwrap();
        assert_eq!(parsed, id(0xab));
        assert_eq!(parsed.to_string(), text);
        assert_eq!(
            serde_json::to_string(&parsed).unwrap(),
            format!("\"{text}\"")
        );
        for bad in [
            "",
            "abc",
            "abcdef",
            &"AB".repeat(20),
            &"zz".repeat(20),
            &"ab".repeat(65),
            "../../../../etc/passwd",
        ] {
            assert_eq!(ModuleId::parse(bad), Err(SymbolError::BadId), "{bad}");
            assert!(serde_json::from_str::<ModuleId>(&format!("\"{bad}\"")).is_err());
        }
    }

    #[test]
    fn rows_are_sorted_and_folded_the_same_in_any_order() {
        let t = table();
        let names: Vec<&str> = t.rows().iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names,
            ["kernel::advance", "kernel::stop", "game::tick"],
            "sorted, folded to the smaller name, the empty one dropped"
        );
        let mut reversed: Vec<SymbolRow> = vec![
            row(0x1000, 0x20, "kernel::advance"),
            row(0x1020, 0x10, "kernel::stop"),
            row(0x1000, 0x20, "kernel::step"),
            row(0x2000, 0x40, "game::tick"),
        ];
        reversed.reverse();
        assert_eq!(SymbolTable::new(id(0xab), reversed).encode(), t.encode());
    }

    #[test]
    fn a_lookup_stays_inside_a_function() {
        let t = table();
        assert_eq!(t.lookup(0x1000).unwrap().name, "kernel::advance");
        assert_eq!(t.lookup(0x101f).unwrap().name, "kernel::advance");
        assert_eq!(t.lookup(0x1020).unwrap().name, "kernel::stop");
        assert_eq!(t.lookup(0x102f).unwrap().name, "kernel::stop");
        assert!(t.lookup(0x1030).is_none(), "past the end of a function");
        assert!(t.lookup(0xfff).is_none(), "before the first");
        assert!(t.lookup(0x2040).is_none());
        assert!(t.lookup(u64::MAX).is_none());
    }

    #[test]
    fn a_return_address_resolves_to_the_caller() {
        let t = table();
        // A call that ends `kernel::advance` returns to 0x1020, the first byte of
        // `kernel::stop`: the frame belongs to `kernel::advance`.
        assert_eq!(t.resolve(0x1020).as_deref(), Some("kernel::advance+0x20"));
        assert_eq!(t.resolve(0x1021).as_deref(), Some("kernel::stop+0x1"));
        assert_eq!(t.resolve(0x2010).as_deref(), Some("game::tick+0x10"));
        assert_eq!(
            t.resolve(0x1000),
            None,
            "nothing ends at the first function"
        );
        assert_eq!(t.resolve(0), None);
    }

    #[test]
    fn a_table_round_trips_and_other_bytes_are_refused() {
        let t = table();
        let bytes = t.encode();
        assert_eq!(SymbolTable::decode(&bytes).unwrap(), t);
        for cut in 0..bytes.len() {
            assert!(SymbolTable::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert!(SymbolTable::decode(&longer).is_err());
        let mut version = bytes.clone();
        version[8] = 2;
        assert!(SymbolTable::decode(&version).is_err());
        // A row count far past what the bytes hold must not reserve memory for it.
        let count_at = 8 + 4 + 1 + 20;
        let mut lying = bytes.clone();
        lying[count_at..count_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(
            SymbolTable::decode(&lying),
            Err(SymbolError::BadTable("more rows than the bytes can hold"))
        );
    }

    #[test]
    fn an_upload_lists_only_the_modules_its_frames_use() {
        let module = |byte: u8, base: u64| CrashModule {
            name: format!("lib{byte}.so"),
            id: id(byte),
            base,
            start: 0x1000,
            size: 0x1000,
        };
        // The executable, a library no frame is in, and a library two frames are in.
        let modules = [
            module(1, 0x5555_0000_0000),
            module(2, 0x7f00_0000_0000),
            module(3, 0x7f10_0000_0000),
        ];
        let frames: Vec<String> = [
            "0x7f1000001010",
            "0x555500001020",
            "0x7f1000001030",
            "0x10",
            "main",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (refs, rebased) = rebase_used(&frames, &modules, 64);
        assert_eq!(
            refs.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
            [id(3), id(1)],
            "first reached first, the unused library left out"
        );
        assert_eq!(
            rebased,
            ["m0+0x1010", "m1+0x1020", "m0+0x1030", "0x10", "main"]
        );
        // Past the cap, a frame is kept as it is rather than naming a module not listed.
        let (refs, rebased) = rebase_used(&frames, &modules, 1);
        assert_eq!(refs.len(), 1);
        assert_eq!(
            rebased,
            ["m0+0x1010", "0x555500001020", "m0+0x1030", "0x10", "main"]
        );
        // Every module used: the same frames as `rebase` gives, by other indices.
        let (all, _) = rebase(&frames, &modules);
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn frames_are_rebased_and_named() {
        let module = CrashModule {
            name: "game".into(),
            id: id(0xab),
            base: 0x5555_0000_0000,
            start: 0x1000,
            size: 0x2000,
        };
        assert_eq!(module.offset_of(0x5555_0000_1000), Some(0x1000));
        assert_eq!(module.offset_of(0x5555_0000_2fff), Some(0x2fff));
        assert_eq!(module.offset_of(0x5555_0000_3000), None);
        assert_eq!(module.offset_of(0x5555_0000_0fff), None);
        assert_eq!(module.offset_of(0x10), None);
        let frames: Vec<String> = [
            "0x555500002010",
            "0x555500001020",
            "0x7fff00001234",
            "main",
            "0x555500002900",
        ]
        .map(String::from)
        .to_vec();
        let (refs, rebased) = rebase(&frames, std::slice::from_ref(&module));
        assert_eq!(
            refs,
            [ModuleRef {
                id: id(0xab),
                size: 0x2000
            }]
        );
        assert_eq!(
            rebased,
            [
                "m0+0x2010",
                "m0+0x1020",
                "0x7fff00001234",
                "main",
                "m0+0x2900"
            ]
        );
        assert_eq!(parse_module_frame("m0+0x2010"), Some((0, 0x2010)));
        for not in ["main", "m+0x1", "mx+0x1", "m0+1", "0x10", "m0+0x"] {
            assert_eq!(parse_module_frame(not), None, "{not}");
        }
        let t = table();
        let (named, resolved) = symbolicate(&rebased, |i| (i == 0).then_some(&t));
        assert_eq!(
            named,
            [
                "game::tick+0x10",
                "kernel::advance+0x20",
                "0x7fff00001234",
                "main",
                "m0+0x2900"
            ]
        );
        assert_eq!(resolved, 2);
        let (untouched, resolved) = symbolicate(&rebased, |_| None);
        assert_eq!(untouched, rebased);
        assert_eq!(resolved, 0);
    }

    #[test]
    fn source_paths_are_shown_as_cargo_trims_them() {
        for (path, shown) in [
            ("/build/crates/x/src/lib.rs", "crates/x/src/lib.rs"),
            ("crates/x/src/lib.rs", "crates/x/src/lib.rs"),
            (
                "/cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde-1.0.219/src/de.rs",
                "serde-1.0.219/src/de.rs",
            ),
            (
                "/cargo/git/checkouts/eucalyptus-0f1e2d3c4b5a6978/603e357/engine/crates/a.rs",
                "engine/crates/a.rs",
            ),
            (
                "/rustc/b940084d7eb6a299eb4bfeb8e34901bc051e7ac4/library/core/src/hint.rs",
                "/rustc/b940084d7eb6a299eb4bfeb8e34901bc051e7ac4/library/core/src/hint.rs",
            ),
            // Only a whole component counts, and a prefix with nothing after it stays.
            ("/buildings/x.rs", "/buildings/x.rs"),
            ("/build/", "/build/"),
            ("/cargo/registry/src/index/", "/cargo/registry/src/index/"),
            ("/cargo/registry/src//x.rs", "/cargo/registry/src//x.rs"),
            (
                "/cargo/git/checkouts/repo/x.rs",
                "/cargo/git/checkouts/repo/x.rs",
            ),
        ] {
            assert_eq!(display_source_path(path), shown, "{path}");
        }
        let location = SourceLocation {
            file: "/build/src/main.rs".into(),
            line: 12,
        };
        assert_eq!(location.to_string(), "src/main.rs:12");
    }

    #[test]
    fn a_location_follows_a_name_and_never_stands_alone() {
        let t = table();
        let frames: Vec<String> = ["m0+0x1014", "m0+0x5000", "m1+0x1014", "0x10"]
            .iter()
            .map(|f| f.to_string())
            .collect();
        let asked = std::cell::RefCell::new(Vec::new());
        let (out, named) = symbolicate_located(
            &frames,
            |i| (i == 0).then_some(&t),
            |module, offset| {
                asked.borrow_mut().push((module, offset));
                Some(SourceLocation {
                    file: "/build/src/lib.rs".into(),
                    line: 7,
                })
            },
        );
        assert_eq!(named, 1);
        assert_eq!(
            out[0],
            format!("{} at src/lib.rs:7", t.resolve(0x1014).unwrap())
        );
        assert_eq!(&out[1..], &frames[1..]);
        // Asked only for the frame that has a name, with its return address as it is.
        assert_eq!(*asked.borrow(), vec![(0, 0x1014)]);
        assert_eq!(
            symbolicate(&frames, |i| (i == 0).then_some(&t)).0[0],
            t.resolve(0x1014).unwrap()
        );
    }

    #[test]
    fn store_paths_cannot_leave_the_store() {
        assert_eq!(
            store_symbols_path(&id(0xab)),
            format!("buildid/{}/symbols", "ab".repeat(20))
        );
        assert_eq!(
            store_release_path("00ff-rc_1").as_deref(),
            Some("builds/00ff-rc_1.json")
        );
        for bad in ["", "../x", "a/b", "a.b", &"a".repeat(65)] {
            assert_eq!(store_release_path(bad), None, "{bad}");
        }
    }
}
