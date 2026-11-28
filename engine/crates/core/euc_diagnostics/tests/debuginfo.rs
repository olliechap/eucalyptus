//! TELE-20: file and line from a build's stored debuginfo file.
//!
//! A fixture program is compiled at test time the way a shipping profile builds (line tables,
//! PKG-15's remap, a build-id) and prints where its own function sits; the lookup must name
//! the fixture's file and the function's lines. Synthetic ELF files built byte by byte pin the
//! row search on DWARF 4 and 5, and seeded damage to both never panics the reader.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_diagnostics::debuginfo::{module_id, DebugInfoError, LineTables};
use euc_diagnostics::symbols::{ModuleId, SourceLocation};

/// The fixture. `crash_here` spans lines 4 to 7.
const FIXTURE: &str = r#"use std::io::Write;

#[inline(never)]
fn crash_here(x: u64) -> u64 {
    let y = (x * 3) ^ (x >> 7);
    y + 1
}

/// The load bias: where the executable's first segment (file offset 0) is mapped.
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

/// A temp folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!("euc-tele20-{tag}-{}", std::process::id()));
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

fn rustc() -> String {
    std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into())
}

/// The toolchain's `llvm-objcopy` from the `llvm-tools` component.
fn objcopy() -> PathBuf {
    if let Ok(path) = std::env::var("EUC_OBJCOPY") {
        return path.into();
    }
    let out = Command::new(rustc())
        .args(["--print", "sysroot"])
        .output()
        .unwrap();
    let sysroot = PathBuf::from(String::from_utf8(out.stdout).unwrap().trim());
    let rustlib = sysroot.join("lib").join("rustlib");
    for entry in std::fs::read_dir(&rustlib).unwrap() {
        let bin = entry.unwrap().path().join("bin").join("llvm-objcopy");
        if bin.is_file() {
            return bin;
        }
    }
    panic!(
        "no llvm-objcopy under {}: rustup component add llvm-tools",
        rustlib.display()
    );
}

/// The fixture built like a shipping binary in `dir`, and the offset it printed.
fn build_fixture(dir: &Path) -> (Vec<u8>, u64) {
    std::fs::write(dir.join("src/fixture.rs"), FIXTURE).unwrap();
    let remap = format!("--remap-path-prefix={}=/build", dir.display());
    let status = Command::new(rustc())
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
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let (offset, value) = text.trim().split_once(' ').unwrap();
    assert_eq!(value, "13");
    (
        std::fs::read(dir.join("fixture")).unwrap(),
        u64::from_str_radix(offset, 16).unwrap(),
    )
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_shipping_build_names_the_file_and_line_of_its_frames() {
    let dir = TempDir::new("lines");
    let (elf, offset) = build_fixture(&dir.0);
    let id = module_id(&elf).unwrap();
    let tables = LineTables::parse(&elf, &id).unwrap();
    let found = tables.locate(&[offset, offset + 4]).unwrap();
    let first = found[0].as_ref().expect("the function has line rows");
    assert_eq!(first.file, "src/fixture.rs");
    assert!((4..=7).contains(&first.line), "{first:?}");
    // Further in, the code may be std's `black_box`, inlined: a line table names the innermost
    // source, so that is the toolchain's file, under its fixed `/rustc/<commit>/` name.
    let inner = found[1].as_ref().expect("the function has line rows");
    assert!(
        inner.file == "src/fixture.rs" && (4..=7).contains(&inner.line)
            || inner.file.starts_with("/rustc/")
                && inner.file.ends_with("library/core/src/hint.rs"),
        "{inner:?}"
    );
    // A return address just past the function's first byte reads as that byte.
    assert_eq!(
        tables.locate_return_addresses(&[offset + 1, 0]).unwrap(),
        vec![tables.locate(&[offset]).unwrap()[0].clone(), None]
    );
    // An offset no code has: the ELF header.
    assert_eq!(tables.locate(&[0x10]).unwrap(), vec![None]);
    // The same twice.
    assert_eq!(tables.locate(&[offset, offset + 4]).unwrap(), found);
    // No part of the folder it was built in is in the file, debug sections included.
    let folder = dir.0.to_str().unwrap().as_bytes();
    assert!(!contains(&elf, folder), "the build folder is in the binary");
}

#[test]
fn a_file_of_another_build_a_stripped_one_and_a_compressed_one_give_no_lines() {
    let dir = TempDir::new("refused");
    let (elf, _) = build_fixture(&dir.0);
    let id = module_id(&elf).unwrap();
    let other = ModuleId::from_bytes(&[0x5a; 20]).unwrap();
    assert_eq!(
        LineTables::parse(&elf, &other).err(),
        Some(DebugInfoError::WrongModule)
    );
    let objcopy = objcopy();
    for (args, refused) in [
        (vec!["--strip-all"], DebugInfoError::NoLineTables),
        (
            vec!["--compress-debug-sections=zlib"],
            DebugInfoError::Compressed,
        ),
    ] {
        let copy = dir.0.join("copy");
        let status = Command::new(&objcopy)
            .args(&args)
            .arg(dir.0.join("fixture"))
            .arg(&copy)
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = std::fs::read(&copy).unwrap();
        assert_eq!(module_id(&bytes).unwrap(), id, "{args:?} keeps the id");
        assert_eq!(
            LineTables::parse(&bytes, &id).err(),
            Some(refused),
            "{args:?}"
        );
    }
    assert_eq!(
        LineTables::parse(b"not an elf file at all", &id).err(),
        Some(DebugInfoError::NotElf("the magic is wrong"))
    );
}

/// Bytes in a byte order.
struct Out {
    be: bool,
    bytes: Vec<u8>,
}

impl Out {
    fn new(be: bool) -> Self {
        Self {
            be,
            bytes: Vec::new(),
        }
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.bytes.push(v);
        self
    }
    fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        let b = if self.be {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.raw(&b)
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        let b = if self.be {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.raw(&b)
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        let b = if self.be {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.raw(&b)
    }
    fn uleb(&mut self, mut v: u64) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                return self.u8(byte);
            }
            self.u8(byte | 0x80);
        }
    }
    fn sleb(&mut self, v: i64) -> &mut Self {
        let mut v = v;
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            let done = (v == 0 && byte & 0x40 == 0) || (v == -1 && byte & 0x40 != 0);
            if done {
                return self.u8(byte);
            }
            self.u8(byte | 0x80);
        }
    }
    fn str(&mut self, s: &str) -> &mut Self {
        self.raw(s.as_bytes()).u8(0)
    }
    fn at(&mut self, at: usize, v: u32) {
        let b = if self.be {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        };
        self.bytes[at..at + 4].copy_from_slice(&b);
    }
}

