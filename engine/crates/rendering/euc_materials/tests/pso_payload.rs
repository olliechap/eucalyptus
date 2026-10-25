//! `euc-materials pso-payload`, the engine's PSO payload writer for any game's package: the
//! standard material's pipelines, a game's own materials added from files, with no GPU.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_materials::{
    standard_material, MaterialDomain, MaterialSettings, PsoCook, PsoManifest, PSO_MANIFEST_FILE,
};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_materials_cli_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn writer(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_euc-materials"))
        .args(args)
        .output()
        .unwrap()
}

fn manifest(dir: &Path) -> PsoManifest {
    PsoManifest::from_ron(&std::fs::read_to_string(dir.join(PSO_MANIFEST_FILE)).unwrap()).unwrap()
}

#[test]
fn the_writer_writes_the_standard_payload() {
    let dir = temp("standard");
    let out = dir.join("pso");
    let run = writer(&["pso-payload", "--out", out.to_str().unwrap()]);
    assert!(run.status.success(), "{run:?}");
    assert!(String::from_utf8_lossy(&run.stdout).contains("pso: 8 pipelines"));
    // The standard opaque material, one- and two-sided, in all four draw bins.
    let written = std::fs::read_to_string(out.join(PSO_MANIFEST_FILE)).unwrap();
    let cooked = PsoCook::standard(MaterialSettings::default())
        .unwrap()
        .manifest()
        .unwrap();
    assert_eq!(written, cooked.to_ron().unwrap());
    assert_eq!(cooked.records.len(), 8);
    let blobs = std::fs::read_dir(out.join("blobs")).unwrap().count();
    assert_eq!(blobs, cooked.shaders().len());

    // It does not write over an old payload, whose stale blobs would ship too.
    let again = writer(&["pso-payload", "--out", out.to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&again.stderr).contains("is not empty"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_game_adds_its_own_materials_from_files() {
    let dir = temp("materials");
    let materials = dir.join("materials");
    std::fs::create_dir_all(&materials).unwrap();
    let mut rock = standard_material(MaterialDomain::Masked);
    rock.name = "game.rock".into();
    std::fs::write(materials.join("rock.ron"), rock.to_ron().unwrap()).unwrap();
    std::fs::write(materials.join("notes.txt"), "not a material").unwrap();
    let out = dir.join("pso");
    let run = writer(&[
        "pso-payload",
        "--out",
        out.to_str().unwrap(),
        "--material",
        materials.to_str().unwrap(),
    ]);
    assert!(run.status.success(), "{run:?}");
    let written = manifest(&out);
    let labels: Vec<&str> = written.records.iter().map(|r| r.label.as_str()).collect();
    // Masked rock: both culls in four draw bins plus its two shadow pipelines; the standard
    // opaque: both culls in four draw bins.
    assert_eq!(written.records.len(), 18, "{labels:?}");
    assert!(
        labels.iter().any(|l| l.contains("game.rock.two_sided")),
        "{labels:?}"
    );

    // Only the game's own, and a material that does not read names its file.
    let only = dir.join("only");
    let file = materials.join("rock.ron");
    let run = writer(&[
        "pso-payload",
        "--out",
        only.to_str().unwrap(),
        "--no-standard",
        "--material",
        file.to_str().unwrap(),
    ]);
    assert!(run.status.success(), "{run:?}");
    assert_eq!(manifest(&only).records.len(), 10);
    let bad = materials.join("bad.ron");
    std::fs::write(&bad, "(name: \"bad\")").unwrap();
    let run = writer(&[
        "pso-payload",
        "--out",
        dir.join("bad").to_str().unwrap(),
        "--material",
        bad.to_str().unwrap(),
    ]);
    assert_eq!(run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&run.stderr).contains("bad.ron"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_wrong_command_line_says_how_to_call_it() {
    for args in [
        &[][..],
        &["pso-payload"][..],
        &["pso-payload", "--out"][..],
        &["pso-payload", "--include", "nameonly", "--out", "x"][..],
        &["bake"][..],
    ] {
        let run = writer(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(
            String::from_utf8_lossy(&run.stderr).contains("usage: euc-materials pso-payload"),
            "{args:?}"
        );
    }
}
