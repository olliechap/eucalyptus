//! BUILD-10 tests: the pieces on their own, and snapshot and restore against real Cargo builds
//! of a small fixture workspace with a git dependency standing in for a third-party crate.

use super::*;
use std::process::Command;
use std::time::Duration;

#[test]
fn unit_hashes_are_read_from_target_names() {
    assert_eq!(
        unit_hash("euc_build-6c2c519d82cf3e6d"),
        Some("6c2c519d82cf3e6d")
    );
    assert_eq!(
        unit_hash("libeuc_build-6c2c519d82cf3e6d.rlib"),
        Some("6c2c519d82cf3e6d")
    );
    assert_eq!(
        unit_hash("serde-json-0123456789abcdef.d"),
        Some("0123456789abcdef")
    );
    assert_eq!(unit_hash("xtask"), None);
    assert_eq!(unit_hash("libfoo-0123456789ABCDEF.rlib"), None);
    assert_eq!(unit_hash("foo-0123456789abcdef0"), None);
    assert_eq!(
        unit_package("my-crate-0123456789abcdef"),
        Some(("my-crate", "0123456789abcdef"))
    );
}

#[test]
fn uplifted_copies_and_incremental_state_are_not_stored() {
    assert_eq!(classify("xtask"), Kind::Skip);
    assert_eq!(classify("libeuc_build.rlib"), Kind::Skip);
    assert_eq!(classify("incremental/x-1/s"), Kind::Skip);
    assert_eq!(classify("examples/demo"), Kind::Skip);
    assert_eq!(
        classify("examples/demo-0123456789abcdef"),
        Kind::Unit("0123456789abcdef")
    );
    assert_eq!(
        classify(".fingerprint/a-0123456789abcdef/lib-a.json"),
        Kind::Unit("0123456789abcdef")
    );
    assert_eq!(
        classify("build/a-0123456789abcdef/out/gen.rs"),
        Kind::Unit("0123456789abcdef")
    );
    assert_eq!(
        classify("deps/liba-0123456789abcdef.rmeta"),
        Kind::Unit("0123456789abcdef")
    );
    assert_eq!(classify("deps/odd"), Kind::Other);
}

#[test]
fn dep_info_paths_read_escaped_spaces() {
    let text = "/t/deps/a-0123456789abcdef.rmeta: /w/src/lib.rs /w/my\\ dir/x.rs\n\n/w/src/lib.rs:\n# env-dep:X=1\n";
    assert_eq!(
        dep_info_paths(text),
        [
            PathBuf::from("/t/deps/a-0123456789abcdef.rmeta"),
            PathBuf::from("/w/src/lib.rs"),
            PathBuf::from("/w/my dir/x.rs"),
            PathBuf::from("/w/src/lib.rs"),
        ]
    );
}

#[test]
fn sccache_lines_point_at_the_cache_folder() {
    let env = sccache_env(Path::new("/c/euc cache"), 12);
    assert_eq!(
        env,
        "export RUSTC_WRAPPER=sccache\nexport SCCACHE_DIR='/c/euc cache/sccache'\nexport SCCACHE_CACHE_SIZE=12G\n"
    );
}

/// A fake snapshot folder of `bytes` bytes, last used `age` seconds ago.
fn fake_snapshot(cache: &Path, key: &str, bytes: usize, used: u64) -> PathBuf {
    let dir = cache.join("snapshots").join(key);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.json"), "{}").unwrap();
    std::fs::write(dir.join("lock"), key).unwrap();
    std::fs::write(dir.join("last_used"), used.to_string()).unwrap();
    std::fs::write(dir.join("pack-0.bin"), vec![0u8; bytes]).unwrap();
    dir
}

