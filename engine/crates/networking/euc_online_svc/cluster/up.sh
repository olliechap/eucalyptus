#!/usr/bin/env bash
# Brings up the local kind cluster the online services' cluster tests run against: Agones, one
# fleet of the fixture server and one ping beacon in each of two regions (ONLN-05), and the
# services themselves in namespace euc-online, over TLS from a local CA, signing in to the
# Kubernetes API with their own service account (ONLN-18).
#
#   cluster/up.sh            # then: EUC_ONLINE_CLUSTER=cluster/.out cargo test ... (see the end)
#   cluster/proxy.sh         # only for ONLN-05's old-mode test: kubectl proxy on loopback
#   cluster/down.sh
#
# For a local kind cluster only: deploying anywhere else is a person's step. Every download is
# pinned and checked against the sha256 below, and the script refuses to go on if one differs.
# Keys are made here at run time, 32 bytes from the OS, into 0600 files under .out/keys; none is
# in the repository. Everything this script writes is under .out/ (git-ignored).
set -euo pipefail
umask 077

HERE="$(cd "$(dirname "$0")" && pwd)"
ENGINE="$(cd "$HERE/../../../.." && pwd)"
OUT="$HERE/.out"
BIN="$OUT/bin"
CLUSTER=euc-online
NAMESPACE=euc
# The services' own namespace (ONLN-18, C13): neither the master join key nor the TLS key is in
# the game servers' namespace.
SVC_NAMESPACE=euc-online
# The NodePort the host-side test reaches the services' gRPC port on.
SVC_NODE_PORT=30051

# ---- pins -------------------------------------------------------------------------------------
KIND_VERSION=v0.29.0
KIND_SHA256=c72eda46430f065fb45c5f70e7c957cc9209402ef309294821978677c8fb3284
KUBECTL_VERSION=v1.33.1
KUBECTL_SHA256=5de4e9f2266738fd112b721265a0c1cd7f4e5208b670f811861f699474a100a3
HELM_VERSION=v3.17.3
HELM_SHA256=ee88b3c851ae6466a3de507f7be73fe94d54cbf2987cbaa3d1a3832ea331f2cd
NODE_IMAGE=kindest/node:v1.33.1@sha256:050072256b9a903bd914c0b2866828150cb229cea0efe5892e2b644d5dd3b34f
AGONES_VERSION=1.53.0
AGONES_CHART_SHA256=0a0c91f95b88373f4a9e52452058fc9c79bc23b18dcf6ab6780b393047999de4
AGONES_REPO=us-docker.pkg.dev/agones-images/release
# The Agones images this install runs, by the digest of each tag's index. The ping and allocator
# services are not installed: nothing of Agones is exposed outside the cluster.
AGONES_IMAGES=(
  "agones-controller@sha256:5ca4ccd929db21be486be4a528f5c3383ffde4b074ddea9e0c9a63b57ec29e5b"
  "agones-extensions@sha256:dc461662dd8cbfa7f4b7dd598cd7648ca5f67c6d26664dbb979a92bde7ae96b9"
  "agones-sdk@sha256:c939f5cb108352ce97791f807f52f6c3fca3bf6fe510f621b8f9d657a262508d"
)
# The NetworkPolicy provider (ONLN-18, C17): Calico's manifest install, its images by the digest
# of each tag's index (pulled from quay.io, the same digests as Docker Hub's).
CALICO_VERSION=v3.30.3
CALICO_MANIFEST_SHA256=9382d2b27a76f40c170454b408653e6d71e2205ef0aef069e942bb690e7381d0
CALICO_IMAGES=(
  "cni@sha256:b32ac832411b188a8adc9e31b3e23cbbecd6d63c182a3802e947303f97c2f700"
  "node@sha256:92d8bcca3280cd27b9c98cb6e70c3af10ad6ff8accd288919b04ae0cd6021c2e"
  "kube-controllers@sha256:b9df43a10ec4cc40ab95779f646d1f9c1675259b3baacf883f5247333bb6385d"
)
# The chart's own hook image, also the services test's `nc` probe pod. The init steps that copy
# keys to 0600 files run the engine's static copier instead (PKG-16).
INIT_IMAGE_TAG=alpine/kubectl:1.33.3
INIT_IMAGE_DIGEST=sha256:2c59a3f0726c97a9c3b98d8b5321bbaf66694252c32727f1d8f721dba82f3af0