/// The line program's opcodes, for an address of `address_size` bytes.
struct Program<'o> {
    out: &'o mut Out,
    address_size: u8,
}

impl Program<'_> {
    fn set_address(&mut self, address: u64) -> &mut Self {
        self.out.u8(0).uleb(1 + u64::from(self.address_size)).u8(2);
        if self.address_size == 8 {
            self.out.u64(address);
        } else {
            self.out.u32(address as u32);
        }
        self
    }
    fn line(&mut self, delta: i64) -> &mut Self {
        self.out.u8(3).sleb(delta);
        self
    }
    fn pc(&mut self, delta: u64) -> &mut Self {
        self.out.u8(2).uleb(delta);
        self
    }
    fn file(&mut self, file: u64) -> &mut Self {
        self.out.u8(4).uleb(file);
        self
    }
    fn copy(&mut self) -> &mut Self {
        self.out.u8(1);
        self
    }
    fn end(&mut self) -> &mut Self {
        self.out.u8(0).uleb(1).u8(1);
        self
    }
}

/// The fixed part of a line header from `minimum_instruction_length` to the opcode lengths.
fn header_params(out: &mut Out) {
    out.u8(1).u8(1).u8(1).u8((-5i8) as u8).u8(14).u8(13);
    out.raw(&[0, 1, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1]);
}

/// A DWARF 4 unit: files `src/a.rs` (dir 1), `/abs/b.rs` and `c.rs` (dir 0). Rows: 0x1000
/// a.rs:10, 0x1010 b.rs:20, end 0x1020; a dropped sequence at 0; 0x2000 c.rs line 0, 0x2008
/// c.rs:5, end 0x2010.
fn dwarf4(out: &mut Out, address_size: u8) {
    let start = out.bytes.len();
    out.u32(0).u16(4).u32(0);
    let params = out.bytes.len();
    header_params(out);
    out.str("src").u8(0);
    out.str("a.rs").uleb(1).uleb(0).uleb(0);
    out.str("/abs/b.rs").uleb(0).uleb(0).uleb(0);
    out.str("c.rs").uleb(0).uleb(0).uleb(0);
    out.u8(0);
    let program = out.bytes.len();
    let mut p = Program { out, address_size };
    p.set_address(0x1000).line(9).copy();
    p.pc(0x10).file(2).line(10).copy();
    p.pc(0x10).end();
    p.set_address(0).copy().pc(0x100).end();
    p.set_address(0x2000).file(3).line(-1).copy();
    p.pc(8).line(5).copy();
    p.pc(8).end();
    let end = out.bytes.len();
    out.at(start, (end - start - 4) as u32);
    out.at(start + 6, (program - params) as u32);
}

