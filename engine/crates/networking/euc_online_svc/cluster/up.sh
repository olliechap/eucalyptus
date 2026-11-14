#!/usr/bin/env bash
# Brings up the local kind cluster ONLN-05's cluster test runs against: Agones, one fleet of the
# fixture server and one ping beacon in each of two regions, and `kubectl proxy` on loopback.
#
#   cluster/up.sh            # then: EUC_ONLINE_CLUSTER=cluster/.out cargo test ... (see the end)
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
# The chart's own hook image, also the fleet's init step that copies the key to a 0600 file.
INIT_IMAGE_TAG=alpine/kubectl:1.33.3
INIT_IMAGE_DIGEST=sha256:2c59a3f0726c97a9c3b98d8b5321bbaf66694252c32727f1d8f721dba82f3af0

# The fixture's transport protocol id, and how long an allocated server waits for its first
# player before it shuts down (online.allocation_timeout_s plus net.token_expiry_s).
PROTOCOL=$((0x4555435f464c4545))
UNJOINED_S=60
# The two regions and their beacons' host ports.
REGIONS=(local-a local-b)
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
say "building the fixture server and the beacon (static)"
(cd "$ENGINE" && RUSTFLAGS="-C target-feature=+crt-static" CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_online --example fleet_fixture)
(cd "$ENGINE" && RUSTFLAGS="-C target-feature=+crt-static" CARGO_TARGET_DIR="$TARGET_DIR" \
  cargo build -q "${SHIP[@]}" -p euc_online_svc --bin online-beacon)
REL="$TARGET_DIR/x86_64-unknown-linux-gnu/release"
rm -rf "$OUT/images"/*
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online --product fleet-fixture --binary "$REL/examples/fleet_fixture" --port 7777 \
  --no-symbols --out "$OUT/images")
(cd "$ENGINE" && cargo run -q -p euc_package --bin euc-package -- package --target linux-server \
  --game euc_online_svc --product online-beacon --binary "$REL/online-beacon" \
  --port "$BEACON_PORT" --no-symbols --out "$OUT/images")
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
FIXTURE_IMAGE="docker.io/euc/fleet-fixture@${FIXTURE_DIGEST}"
BEACON_IMAGE="docker.io/euc/online-beacon@${BEACON_DIGEST}"

# ---- the cluster ------------------------------------------------------------------------------
say "creating the kind cluster ${CLUSTER} (${NODE_IMAGE%%@*})"
"$KIND" create cluster --name "$CLUSTER" --config "$HERE/kind.yaml" --image "$NODE_IMAGE" \
  --kubeconfig "$KUBECONFIG" --wait 180s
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

say "installing Agones ${AGONES_VERSION}"
"$KUBECTL" create namespace agones-system >/dev/null
"$KUBECTL" create namespace "$NAMESPACE" >/dev/null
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

"$KUBECTL" apply -f "$HERE/rbac.yaml" >/dev/null
say "the services' account may do (kubectl auth can-i --list):"
"$KUBECTL" auth can-i --list -n "$NAMESPACE" \
  --as "system:serviceaccount:${NAMESPACE}:euc-online-services" | sed 's/^/up.sh:   /'

# ---- fleets and beacons -----------------------------------------------------------------------
render() {
  sed -e "s|@REGION@|$2|g" -e "s|@IMAGE@|$3|g" -e "s|@PORT@|$4|g" -e "s|@HOST_PORT@|${5:-}|g" \
    -e "s|@PROTOCOL@|$PROTOCOL|g" -e "s|@UNJOINED@|$UNJOINED_S|g" -e "s|@INIT_IMAGE@|$INIT_IMAGE|g" \
    "$1"
}
REGION_ARGS=()
for i in "${!REGIONS[@]}"; do
  region=${REGIONS[$i]}
  render "$HERE/fleet.yaml.in" "$region" "$FIXTURE_IMAGE" "$FIXTURE_PORT" \
    > "$OUT/manifests/fleet-$region.yaml"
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

# ---- the API on loopback ----------------------------------------------------------------------
# The proxy impersonates the services' account, so the services (and the cluster test) allocate
# and release with rbac.yaml's rights and nothing more (reviews/onln05-pr432-review.md, F2).
"$KUBECTL" proxy --address 127.0.0.1 --port 0 \
  --as "system:serviceaccount:${NAMESPACE}:euc-online-services" > "$OUT/proxy.log" 2>&1 &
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

# ---- what the tests read ----------------------------------------------------------------------
cat > "$OUT/cluster.env" <<EOF
api=$API
namespace=$NAMESPACE
fleet=euc-fixture
image=${FIXTURE_DIGEST#sha256:}
protocol=$PROTOCOL
regions=${REGION_ARGS[*]}
token_key=$OUT/keys/token-key
join_key=$OUT/keys/join-key
kubectl=$KUBECTL
kubeconfig=$KUBECONFIG
EOF
say "cluster up: Agones ${AGONES_VERSION} on Kubernetes ${KUBECTL_VERSION}, node ${NODE_IP}, API ${API}"
say "fixture image ${FIXTURE_IMAGE}"
say "beacon image ${BEACON_IMAGE}"
say "run: EUC_ONLINE_CLUSTER=$OUT cargo test -p euc_online_svc --features tools --test cluster -- --ignored --test-threads 1"
