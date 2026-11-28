//! File and line for symbolicated frames (TELE-20), read from a build's stored `debuginfo`
//! file: the unstripped ELF binary the packer keeps in the symbol store beside the table
//! ([`crate::symbols::store_debuginfo_path`]).
//!
//! Behind the `debuginfo` feature, which no shipping build turns on: ingest and the packer's
//! tools read these files, a game never does. The ELF reader here is only what the lookup
//! needs (the section headers, the build-id note and three debug sections); the DWARF line
//! programs are read with `gimli`.
//!
//! The shipping profiles build with `-C debuginfo=line-tables-only`, so `.debug_line` holds a
//! line program per compilation unit. Every program is walked one header after the next, with
//! no `.debug_info`: a file whose directory is entry 0, or a relative one, is relative to the
//! compilation directory, which PKG-15's remap makes the workspace (`/build`), so it is given
//! relative, as a panic message gives it. A path is never joined to a folder the line table
//! does not name.
//!
//! Every offset and size is checked against the file: no bytes make this panic, and nothing
//! allocates more than the file holds.

use std::fmt;

use gimli::{AttributeValue, EndianSlice, RunTimeEndian};

use crate::symbols::{ModuleId, SourceLocation};

/// What is wrong with a debuginfo file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DebugInfoError {
    /// Not an ELF file this reader takes; the text says where it stops making sense.
    NotElf(&'static str),
    /// The file has no GNU build-id note.
    NoBuildId,
    /// The file's build-id is not the module's: it belongs to another build.
    WrongModule,
    /// The file has no `.debug_line` (stripped, or built without line tables).
    NoLineTables,
    /// A debug section is compressed (`SHF_COMPRESSED` or `.zdebug_*`), which this reader
    /// does not undo.
    Compressed,
    /// A line program is malformed.
    BadDwarf(String),
}

impl fmt::Display for DebugInfoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DebugInfoError::NotElf(why) => write!(f, "not an ELF file: {why}"),
            DebugInfoError::NoBuildId => write!(f, "the file has no GNU build-id"),
            DebugInfoError::WrongModule => write!(f, "the file belongs to another build"),
            DebugInfoError::NoLineTables => write!(f, "the file has no line tables"),
            DebugInfoError::Compressed => write!(f, "the file's debug sections are compressed"),
            DebugInfoError::BadDwarf(why) => write!(f, "a line program is malformed: {why}"),
        }
    }
}

impl std::error::Error for DebugInfoError {}

impl From<gimli::Error> for DebugInfoError {
    fn from(err: gimli::Error) -> Self {
        DebugInfoError::BadDwarf(err.to_string())
    }
}

/// `sh_type`: the section holds no bytes in the file.
const SHT_NOBITS: u32 = 8;
/// `sh_type`: notes.
const SHT_NOTE: u32 = 7;
/// `sh_flags`: the section's bytes are compressed.
const SHF_COMPRESSED: u64 = 0x800;
/// `e_shstrndx`: the real index is in section 0's `sh_link`.
const SHN_XINDEX: u32 = 0xffff;
/// The note type of a GNU build-id.
const NT_GNU_BUILD_ID: u32 = 3;
/// The most sections the reader looks at.
const MAX_SECTIONS: usize = 1 << 16;

/// The parts of an ELF file the lookup reads.
struct Elf<'a> {
    bytes: &'a [u8],
    big_endian: bool,
    is_64: bool,
    sections: Vec<Section>,
    /// The section-name string table's index.
    names: usize,
}

#[derive(Clone, Copy)]
struct Section {
    name: u32,
    kind: u32,
    flags: u64,
    offset: u64,
    size: u64,
    link: u32,
}

