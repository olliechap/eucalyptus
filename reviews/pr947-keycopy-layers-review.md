# PR #947: `euc_keycopy` in `engine/layers.ron` (architect and security review)

**Who decided:** the Decision Maker agent, as delegated architect and security, under Ollie's standing instruction (cmsg_01LTfZgig7JEGHXLqUk7Vi14Mvgt6pMUEiwt1YzedS1BPg). Date: 2026-12-08.

**Verdict: APPROVED WITH CONDITIONS.** The `layers.ron` line `"euc_keycopy": 5` and its comment are approved as written. Two conditions, C1 and C2, must be met before merge. N1 to N3 are nits and do not block.

## What I reviewed

**The PR.** `pull/947/head` is e2644f4e, on main 5b153107. It has four commits:
- d2b5108c VOX-15;
- 2f9b4331 PROC-12;
- 8b16f92c PKG-16, the copier;
- e2644f4e PKG-16, docs.

I read the PKG-16 part in full:
- `engine/layers.ron`;
- `engine/Cargo.toml` and `Cargo.lock`;
- `euc_keycopy`'s `Cargo.toml`, `src/lib.rs`, `src/bin/euc-keycopy.rs` and `tests/copy.rs`;
- `euc_package/tests/server_image.rs`;
- the cluster's `fleet.yaml.in`, `services.yaml.in`, `up.sh` and `README.md`;
- the packaging module spec's diff.

**Layer rules.** README §5 and §7.1. In the PR head's tree:
- `cargo run -p xtask -- check-deps` gives "layer check ok", exit 0;
- `check-server` gives "server check ok", exit 0;
- `cargo test -p euc_keycopy` passes 9 of 9;
- `cargo clippy -p euc_keycopy --all-targets -D warnings` is clean.

These ran on a `git archive` copy of the PR head in scratch, with a scratch target dir that was deleted afterwards. The repository was not touched.

**cargo-deny.** It is not installed here. The PR's comment reports the full gate, cargo-deny included, as `ci ok` at e2644f4e.

## 1. The `layers.ron` entry

**L5 is right.**
- The crate belongs to packaging and deployment (build-ops), which is L5 ("Product and services: online backend, builds, packaging, live ops"). The module spec's Crate(s) row now names it, beside `euc_package` and `euc_build` at 5.
- It depends on no `euc_*` crate, so check-deps would accept any layer. The placement is about who may depend on it.
- L0 is for leaf crates that many layers link (formats, codecs, the DDC, TLS). Nothing should link a key copier. At L5, rule 1 keeps every L0 to L4 crate from depending on it, and only L5 peers (none are named) and L6 could.
- It needs no peer edge and has none.
- L6 would be wrong: L6 is tooling, "never linked into shipping runtime", and this binary ships in a server pod.

**`side = "server"` and `ships = true` are right.**
- It runs only in a server pod's init step, packed `FROM scratch` by `euc-package --target linux-server`.
- `the_key_copier_s_closure_packs` proves that its closure is `euc_keycopy` alone, with side `server` and no tools, editor or test-only feature.
- `check-server` counts it among the server crates that link no presentation code and no async runtime.

**The comment** states its owner WP, its dependencies (std and libc) and how it is packed. Approved.

## 2. The crate's security

The crate does what it claims.

