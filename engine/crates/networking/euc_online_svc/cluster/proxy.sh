#!/usr/bin/env bash
# Starts `kubectl proxy` on loopback for ONLN-05's old-mode cluster test (`--fleet agones
# --fleet-api`, a tools build only) and adds its address to cluster.env as `api=`. The default
# run no longer needs it (ONLN-18, C18 as amended by D6): the services sign in to the API
# themselves. down.sh stops it.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/.out"
say() { echo "proxy.sh: $*"; }
die() { echo "proxy.sh: $*" >&2; exit 1; }
[ -f "$OUT/cluster.env" ] || die "run cluster/up.sh first"
env_value() { sed -n "s/^$1=//p" "$OUT/cluster.env" | tail -n1; }
KUBECTL=$(env_value kubectl)
export KUBECONFIG=$(env_value kubeconfig)
NAMESPACE=$(env_value namespace)
SVC_NAMESPACE=$(env_value svc_namespace)
if [ -n "$(env_value api)" ]; then
  say "already running at $(env_value api)"
  exit 0
fi
# The proxy impersonates the services' account, so the old-mode test allocates and releases with
# rbac.yaml's rights and nothing more (reviews/onln05-pr432-review.md, F2).
"$KUBECTL" proxy --address 127.0.0.1 --port 0 \
  --as "system:serviceaccount:${SVC_NAMESPACE}:euc-online-services" > "$OUT/proxy.log" 2>&1 &
echo $! > "$OUT/proxy.pid"
for _ in $(seq 1 50); do
  grep -q 'Starting to serve on' "$OUT/proxy.log" && break
  sleep 0.1
done
API="http://$(sed -n 's/^Starting to serve on //p' "$OUT/proxy.log")"
[ "$API" != "http://" ] || die "kubectl proxy did not start: $(cat "$OUT/proxy.log")"
# The proxy holds only the services' rights: listing secrets or game servers is refused.
for path in "/api/v1/namespaces/${NAMESPACE}/secrets" "/apis/agones.dev/v1/namespaces/${NAMESPACE}/gameservers"; do
  code=$(curl --noproxy '*' -s -o /dev/null -w '%{http_code}' "$API$path")
  [ "$code" = 403 ] || die "the proxy may list $path (HTTP $code); it must run as the services' account"
  say "the proxy, as the services' account, may not list $path (HTTP $code)"
done
echo "api=$API" >> "$OUT/cluster.env"
say "kubectl proxy on $API"