/// A DWARF 5 unit: directories `/build` and `src`, files `main.rs` (dir 1) and `lib.rs`
/// (dir 0), named through `.debug_line_str` at 0 and 8. Rows: 0x3000 src/main.rs:42, 0x3004
/// lib.rs:42, end 0x3008.
fn dwarf5(out: &mut Out, address_size: u8) {
    let start = out.bytes.len();
    out.u32(0).u16(5).u8(address_size).u8(0).u32(0);
    let params = out.bytes.len();
    header_params(out);
    // Directories: one format (path as a string), two entries.
    out.u8(1)
        .uleb(1)
        .uleb(0x08)
        .uleb(2)
        .str("/build")
        .str("src");
    // Files: path as a line_strp, directory index as udata.
    out.u8(2).uleb(1).uleb(0x1f).uleb(2).uleb(0x0f).uleb(2);
    out.u32(0).uleb(1);
    out.u32(8).uleb(0);
    let program = out.bytes.len();
    let mut p = Program { out, address_size };
    p.set_address(0x3000).file(0).line(41).copy();
    p.pc(4).file(1).copy();
    p.pc(4).end();
    let end = out.bytes.len();
    out.at(start, (end - start - 4) as u32);
    out.at(start + 8, (program - params) as u32);
}

const SYNTHETIC_ID: [u8; 20] = [0x42; 20];

/// An ELF file holding a build-id note, `.debug_line` with both units and `.debug_line_str`.
fn synthetic(is_64: bool, be: bool) -> Vec<u8> {
    let address_size = if is_64 { 8 } else { 4 };
    let mut line = Out::new(be);
    dwarf4(&mut line, address_size);
    dwarf5(&mut line, address_size);
    let mut note = Out::new(be);
    note.u32(4).u32(20).u32(3).raw(b"GNU\0").raw(&SYNTHETIC_ID);
    let line_str = b"main.rs\0lib.rs\0".to_vec();
    let names = b"\0.shstrtab\0.note.gnu.build-id\0.debug_line\0.debug_line_str\0".to_vec();
    // (name offset, type, contents)
    let sections: Vec<(u32, u32, Vec<u8>)> = vec![
        (1, 3, names),
        (11, 7, note.bytes),
        (30, 1, line.bytes),
        (42, 1, line_str),
    ];
    let header_size = if is_64 { 64 } else { 52 };
    let entry = if is_64 { 64 } else { 40 };
    let mut out = Out::new(be);
    out.raw(&[
        0x7f,
        b'E',
        b'L',
        b'F',
        if is_64 { 2 } else { 1 },
        if be { 2 } else { 1 },
        1,
    ]);
    out.raw(&[0; 9]);
    let mut data = Out::new(be);
    let mut placed = Vec::new();
    for (_, _, bytes) in &sections {
        placed.push((header_size + data.bytes.len(), bytes.len()));
        data.raw(bytes);
    }
    let shoff = header_size + data.bytes.len();
    // e_type, e_machine, e_version, e_entry, e_phoff, e_shoff, e_flags, e_ehsize,
    // e_phentsize, e_phnum, e_shentsize, e_shnum, e_shstrndx.
    out.u16(2).u16(if is_64 { 62 } else { 3 }).u32(1);
    if is_64 {
        out.u64(0).u64(0).u64(shoff as u64);
    } else {
        out.u32(0).u32(0).u32(shoff as u32);
    }
    out.u32(0).u16(header_size as u16).u16(0).u16(0);
    out.u16(entry as u16).u16(sections.len() as u16 + 1).u16(1);
    assert_eq!(out.bytes.len(), header_size);
    out.raw(&data.bytes);
    out.raw(&vec![0; entry]);
    for ((name, kind, _), (offset, size)) in sections.iter().zip(&placed) {
        out.u32(*name).u32(*kind);
        if is_64 {
            out.u64(0).u64(0).u64(*offset as u64).u64(*size as u64);
            out.u32(0).u32(0).u64(1).u64(0);
        } else {
            out.u32(0).u32(0).u32(*offset as u32).u32(*size as u32);
            out.u32(0).u32(0).u32(1).u32(0);
        }
    }
    out.bytes
}

