//! The packer's one ELF reader: 64-bit files, both byte orders for the header checks, little
//! endian for symbols. [`elf_info`] is what the server image checks (PKG-03); [`ElfFile`] also
//! reads section headers, the symbol table and the GNU build-id for the symbol store
//! (TELE-06).
//!
//! The input is a build's own output, but it is read as if it were hostile: every offset and
//! count is checked against the file, counts are capped by the bytes that hold them, and no
//! input can make this panic. What does not parse is a [`PackageError::Format`].

use crate::{Arch, PackageError};

/// How an ELF binary is linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    /// No program interpreter and no needed libraries: runs on an empty filesystem.
    Static,
    /// A program interpreter, needed shared libraries, or both.
    Dynamic { interpreter: bool, needed: usize },
}

/// What the packer reads from an ELF executable's header and program headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElfInfo {
    /// `e_type`: 2 an executable, 3 a position-independent executable.
    pub kind: u16,
    /// `e_machine`: 62 x86_64, 183 aarch64.
    pub machine: u16,
    pub linkage: Linkage,
}

/// The `e_machine` of an architecture's ELF files.
pub fn elf_machine(arch: Arch) -> u16 {
    match arch {
        Arch::X86_64 => 62,
        Arch::Aarch64 => 183,
    }
}

/// Reads `bytes`, a 64-bit ELF file: its type, machine, `PT_INTERP` program header and the
/// `DT_NEEDED` entries of its dynamic section. Offsets are checked, so a crafted header is a
/// "truncated ELF file", never a panic.
pub fn elf_info(bytes: &[u8]) -> Result<ElfInfo, PackageError> {
    let bad = |why: &str| PackageError::format("server binary", why);
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
        return Err(bad("not an ELF file"));
    }
    if bytes[4] != 2 {
        return Err(bad("not a 64-bit ELF file"));
    }
    let little = match bytes[5] {
        1 => true,
        2 => false,
        _ => return Err(bad("unknown ELF byte order")),
    };
    let int = |at: usize, len: usize| -> Result<u64, PackageError> {
        let slice = at
            .checked_add(len)
            .and_then(|end| bytes.get(at..end))
            .ok_or_else(|| bad("truncated ELF file"))?;
        let mut out = 0u64;
        for i in 0..len {
            let b = if little { slice[len - 1 - i] } else { slice[i] };
            out = (out << 8) | u64::from(b);
        }
        Ok(out)
    };
    let usize_of = |v: u64| usize::try_from(v).map_err(|_| bad("truncated ELF file"));
    let at = |base: usize, step: usize, i: usize| {
        step.checked_mul(i)
            .and_then(|o| base.checked_add(o))
            .ok_or_else(|| bad("truncated ELF file"))
    };
    let kind = int(0x10, 2)? as u16;
    let machine = int(0x12, 2)? as u16;
    let phoff = usize_of(int(0x20, 8)?)?;
    let phentsize = usize_of(int(0x36, 2)?)?;
    let phnum = usize_of(int(0x38, 2)?)?;
    if phentsize < 56 {
        return Err(bad("bad program header size"));
    }
    let mut interpreter = false;
    let mut dynamic = None;
    for i in 0..phnum {
        let header = at(phoff, phentsize, i)?;
        match int(header, 4)? {
            3 => interpreter = true,
            2 => {
                dynamic = Some((
                    usize_of(int(at(header, 1, 8)?, 8)?)?,
                    usize_of(int(at(header, 1, 32)?, 8)?)?,
                ))
            }
            _ => {}
        }
    }
    let mut needed = 0;
    if let Some((offset, size)) = dynamic {
        for entry in 0..size / 16 {
            match int(at(offset, 16, entry)?, 8)? {
                0 => break,
                1 => needed += 1,
                _ => {}
            }
        }
    }
    let linkage = if interpreter || needed > 0 {
        Linkage::Dynamic {
            interpreter,
            needed,
        }
    } else {
        Linkage::Static
    };
    Ok(ElfInfo {
        kind,
        machine,
        linkage,
    })
}


fn truncated() -> PackageError {
    PackageError::format("ELF file", "truncated ELF file")
}

/// A section header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElfSection {
    pub name: String,
    /// `sh_type`: 2 a symbol table, 3 a string table, 7 notes.
    pub kind: u32,
    pub flags: u64,
    pub offset: u64,
    pub size: u64,
    pub link: u32,
    pub entsize: u64,
}

impl ElfSection {
    /// `SHF_EXECINSTR`: the section holds code.
    pub fn is_code(&self) -> bool {
        self.flags & 0x4 != 0
    }
}

/// A function symbol: `STT_FUNC` or `STT_GNU_IFUNC`, with a size, defined in a code section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElfFunction {
    /// `st_value`: the function's address as linked, which is its offset from the load bias.
    pub value: u64,
    pub size: u64,
    /// The name as the file has it, mangled.
    pub name: Vec<u8>,
}

