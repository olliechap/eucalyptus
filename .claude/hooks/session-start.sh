#!/bin/bash
# Installs the prebuilt cargo-deny and cargo-vet that `cargo run -p xtask -- ci` needs
# (CONTRIBUTING.md) when a Claude Code cloud session starts, so their steps run instead of failing
# or being skipped. Local machines are left alone. Any failure prints a line and lets the session
# start; `xtask ci` then reports the tool missing.
set -uo pipefail

if [ "${CLAUDE_CODE_REMOTE:-}" != "true" ]; then
  exit 0
fi

tmp="$(mktemp -d)" || exit 0
trap 'rm -rf "$tmp"' EXIT

# install <tool> <version> <sha256> <url>: puts the binary named <tool> from the release archive at
# <url>, whose published sha256 is <sha256>, in ~/.cargo/bin, unless that version is there.
install() {
  local tool="$1" version="$2" sha256="$3" url="$4"
  local bin="$HOME/.cargo/bin/$tool" dir="$tmp/$tool"
  if [ -x "$bin" ] && "$bin" --version 2>/dev/null | grep -qx "$tool ${version}"; then
    return
  fi
  if [ "$(uname -m)" != "x86_64" ]; then
    echo "session-start: no prebuilt $tool for $(uname -m); install it as CONTRIBUTING.md says" >&2
    return
  fi
  if mkdir -p "$dir" "$HOME/.cargo/bin" \
    && curl -sSfL --connect-timeout 10 --max-time 120 -o "$dir/archive" "$url" \
    && echo "${sha256}  $dir/archive" | sha256sum -c --status \
    && tar xf "$dir/archive" -C "$dir" --strip-components=1 \
    && mv "$dir/$tool" "$bin"; then
    return
  fi
  echo "session-start: could not install $tool ${version}; run: cargo install $tool --locked --version ${version}" >&2
}

# The versions CONTRIBUTING.md names, for `engine/deny.toml` and `engine/supply-chain`.
install cargo-deny 0.20.2 9f12ed4c49936e09b48bf862b595cde2fe64fcbd9d74dfacac6131ca824c8d5f \
  "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.20.2/cargo-deny-0.20.2-x86_64-unknown-linux-musl.tar.gz"
install cargo-vet 0.10.5 b4f365ae6acf5f4600e3d4f39102e1ea01228e8b91690ca928324a0aadc267ae \
  "https://github.com/mozilla/cargo-vet/releases/download/v0.10.5/cargo-vet-x86_64-unknown-linux-gnu.tar.xz"
exit 0
