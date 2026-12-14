# Local Agones cluster (ONLN-05, ONLN-18, TRAN-43)

These files bring up a **local kind cluster only**, for ONLN-05's and ONLN-18's cluster tests.
Deploying the
services, the server or the beacons anywhere else is a person's step, and nothing here is meant
for it. Nothing in this folder is secret: there is no key, token, kubeconfig, registry
credential, cloud project, external host name or game name in it.

```bash
cluster/up.sh                        # kind, Calico, Agones, the fleets and beacons, the services
EUC_ONLINE_CLUSTER=cluster/.out cargo test -p euc_online_svc --features tools \
  --test cluster_services -- --ignored --test-threads 1      # ONLN-18: the services in the cluster
cluster/proxy.sh                     # kubectl proxy, for ONLN-05's old-mode test only
EUC_ONLINE_CLUSTER=cluster/.out cargo test -p euc_online_svc --features tools \
  --test cluster -- --ignored --test-threads 1               # ONLN-05: the services on the host
EUC_ONLINE_CLUSTER=$PWD/crates/networking/euc_online_svc/cluster/.out \
  cargo run -p xtask -- web-net --cluster                    # TRAN-43: a browser through the gateway
cluster/down.sh                      # the proxy, the Jobs, the cluster, its keys and kubeconfig
cluster/run.sh 2>&1 | tee run.log    # all of it, with the commit header and the log greps
```

Run them from `engine/`. They need Linux on x86_64, Docker, curl, python3 and the engine's Rust
toolchain. Everything they write is under `.out/` (git-ignored); the keys are under `.out/keys`.

## What up.sh does

