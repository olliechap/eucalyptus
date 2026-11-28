//! PKG-15: the mappings a shipping plan hands rustc and C compilers keep the build machine's
//! folders out of the output, checked on fixtures compiled the way the plan builds them.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_build::{BuildPaths, MSVC_C_COMPILER};

/// A fresh folder standing in for a workspace inside a person's home.
fn workspace(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join(format!("euc_build_remap_{name}_{}", std::process::id()))
        .join("home")
        .join("ana")
        .join("game");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

fn paths(workspace: &Path) -> BuildPaths {
    BuildPaths {
        home: workspace.parent().map(Path::to_path_buf),
        workspace: Some(workspace.to_path_buf()),
        ..BuildPaths::default()
    }
}

fn holds(bytes: &[u8], folder: &Path) -> bool {
    let needle = folder.to_str().unwrap().as_bytes();
    bytes.windows(needle.len()).any(|w| w == needle)
}

/// A panic location is an absolute source path in `.rodata`; remapped, it names `/build`.
#[test]
fn a_rust_fixture_built_with_the_remap_names_no_folder() {
    let dir = workspace("rust");
    let source = dir.join("src/main.rs");
    std::fs::write(
        &source,
        "fn main() { let v: Vec<u8> = Vec::new(); println!(\"{}\", v[std::env::args().count()]); }\n",
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let build = |name: &str, flags: &[String]| {
        let out = dir.join(name);
        let status = Command::new(&rustc)
            .args(["--edition", "2021", "-O"])
            .args(flags)
            .arg(&source)
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::read(out).unwrap()
    };
    let plain = build("plain", &[]);
    assert!(holds(&plain, &dir), "the fixture would show a leak");
    let remapped = build("remapped", &paths(&dir).remap_flags());
    assert!(!holds(&remapped, &dir));
    assert!(!holds(&remapped, dir.parent().unwrap()));
    assert!(holds(&remapped, Path::new("/build/src/main.rs")));
}

/// `__FILE__` in C code built by a build script; remapped by the plan's C flags.
#[test]
fn a_c_fixture_built_with_the_prefix_map_names_no_folder() {
    let dir = workspace("c");
    let source = dir.join("src/codec.c");
    std::fs::write(
        &source,
        "const char *where_am_i(void) { return __FILE__; }\n",
    )
    .unwrap();
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    let build = |name: &str, flags: &[String]| {
        let out = dir.join(name);
        let status = Command::new(&cc)
            .args(["-c", "-O2"])
            .args(flags)
            .arg(&source)
            .arg("-o")
            .arg(&out)
            .status()
            .expect("a C compiler (the libopus build needs one too)");
        assert!(status.success());
        std::fs::read(out).unwrap()
    };
    let plain = build("plain.o", &[]);
    assert!(holds(&plain, &dir), "the fixture would show a leak");
    let mapped = build("mapped.o", &paths(&dir).c_flags());
    assert!(!holds(&mapped, &dir));
    assert!(holds(&mapped, Path::new("/build/src/codec.c")));
}

/// PKG-23: an MSVC target's C code, built with `clang-cl` and the plan's MSVC flags, names no
/// folder in `__FILE__` or in its CodeView debug info; without them it does. It cross-compiles
/// a COFF object for `x86_64-pc-windows-msvc`, which needs no Windows headers or linker, so it
/// runs wherever `clang-cl` is installed. Linking a whole Windows shipping client is a Windows
/// runner's (VER-20).
#[test]
fn an_msvc_c_fixture_built_by_clang_cl_with_the_prefix_map_names_no_folder() {
    // `clang-cl`, or Clang's own driver in its MSVC mode, which is the same compiler.
    let runs = |program: &str, args: &[&str]| {
        Command::new(program)
            .args(args)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
    };
    let (clang_cl, mode): (&str, &[&str]) = if runs(MSVC_C_COMPILER, &[]) {
        (MSVC_C_COMPILER, &[])
    } else if runs("clang", &["--driver-mode=cl"]) {
        ("clang", &["--driver-mode=cl"])
    } else {
        // A Windows shipping build needs it; a machine without it cannot make one, and the
        // plan's flags are checked by `profile.rs`'s tests.
        eprintln!("skipped: neither clang-cl nor clang is on PATH");
        return;
    };
    let dir = workspace("msvc");
    let source = dir.join("src/codec.c");
    std::fs::write(
        &source,
        "const char *where_am_i(void) { return __FILE__; }\n",
    )
    .unwrap();
    // The object goes outside the workspace, as a build script's goes to `OUT_DIR` in the
    // target folder: CodeView names the object file itself, and the linker keeps that in the
    // PDB, which is published to the symbol store, not shipped.
    let objects = dir.parent().unwrap().parent().unwrap().join("target");
    std::fs::create_dir_all(&objects).unwrap();
    let build = |name: &str, flags: &[String]| {
        let out = objects.join(name);
        let output = Command::new(clang_cl)
            .args(mode)
            .args(["--target=x86_64-pc-windows-msvc", "/c", "/O2", "/Z7"])
            .args(flags)
            .arg(&source)
            .arg(format!("/Fo{}", out.display()))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::read(out).unwrap()
    };
    let plain = build("plain.obj", &[]);
    assert!(holds(&plain, &dir), "the fixture would show a leak");
    let mapped = build("mapped.obj", &paths(&dir).msvc_c_flags());
    assert!(!holds(&mapped, &dir));
    assert!(!holds(&mapped, dir.parent().unwrap()));
    assert!(holds(&mapped, Path::new("/build/src/codec.c")));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap().parent().unwrap());
}
