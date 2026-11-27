#!/bin/bash
# Installs the prebuilt cargo-deny that `cargo run -p xtask -- ci` needs (CONTRIBUTING.md) when a
# Claude Code cloud session starts, so the licence and sources step runs instead of failing or
# being skipped. Local machines are left alone.
set -euo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

# The version CONTRIBUTING.md names for `engine/deny.toml`.
deny_version="0.20.2"
if cargo deny --version 2>/dev/null | grep -qx "cargo-deny ${deny_version}"; then
  exit 0
fi

name="cargo-deny-${deny_version}-x86_64-unknown-linux-musl"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
if curl -sSfL "https://github.com/EmbarkStudios/cargo-deny/releases/download/${deny_version}/${name}.tar.gz" \
  | tar xz -C "$tmp"; then
  mkdir -p "$HOME/.cargo/bin"
  mv "$tmp/${name}/cargo-deny" "$HOME/.cargo/bin/"
else
  # A failed download must not stop the session; `xtask ci` then reports cargo-deny missing.
  echo "session-start: could not download cargo-deny ${deny_version}" >&2
fi