- **Pins.** kind v0.29.0, kubectl v1.33.1, helm v3.17.3, the `kindest/node:v1.33.1` image by
  digest, Calico v3.30.3's manifest and its three images by digest, the Agones 1.53.0 chart
  and its controller, extensions and SDK images by digest, and the chart's
  `alpine/kubectl:1.33.3` image (also the services test's `nc` probe pod) by digest. Each download is
  checked against the sha256 in the script; a mismatch stops it.
- **Preflight.** Linux, x86_64, Docker running, no cluster of the same name. On cgroup v1 it
  says so and goes on: Kubernetes 1.33's kubelet still runs there (deprecated); a pin past 1.34
  needs cgroup v2.
- **Calico, not kindnet.** `kind.yaml` turns off kind's own CNI: kindnet enforces
  NetworkPolicy with nftables' `queue` verdict, which some hosts' kernels lack, and ONLN-18's
  policy test never skips (C17). up.sh applies Calico's pinned manifest, changed only to run the
  loaded images (`quay.io`, the same digests as Docker Hub's), never pull, use the pod range
  `10.244.0.0/16` and route without a tunnel.
- **Images.** The fixture server (`euc_online/examples/fleet_fixture.rs`) and `online-beacon`
  are built static with the `server-ship` profile's settings and packed by
  `euc-package package --target linux-server` (PKG-03), without `tools`, unmodified: `FROM
  scratch`, user 65532, no Dockerfile and no base image. The OCI layouts are imported into the
  node by their manifest digests from `images/server.json`, and the Fleet names the fixture by
  that digest. `online-accounts`, the `fleet_probe` example and the key copier
  (`euc-keycopy`, PKG-16) are built and packed the same way, without `tools`, and so is the
  WebTransport gateway (`euc-webtransport-gw`, TRAN-43), named in the Fleet by its digest. The node pulls nothing: every image is pulled on the host and loaded.
- **Agones** without its ping and allocator services, so nothing of Agones is exposed outside
  the cluster. Game servers run in namespace `euc`.
- **Keys.** The connect-token key and the services' master join key: 32 bytes each from the OS,
  in 0600 files under `.out/keys`. The Secret `euc-token-key` holds only the connect-token key;
  the fleet's init step copies it with the engine's key copier (`euc-keycopy`, FROM scratch: no
  shell, no lookup, a new 0600 file, no link followed out of the Secret's folder) to a file owned
  by 65532 in a memory `emptyDir`, mounted
  into the server with `subPath`, so `read_key_file`'s rules hold unchanged. The init step mounts
  an empty directory over the service-account token's path, as Agones does for the game-server
  container, so no container but Agones's sidecar holds a Kubernetes credential. The services'
  init step copies their two keys the same way.
- **RBAC.** `rbac.yaml`'s account `euc-online-services`, in the services' namespace
  `euc-online`, may create allocations and get and delete game servers in `euc`, and nothing
  else; `up.sh` prints `kubectl auth can-i --list` for it. `euc-online-no-role` has no Role, for
  the 403 refusal. Neither account mounts a token by default.
- **The services** (`services.yaml.in`) run in `euc-online`: the packed image by digest, user
  65532, read-only root, no capabilities. Their TLS pair comes from a local CA that
  `euc-local-certs` (a tools-only binary over `euc_tls`) writes under `.out/keys/ca`, for the
  service's cluster name and the node's address, in the Secret `euc-online-tls`, mounted as a
  volume so a rotated Secret reaches the service. Each key is in its own Secret in `euc-online`,
  copied by the init step into a memory `emptyDir`. The service account's token (an hour) and
  the cluster CA come through one projected volume mounted only in the services container; the
  services sign in to the API with it (`--fleet agones-in-cluster`) and check it once at start
  (D1): up.sh waits for the rollout and prints the "ready" line. A NodePort (30051) carries the
  gRPC port to the host. `netpol.yaml.in`, rendered with the host's address on kind's network,
  is applied by the cluster test after its control probe, not by up.sh. **Its `ipBlock` rule
  for the host's address is for the kind tests only.** A production policy has no `ipBlock`:
  it admits the gRPC port only from the ingress, named by its namespace and by a pod selector
  for the ingress controller's pods (a namespace alone admits every pod in it), limits the
  health port to the kubelet's source where the CNI allows it, and is checked by a person with
  a control probe before any exposure.
- **The probe** (`probe-job.yaml.in`): the cluster test renders one Job per `fleet_probe` run,
  in `euc-online`, with only the projected token and CA, to allocate and release as the
  services' account and to show each refusal.
- **Fleets and beacons.** One Fleet per region (`local-a`, `local-b`), labelled
  `eucalyptus.dev/fleet: euc-fixture` and `eucalyptus.dev/region`, UDP with the Dynamic port
  policy on the image's exposed port, and a hardened security context. One beacon per region
  answers on the node's address at 40101 and 40102. There are no kind port mappings: the tests
  reach the node's address on the Docker network.
- **The WebTransport gateway (TRAN-43, `reviews/tran43-design-ruling.md`).** `local-a`'s servers
  run a second container, `gateway`, on the pod's loopback: an Agones port named `gateway`
  (Dynamic, UDP, `container: gateway`) beside the server's `game` (`container: server`; the
  GameServer's `container: server` keeps Agones's health and SDK with the server). It relays
  from `127.0.0.13`, which the fixture trusts (`--gateway`), to the game port, admits one page
  origin (`http://127.0.0.1:47811`, in `cluster.env`) on `/play`, and has the server's security
  context and no service-account token. Its TLS leaf is P-256, valid 13 days (Chrome refuses to
  pin a longer one), for the node's address, issued fresh on every run by `euc-local-certs
  webtransport` and never from the CA; its SHA-256, which the page pins, goes to `cluster.env`.
  The pair is in its own Secret `euc-gateway-tls`, mounted only in the init step, whose copier
  writes both files to a separate memory `emptyDir` that only the gateway mounts; the gateway
  never mounts the connect-token key. Kubernetes has no pod field for the open-file limit: the
  gateway raises its own soft limit to `net.gateway.max_ports` plus 64 within the hard limit
  and logs it, so the runtime's hard limit must allow that (common runtimes allow 524,288 or
  more). `local-b`'s template has the lines between the `gateway:` markers removed, so its
  servers take UDP players only.
- **The API on loopback, for the old mode only.** `proxy.sh` starts `kubectl proxy` on
  `127.0.0.1` with an OS-chosen port, as the services' account, and adds it to `cluster.env`
  for ONLN-05's test, which runs the services on the host with `--fleet agones --fleet-api`
  (tools builds only). The default run does not start it.

## What the tests check

- `cluster_services` (ONLN-18): the "ready" line and `fleet_api: ok` on `/healthz`; only the
  services container mounts the projected volume; TLS on the NodePort with the local CA's
  certificate, a gRPC answer over it, and no HTTP answer to plain HTTP; a second leaf from the
  same CA, put in the Secret, seen by new connections without a restart; the NetworkPolicy's
  three steps (a control probe connects, the same probe is refused once the policy is applied,
  a probe from `euc-ingress` connects) and the host still connecting; the probe allocating and
  releasing, with the annotations read by JSONPath and the join key matched to the probe's
  BLAKE3 commitment; and five refusals: no token, a token for another audience (401), the
  account with no Role (403), the local CA in place of the cluster's, and the real image with a
  wrong-audience token stopping at its self-check.
- `cluster` (ONLN-05): allocation, admission and release through the services on the host, and
  each region's beacon.
- `xtask web-net --cluster` (TRAN-43; needs `proxy.sh`): the services on the host join a session
  in `local-a` over WebTransport; the allocation's `web_gateway` must be the GameServer's
  `https://<node>:<gateway port>/play`, the pod must run the gateway image by digest, and the
  gateway must mount only its TLS volume and the token mask. Headless Chromium opens that URL,
  pinned by hash, with the token only in the URL fragment; the fixture must admit the page
  relayed from `127.0.0.13` with no relay fault, the session must end and Agones remove the
  server, and the gateway's log must show a soft limit of at least 1,088, one session and no
  refused or dropped datagram, with `restartCount` 0. No log (the services', the fixture's, the
  gateway's, the sidecar's, Agones's, the page's) may hold the token, the session's join key or
  the gateway's TLS key. It fails when the leaf is near its 13 days: re-run up.sh.
- `run.sh` greps its whole log for the keys' hex, every line of the TLS keys, a join-key
  annotation value and a service-account token, and fails if one is there.

Two host-specific settings, both inside the kind node only: `kind.yaml` sets containerd's
`restrict_oom_score_adj`, for hosts that refuse a lower `oom_score_adj`, and `up.sh` drops a
stale conntrack entry inside the node when Agones's allocation API does not turn Available,
for hosts whose network answers connections to unknown addresses.
