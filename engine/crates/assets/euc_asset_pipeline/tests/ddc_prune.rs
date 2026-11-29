//! APIPE-42: `eucalyptus-cook ddc prune --shared` is a dry run unless told to apply, and
//! `ddc lifecycle` prints a bucket rule. Runs the binary against a folder share in a scratch
//! folder; nothing here reaches a network.

use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use euc_asset_pipeline::ddc::{FolderShare, SharedCache};
use euc_asset_pipeline::CacheKey;
use euc_verify_harness::scratch_dir;

fn cook(project: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook"))
        .args(args)
        .arg("--project")
        .arg(project)
        .output()
        .unwrap()
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn configure(project: &Path, values: &str) {
    std::fs::create_dir_all(project.join("config")).unwrap();
    std::fs::write(project.join("config/asset-pipeline.ron"), values).unwrap();
}

#[test]
fn prune_is_a_dry_run_unless_applied() {
    let dir = scratch_dir("cook-ddc-prune");
    let project = dir.path();
    let share = FolderShare::open(&project.join("share"), true).unwrap();
    #[allow(clippy::disallowed_methods)] // File times are wall-clock by nature.
    let now = SystemTime::now();
    let mut files = Vec::new();
    for (n, days) in [(0u32, 45u64), (1, 2)] {
        let key = CacheKey::builder("cli", 1)
            .input("n", &n.to_le_bytes())
            .finish();
        share.put(&key, &[7; 64]).unwrap();
        let hex = key.to_hex();
        let path = project.join("share/v1/entries").join(&hex[..2]).join(hex);
        let when = now - Duration::from_secs(days * 86_400);
        std::fs::File::options()
            .append(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(when)
                    .set_accessed(when),
            )
            .unwrap();
        files.push(path);
    }
    configure(project, r#"{"ddc.shared_url": "share"}"#);

    let out = cook(project, &["ddc", "prune"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("--shared"), "{}", text(&out));

    let out = cook(project, &["ddc", "prune", "--shared"]);
    assert!(out.status.success(), "{}", text(&out));
    let said = text(&out);
    assert!(said.contains("unused for 30 days"), "{said}");
    assert!(said.contains("would remove 1 entries"), "{said}");
    assert!(said.contains("dry run"), "{said}");
    assert!(files.iter().all(|f| f.is_file()));

    let out = cook(
        project,
        &["ddc", "prune", "--shared", "--dry-run", "--apply"],
    );
    assert_eq!(out.status.code(), Some(64), "{}", text(&out));

    let out = cook(project, &["ddc", "prune", "--shared", "--apply"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("removed 1 entries"), "{}", text(&out));
    assert!(!files[0].exists() && files[1].is_file());

    // A flag overrides the setting for one run.
    let out = cook(
        project,
        &["ddc", "prune", "--shared", "--max-age-days", "1"],
    );
    assert!(
        text(&out).contains("would remove 1 entries"),
        "{}",
        text(&out)
    );
    assert!(files[1].is_file());

    // A folder share has no bucket rule.
    let out = cook(project, &["ddc", "lifecycle"]);
    assert!(!out.status.success(), "{}", text(&out));
}

#[test]
fn remote_addresses_get_a_rule_or_a_refusal() {
    let dir = scratch_dir("cook-ddc-lifecycle");
    let project = dir.path();
    configure(
        project,
        r#"{"ddc.shared_url": "s3://team-ddc/game?region=eu-west-1", "ddc.shared_max_age_days": 14}"#,
    );
    let out = cook(project, &["ddc", "lifecycle"]);
    assert!(out.status.success(), "{}", text(&out));
    let rule = String::from_utf8_lossy(&out.stdout);
    assert!(rule.contains(r#""Prefix": "game/v1/entries/""#), "{rule}");
    assert!(rule.contains(r#""Days": 14"#), "{rule}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("put-bucket-lifecycle-configuration"));

    configure(
        project,
        r#"{"ddc.shared_url": "https://cache.example/ddc"}"#,
    );
    let out = cook(project, &["ddc", "prune", "--shared"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("server's job"), "{}", text(&out));

    configure(project, r#"{}"#);
    let out = cook(project, &["ddc", "prune", "--shared"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("empty"), "{}", text(&out));
}