impl<'a> Elf<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, DebugInfoError> {
        let ident = bytes
            .get(..16)
            .ok_or(DebugInfoError::NotElf("too short for the header"))?;
        if ident[..4] != *b"\x7fELF" {
            return Err(DebugInfoError::NotElf("the magic is wrong"));
        }
        let is_64 = match ident[4] {
            1 => false,
            2 => true,
            _ => return Err(DebugInfoError::NotElf("an unknown class")),
        };
        let big_endian = match ident[5] {
            1 => false,
            2 => true,
            _ => return Err(DebugInfoError::NotElf("an unknown byte order")),
        };
        let mut elf = Elf {
            bytes,
            big_endian,
            is_64,
            sections: Vec::new(),
            names: 0,
        };
        let header = "too short for the header";
        let (shoff, shentsize, shnum, shstrndx) = if is_64 {
            (
                elf.u64_at(0x28, header)?,
                elf.u16_at(0x3a, header)?,
                elf.u16_at(0x3c, header)?,
                elf.u16_at(0x3e, header)?,
            )
        } else {
            (
                u64::from(elf.u32_at(0x20, header)?),
                elf.u16_at(0x2e, header)?,
                elf.u16_at(0x30, header)?,
                elf.u16_at(0x32, header)?,
            )
        };
        if shoff == 0 {
            return Err(DebugInfoError::NotElf("no section headers"));
        }
        let entry = if is_64 { 64 } else { 40 };
        if usize::from(shentsize) < entry {
            return Err(DebugInfoError::NotElf("section headers are too small"));
        }
        let at = |index: usize| -> Result<usize, DebugInfoError> {
            let start = (index as u64)
                .checked_mul(u64::from(shentsize))
                .and_then(|n| n.checked_add(shoff))
                .ok_or(DebugInfoError::NotElf("a section header is out of range"))?;
            usize::try_from(start)
                .map_err(|_| DebugInfoError::NotElf("a section header is out of range"))
        };
        let first = elf.section_at(at(0)?)?;
        // Extended numbering: with more than 0xff00 sections the count and the name table's
        // index live in section 0.
        let count = match shnum {
            0 => usize::try_from(first.size).unwrap_or(usize::MAX),
            n => usize::from(n),
        };
        if count > MAX_SECTIONS {
            return Err(DebugInfoError::NotElf("too many sections"));
        }
        let names = match u32::from(shstrndx) {
            SHN_XINDEX => first.link as usize,
            n => n as usize,
        };
        let mut sections = Vec::with_capacity(count.min(bytes.len() / entry));
        sections.push(first);
        for index in 1..count {
            sections.push(elf.section_at(at(index)?)?);
        }
        if names >= sections.len() {
            return Err(DebugInfoError::NotElf("the section-name table is missing"));
        }
        elf.sections = sections;
        elf.names = names;
        Ok(elf)
    }

    fn take(&self, at: usize, n: usize, why: &'static str) -> Result<&'a [u8], DebugInfoError> {
        let end = at.checked_add(n).ok_or(DebugInfoError::NotElf(why))?;
        self.bytes.get(at..end).ok_or(DebugInfoError::NotElf(why))
    }

    fn u16_at(&self, at: usize, why: &'static str) -> Result<u16, DebugInfoError> {
        let b: [u8; 2] = self
            .take(at, 2, why)?
            .try_into()
            .map_err(|_| DebugInfoError::NotElf(why))?;
        Ok(if self.big_endian {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        })
    }

    fn u32_at(&self, at: usize, why: &'static str) -> Result<u32, DebugInfoError> {
        let b: [u8; 4] = self
            .take(at, 4, why)?
            .try_into()
            .map_err(|_| DebugInfoError::NotElf(why))?;
        Ok(if self.big_endian {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    }

    fn u64_at(&self, at: usize, why: &'static str) -> Result<u64, DebugInfoError> {
        let b: [u8; 8] = self
            .take(at, 8, why)?
            .try_into()
            .map_err(|_| DebugInfoError::NotElf(why))?;
        Ok(if self.big_endian {
            u64::from_be_bytes(b)
        } else {
            u64::from_le_bytes(b)
        })
    }

    /// A word of the file's class: 8 bytes in ELF64, 4 in ELF32.
    fn word_at(&self, at: usize, why: &'static str) -> Result<u64, DebugInfoError> {
        if self.is_64 {
            self.u64_at(at, why)
        } else {
            self.u32_at(at, why).map(u64::from)
        }
    }

    fn section_at(&self, at: usize) -> Result<Section, DebugInfoError> {
        let why = "a section header runs past the end";
        let w = if self.is_64 { 8 } else { 4 };
        // name, type, flags, addr, offset, size, link: the flags and the three after are
        // words.
        Ok(Section {
            name: self.u32_at(at, why)?,
            kind: self.u32_at(at + 4, why)?,
            flags: self.word_at(at + 8, why)?,
            offset: self.word_at(at + 8 + 2 * w, why)?,
            size: self.word_at(at + 8 + 3 * w, why)?,
            link: self.u32_at(at + 8 + 4 * w, why)?,
        })
    }

    /// A section's bytes; a section that holds none in the file is empty.
    fn data(&self, section: &Section) -> Result<&'a [u8], DebugInfoError> {
        if section.kind == SHT_NOBITS {
            return Ok(&[]);
        }
        let why = "a section runs past the end";
        let at = usize::try_from(section.offset).map_err(|_| DebugInfoError::NotElf(why))?;
        let n = usize::try_from(section.size).map_err(|_| DebugInfoError::NotElf(why))?;
        self.take(at, n, why)
    }

    /// A section's name, or `None` when it is not a string the name table holds.
    fn name(&self, section: &Section) -> Option<&'a [u8]> {
        let table = self.data(self.sections.get(self.names)?).ok()?;
        let rest = table.get(section.name as usize..)?;
        let end = rest.iter().position(|&b| b == 0)?;
        Some(&rest[..end])
    }

    /// The bytes of the section called `name`, refusing a compressed one. `None` when the file
    /// has no such section.
    fn named(&self, name: &str) -> Result<Option<&'a [u8]>, DebugInfoError> {
        for section in &self.sections {
            let Some(found) = self.name(section) else {
                continue;
            };
            if found == name.as_bytes() {
                if section.flags & SHF_COMPRESSED != 0 {
                    return Err(DebugInfoError::Compressed);
                }
                return self.data(section).map(Some);
            }
            if found.strip_prefix(b".z") == name.as_bytes().strip_prefix(b".") {
                return Err(DebugInfoError::Compressed);
            }
        }
        Ok(None)
    }

    /// The descriptor of the first GNU build-id note in any note section.
    fn build_id(&self) -> Option<&'a [u8]> {
        for section in self.sections.iter().filter(|s| s.kind == SHT_NOTE) {
            let Ok(mut notes) = self.data(section) else {
                continue;
            };
            while notes.len() >= 12 {
                let word = |at: usize| {
                    let b: [u8; 4] = notes[at..at + 4].try_into().unwrap_or_default();
                    if self.big_endian {
                        u32::from_be_bytes(b)
                    } else {
                        u32::from_le_bytes(b)
                    }
                };
                let (namesz, descsz, kind) = (word(0) as usize, word(4) as usize, word(8));
                let pad = |n: usize| n.checked_add(3).map(|n| n & !3);
                let Some(name_end) = pad(namesz).and_then(|n| n.checked_add(12)) else {
                    break;
                };
                let Some(end) = pad(descsz).and_then(|n| n.checked_add(name_end)) else {
                    break;
                };
                let (Some(name), Some(desc)) = (
                    notes.get(12..12 + namesz),
                    notes.get(name_end..name_end.saturating_add(descsz)),
                ) else {
                    break;
                };
                if kind == NT_GNU_BUILD_ID && name == b"GNU\0" {
                    return Some(desc);
                }
                notes = notes.get(end..).unwrap_or_default();
            }
        }
        None
    }
}

