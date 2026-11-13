//! The services binary's `--region` and `--settings` arguments (ONLN-15): the configured
//! regions are checked against `online.fleet_regions` before anything listens.

use std::process::Command;

fn run(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_online-accounts"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn a_region_outside_the_fleet_regions_setting_is_refused_at_start() {
    let dir = std::env::temp_dir().join(format!("euc_online_region_args_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("online-services.ron");
    std::fs::write(&file, "{\n    \"online.fleet_regions\": \"eu, us\",\n}\n").unwrap();
    let settings = file.to_str().unwrap();
    let (code, err) = run(&[
        "--settings",
        settings,
        "--region",
        "eu=127.0.0.1:40001",
        "--region",
        "ap=127.0.0.1:40002",
    ]);
    assert_eq!(code, Some(1), "{err}");
    assert!(
        err.contains("`ap`") && err.contains("online.fleet_regions"),
        "{err}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn bad_region_arguments_are_refused() {
    for (args, says) in [
        (
            &["--region", "eu"][..],
            "expected <region id>=<beacon ip:port>",
        ),
        (
            &["--region", "eu=beacon.example.com:1"],
            "never a host name",
        ),
        (&["--region", "EU=127.0.0.1:1"], "a region id is"),
        (
            &["--region", "eu=127.0.0.1:1", "--region", "eu=127.0.0.1:2"],
            "listed twice",
        ),
        (
            &["--settings", "/nonexistent/online-services.ron"],
            "--settings",
        ),
    ] {
        let (code, err) = run(args);
        assert_eq!(code, Some(1), "{args:?}: {err}");
        assert!(err.contains(says), "{args:?}: {err}");
    }
}
