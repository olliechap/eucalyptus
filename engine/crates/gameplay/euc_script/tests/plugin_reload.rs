//! The full-swap hot reload on a real plugin library: the fixture game crate is built three
//! times (`EUC_FIXTURE_VERSION` 1, 2 and `panic`) next to the example host, in one cargo
//! command each so host and plugin share one build of every dependency, then the host loads
//! version 1, swaps to 2, migrating the reflected `Lap` whose fields 2 renames, adds and
//! removes (SCRIPT-16), and is refused 3. A fourth build (`late-panic`) registers and then
//! panics; the host loads it first and must be left with none of its code, and with the library
//! unloaded. When a panic unwinds out of that load instead, or a host is dropped before its
//! world, the library must stay mapped and the world keep running (SCRIPT-14).

use std::path::{Path, PathBuf};
use std::process::Command;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn target() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace().join("target"))
        .join("debug")
}

/// Held while the fixture library is built and copied out: another test program builds it into
/// the same folder as another version, and `xtask test-jobs` runs both at once (BUILD-51).
fn fixture_lock() -> std::fs::File {
    let lock = std::fs::File::create(target().join("script_fixture_plugin.lock")).unwrap();
    lock.lock().unwrap();
    lock
}

/// Builds the example host and the fixture as `version`, and copies the library out.
fn build(version: &str, out: &Path) {
    let _lock = fixture_lock();
    let status = Command::new(env!("CARGO"))
        .current_dir(workspace())
        .args([
            "build",
            "-q",
            "-p",
            "euc_script",
            "-p",
            "script_fixture_plugin",
        ])
        .args(["--lib", "--example", "plugin_host"])
        .env("EUC_FIXTURE_VERSION", version)
        .status()
        .expect("cargo");
    assert!(status.success(), "building the fixture as {version} failed");
    let name = format!(
        "{}script_fixture_plugin{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    std::fs::copy(target().join(name), out).unwrap();
}

/// Both tests build the fixture into one target directory under different versions, so they
/// take turns.
static BUILDS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn host_exe() -> PathBuf {
    target()
        .join("examples")
        .join(format!("plugin_host{}", std::env::consts::EXE_SUFFIX))
}

/// Checks a `<library> mapped <answer>` line printed after an explicit unload. On Linux the
/// library must be gone (`dlopen` with `RTLD_NOLOAD`); without that check a loader that kept it
/// mapped would let the test pass however the host behaved. Where the loader may keep it
/// mapped (macOS keeps any image with thread-local variables) or the platform cannot say, the
/// check is skipped and the reason printed.
fn assert_unloaded(line: &str, what: &str) {
    match line.rsplit(' ').next() {
        Some("false") => {}
        Some("true") if cfg!(target_os = "linux") => {
            panic!("{what} is still mapped after it was unloaded: {line}")
        }
        Some("true") => eprintln!(
            "skipped: the loader keeps {what} mapped on this platform (it pins images with \
             thread-local variables), so its unload is not checked"
        ),
        _ => eprintln!("skipped: this platform cannot say whether {what} is mapped"),
    }
}

#[test]
fn a_first_load_that_registers_then_panics_leaves_no_code_behind() {
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_first_load_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let suffix = std::env::consts::DLL_SUFFIX;
    let libs: Vec<PathBuf> = ["late-panic", "1"]
        .iter()
        .map(|v| {
            let out = dir.join(format!("fixture_{v}{suffix}"));
            build(v, &out);
            out
        })
        .collect();
    let output = Command::new(host_exe())
        .arg("--first-load")
        .args(&libs)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    // Without the fix the host calls into the unloaded library and dies here.
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("late refused: "), "{}", lines[0]);
    assert!(lines[0].contains("register panicked"), "{}", lines[0]);
    assert!(lines[1].starts_with("late mapped "), "{}", lines[1]);
    assert_unloaded(lines[1], "the refused late library");
    assert_eq!(lines[2], "running false");
    assert_eq!(
        lines[3], "systems []",
        "the refused library's system is gone"
    );
    assert_eq!(lines[4], "components []", "and so is its component codec");
    assert_eq!(
        lines[5], "entities 1 kept=true",
        "the world's own entity is restored and the fixture's system seeded none"
    );
    assert_eq!(lines[6], "scores []");
    assert_eq!(
        lines[7], "load fixture v1",
        "the world takes a good library"
    );
    assert_eq!(lines[8], "scores 3,3,3");
    assert_eq!(lines[9], "dropped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unwinding_load_and_a_dropped_host_leak_the_library_and_the_world_runs() {
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_unwind_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let suffix = std::env::consts::DLL_SUFFIX;
    let libs: Vec<PathBuf> = ["late-panic", "1"]
        .iter()
        .map(|v| {
            let out = dir.join(format!("fixture_{v}{suffix}"));
            build(v, &out);
            out
        })
        .collect();
    let output = Command::new(host_exe())
        .arg("--setup-panics")
        .args(&libs)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    // If the unwind or the host's drop unloaded a library, the host calls into it and dies.
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "load unwound true");
    assert_eq!(lines[1], "running false");
    if !lines[2].ends_with("unknown") {
        assert_eq!(
            lines[2], "late mapped true",
            "the unwind leaked the library"
        );
    }
    assert_eq!(
        lines[3], "systems [fixture.play]",
        "the library's system is still in the caller's world"
    );
    assert_eq!(lines[4], "scores 3,3,3", "and it runs");
    if !lines[5].ends_with("unknown") {
        assert_eq!(lines[5], "v1 mapped true", "the dropped host leaked v1");
    }
    assert_eq!(lines[6], "scores 3,3,3", "the world outlives its host");
    assert_eq!(lines[7], "dropped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn full_swap_keeps_state_and_refuses_a_bad_library() {
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_reload_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let suffix = std::env::consts::DLL_SUFFIX;
    let libs: Vec<PathBuf> = ["1", "2", "panic"]
        .iter()
        .map(|v| {
            let out = dir.join(format!("fixture_{v}{suffix}"));
            build(v, &out);
            out
        })
        .collect();
    let output = Command::new(host_exe()).args(&libs).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "load fixture v1");
    assert_eq!(
        lines[1], "scores 3,3,3",
        "v1 seeds three scores and adds 1 a tick"
    );
    assert_eq!(
        lines[2], "laps count=1 label=lap,count=2 label=lap,count=3 label=lap",
        "v1 seeds a reflected Lap on each entity"
    );
    assert!(
        lines[3].starts_with("swap v2 restored=2 dropped=Spin entities=3 "),
        "{}",
        lines[3]
    );
    // SCRIPT-16: the library build changed `Lap`'s fields, and the swap migrated it.
    assert_eq!(
        lines[4],
        "migrated script_fixture_plugin::Lap renamed=count>laps added=best reset= removed=label \
         lossy=true",
        "the report names the rename, the defaulted field and the declared removal"
    );
    assert_eq!(
        lines[5], "laps laps=1 best=0,laps=2 best=0,laps=3 best=0",
        "each count moved to laps, best took its default and label is gone"
    );
    assert_eq!(lines[6], "scores 13,13,13", "state kept, v2 adds 10");
    assert!(lines[7].starts_with("bad refused: "), "{}", lines[7]);
    assert!(lines[7].contains("register panicked"), "{}", lines[7]);
    assert_eq!(lines[8], "running fixture v2");
    assert_eq!(
        lines[9], "scores 23,23,23",
        "v2 still runs after the refused swap"
    );
    assert_eq!(lines[10], "unloaded true");
    // The timing row: recorded, not a gate on a shared machine.
    let swap_us: u64 = lines[3]
        .rsplit("swap_us=")
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap();
    eprintln!("full swap: {swap_us} us (target under 2 s)");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn names_taken_from_a_library_plugins_world_outlive_the_library() {
    // SCRIPT-15: the world keeps its own copies of the names a library registers, so a name
    // taken from it is still readable once the library is unloaded.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_names_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join(format!("fixture_1{}", std::env::consts::DLL_SUFFIX));
    build("1", &lib);
    let output = Command::new(host_exe())
        .arg("--names")
        .arg(&lib)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("v1 mapped "), "{}", lines[0]);
    assert_unloaded(lines[0], "the unloaded v1 library");
    assert_eq!(lines[1], "system fixture.play timed fixture.play");
    assert!(
        lines[2].starts_with("components [") && lines[2].contains("Score,Spin"),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "reflected [script_fixture_plugin::Lap]");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn type_info_and_access_taken_from_a_library_plugins_world_outlive_the_library() {
    // SCRIPT-17: the world keeps its own copies of a library's type info (nested types and
    // all) and of its systems' access names, so ones taken from it are still readable once the
    // library is unloaded, and again after it is loaded and unloaded once more.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_type_info_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join(format!("fixture_1{}", std::env::consts::DLL_SUFFIX));
    build("1", &lib);
    let output = Command::new(host_exe())
        .arg("--type-info")
        .arg(&lib)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[0].starts_with("v1 mapped "), "{}", lines[0]);
    assert_unloaded(lines[0], "the unloaded v1 library");
    let ty = "type script_fixture_plugin::Lap Struct v1 [count:i64=i64,label:String=String]";
    let nested = "nested String Primitive v1 []";
    let access = "access fixture.play reads [script_fixture_plugin::Lap] writes [Score,Spin]";
    assert_eq!(lines[1], format!("unloaded {ty}"));
    assert_eq!(lines[2], format!("unloaded {nested}"));
    assert_eq!(lines[3], format!("unloaded {access}"));
    assert_eq!(lines[4], format!("reloaded {}", &ty["type ".len()..]));
    // SCRIPT-23: the second load registers through the host's interners, so it is handed
    // the first load's copy rather than making its own.
    assert_eq!(lines[5], "reloaded same copy true");
    assert_unloaded(lines[6], "the v1 library unloaded again");
    assert_eq!(lines[7], format!("unloaded again {ty}"));
    assert_eq!(lines[8], format!("unloaded again {nested}"));
    assert_eq!(lines[9], format!("unloaded again {access}"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn each_reload_leaks_only_the_copies_of_one_load() {
    // SCRIPT-17 (review S1) measured that every load of a library made, and leaked, one more
    // copy of what the plugin registers, because the copies' sets were the library's own
    // statics. SCRIPT-23: the library registers through the interners the host's `World::new`
    // stored in the world, so after the first load no reload makes a new copy.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("euc_plugin_leak_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lib = dir.join(format!("fixture_1{}", std::env::consts::DLL_SUFFIX));
    build("1", &lib);
    let output = Command::new(host_exe())
        .args(["--leak", "200"])
        .arg(&lib)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{text}");
    let line = text.lines().next().unwrap();
    let copies: usize = line
        .strip_prefix("copies ")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{line}"));
    // The fixture registers one reflected struct with two fields, three components and one
    // system: a few hundred bytes, the same every load.
    assert!((100..4_096).contains(&copies), "{line}");
    let grown: usize = line
        .split("new copies ")
        .nth(1)
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{line}"));
    assert_eq!(
        grown, 0,
        "a reload made copies the first load had made: {line}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Builds `versions` into a fresh folder and runs the example host with `flag` on them.
fn run_host(tag: &str, flag: &str, versions: &[&str]) -> (Vec<String>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("euc_plugin_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let suffix = std::env::consts::DLL_SUFFIX;
    let libs: Vec<PathBuf> = versions
        .iter()
        .map(|v| {
            let out = dir.join(format!("fixture_{v}{suffix}"));
            build(v, &out);
            out
        })
        .collect();
    let output = Command::new(host_exe())
        .arg(flag)
        .args(&libs)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    // Had the host unmapped a pinned library, nothing here would call into it, but a later
    // run of the hook would; the exit status still says the host itself finished.
    assert!(
        output.status.success(),
        "{:?}\n{text}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    (text.lines().map(str::to_string).collect(), dir)
}

#[test]
fn a_plugin_whose_hook_is_pinned_is_refused_an_unload_and_a_swap_until_the_pin_drops() {
    // SCRIPT-31: a hook held outside the world pins its code, and the host keeps the plugin.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let (lines, dir) = run_host("pins", "--pins", &["pin", "1"]);
    assert_eq!(lines[0], "load fixture v0");
    if cfg!(target_os = "linux") {
        // The library's span holds the pinned function, and not the host's code. It also holds
        // the SCRIPT-32 pins on the plugin's own type, through an engine trait's provided
        // method and by type: the address of code compiled in the plugin, not in the engine
        // crates the host links (`reviews/p4m-script32-plan-ruling.md` R3).
        assert_eq!(
            lines[1],
            "pins in image [`fixture::Doors` keyframe hook,`fixture::Hook` pinned by its type,\
             `fixture::Hook` trait object] host code inside false"
        );
    }
    assert!(lines[2].starts_with("unload refused: "), "{}", lines[2]);
    assert!(
        lines[2].contains(
            "`fixture::Doors` keyframe hook, `fixture::Hook` pinned by its type, \
             `fixture::Hook` trait object are held outside the world"
        ),
        "the refusal names every holder: {}",
        lines[2]
    );
    assert_eq!(lines[3], "running true", "the plugin keeps running");
    assert!(lines[4].starts_with("swap refused: "), "{}", lines[4]);
    assert!(
        lines[4].contains("`fixture::Doors` keyframe hook"),
        "{}",
        lines[4]
    );
    assert_eq!(
        lines[5], "scores 4,4,4",
        "the world was not touched and still plays"
    );
    assert_eq!(lines[6], "unload accepted", "the pin dropped");
    assert!(lines[7].starts_with("pin mapped "), "{}", lines[7]);
    assert_unloaded(&lines[7], "the pinned library once its pin dropped");
    assert_eq!(lines[8], "poisoned false");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pin_made_before_register_is_the_host_s_and_refuses_the_unload() {
    // SCRIPT-31 review F1: the host links the library before it calls the entry point, so a
    // pin the plugin makes there lands in the host's registry, not the library's own.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let (lines, dir) = run_host("pin_early", "--pin-early", &["pin-early"]);
    assert_eq!(lines[0], "load fixture v0");
    if cfg!(target_os = "linux") {
        assert_eq!(
            lines[1],
            "pins in image [`fixture::Doors` keyframe hook] host code inside false"
        );
    }
    assert!(
        lines[2].starts_with("unload refused: ")
            && lines[2].contains("`fixture::Doors` keyframe hook is held outside the world"),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "running true");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_register_that_pins_and_panics_leaks_its_library_and_stops_later_loads() {
    // SCRIPT-31 R4 and R5: the unload every path goes through finds the pin a failed
    // `register` left, leaks the library, names the hook and refuses every later load.
    let _turn = BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let (lines, dir) = run_host("pin_panic", "--pin-panic", &["pin-panic", "1"]);
    assert!(lines[0].starts_with("pin-panic refused: "), "{}", lines[0]);
    assert!(lines[0].contains("register panicked"), "{}", lines[0]);
    assert!(
        lines[0].contains("was left loaded, not unmapped, because `fixture::Doors` keyframe hook"),
        "{}",
        lines[0]
    );
    if !lines[1].ends_with("unknown") {
        assert_eq!(lines[1], "pin-panic mapped true", "leaked, not unmapped");
    }
    assert!(
        lines[2].starts_with("poisoned the library of plugin `fixture` was left loaded"),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].starts_with("v1 refused: ") && lines[3].contains("off until the process restarts"),
        "{}",
        lines[3]
    );
    if !lines[4].ends_with("unknown") {
        assert_eq!(lines[4], "v1 mapped false", "a refused load maps nothing");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