/// The GNU build-id of an ELF file, the id its symbols are stored under.
pub fn module_id(elf: &[u8]) -> Result<ModuleId, DebugInfoError> {
    let id = Elf::parse(elf)?
        .build_id()
        .ok_or(DebugInfoError::NoBuildId)?;
    ModuleId::from_bytes(id).map_err(|_| DebugInfoError::NoBuildId)
}

type Slice<'a> = EndianSlice<'a, RunTimeEndian>;

/// A binary's line tables, borrowed from its unstripped file.
pub struct LineTables<'a> {
    endian: RunTimeEndian,
    address_size: u8,
    debug_line: &'a [u8],
    debug_line_str: &'a [u8],
    debug_str: &'a [u8],
}

impl<'a> LineTables<'a> {
    /// The line tables of `elf`, the unstripped file of `module`. The file's GNU build-id must
    /// be the module's, so a file from another build is never read for this one.
    pub fn parse(elf: &'a [u8], module: &ModuleId) -> Result<Self, DebugInfoError> {
        let file = Elf::parse(elf)?;
        let id = file.build_id().ok_or(DebugInfoError::NoBuildId)?;
        if id != module.as_bytes() {
            return Err(DebugInfoError::WrongModule);
        }
        let debug_line = file
            .named(".debug_line")?
            .filter(|bytes| !bytes.is_empty())
            .ok_or(DebugInfoError::NoLineTables)?;
        Ok(Self {
            endian: if file.big_endian {
                RunTimeEndian::Big
            } else {
                RunTimeEndian::Little
            },
            address_size: if file.is_64 { 8 } else { 4 },
            debug_line,
            debug_line_str: file.named(".debug_line_str")?.unwrap_or_default(),
            debug_str: file.named(".debug_str")?.unwrap_or_default(),
        })
    }

    /// The location of the code at each of `offsets` (from the binary's link base, as a symbol
    /// table's rows are), in one pass over every line program. `None` where no sequence covers
    /// the offset, or where the row says the code has no line (line 0). A sequence that starts
    /// at address 0, or at a linker's tombstone (`-1`, `-2`), is code the linker dropped and is
    /// skipped.
    pub fn locate(&self, offsets: &[u64]) -> Result<Vec<Option<SourceLocation>>, DebugInfoError> {
        let mut found: Vec<Option<SourceLocation>> = vec![None; offsets.len()];
        if offsets.is_empty() {
            return Ok(found);
        }
        // The offsets sorted, with where each goes.
        let mut sorted: Vec<(u64, usize)> = offsets.iter().copied().zip(0..).collect();
        sorted.sort_unstable();
        let debug_line = gimli::DebugLine::new(self.debug_line, self.endian);
        let mut unit = 0usize;
        while unit < self.debug_line.len() {
            let program =
                debug_line.program(gimli::DebugLineOffset(unit), self.address_size, None, None)?;
            let header = program.header();
            let next = header
                .unit_length()
                .checked_add(usize::from(header.format().initial_length_size()))
                .and_then(|n| n.checked_add(unit))
                .filter(|&n| n > unit)
                .ok_or(DebugInfoError::BadDwarf(
                    "a unit's length is out of range".into(),
                ))?;
            self.locate_in(program, &sorted, &mut found)?;
            unit = next;
        }
        Ok(found)
    }

