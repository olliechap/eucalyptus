#!/usr/bin/env bash
# One clean run of the online services' cluster tests, for the Built notes' logs (ONLN-05 R4.2,
# ONLN-18 D8): the commit, tree and `git status`, then up.sh, ONLN-18's ignored tests (the
# services in the cluster), ONLN-05's old-mode tests through proxy.sh, down.sh, and checks that
# the log holds no key, no join-key annotation value and no service-account token.
#
#   cluster/run.sh 2>&1 | tee onln18-cluster.log
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ENGINE="$(cd "$HERE/../../../.." && pwd)"
LOG="$(mktemp)"
SECRETS="$(mktemp)"
trap 'rm -f "$LOG" "$SECRETS"' EXIT
chmod 0600 "$SECRETS"
{
  echo "run.sh: commit $(git -C "$ENGINE" rev-parse HEAD) tree $(git -C "$ENGINE" rev-parse 'HEAD^{tree}')"
  status=$(git -C "$ENGINE" status --porcelain)
  echo "run.sh: git status: ${status:-clean}"
  echo "run.sh: docker containers before: $(docker ps -aq | wc -l), images before: $(docker images -q | wc -l)"
  "$HERE/up.sh"
  (cd "$ENGINE" && EUC_ONLINE_CLUSTER="$HERE/.out" cargo test -p euc_online_svc --features tools \
    --test cluster_services -- --ignored --test-threads 1 --nocapture)
  "$HERE/proxy.sh"
  (cd "$ENGINE" && EUC_ONLINE_CLUSTER="$HERE/.out" cargo test -p euc_online_svc --features tools \
    --test cluster -- --ignored --test-threads 1 --nocapture)
  # What the greps look for, kept out of the log: each key's hex and the TLS keys' base64 lines.
  for key in "$HERE/.out/keys/token-key" "$HERE/.out/keys/join-key"; do
    od -An -v -tx1 "$key" | tr -d ' \n'; echo
  done > "$SECRETS"
  # The probe's session join key, which cluster_services' test e wrote (#439 review F1).
  [ -s "$HERE/.out/keys/probe-join-key" ] || { echo "run.sh: no probe join key was written" >&2; exit 1; }
  { cat "$HERE/.out/keys/probe-join-key"; echo; } >> "$SECRETS"
  for pem in "$HERE"/.out/keys/tls-*.key "$HERE/.out/keys/ca/ca.key"; do
    grep -v -- '-----' "$pem" | awk 'length($0) >= 32'
  done >> "$SECRETS"
  "$HERE/down.sh"
  echo "run.sh: docker containers after: $(docker ps -aq | wc -l), images after: $(docker images -q | wc -l) (down.sh keeps pulled images)"
} 2>&1 | tee "$LOG"
# R1.3: no join-key annotation with a value anywhere in the log.
if grep -Eq 'eucalyptus\.dev/join-key"?[:=] *"?[0-9a-f]{64}' "$LOG"; then
  echo "run.sh: the log holds a join-key annotation value" >&2
  exit 1
fi
echo "run.sh: no join-key annotation value in this log"
# C14, C16, D3: neither key's hex, the probe's join key nor any line of a TLS key, in any case.
[ "$(wc -l < "$SECRETS")" -ge 5 ] || { echo "run.sh: the key list is short" >&2; exit 1; }
if grep -Fiqf "$SECRETS" "$LOG"; then
  echo "run.sh: the log holds a key" >&2
  exit 1
fi
echo "run.sh: no key in this log ($(wc -l < "$SECRETS") patterns)"
# C12: no service-account token (a JWT's header, base64 of '{"alg":').
if grep -q 'eyJhbGciOi' "$LOG"; then
  echo "run.sh: the log holds a token" >&2
  exit 1
fi
echo "run.sh: no service-account token in this log"
# G5 (#439 review): the services logged both certificates; test c asserts the rotated one.
echo "run.sh: the services' tls certificate loaded lines: $(grep -c 'services: .*tls certificate loaded' "$LOG")"
echo "run.sh: ok"