# The fixture's transport protocol id, and how long an allocated server waits for its first
# player before it shuts down (online.allocation_timeout_s plus net.token_expiry_s).
PROTOCOL=$((0x4555435f464c4545))
UNJOINED_S=60
# The two regions and their beacons' host ports.
REGIONS=(local-a local-b)
# The WebTransport gateway (TRAN-43; reviews/tran43-design-ruling.md C3): a second container in
# local-a's servers only, so local-b's take UDP players only (ONLN-31's region without one). Its
# container port, the loopback relay source the fixture trusts, and the one page origin it
# admits, which `xtask web-net --cluster` serves its page on.
GATEWAY_REGION=local-a
GATEWAY_PORT=4433
RELAY_SOURCE=127.0.0.13
WEB_ORIGIN=http://127.0.0.1:47811
BEACON_PORT=40001
BEACON_HOST_PORTS=(40101 40102)

say() { printf 'up.sh: %s\n' "$*"; }
die() { printf 'up.sh: %s\n' "$*" >&2; exit 1; }

# ---- preflight --------------------------------------------------------------------------------
[ "$(uname -s)" = Linux ] || die "this script runs on Linux only"
[ "$(uname -m)" = x86_64 ] || die "this script pins x86_64 tools and images; this host is $(uname -m)"
command -v docker >/dev/null || die "docker is not installed"
docker info >/dev/null 2>&1 || die "docker is not running, or this user cannot reach it"
command -v curl >/dev/null || die "curl is not installed"
command -v sha256sum >/dev/null || die "sha256sum is not installed"
if [ -f /sys/fs/cgroup/cgroup.controllers ]; then
  say "cgroup v2"