#[test]
fn prune_keeps_the_most_recently_used_within_both_limits_and_skips_a_held_one() {
    let scratch = euc_verify_harness::scratch_dir("cache_prune");
    let cache = scratch.path();
    for (key, used) in [("a", 100), ("b", 200), ("c", 300), ("d", 400)] {
        fake_snapshot(cache, key, 1000, used);
    }
    std::fs::create_dir_all(cache.join("snapshots/.trash-x")).unwrap();
    let removed = prune(
        cache,
        Limits {
            keep: 3,
            max_bytes: 1 << 30,
        },
    )
    .unwrap();
    assert_eq!(removed, ["a"]);
    assert!(!cache.join("snapshots/.trash-x").exists());
    // A size limit of about two snapshots, with the oldest held by a reader: it stays.
    let held = File::open(cache.join("snapshots/b/lock")).unwrap();
    held.lock_shared().unwrap();
    let removed = prune(
        cache,
        Limits {
            keep: 10,
            max_bytes: 2100,
        },
    )
    .unwrap();
    assert!(removed.is_empty(), "{removed:?}");
    drop(held);
    // A child process another test forks in this process can hold a copy of the lock's file
    // until it execs, so the release may take a moment to be seen.
    let mut removed = Vec::new();
    for _ in 0..100 {
        removed = prune(
            cache,
            Limits {
                keep: 10,
                max_bytes: 2100,
            },
        )
        .unwrap();
        if !removed.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(removed, ["b"]);
    let left: Vec<String> = list(cache).into_iter().map(|s| s.key).collect();
    assert_eq!(left, ["d", "c"]);
}

// The fixture: a workspace with one member, `app`, which uses `gitdep` from a local git
// repository. Cargo judges `gitdep` as it judges a crates.io crate.

struct Fixture {
    _scratch: euc_verify_harness::ScratchDir,
    root: PathBuf,
    home: PathBuf,
    cache: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Sets every file under `dir` (but `.git` and `target`) a minute into the past, so the
/// fixture's sources are older than any build on any file system's time resolution.
fn age_files(dir: &Path) {
    let past = SystemTime::now() - Duration::from_secs(60);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap().flatten() {
            let name = entry.file_name();
            if name == ".git" || name == "target" {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                stack.push(entry.path());
            } else {
                File::options()
                    .write(true)
                    .open(entry.path())
                    .unwrap()
                    .set_modified(past)
                    .unwrap();
            }
        }
    }
}

impl Fixture {
    fn new() -> Self {
        let scratch = euc_verify_harness::scratch_dir("cache_fixture");
        let base = scratch.path().canonicalize().unwrap();
        let (root, dep, home, cache) = (
            base.join("ws"),
            base.join("gitdep"),
            base.join("home"),
            base.join("cache"),
        );
        write(
            &dep.join("Cargo.toml"),
            "[package]\nname = \"gitdep\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        write(
            &dep.join("src/lib.rs"),
            "pub fn word() -> &'static str { \"warm\" }\n",
        );
        git(&dep, &["init", "-q"]);
        git(&dep, &["add", "."]);
        git(&dep, &["commit", "-q", "-m", "fixture"]);
        let toolchain = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../rust-toolchain.toml"),
        )
        .unwrap();
        write(&root.join("rust-toolchain.toml"), &toolchain);
        write(&root.join(".gitignore"), "/target\n");
        write(
            &root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"app\"]\nresolver = \"2\"\n",
        );
        write(
            &root.join("app/Cargo.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\ngitdep = {{ git = \"{}\" }}\n",
                url(&dep)
            ),
        );
        write(
            &root.join("app/src/main.rs"),
            "fn main() { println!(\"{} one\", gitdep::word()); }\n",
        );
        git(&root, &["init", "-q"]);
        let fixture = Self {
            _scratch: scratch,
            root,
            home,
            cache,
        };
        fixture.cargo(&fixture.root, &["generate-lockfile"]);
        age_files(&fixture.root);
        fixture
    }

    /// Runs Cargo in `dir` with the fixture's home and `dir/target`; returns stderr.
    fn cargo(&self, dir: &Path, args: &[&str]) -> String {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let out = Command::new(cargo)
            .args(args)
            .current_dir(dir)
            .env("CARGO_HOME", &self.home)
            .env("CARGO_TARGET_DIR", dir.join("target"))
            .env_remove("RUSTC_WRAPPER")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "cargo {args:?}: {stderr}");
        stderr
    }

    fn ctx(&self, dir: &Path) -> Ctx {
        let target = dir.join("target");
        Ctx {
            workspace: dir.to_path_buf(),
            target: target.clone(),
            cache: self.cache.clone(),
            limits: Limits {
                keep: 3,
                max_bytes: 1 << 30,
            },
            key_text: "fixture key\n".into(),
            tree: SourceTree::of(dir),
            path_packages: BTreeMap::from([("app".into(), dir.join("app"))]),
            allowed_roots: vec![target, self.home.clone(), sysroot(dir).unwrap()],
            threads: 2,
        }
    }

    fn run_app(&self, dir: &Path) -> String {
        let out = Command::new(dir.join("target/debug/app")).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

fn url(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

fn compiled(stderr: &str, name: &str) -> bool {
    stderr
        .lines()
        .any(|l| l.trim_start().starts_with(&format!("Compiling {name} ")))
}

fn fresh(stderr: &str, name: &str) -> bool {
    stderr
        .lines()
        .any(|l| l.trim_start().starts_with(&format!("Fresh {name} ")))
}

#[test]
fn restore_never_gives_a_stale_workspace_crate() {
    let f = Fixture::new();
    let ws = f.root.clone();
    let first = f.cargo(&ws, &["build", "-v"]);
    assert!(
        compiled(&first, "app") && compiled(&first, "gitdep"),
        "{first}"
    );
    assert_eq!(f.run_app(&ws), "warm one");

    let ctx = f.ctx(&ws);
    let saved = snapshot(&ctx).unwrap();
    assert!(saved.installed);
    assert!(saved.workspace_units >= 1, "{saved:?}");
    assert_eq!(
        saved.kept_workspace_units, saved.workspace_units,
        "{saved:?}"
    );

    // 1. Same folder, same tree: everything comes back and Cargo compiles nothing.
    std::fs::remove_dir_all(&ctx.target).unwrap();
    let hit = restore(&ctx, false).unwrap();
    assert!(
        matches!(&hit, Restored::Hit { workspace: Ok(n), .. } if *n >= 1),
        "{hit:?}"
    );
    let again = f.cargo(&ws, &["build", "-v"]);
    assert!(!again.contains("Compiling"), "{again}");
    assert!(fresh(&again, "app") && fresh(&again, "gitdep"), "{again}");
    assert_eq!(f.run_app(&ws), "warm one");

    // A full target folder is refused, and --replace replaces it.
    let err = restore(&f.ctx(&ws), false).unwrap_err();
    assert!(err.contains("not empty"), "{err}");
    assert!(matches!(
        restore(&f.ctx(&ws), true).unwrap(),
        Restored::Hit { .. }
    ));

    // 2. The source changed: the workspace crate is left out and built again; the git
    //    dependency is still restored.
    write(
        &ws.join("app/src/main.rs"),
        "fn main() { println!(\"{} two\", gitdep::word()); }\n",
    );
    age_files(&ws);
    std::fs::remove_dir_all(&ctx.target).unwrap();
    let hit = restore(&f.ctx(&ws), false).unwrap();
    assert!(
        matches!(
            &hit,
            Restored::Hit {
                workspace: Err("another source tree"),
                ..
            }
        ),
        "{hit:?}"
    );
    let changed = f.cargo(&ws, &["build", "-v"]);
    assert!(
        compiled(&changed, "app") && fresh(&changed, "gitdep"),
        "{changed}"
    );
    assert_eq!(f.run_app(&ws), "warm two");

    // 3. Another checkout folder of the same tree: its workspace crates carry this folder's
    //    paths, so they are left out too.
    write(
        &ws.join("app/src/main.rs"),
        "fn main() { println!(\"{} one\", gitdep::word()); }\n",
    );
    age_files(&ws);
    let other = ws.with_file_name("ws2");
    copy_tree(&ws, &other);
    let hit = restore(&f.ctx(&other), false).unwrap();
    assert!(
        matches!(
            &hit,
            Restored::Hit {
                workspace: Err("another checkout folder"),
                ..
            }
        ),
        "{hit:?}"
    );
    let moved = f.cargo(&other, &["build", "-v"]);
    assert!(
        compiled(&moved, "app") && fresh(&moved, "gitdep"),
        "{moved}"
    );
    assert_eq!(f.run_app(&other), "warm one");
    let marker = std::fs::read_to_string(other.join("target").join(target_guard::MARKER)).unwrap();
    assert_eq!(marker.trim(), other.to_string_lossy());

    // 4. A target folder another checkout marked is refused for a snapshot.
    let err = snapshot(&f.ctx(&ws).with_target(other.join("target"))).unwrap_err();
    assert!(err.contains("NETC-27"), "{err}");

    // 5. A source file touched after the build, same content: the units are not current, so
    //    the snapshot keeps none of them even for this very tree.
    std::fs::remove_dir_all(&ctx.target).unwrap();
    f.cargo(&ws, &["build"]);
    let main = ws.join("app/src/main.rs");
    File::options()
        .write(true)
        .open(&main)
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(5))
        .unwrap();
    let saved = snapshot(&f.ctx(&ws)).unwrap();
    assert_eq!(saved.kept_workspace_units, 0, "{saved:?}");
    age_files(&ws);
    std::fs::remove_dir_all(&ctx.target).unwrap();
    restore(&f.ctx(&ws), false).unwrap();
    let rebuilt = f.cargo(&ws, &["build", "-v"]);
    assert!(
        compiled(&rebuilt, "app") && fresh(&rebuilt, "gitdep"),
        "{rebuilt}"
    );

    // 6. Another key misses, naming the line that differs.
    let mut other_key = f.ctx(&ws);
    other_key.key_text = "fixture key 2\n".into();
    match restore(&other_key, true).unwrap() {
        Restored::Miss {
            nearest: Some((_, ours, theirs)),
            ..
        } => {
            assert_eq!(ours, ["fixture key 2"]);
            assert_eq!(theirs, ["fixture key"]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_crate_that_reads_an_ignored_file_is_never_kept() {
    let f = Fixture::new();
    let ws = f.root.clone();
    // The tree's hash leaves out what git ignores, so a unit that reads such a file cannot be
    // shown to match.
    write(&ws.join(".gitignore"), "/target\n/app/local.txt\n");
    write(&ws.join("app/local.txt"), "local");
    write(
        &ws.join("app/src/main.rs"),
        "fn main() { println!(\"{} {}\", gitdep::word(), include_str!(\"../local.txt\")); }\n",
    );
    age_files(&ws);
    f.cargo(&ws, &["build"]);
    let saved = snapshot(&f.ctx(&ws)).unwrap();
    assert!(saved.workspace_units >= 1);
    assert_eq!(saved.kept_workspace_units, 0, "{saved:?}");
    write(&ws.join("app/local.txt"), "edited");
    age_files(&ws);
    std::fs::remove_dir_all(ws.join("target")).unwrap();
    restore(&f.ctx(&ws), false).unwrap();
    let built = f.cargo(&ws, &["build", "-v"]);
    assert!(
        compiled(&built, "app") && fresh(&built, "gitdep"),
        "{built}"
    );
    assert_eq!(f.run_app(&ws), "warm edited");
}

#[test]
fn two_restores_into_one_target_folder_do_not_both_win() {
    let f = Fixture::new();
    let ws = f.root.clone();
    f.cargo(&ws, &["build"]);
    snapshot(&f.ctx(&ws)).unwrap();
    std::fs::remove_dir_all(ws.join("target")).unwrap();
    let results: Vec<Result<Restored, String>> = std::thread::scope(|s| {
        let a = s.spawn(|| restore(&f.ctx(&ws), false));
        let b = s.spawn(|| restore(&f.ctx(&ws), false));
        vec![a.join().unwrap(), b.join().unwrap()]
    });
    assert_eq!(
        results.iter().filter(|r| r.is_ok()).count(),
        1,
        "{results:?}"
    );
    // No restore folder is left beside the target.
    let leftovers: Vec<_> = std::fs::read_dir(&ws)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".target-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
    let built = f.cargo(&ws, &["build", "-v"]);
    assert!(!built.contains("Compiling"), "{built}");
}

impl Ctx {
    fn with_target(mut self, target: PathBuf) -> Self {
        self.target = target;
        self
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        if entry.file_name() == "target" {
            continue;
        }
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else {
            std::fs::copy(entry.path(), &dest).unwrap();
            let time = entry.metadata().unwrap().modified().unwrap();
            File::options()
                .write(true)
                .open(&dest)
                .unwrap()
                .set_modified(time)
                .unwrap();
        }
    }
}
