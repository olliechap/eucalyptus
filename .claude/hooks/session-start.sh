#!/bin/bash
# Installs the prebuilt cargo-deny that `cargo run -p xtask -- ci` needs (CONTRIBUTING.md) when a
# Claude Code cloud session starts, so the licence and sources step runs instead of failing or
# being skipped. Local machines are left alone. Any failure prints a line and lets the session
# start; `xtask ci` then reports cargo-deny missing.
set -uo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

# The version CONTRIBUTING.md names for `engine/deny.toml`, and its published sha256.
deny_version="0.20.2"
deny_sha256="9f12ed4c49936e09b48bf862b595cde2fe64fcbd9d74dfacac6131ca824c8d5f"
bin="$HOME/.cargo/bin/cargo-deny"

if [ -x "$bin" ] && "$bin" --version 2>/dev/null | grep -qx "cargo-deny ${deny_version}"; then
  exit 0
fi
if [ "$(uname -m)" != "x86_64" ]; then
  echo "session-start: no prebuilt cargo-deny for $(uname -m); install it as CONTRIBUTING.md says" >&2
  exit 0
fi

name="cargo-deny-${deny_version}-x86_64-unknown-linux-musl"
tmp="$(mktemp -d)" || exit 0
trap 'rm -rf "$tmp"' EXIT
if curl -sSfL --connect-timeout 10 --max-time 120 -o "$tmp/deny.tar.gz" \
    "https://github.com/EmbarkStudios/cargo-deny/releases/download/${deny_version}/${name}.tar.gz" \
  && echo "${deny_sha256}  $tmp/deny.tar.gz" | sha256sum -c --status \
  && tar xzf "$tmp/deny.tar.gz" -C "$tmp" \
  && mkdir -p "$HOME/.cargo/bin" \
  && mv "$tmp/${name}/cargo-deny" "$bin"; then
  exit 0
fi
echo "session-start: could not install cargo-deny ${deny_version}" >&2
exit 0