elif [ -d /sys/fs/cgroup/memory ]; then
  # The kubelet still runs on cgroup v1 up to 1.34 (failCgroupV1 is on by default from 1.35),
  # with a deprecation warning. The guard reads the pinned node image's minor, so a pin bump
  # past 1.34 fails here instead of in the kubelet (reviews/onln05-pr432-review.md, F3).
  node_tag=${NODE_IMAGE#*:v}
  node_minor=$(echo "${node_tag%%@*}" | cut -d. -f2)
  if [ "$node_minor" -ge 35 ]; then
    die "cgroup v1: the pinned Kubernetes ${node_tag%%@*} needs cgroup v2 (failCgroupV1 is on from 1.35)"
  fi
  say "cgroup v1: Kubernetes ${node_tag%%@*} still runs on it, deprecated; a pin of 1.35 or later needs cgroup v2"
else
  die "no cgroup hierarchy found at /sys/fs/cgroup; Kubernetes ${KUBECTL_VERSION} cannot run here"
fi
if docker ps -a --format '{{.Names}}' | grep -qx "${CLUSTER}-control-plane"; then
  die "a cluster named ${CLUSTER} already exists; run cluster/down.sh first"
fi

mkdir -p "$OUT" "$BIN" "$OUT/keys" "$OUT/images" "$OUT/manifests"
chmod 0700 "$OUT" "$OUT/keys"

# ---- pinned tools -----------------------------------------------------------------------------
# fetch <url> <sha256> <file>: downloads, checks the hash, and refuses on a mismatch.
fetch() {
  local url=$1 want=$2 file=$3
  if [ ! -f "$file" ]; then
    curl -fsSL --retry 3 -o "$file.part" "$url"
    mv "$file.part" "$file"
  fi
  local got
  got=$(sha256sum "$file" | cut -d' ' -f1)
  if [ "$got" != "$want" ]; then
    rm -f "$file"
    die "$url: sha256 $got is not the pinned $want; refusing to go on"
  fi
  say "sha256 ok: $(basename "$file") $got"
}
fetch "https://github.com/kubernetes-sigs/kind/releases/download/${KIND_VERSION}/kind-linux-amd64" \
  "$KIND_SHA256" "$BIN/kind"
fetch "https://dl.k8s.io/release/${KUBECTL_VERSION}/bin/linux/amd64/kubectl" \
  "$KUBECTL_SHA256" "$BIN/kubectl"
fetch "https://get.helm.sh/helm-${HELM_VERSION}-linux-amd64.tar.gz" "$HELM_SHA256" "$OUT/helm.tar.gz"
tar -xzf "$OUT/helm.tar.gz" -C "$BIN" --strip-components=1 linux-amd64/helm
fetch "https://agones.dev/chart/stable/agones-${AGONES_VERSION}.tgz" "$AGONES_CHART_SHA256" \
  "$OUT/agones-${AGONES_VERSION}.tgz"
fetch "https://raw.githubusercontent.com/projectcalico/calico/${CALICO_VERSION}/manifests/calico.yaml" \
  "$CALICO_MANIFEST_SHA256" "$OUT/calico-${CALICO_VERSION}.yaml"
chmod 0755 "$BIN/kind" "$BIN/kubectl" "$BIN/helm"
KIND="$BIN/kind"
KUBECTL="$BIN/kubectl"
HELM="$BIN/helm"
export KUBECONFIG="$OUT/kubeconfig"

# ---- the fixture server and the beacon, packed as PKG-03 server images ------------------------
# Built static (glibc's +crt-static) with the server-ship profile's settings, then packed by
# euc-package unchanged: FROM scratch, user 65532, no Dockerfile and no base image.
TARGET_DIR="$OUT/target"
SHIP=(--release --config profile.release.opt-level=3 --config 'profile.release.lto="thin"'
      --config profile.release.codegen-units=16 --config profile.release.debug=0
      --config profile.release.strip=false --target x86_64-unknown-linux-gnu)
# The build machine's folders are remapped as a shipping plan remaps them (PKG-15), or the pack
# refuses the binary for holding this machine's paths: least specific first, since rustc and the
# C compilers apply the last mapping that matches.
REMAP=()
for pair in "${HOME:-}=/home" "${RUSTUP_HOME:-${HOME:-}/.rustup}=/rustup" \
            "${CARGO_HOME:-${HOME:-}/.cargo}=/cargo" "$ENGINE=/build" "$TARGET_DIR=/target"; do
  from="${pair%=*}"
  case "$from" in ""|/|/.rustup|/.cargo) continue ;; esac
  REMAP+=("$pair")
done
SHIP_RUSTFLAGS="-C target-feature=+crt-static"
SHIP_CFLAGS=""
for pair in "${REMAP[@]}"; do
  SHIP_RUSTFLAGS="$SHIP_RUSTFLAGS --remap-path-prefix=$pair"
  SHIP_CFLAGS="${SHIP_CFLAGS:+$SHIP_CFLAGS }-ffile-prefix-map=$pair"
done
say "building the fixture server, the beacon, the services, the fleet probe, the key copier and the gateway (static, no tools)"
(cd "$ENGINE" && RUSTFLAGS="$SHIP_RUSTFLAGS" CFLAGS="$SHIP_CFLAGS" CXXFLAGS="$SHIP_CFLAGS" \
  CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_online --example fleet_fixture)
(cd "$ENGINE" && RUSTFLAGS="$SHIP_RUSTFLAGS" CFLAGS="$SHIP_CFLAGS" CXXFLAGS="$SHIP_CFLAGS" \
  CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_online_svc --bin online-beacon --bin online-accounts \
  --example fleet_probe)
# The init steps' key copier (PKG-16): std and libc only, packed FROM scratch the same way.
(cd "$ENGINE" && RUSTFLAGS="$SHIP_RUSTFLAGS" CFLAGS="$SHIP_CFLAGS" CXXFLAGS="$SHIP_CFLAGS" \
  CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_keycopy --bin euc-keycopy)
# The WebTransport gateway (TRAN-43, C8): packed the same way, run beside the fixture.
(cd "$ENGINE" && RUSTFLAGS="$SHIP_RUSTFLAGS" CFLAGS="$SHIP_CFLAGS" CXXFLAGS="$SHIP_CFLAGS" \
  CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_webtransport_gw --bin euc-webtransport-gw)
