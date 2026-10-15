//! Names the checks the workspace already runs.
//! Signed store packages are not built here.

#![forbid(unsafe_code)]

pub fn required_checks() -> &'static [&'static str] {
    &["cargo test", "cargo run -p xtask -- check-deps"]
}

pub fn policy_files() -> &'static [&'static str] {
    &["deny.toml", "rust-toolchain.toml"]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_name_the_workspace_commands() {
        assert!(required_checks().contains(&"cargo test"));
        assert!(policy_files().contains(&"deny.toml"));
    }
}