    /// [`LineTables::locate`] for return addresses: the code at `offset - 1`, the call the
    /// frame returns from (see [`crate::symbols`]).
    pub fn locate_return_addresses(
        &self,
        offsets: &[u64],
    ) -> Result<Vec<Option<SourceLocation>>, DebugInfoError> {
        let before: Vec<u64> = offsets.iter().map(|o| o.saturating_sub(1)).collect();
        let mut found = self.locate(&before)?;
        for (slot, offset) in found.iter_mut().zip(offsets) {
            if *offset == 0 {
                *slot = None;
            }
        }
        Ok(found)
    }

    /// Runs one line program and fills `found` for each sorted offset a row covers: inside a
    /// sequence, the row with the greatest address not above the offset, up to but not
    /// including the sequence's end.
    fn locate_in(
        &self,
        program: gimli::IncompleteLineProgram<Slice<'a>>,
        sorted: &[(u64, usize)],
        found: &mut [Option<SourceLocation>],
    ) -> Result<(), DebugInfoError> {
        let mut rows = program.rows();
        // The row that starts the range being read: its address, file index and line.
        let mut open: Option<(u64, u64, u64)> = None;
        // Whether the next row starts a sequence, and whether the current one is skipped.
        let mut starts = true;
        let mut skipping = false;
        while let Some((header, row)) = rows.next_row()? {
            let address = row.address();
            if let Some((start, file, line)) = open.take()
                && !skipping
                && address > start
            {
                let lo = sorted.partition_point(|&(o, _)| o < start);
                let hi = sorted.partition_point(|&(o, _)| o < address);
                if lo < hi && line != 0 {
                    let location = self.location(header, file, line)?;
                    for &(_, index) in &sorted[lo..hi] {
                        found[index] = location.clone();
                    }
                }
            }
            if row.end_sequence() {
                starts = true;
                continue;
            }
            if starts {
                skipping = rows_start_dropped(address);
                starts = false;
            }
            open = Some((address, row.file_index(), row.line().map_or(0, |l| l.get())));
        }
        Ok(())
    }

    /// The location a row names, or `None` when its file is not in the header.
    fn location(
        &self,
        header: &gimli::LineProgramHeader<Slice<'a>>,
        file: u64,
        line: u64,
    ) -> Result<Option<SourceLocation>, DebugInfoError> {
        let Some(entry) = header.file(file) else {
            return Ok(None);
        };
        let name = self.string(entry.path_name())?;
        let path = if name.starts_with('/') || entry.directory_index() == 0 {
            name
        } else {
            match header.directory(entry.directory_index()) {
                Some(dir) => {
                    let dir = self.string(dir)?;
                    if dir.is_empty() {
                        name
                    } else {
                        format!("{}/{name}", dir.trim_end_matches('/'))
                    }
                }
                None => name,
            }
        };
        Ok(Some(SourceLocation {
            file: path,
            line: u32::try_from(line).unwrap_or(u32::MAX),
        }))
    }

    /// A string attribute of a line header, from the header itself, `.debug_line_str` or
    /// `.debug_str`. Bytes that are not UTF-8 are replaced.
    fn string(&self, value: AttributeValue<Slice<'a>>) -> Result<String, DebugInfoError> {
        let bytes = match value {
            AttributeValue::String(s) => s,
            AttributeValue::DebugLineStrRef(offset) => {
                gimli::DebugLineStr::new(self.debug_line_str, self.endian).get_str(offset)?
            }
            AttributeValue::DebugStrRef(offset) => {
                gimli::DebugStr::new(self.debug_str, self.endian).get_str(offset)?
            }
            _ => return Err(DebugInfoError::BadDwarf("a path is not a string".into())),
        };
        Ok(bytes.to_string_lossy().into_owned())
    }
}

/// Whether a sequence starting at `address` is code the linker dropped: its address is 0, or
/// a tombstone (`-1`, or `-2` that lld writes for `.debug_ranges` and `.debug_loc`).
fn rows_start_dropped(address: u64) -> bool {
    address == 0 || address >= u64::MAX - 1
}
