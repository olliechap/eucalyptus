#!/usr/bin/env bash
# Tears down what up.sh made: kubectl proxy (proxy.sh), the probe Jobs, the kind cluster, and
# the keys and kubeconfig under .out/. The pinned tools and the Cargo target directory under .out/
# are kept for the next run;
# `rm -rf cluster/.out` removes them too. The images up.sh pulled and tagged in the host's Docker
# (the node image, Agones's and alpine/kubectl) are kept too; `docker image rm` removes them.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="$HERE/.out"
CLUSTER=euc-online

if [ -f "$OUT/proxy.pid" ]; then
  pid=$(cat "$OUT/proxy.pid")
  # Only if that pid is still kubectl proxy.
  if [ "$(cat "/proc/$pid/comm" 2>/dev/null)" = kubectl ]; then
    kill "$pid" 2>/dev/null || true
  fi
  rm -f "$OUT/proxy.pid" "$OUT/proxy.log"
fi
# The probe Jobs go with the cluster; delete them first so none outlives a kept cluster.
if [ -f "$OUT/kubeconfig" ] && [ -x "$OUT/bin/kubectl" ]; then
  KUBECONFIG="$OUT/kubeconfig" "$OUT/bin/kubectl" -n euc-online delete jobs \
    -l app=euc-fleet-probe --ignore-not-found --wait=false >/dev/null 2>&1 || true
  KUBECONFIG="$OUT/kubeconfig" "$OUT/bin/kubectl" -n euc-online delete job \
    euc-services-wrong-audience --ignore-not-found --wait=false >/dev/null 2>&1 || true
fi
if [ -x "$OUT/bin/kind" ]; then
  "$OUT/bin/kind" delete cluster --name "$CLUSTER" --kubeconfig "$OUT/kubeconfig" 2>&1 \
    | sed 's/^/down.sh: /'
elif docker ps -a --format '{{.Names}}' | grep -qx "${CLUSTER}-control-plane"; then
  docker rm -f "${CLUSTER}-control-plane" >/dev/null
fi
rm -rf "$OUT/keys" "$OUT/kubeconfig" "$OUT/cluster.env" "$OUT/manifests" "$OUT/images"
echo "down.sh: the cluster, its keys and its kubeconfig are gone"