fn at(file: &str, line: u32) -> Option<SourceLocation> {
    Some(SourceLocation {
        file: file.into(),
        line,
    })
}

#[test]
fn rows_read_back_exactly_on_dwarf_4_and_5_in_every_class_and_byte_order() {
    let id = ModuleId::from_bytes(&SYNTHETIC_ID).unwrap();
    for (is_64, be) in [(true, false), (false, false), (true, true), (false, true)] {
        let elf = synthetic(is_64, be);
        assert_eq!(module_id(&elf).unwrap(), id);
        let tables = LineTables::parse(&elf, &id).unwrap();
        let asked = [
            0xfff, 0x1000, 0x100f, 0x1010, 0x101f, 0x1020, 0x50, 0x2000, 0x2008, 0x200f, 0x2010,
            0x3000, 0x3004, 0x3007, 0x3008,
        ];
        let want = vec![
            None,
            at("src/a.rs", 10),
            at("src/a.rs", 10),
            at("/abs/b.rs", 20),
            at("/abs/b.rs", 20),
            // The end of a sequence is not in it.
            None,
            // Code the linker dropped, at address 0.
            None,
            // Line 0: the compiler's own code.
            None,
            at("c.rs", 5),
            at("c.rs", 5),
            None,
            at("src/main.rs", 42),
            // Directory 0 is the compilation directory: the path stays relative.
            at("lib.rs", 42),
            at("lib.rs", 42),
            None,
        ];
        assert_eq!(
            tables.locate(&asked).unwrap(),
            want,
            "64-bit {is_64}, big-endian {be}"
        );
        // A return address is looked up one byte before.
        assert_eq!(
            tables
                .locate_return_addresses(&[0x1010, 0x1020, 0x1000])
                .unwrap(),
            vec![at("src/a.rs", 10), at("/abs/b.rs", 20), None]
        );
        assert_eq!(tables.locate(&[]).unwrap(), Vec::new());
    }
}

/// A small seeded generator (xorshift64*), so the damage is the same every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// One damaged copy: a truncation, flipped bytes, or an overwritten header or section-header
/// field.
fn damage(rng: &mut Rng, elf: &[u8]) -> Vec<u8> {
    let mut bytes = elf.to_vec();
    match rng.below(4) {
        0 => bytes.truncate(rng.below(bytes.len())),
        1 => {
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(bytes.len());
                bytes[at] ^= 1 << rng.below(8);
            }
        }
        2 => {
            let at = rng.below(64.min(bytes.len()));
            let len = (bytes.len() - at).min(8);
            let value = rng.next().to_le_bytes();
            bytes[at..at + len].copy_from_slice(&value[..len]);
        }
        _ => {
            let at = rng.below(bytes.len());
            let len = (bytes.len() - at).min(1 + rng.below(8));
            let value = [0xff, 0, 0x7f, 0x80][rng.below(4)];
            bytes[at..at + len].fill(value);
        }
    }
    bytes
}

fn never_panics(elf: &[u8], id: &ModuleId, rounds: usize, seed: u64, asked: &[u64]) {
    let mut rng = Rng(seed);
    for round in 0..rounds {
        let bytes = damage(&mut rng, elf);
        let outcome = std::panic::catch_unwind(|| {
            let _ = module_id(&bytes);
            if let Ok(tables) = LineTables::parse(&bytes, id) {
                let _ = tables.locate(asked);
            }
        });
        assert!(outcome.is_ok(), "round {round} of seed {seed:#x} panicked");
    }
}

#[test]
fn damaged_files_never_panic_the_reader() {
    let id = ModuleId::from_bytes(&SYNTHETIC_ID).unwrap();
    for (i, (is_64, be)) in [(true, false), (false, true)].into_iter().enumerate() {
        let elf = synthetic(is_64, be);
        never_panics(
            &elf,
            &id,
            5_000,
            0x7e1e_2000 + i as u64,
            &[0x1004, 0x2008, 0x3004],
        );
    }
    // The real thing, fewer rounds: every round walks its whole line table.
    let dir = TempDir::new("damage");
    let (elf, offset) = build_fixture(&dir.0);
    let id = module_id(&elf).unwrap();
    never_panics(&elf, &id, 300, 0x7e1e_2001, &[offset]);
}
