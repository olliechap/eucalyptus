#!/usr/bin/env bash
# One clean run of ONLN-05's cluster test, for the Built note's log (R4.2): the commit, tree and
# `git status`, then up.sh, both ignored cluster tests, down.sh, and a check that the log holds no
# join-key annotation value.
#
#   cluster/run.sh 2>&1 | tee onln05-cluster.log
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ENGINE="$(cd "$HERE/../../../.." && pwd)"
LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT
{
  echo "run.sh: commit $(git -C "$ENGINE" rev-parse HEAD) tree $(git -C "$ENGINE" rev-parse 'HEAD^{tree}')"
  status=$(git -C "$ENGINE" status --porcelain)
  echo "run.sh: git status: ${status:-clean}"
  echo "run.sh: docker containers before: $(docker ps -aq | wc -l), images before: $(docker images -q | wc -l)"
  "$HERE/up.sh"
  (cd "$ENGINE" && EUC_ONLINE_CLUSTER="$HERE/.out" cargo test -p euc_online_svc --features tools \
    --test cluster -- --ignored --test-threads 1 --nocapture)
  "$HERE/down.sh"
  echo "run.sh: docker containers after: $(docker ps -aq | wc -l), images after: $(docker images -q | wc -l) (down.sh keeps pulled images)"
} 2>&1 | tee "$LOG"
# R1.3: no join-key annotation with a value anywhere in the log.
if grep -Eq 'eucalyptus\.dev/join-key"?[:=] *"?[0-9a-f]{64}' "$LOG"; then
  echo "run.sh: the log holds a join-key annotation value" >&2
  exit 1
fi
echo "run.sh: no join-key annotation value in this log"
echo "run.sh: ok"