| Point | Finding |
|---|---|
| Target | `create_new(true)` (`O_CREAT \| O_EXCL`) with `O_NOFOLLOW`. An existing file, folder or link at the target is refused (`TargetExists`, including `ELOOP`) and is never followed, replaced or written through. It is created 0600 and set to 0600 again on the handle, whatever the umask. It is written, then `sync_all`. A failed write removes the target. Tests: `an_existing_target_is_refused_and_kept`, `a_link_at_the_target_is_refused_and_not_written_through`. |
| Source confined to its folder | The named parent is canonicalized, the source is canonicalized, and `starts_with` is checked. A Secret volume's `key -> ..data/key -> ..<ts>/key` resolves inside, and a link out is refused (`a_source_link_out_of_its_folder_is_refused`). |
| Opening the source | It opens the resolved path with `O_NOFOLLOW \| O_NONBLOCK`, then checks *the opened handle's* metadata: it must be a regular file of at most 64 KiB. A FIFO opens without blocking and is refused, and a folder is refused (`a_source_that_is_not_a_regular_file_is_refused`). |
| The 64 KiB cap | It is checked on the handle and again on the bytes read (`take(MAX + 1)`), so a file that grows between `fstat` and the read is still refused (`a_large_source_is_refused`). The allocation is at most 64 KiB. |
| TOCTOU | The type and size are checked on the handle, not the path, so they hold. The window between `canonicalize` and `open` matters only for non-final path components, and a change there needs write access to the Secret volume, which is read-only to the pod. kubelet's atomic `..data` swap can only make the open fail (ENOENT), and the init step is retried, failing closed. The same holds for a hard link planted in the source folder. Accepted as residual. |
| `forbid(unsafe_code)`, libc | Both the crate attribute and `[lints.rust]` forbid unsafe code. `libc` is used only for the constants `O_NOFOLLOW`, `O_NONBLOCK` and `ELOOP`, with no foreign call. It is unix-only, and a non-unix build refuses with `Unsupported`. |
| Error output | `CopyError` holds paths, lengths and `io::Error`s, never bytes. `Display` prints the path and the reason, and `Debug` holds no buffer. The binary prints only to stderr, and only on failure. No key byte can reach a log. C2 pins this with a test. |
| Arguments | Positional `SRC DST` pairs only: no option, no shell, no `PATH`, no user or group lookup. A malformed list exits 2 with the usage line. |
| Licence and deny | No new third-party crate. `libc` (MIT OR Apache-2.0) is already a workspace dependency. |

## 3. The manifest change

- **Image.** `alpine/kubectl` with `sh -c "umask 077 && cp … && chmod …"` is replaced by the engine-built `euc-keycopy` image. It is `FROM scratch`, pinned by its OCI manifest digest, and has `imagePullPolicy: Never`. `args` fill the image's empty `Cmd` after its `Entrypoint` (the binary), so no shell is involved. The `alpine/kubectl` image now remains only for the services test's `nc` probe pod, which is local-cluster test tooling.
- **Privileges.** These are unchanged and already minimal on both init containers:
  - `runAsNonRoot`, `runAsUser` and `runAsGroup` 65532;
  - `readOnlyRootFilesystem`;
  - `allowPrivilegeEscalation: false`;
  - `capabilities.drop: ["ALL"]`.

  The Secrets are mounted `readOnly`. The service-account token path is masked with an empty read-only volume, so the init step holds no Kubernetes credential.
- **Ownership.** The target is created by uid 65532, so it is owned by 65532 with mode 0600, in the memory `emptyDir`, which is what `read_key_file`'s rules expect unchanged. The services' init step copies its two keys in one run, and the first failure stops it with a non-zero exit, so the pod does not start.
- **Logs.** The manifests and `up.sh` carry paths only. The copier writes no key bytes anywhere but the target. `up.sh` prints the image's digest, not a key.

## Conditions (before merge)

- **C1. Docs.** Add `euc_keycopy` to README §6's crate tree: `build-ops/(euc_build, euc_package + euc_keycopy, euc_telemetry + euc_telemetry_svc)`. The module spec's Crate(s) row already names it, and the layout tree should match it.
- **C2. A test that no key byte reaches the output.** In `tests/copy.rs`, give `the_binary_copies_and_reports_a_refusal` (or a new test) a source with a recognisable key. Then assert that the binary's stdout is empty and its stderr does not contain the key's bytes, for one refusal (target exists) and one I/O failure (the target's folder missing). This pins the property this review relies on.

## Nits (non-blocking)

- **N1.** A source named in `/` has `/` as its folder, so the confinement is vacuous. The arguments come from the manifest, so this is not an attack path. Still, refusing a source whose named folder is the root, or which has a `..` component, would make "within its own folder" always mean the Secret's folder.
- **N2.** `euc-package --target linux-server` needs `--port`, so the copier's image declares `ExposedPorts 1/udp`. This is harmless, because the init container opens no port. A product kind without a port could come later.
- **N3.** On a failed write the target is removed by path. That is fine in a pod-private `emptyDir`. Unlinking through the parent directory's handle would be needed only if the copier ever ran in a shared folder.

## Approval line

APPROVED WITH CONDITIONS (architect and security, delegated): `engine/layers.ron` gains `"euc_keycopy": 5` with its comment. That is L5, the packaging module's layer, a leaf with no peers, `side = "server"`. The copier and the manifest change are approved on C1 (README §6 tree) and C2 (a test that no key byte reaches stdout or stderr). N1 to N3 do not block.