# The local CA's tool: a tools build for the host only, never packed.
(cd "$ENGINE" && cargo build -q -p euc_online_svc --features tools --bin euc-local-certs)
CERTS="${CARGO_TARGET_DIR:-$ENGINE/target}/debug/euc-local-certs"
REL="$TARGET_DIR/x86_64-unknown-linux-gnu/release"
rm -rf "$OUT/images"/*
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online --product fleet-fixture --binary "$REL/examples/fleet_fixture" --port 7777 \
  --no-symbols --out "$OUT/images")
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online_svc --product online-beacon --binary "$REL/online-beacon" \
  --port "$BEACON_PORT" --no-symbols --out "$OUT/images")
# The services and the probe, packed the same way (Q4: only here, for the local cluster, until
# PKG-17's services-ship profile). The descriptor's port is written as UDP; the Deployment
# declares its TCP ports itself.
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online_svc --product online-accounts --binary "$REL/online-accounts" \
  --port 50051 --no-symbols --out "$OUT/images")
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online_svc --product fleet-probe --binary "$REL/examples/fleet_probe" \
  --port 1 --no-symbols --out "$OUT/images")
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_keycopy --product key-copier --binary "$REL/euc-keycopy" \
  --port 1 --no-symbols --out "$OUT/images")
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_webtransport_gw --product webtransport-gw --binary "$REL/euc-webtransport-gw" \
  --port "$GATEWAY_PORT" --no-symbols --out "$OUT/images")
FIXTURE_OCI="$OUT/images/fleet-fixture-server-linux-x86_64.oci"
BEACON_OCI="$OUT/images/online-beacon-server-linux-x86_64.oci"
# descriptor <oci dir> <field>: one field of images/server.json.
descriptor() {
  python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' \
    "$1/images/server.json" "$2"
}
FIXTURE_DIGEST=$(descriptor "$FIXTURE_OCI" oci_digest)
FIXTURE_PORT=$(descriptor "$FIXTURE_OCI" health_port)
BEACON_DIGEST=$(descriptor "$BEACON_OCI" oci_digest)
SERVICES_OCI="$OUT/images/online-accounts-server-linux-x86_64.oci"
PROBE_OCI="$OUT/images/fleet-probe-server-linux-x86_64.oci"
SERVICES_DIGEST=$(descriptor "$SERVICES_OCI" oci_digest)
PROBE_DIGEST=$(descriptor "$PROBE_OCI" oci_digest)
KEYCOPY_OCI="$OUT/images/key-copier-server-linux-x86_64.oci"
KEYCOPY_DIGEST=$(descriptor "$KEYCOPY_OCI" oci_digest)
SERVICES_IMAGE="docker.io/euc/online-accounts@${SERVICES_DIGEST}"
PROBE_IMAGE="docker.io/euc/fleet-probe@${PROBE_DIGEST}"
KEYCOPY_IMAGE="docker.io/euc/key-copier@${KEYCOPY_DIGEST}"
FIXTURE_IMAGE="docker.io/euc/fleet-fixture@${FIXTURE_DIGEST}"
BEACON_IMAGE="docker.io/euc/online-beacon@${BEACON_DIGEST}"
GATEWAY_OCI="$OUT/images/webtransport-gw-server-linux-x86_64.oci"
GATEWAY_DIGEST=$(descriptor "$GATEWAY_OCI" oci_digest)
GATEWAY_IMAGE="docker.io/euc/webtransport-gw@${GATEWAY_DIGEST}"

# ---- the cluster ------------------------------------------------------------------------------
say "creating the kind cluster ${CLUSTER} (${NODE_IMAGE%%@*})"
# No --wait: the node is not Ready until Calico runs.
"$KIND" create cluster --name "$CLUSTER" --config "$HERE/kind.yaml" --image "$NODE_IMAGE" \
  --kubeconfig "$KUBECONFIG"
NODE="${CLUSTER}-control-plane"
NODE_IP=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$NODE")

# Images go into the node's containerd from the host: the node pulls nothing itself.
# load_image <ref>: pulls the pinned ref on the host and imports it into the node.
load_image() {
  local ref=$1 tag=$2
  docker pull -q "$ref" >/dev/null
  docker tag "$ref" "$tag"
  docker save "$tag" | docker exec -i "$NODE" ctr -n k8s.io images import --platform linux/amd64 - >/dev/null
}
for image in "${CALICO_IMAGES[@]}"; do
  load_image "quay.io/calico/$image" "quay.io/calico/${image%%@*}:${CALICO_VERSION}"
done
# The pinned manifest, changed only to run the loaded images, never pull, use the cluster's pod
# range and route without a tunnel (one node).
sed -e "s|image: docker.io/calico/\([a-z-]*\):${CALICO_VERSION}|image: quay.io/calico/\1:${CALICO_VERSION}|" \
  -e 's|imagePullPolicy: IfNotPresent|imagePullPolicy: Never|' \
  -e '/name: CALICO_IPV4POOL_IPIP/{n;s|"Always"|"Never"|}' \
  -e 's|# - name: CALICO_IPV4POOL_CIDR|- name: CALICO_IPV4POOL_CIDR|' \
  -e 's|#   value: "192.168.0.0/16"|  value: "10.244.0.0/16"|' \
  "$OUT/calico-${CALICO_VERSION}.yaml" > "$OUT/manifests/calico.yaml"
grep -q 'docker.io/calico' "$OUT/manifests/calico.yaml" && die "the Calico manifest still names Docker Hub images"
say "installing Calico ${CALICO_VERSION}"
"$KUBECTL" apply -f "$OUT/manifests/calico.yaml" >/dev/null
"$KUBECTL" -n kube-system rollout status daemonset/calico-node --timeout 300s >/dev/null \
  || die "Calico never became ready"
"$KUBECTL" wait --for=condition=Ready node --all --timeout 180s >/dev/null
"$KUBECTL" -n kube-system rollout status deployment/coredns --timeout 180s >/dev/null
for image in "${AGONES_IMAGES[@]}"; do
  load_image "$AGONES_REPO/$image" "$AGONES_REPO/${image%%@*}:${AGONES_VERSION}"
done
load_image "${INIT_IMAGE_TAG%%:*}@${INIT_IMAGE_DIGEST}" "$INIT_IMAGE_TAG"
# By the tag the pinned digest was loaded under: the node holds no other image of that name.
INIT_IMAGE="docker.io/$INIT_IMAGE_TAG"
# The OCI layouts, as euc-package wrote them, named by their manifest digests.
tar -C "$FIXTURE_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/fleet-fixture --digests --platform linux/amd64 - >/dev/null
tar -C "$BEACON_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/online-beacon --digests --platform linux/amd64 - >/dev/null
tar -C "$SERVICES_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/online-accounts --digests --platform linux/amd64 - >/dev/null
tar -C "$PROBE_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/fleet-probe --digests --platform linux/amd64 - >/dev/null
tar -C "$KEYCOPY_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/key-copier --digests --platform linux/amd64 - >/dev/null
tar -C "$GATEWAY_OCI" -cf - . | docker exec -i "$NODE" ctr -n k8s.io images import \
  --base-name docker.io/euc/webtransport-gw --digests --platform linux/amd64 - >/dev/null

say "installing Agones ${AGONES_VERSION}"
"$KUBECTL" create namespace agones-system >/dev/null
"$KUBECTL" create namespace "$NAMESPACE" >/dev/null
"$KUBECTL" create namespace "$SVC_NAMESPACE" >/dev/null
"$HELM" install agones "$OUT/agones-${AGONES_VERSION}.tgz" --namespace agones-system \
  --set agones.ping.install=false --set agones.allocator.install=false \
  --set agones.image.controller.pullPolicy=Never --set agones.image.extensions.pullPolicy=Never \
  --set agones.image.sdk.alwaysPull=false --set "gameservers.namespaces={${NAMESPACE}}" \
  --wait --timeout 6m >/dev/null

# The allocation API is Agones's aggregated API. On a host that answers outbound connections to
# addresses it does not know (a sandbox's network proxy, for one), the API server's first
# connection to the service's address, made before kube-proxy's rules exist, can reach the host
# instead of the pod and stay pooled, so the APIService never turns Available. Dropping that
# connection's conntrack entry inside the node makes the API server connect again, to the pod.
apiservice_available() {
  [ "$("$KUBECTL" get apiservice v1.allocation.agones.dev \
      -o jsonpath='{.status.conditions[?(@.type=="Available")].status}')" = True ]
}
for attempt in $(seq 1 60); do
  apiservice_available && break
  if [ "$attempt" = 20 ] || [ "$attempt" = 40 ]; then
    svc_ip=$("$KUBECTL" -n agones-system get service agones-controller-service -o jsonpath='{.spec.clusterIP}')
    say "the allocation API is not Available yet; dropping the node's stale connections to $svc_ip:443"
    docker exec "$NODE" conntrack -D -d "$svc_ip" -p tcp --dport 443 >/dev/null 2>&1 || true
  fi
  sleep 2
done
apiservice_available || die "Agones's allocation API (v1.allocation.agones.dev) never became Available"

# ---- keys -------------------------------------------------------------------------------------
# The connect-token key the services and the fixture share, and the services' master join key:
# 32 bytes each from the OS, written once into 0600 files. The fixture gets only the first.
head -c 32 /dev/urandom > "$OUT/keys/token-key"
head -c 32 /dev/urandom > "$OUT/keys/join-key"
chmod 0600 "$OUT/keys/token-key" "$OUT/keys/join-key"
"$KUBECTL" -n "$NAMESPACE" create secret generic euc-token-key \
  --from-file=token-key="$OUT/keys/token-key" >/dev/null

# The services' copies, each key in its own Secret in their namespace (C14).
"$KUBECTL" -n "$SVC_NAMESPACE" create secret generic euc-online-token-key \
  --from-file=token-key="$OUT/keys/token-key" >/dev/null
"$KUBECTL" -n "$SVC_NAMESPACE" create secret generic euc-online-join-key \
  --from-file=join-key="$OUT/keys/join-key" >/dev/null

# The local CA and the services' certificate, from euc_tls (C16): for the cluster name and the
# node's address, which the host-side test dials. Keys are 0600 under .out/keys.
mkdir -p "$OUT/keys/ca"
"$CERTS" ca "$OUT/keys/ca" | sed 's/^/up.sh: /'
TLS_FINGERPRINT=$("$CERTS" leaf "$OUT/keys/ca" "$OUT/keys/tls-1" \
  "euc-online-services.${SVC_NAMESPACE}.svc" "$NODE_IP" | sed -n 's/^fingerprint //p')
"$KUBECTL" -n "$SVC_NAMESPACE" create secret generic euc-online-tls \
  --from-file=tls.crt="$OUT/keys/tls-1.crt" --from-file=tls.key="$OUT/keys/tls-1.key" >/dev/null
# The wrong CA for the probe's refusal case (D5.4): the local CA in place of the cluster's.
"$KUBECTL" -n "$SVC_NAMESPACE" create configmap euc-test-ca \
  --from-file=ca.crt="$OUT/keys/ca/ca.crt" >/dev/null

# The gateway's own leaf (C4): P-256, valid 13 days, for the node's address, issued fresh on
# every run and never from the CA. Its SHA-256 is what the page pins; it is not secret. The key
# goes only into its own Secret in the fleet namespace, which only the init step mounts.
GATEWAY_SHA256=$("$CERTS" webtransport "$OUT/keys/gateway" "$NODE_IP" | sed -n 's/^sha256 //p')
[ -n "$GATEWAY_SHA256" ] || die "euc-local-certs printed no sha256 for the gateway's leaf"
GATEWAY_ISSUED=$(date +%s)
"$KUBECTL" -n "$NAMESPACE" create secret generic euc-gateway-tls \
  --from-file=tls.crt="$OUT/keys/gateway.crt" --from-file=tls.key="$OUT/keys/gateway.key" >/dev/null

"$KUBECTL" apply -f "$HERE/rbac.yaml" >/dev/null
say "the services' account may do (kubectl auth can-i --list):"
"$KUBECTL" auth can-i --list -n "$NAMESPACE" \
  --as "system:serviceaccount:${SVC_NAMESPACE}:euc-online-services" | sed 's/^/up.sh:   /'

# ---- fleets and beacons -----------------------------------------------------------------------
render() {
  sed -e "s|@REGION@|$2|g" -e "s|@IMAGE@|$3|g" -e "s|@PORT@|$4|g" -e "s|@HOST_PORT@|${5:-}|g" \
    -e "s|@PROTOCOL@|$PROTOCOL|g" -e "s|@UNJOINED@|$UNJOINED_S|g" -e "s|@KEYCOPY_IMAGE@|$KEYCOPY_IMAGE|g" \
    "$1"
}
# render_fleet <region>: the fleet with its gateway in GATEWAY_REGION, and without one elsewhere
# (the lines between the "gateway:" markers removed).
render_fleet() {
  if [ "$1" = "$GATEWAY_REGION" ]; then
    render "$HERE/fleet.yaml.in" "$1" "$FIXTURE_IMAGE" "$FIXTURE_PORT" \
      | sed -e "s|@GATEWAY_IMAGE@|$GATEWAY_IMAGE|g" -e "s|@GATEWAY_PORT@|$GATEWAY_PORT|g" \
        -e "s|@RELAY_SOURCE@|$RELAY_SOURCE|g" -e "s|@WEB_ORIGIN@|$WEB_ORIGIN|g" \
        -e "s|@GATEWAY_KEYCOPY_ARGS@|, \"/gateway-secret/tls.crt\", \"/gateway-tls/tls.crt\", \"/gateway-secret/tls.key\", \"/gateway-tls/tls.key\"|" \
        -e "s|@FIXTURE_GATEWAY_ARGS@|, \"--gateway\", \"$RELAY_SOURCE\"|"
  else
    render "$HERE/fleet.yaml.in" "$1" "$FIXTURE_IMAGE" "$FIXTURE_PORT" \
      | sed -e '/# gateway: begin/,/# gateway: end/d' \
        -e 's|@GATEWAY_KEYCOPY_ARGS@||' -e 's|@FIXTURE_GATEWAY_ARGS@||'
  fi
}
REGION_ARGS=()
for i in "${!REGIONS[@]}"; do
  region=${REGIONS[$i]}
  render_fleet "$region" > "$OUT/manifests/fleet-$region.yaml"
  grep -q '@[A-Z_]*@' "$OUT/manifests/fleet-$region.yaml" \
    && die "fleet-$region.yaml still holds a placeholder"
  render "$HERE/beacon.yaml.in" "$region" "$BEACON_IMAGE" "$BEACON_PORT" "${BEACON_HOST_PORTS[$i]}" \
    > "$OUT/manifests/beacon-$region.yaml"
  "$KUBECTL" apply -f "$OUT/manifests/fleet-$region.yaml" -f "$OUT/manifests/beacon-$region.yaml" >/dev/null
  REGION_ARGS+=("$region=$NODE_IP:${BEACON_HOST_PORTS[$i]}")
done
say "waiting for both fleets' servers to be Ready and the beacons to run"
for region in "${REGIONS[@]}"; do
  "$KUBECTL" -n "$NAMESPACE" rollout status "deployment/euc-beacon-$region" --timeout 120s >/dev/null
  for _ in $(seq 1 120); do
    ready=$("$KUBECTL" -n "$NAMESPACE" get fleet "euc-fixture-$region" -o jsonpath='{.status.readyReplicas}')
    [ "${ready:-0}" = 2 ] && break
    sleep 1
  done
  [ "${ready:-0}" = 2 ] || { "$KUBECTL" -n "$NAMESPACE" get gameservers,pods -o wide; die "fleet euc-fixture-$region never had 2 Ready servers"; }
done

# ---- the services -----------------------------------------------------------------------------
REGION_YAML=""
for arg in "${REGION_ARGS[@]}"; do
  REGION_YAML="${REGION_YAML:+$REGION_YAML, }\"--region\", \"$arg\""
done
sed -e "s|@IMAGE@|$SERVICES_IMAGE|g" -e "s|@KEYCOPY_IMAGE@|$KEYCOPY_IMAGE|g" \
  -e "s|@FLEET_IMAGE@|${FIXTURE_DIGEST#sha256:}|g" -e "s|@PROTOCOL@|$PROTOCOL|g" \
  -e "s|@REGION_ARGS@|$REGION_YAML|g" -e "s|@NODE_PORT@|$SVC_NODE_PORT|g" \
  "$HERE/services.yaml.in" > "$OUT/manifests/services.yaml"
# The host's address on kind's network: the node's default gateway.
HOST_IP=$(docker exec "$NODE" ip -4 route show default | awk '{print $3; exit}')
[ -n "$HOST_IP" ] || die "could not find the host's address on the kind network"
sed -e "s|@HOST_IP@|$HOST_IP|g" "$HERE/netpol.yaml.in" > "$OUT/manifests/netpol.yaml"
cp "$HERE/probe-job.yaml.in" "$OUT/manifests/probe-job.yaml.in"
"$KUBECTL" apply -f "$OUT/manifests/services.yaml" >/dev/null
say "waiting for the services to start (their fleet API self-check runs first)"
"$KUBECTL" -n "$SVC_NAMESPACE" rollout status deployment/euc-online-services --timeout 120s >/dev/null \
  || { "$KUBECTL" -n "$SVC_NAMESPACE" logs deployment/euc-online-services --all-containers || true; \
       die "the services never became ready"; }
"$KUBECTL" -n "$SVC_NAMESPACE" logs deployment/euc-online-services -c services | sed 's/^/up.sh: services: /'

# ---- what the tests read ----------------------------------------------------------------------
cat > "$OUT/cluster.env" <<EOF
namespace=$NAMESPACE
svc_namespace=$SVC_NAMESPACE
services=$NODE_IP:$SVC_NODE_PORT
node_ip=$NODE_IP
ca=$OUT/keys/ca/ca.crt
ca_dir=$OUT/keys/ca
certs=$CERTS
keys_dir=$OUT/keys
tls_fingerprint=$TLS_FINGERPRINT
services_image=$SERVICES_IMAGE
probe_image=$PROBE_IMAGE
init_image=$INIT_IMAGE
keycopy_image=$KEYCOPY_IMAGE
manifests=$OUT/manifests
fleet=euc-fixture
image=${FIXTURE_DIGEST#sha256:}
protocol=$PROTOCOL
regions=${REGION_ARGS[*]}
token_key=$OUT/keys/token-key
join_key=$OUT/keys/join-key
kubectl=$KUBECTL
kubeconfig=$KUBECONFIG
gateway_region=$GATEWAY_REGION
gateway_image=${GATEWAY_DIGEST#sha256:}
gateway_sha256=$GATEWAY_SHA256
gateway_issued=$GATEWAY_ISSUED
relay_source=$RELAY_SOURCE
web_origin=$WEB_ORIGIN
EOF
say "cluster up: Agones ${AGONES_VERSION} on Kubernetes ${KUBECTL_VERSION}, node ${NODE_IP}"
say "fixture image ${FIXTURE_IMAGE}"
say "beacon image ${BEACON_IMAGE}"
say "services image ${SERVICES_IMAGE}, on ${NODE_IP}:${SVC_NODE_PORT} over TLS (certificate ${TLS_FINGERPRINT})"
say "fleet probe image ${PROBE_IMAGE}"
say "key copier image ${KEYCOPY_IMAGE} (the init steps)"
say "gateway image ${GATEWAY_IMAGE} in ${GATEWAY_REGION}'s servers (leaf sha256 ${GATEWAY_SHA256}, page origin ${WEB_ORIGIN})"
say "for ONLN-05's old-mode test, start kubectl proxy with cluster/proxy.sh first"
say "run: EUC_ONLINE_CLUSTER=$OUT cargo test -p euc_online_svc --features tools --test cluster_services -- --ignored --test-threads 1"
say "then, after proxy.sh: the same with --test cluster, and the browser through the gateway:"
say "  EUC_ONLINE_CLUSTER=$OUT cargo run -p xtask -- web-net --cluster"
