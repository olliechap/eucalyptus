# Local Agones cluster (ONLN-05)

These files bring up a **local kind cluster only**, for ONLN-05's cluster test. Deploying the
services, the server or the beacons anywhere else is a person's step, and nothing here is meant
for it. Nothing in this folder is secret: there is no key, token, kubeconfig, registry
credential, cloud project, external host name or game name in it.

```bash
cluster/up.sh                        # kind, Agones, two regions' fleets and beacons, kubectl proxy
EUC_ONLINE_CLUSTER=cluster/.out cargo test -p euc_online_svc --features tools \
  --test cluster -- --ignored --test-threads 1
cluster/down.sh                      # the cluster, its keys and its kubeconfig
cluster/run.sh 2>&1 | tee run.log    # all three, with the commit header, for a Built note
```

Run them from `engine/`. They need Linux on x86_64, Docker, curl, python3 and the engine's Rust
toolchain. Everything they write is under `.out/` (git-ignored); the keys are under `.out/keys`.

## What up.sh does

- **Pins.** kind v0.29.0, kubectl v1.33.1, helm v3.17.3, the `kindest/node:v1.33.1` image by
  digest, the Agones 1.53.0 chart and its controller, extensions and SDK images by digest, and
  the chart's `alpine/kubectl:1.33.3` image (also the fleet's init step) by digest. Each
  download is checked against the sha256 in the script; a mismatch stops it.
- **Preflight.** Linux, x86_64, Docker running, no cluster of the same name. On cgroup v1 it
  says so and goes on: Kubernetes 1.33's kubelet still runs there (deprecated); a pin past 1.34
  needs cgroup v2.
- **Images.** The fixture server (`euc_online/examples/fleet_fixture.rs`) and `online-beacon`
  are built static with the `server-ship` profile's settings and packed by
  `euc-package package --target linux-server` (PKG-03), without `tools`, unmodified: `FROM
  scratch`, user 65532, no Dockerfile and no base image. The OCI layouts are imported into the
  node by their manifest digests from `images/server.json`, and the Fleet names the fixture by
  that digest. The node pulls nothing: every image is pulled on the host and loaded.
- **Agones** without its ping and allocator services, so nothing of Agones is exposed outside
  the cluster. Game servers run in namespace `euc`.
- **Keys.** The connect-token key and the services' master join key: 32 bytes each from the OS,
  in 0600 files under `.out/keys`. The Secret `euc-token-key` holds only the connect-token key;
  the fleet's init step copies it to a 0600 file owned by 65532 in a memory `emptyDir`, mounted
  into the server with `subPath`, so `read_key_file`'s rules hold unchanged. The init step mounts
  an empty directory over the service-account token's path, as Agones does for the game-server
  container, so no container but Agones's sidecar holds a Kubernetes credential. The init step's
  `alpine/kubectl` image is for the local cluster only: before any deployment beyond it, an
  engine-built static copier packed `FROM scratch` replaces it.
- **RBAC.** `rbac.yaml`'s account may create allocations and get and delete game servers, and
  nothing else; `up.sh` prints `kubectl auth can-i --list` for it. `kubectl proxy` impersonates
  that account (`--as`), so the services, and the cluster test through them, allocate and release
  with exactly these rights.
- **Fleets and beacons.** One Fleet per region (`local-a`, `local-b`), labelled
  `eucalyptus.dev/fleet: euc-fixture` and `eucalyptus.dev/region`, UDP with the Dynamic port
  policy on the image's exposed port, and a hardened security context. One beacon per region
  answers on the node's address at 40101 and 40102. There are no kind port mappings: the tests
  reach the node's address on the Docker network.
- **The API on loopback.** `kubectl proxy` on `127.0.0.1` with an OS-chosen port, as the
  services' account, which the services' `--fleet-api` names.

Two host-specific settings, both inside the kind node only: `kind.yaml` sets containerd's
`restrict_oom_score_adj`, for hosts that refuse a lower `oom_score_adj`, and `up.sh` drops a
stale conntrack entry inside the node when Agones's allocation API does not turn Available,
for hosts whose network answers connections to unknown addresses.
