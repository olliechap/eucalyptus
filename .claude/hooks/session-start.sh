#!/bin/bash
# Sets up a Claude Code cloud session so `cargo run -p xtask -- ci` runs in full and fits the
# session's disk: the system packages CONTRIBUTING.md lists, the prebuilt cargo-deny the workflow
# uses (so the licence step runs instead of being skipped), and a user-level Cargo config that
# keeps the target folder small. Then it starts building what `xtask ci` builds in the
# background, so the session's first run finds it warm. EUC_NO_PREWARM=1 turns the warm-up off.
# Local machines are left alone.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

packages="pkg-config cmake libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev libxkbcommon-x11-0 mesa-vulkan-drivers"
missing=""
for package in $packages; do
  dpkg -s "$package" >/dev/null 2>&1 || missing="$missing $package"
done
if [ -n "$missing" ]; then
  sudo_cmd=""
  [ "$(id -u)" -ne 0 ] && sudo_cmd="sudo"
  $sudo_cmd apt-get update -qq
  DEBIAN_FRONTEND=noninteractive $sudo_cmd apt-get install -y -qq $missing >/dev/null
fi

# The same pinned build as .github/workflows/engine.yml.
deny_version="0.18.9"
if ! cargo deny --version 2>/dev/null | grep -q "$deny_version"; then
  tmp="$(mktemp -d)"
  curl -sSfL "https://github.com/EmbarkStudios/cargo-deny/releases/download/${deny_version}/cargo-deny-${deny_version}-x86_64-unknown-linux-musl.tar.gz" \
    | tar xz -C "$tmp"
  mkdir -p "$HOME/.cargo/bin"
  mv "$tmp/cargo-deny-${deny_version}-x86_64-unknown-linux-musl/cargo-deny" "$HOME/.cargo/bin/"
  rm -rf "$tmp"
fi

# With full debug info a clean `xtask ci` writes about 25 GB of test binaries and incremental
# caches, which fills a cloud session's disk. Line tables keep file and line in panics and
# backtraces; third-party crates carry no debug info; incremental caches are off, since the
# test binaries relink on every change anyway. Clean target, 4 cores: 25 GB and out of disk
# before, 14 GB and 14.5 min after. In ~/.cargo, not the repository, so local builds keep
# their debug info.
mkdir -p "$HOME/.cargo"
if ! grep -q "euc-cloud-profile" "$HOME/.cargo/config.toml" 2>/dev/null; then
  cat >>"$HOME/.cargo/config.toml" <<'TOML'

# euc-cloud-profile: written by eucalyptus/.claude/hooks/session-start.sh
[profile.dev]
debug = "line-tables-only"
incremental = false

[profile.dev.package."*"]
debug = false
TOML
fi

if [ "${EUC_NO_PREWARM:-}" != "1" ]; then
  engine="$CLAUDE_PROJECT_DIR/engine"
  mkdir -p "$engine/target"
  # Detached, so the session starts at once; cargo's build lock makes any cargo command the
  # session runs meanwhile wait for, and then reuse, what this has built.
  # The same arguments as engine/ci/pre-merge.ron and xtask's determinism step, so the
  # builds match what `xtask ci` asks for.
  nohup nice -n 10 bash -c "cd '$engine' || exit 1
    cargo test --no-run
    cargo test --release -p euc_ecs --test headless --no-run
    cargo test --release -p euc_ecs --test headless --features determinism-fixture --no-run
    cargo clippy --workspace --all-targets -- -D warnings" \
    >"$engine/target/prewarm.log" 2>&1 </dev/null &
fi
