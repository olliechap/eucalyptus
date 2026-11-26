//! IO-14 review, S6: `eucalyptus-cook provenance agent` records only files under the content
//! folder: a link out of it, and a `..` path, are refused before their bytes are read.

#[cfg(unix)]
#[test]
fn provenance_agent_refuses_paths_out_of_the_content() {
    use std::os::unix::fs::symlink;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("euc-record-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (project, outside) = (base.join("project"), base.join("outside"));
    let content = project.join("content");
    std::fs::create_dir_all(&content).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), b"secret").unwrap();
    std::fs::write(content.join("note.txt"), b"note").unwrap();
    symlink(outside.join("secret.txt"), content.join("leak.txt")).unwrap();
    let record = |path: &str| {
        Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook"))
            .args(["provenance", "agent", "--role", "writer", "--run", "r1"])
            .args(["--licence", "MIT", "--project"])
            .arg(&project)
            .arg(path)
            .output()
            .unwrap()
    };
    for path in ["leak.txt", "../outside/secret.txt"] {
        let out = record(path);
        assert!(!out.status.success(), "{path} was recorded");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(path), "{path}: {said}");
    }
    let out = record("note.txt");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&base);
}