/// A little-endian 64-bit ELF file's section headers, read once.
#[derive(Clone, Debug)]
pub struct ElfFile<'a> {
    bytes: &'a [u8],
    /// `(type, offset, file size)` of every program header.
    segments: Vec<(u32, u64, u64)>,
    pub sections: Vec<ElfSection>,
}

/// The smallest section header, program header and symbol entry of a 64-bit file.
const SHDR: usize = 64;
const PHDR: usize = 56;
const SYM: usize = 24;
/// The longest section or symbol name read, in bytes; the rest is cut.
const MAX_NAME: usize = 4096;

impl<'a> ElfFile<'a> {
    /// Reads the headers of `bytes`. Refuses anything but a little-endian 64-bit ELF file, and
    /// any header that points outside the file.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, PackageError> {
        let bad = |why: &str| PackageError::format("ELF file", why);
        if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
            return Err(bad("not an ELF file"));
        }
        if bytes[4] != 2 {
            return Err(bad("not a 64-bit ELF file"));
        }
        if bytes[5] != 1 {
            return Err(bad("symbols are read from little-endian ELF files only"));
        }
        let file = Self {
            bytes,
            segments: Vec::new(),
            sections: Vec::new(),
        };
        let phoff = file.u64_at(0x20)?;
        let shoff = file.u64_at(0x28)?;
        let phentsize = usize::from(file.u16_at(0x36)?);
        let phnum = usize::from(file.u16_at(0x38)?);
        let shentsize = usize::from(file.u16_at(0x3a)?);
        let mut shnum = u64::from(file.u16_at(0x3c)?);
        let mut shstrndx = u64::from(file.u16_at(0x3e)?);

        let mut segments = Vec::new();
        if phnum > 0 {
            if phentsize < PHDR {
                return Err(bad("bad program header size"));
            }
            for i in 0..phnum {
                let at = entry_at(phoff, phentsize, i as u64)?;
                segments.push((
                    file.u32_at(at)?,
                    file.u64_at(at.checked_add(8).ok_or_else(truncated)?)?,
                    file.u64_at(at.checked_add(32).ok_or_else(truncated)?)?,
                ));
            }
        }

        let mut sections = Vec::new();
        if shoff != 0 {
            if shentsize < SHDR {
                return Err(bad("bad section header size"));
            }
            let first = entry_at(shoff, shentsize, 0)?;
            // A count or a string table index too large for the header is in section 0.
            if shnum == 0 {
                shnum = file.u64_at(first.checked_add(32).ok_or_else(truncated)?)?;
            }
            if shstrndx == 0xffff {
                shstrndx = u64::from(file.u32_at(first.checked_add(40).ok_or_else(truncated)?)?);
            }
            // The headers must fit in the file, which caps the count.
            let room = (bytes.len() as u64).saturating_sub(shoff) / shentsize as u64;
            if shnum > room {
                return Err(truncated());
            }
            let mut raw = Vec::with_capacity(shnum as usize);
            for i in 0..shnum {
                let at = entry_at(shoff, shentsize, i)?;
                let field = |add: usize| at.checked_add(add).ok_or_else(truncated);
                raw.push((
                    file.u32_at(at)?,
                    ElfSection {
                        name: String::new(),
                        kind: file.u32_at(field(4)?)?,
                        flags: file.u64_at(field(8)?)?,
                        offset: file.u64_at(field(24)?)?,
                        size: file.u64_at(field(32)?)?,
                        link: file.u32_at(field(40)?)?,
                        entsize: file.u64_at(field(56)?)?,
                    },
                ));
            }
            let names = raw
                .get(usize::try_from(shstrndx).map_err(|_| truncated())?)
                .map(|(_, section)| section.clone());
            for (name_at, mut section) in raw {
                if let Some(names) = &names {
                    // A name that cannot be read is left empty: only `.debug_*` is looked for.
                    if let Ok(name) = file.string_in(names, u64::from(name_at)) {
                        section.name = String::from_utf8_lossy(name).into_owned();
                    }
                }
                sections.push(section);
            }
        }
        Ok(Self {
            bytes,
            segments,
            sections,
        })
    }

    fn slice(&self, at: usize, len: usize) -> Result<&'a [u8], PackageError> {
        at.checked_add(len)
            .and_then(|end| self.bytes.get(at..end))
            .ok_or_else(truncated)
    }

    fn u16_at(&self, at: usize) -> Result<u16, PackageError> {
        let b = self.slice(at, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32_at(&self, at: usize) -> Result<u32, PackageError> {
        let b = self.slice(at, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64_at(&self, at: usize) -> Result<u64, PackageError> {
        let b = self.slice(at, 8)?;
        let mut word = [0u8; 8];
        word.copy_from_slice(b);
        Ok(u64::from_le_bytes(word))
    }

    /// The bytes `[offset, offset + size)` of the file.
    fn range(&self, offset: u64, size: u64) -> Result<&'a [u8], PackageError> {
        let at = usize::try_from(offset).map_err(|_| truncated())?;
        let len = usize::try_from(size).map_err(|_| truncated())?;
        self.slice(at, len)
    }

    /// A section's bytes. A section with no bytes in the file (`SHT_NOBITS`) is empty.
    fn section_bytes(&self, section: &ElfSection) -> Result<&'a [u8], PackageError> {
        if section.kind == 8 {
            return Ok(&[]);
        }
        self.range(section.offset, section.size)
    }

    /// The NUL-terminated string at `at` in a string table section, without the NUL, never
    /// past the section's end, cut at [`MAX_NAME`].
    fn string_in(&self, table: &ElfSection, at: u64) -> Result<&'a [u8], PackageError> {
        let bytes = self.section_bytes(table)?;
        let start = usize::try_from(at).map_err(|_| truncated())?;
        let rest = bytes.get(start..).ok_or_else(truncated)?;
        let rest = &rest[..rest.len().min(MAX_NAME)];
        let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        Ok(&rest[..end])
    }

    /// The GNU build-id: from the `PT_NOTE` segments, which are what a loaded image has, and
    /// then from note sections. `None` when the file has none.
    pub fn build_id(&self) -> Result<Option<Vec<u8>>, PackageError> {
        const PT_NOTE: u32 = 4;
        const SHT_NOTE: u32 = 7;
        for (kind, offset, size) in &self.segments {
            if *kind == PT_NOTE {
                if let Some(id) = euc_platform::gnu_build_id(self.range(*offset, *size)?) {
                    return Ok(Some(id.to_vec()));
                }
            }
        }
        for section in self.sections.iter().filter(|s| s.kind == SHT_NOTE) {
            if let Some(id) = euc_platform::gnu_build_id(self.section_bytes(section)?) {
                return Ok(Some(id.to_vec()));
            }
        }
        Ok(None)
    }

    /// Whether the file has a symbol table (`SHT_SYMTAB`, which `.dynsym` is not).
    pub fn has_symbol_table(&self) -> bool {
        self.sections.iter().any(|s| s.kind == 2)
    }

    /// The names of the file's debug sections (`.debug_*` and the compressed `.zdebug_*`).
    pub fn debug_sections(&self) -> Vec<&str> {
        self.sections
            .iter()
            .map(|s| s.name.as_str())
            .filter(|name| name.starts_with(".debug_") || name.starts_with(".zdebug_"))
            .collect()
    }

    /// Every function of the symbol table, in file order. Empty when there is no table.
    pub fn functions(&self) -> Result<Vec<ElfFunction>, PackageError> {
        let bad = |why: &str| PackageError::format("ELF file", why);
        let mut out = Vec::new();
        for table in self.sections.iter().filter(|s| s.kind == 2) {
            let entsize = usize::try_from(table.entsize).map_err(|_| truncated())?;
            if entsize < SYM {
                return Err(bad("bad symbol entry size"));
            }
            let symbols = self.section_bytes(table)?;
            let names = self
                .sections
                .get(table.link as usize)
                .ok_or_else(|| bad("the symbol table names no string table"))?;
            // `chunks_exact` caps the count by the section's own bytes.
            for entry in symbols.chunks_exact(entsize) {
                let name_at = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
                let kind = entry[4] & 0xf;
                let shndx = u16::from_le_bytes([entry[6], entry[7]]);
                let mut word = [0u8; 8];
                word.copy_from_slice(&entry[8..16]);
                let value = u64::from_le_bytes(word);
                word.copy_from_slice(&entry[16..24]);
                let size = u64::from_le_bytes(word);
                // STT_FUNC or STT_GNU_IFUNC, with a size, defined in a section that holds code.
                if (kind != 2 && kind != 10) || size == 0 {
                    continue;
                }
                let in_code = self
                    .sections
                    .get(usize::from(shndx))
                    .is_some_and(ElfSection::is_code);
                if !in_code {
                    continue;
                }
                let name = self.string_in(names, u64::from(name_at))?;
                if name.is_empty() {
                    continue;
                }
                out.push(ElfFunction {
                    value,
                    size,
                    name: name.to_vec(),
                });
            }
        }
        Ok(out)
    }
}

/// The file offset of entry `i` of a table at `base` with entries of `step` bytes.
fn entry_at(base: u64, step: usize, i: u64) -> Result<usize, PackageError> {
    (step as u64)
        .checked_mul(i)
        .and_then(|offset| base.checked_add(offset))
        .and_then(|at| usize::try_from(at).ok())
        .ok_or_else(truncated)
}
