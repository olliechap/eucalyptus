# TRAN-48 ruling

**Date:** 2026-12-20
**By:** Decision Maker, on Ollie's delegation (the owner is away; this ruling is acted on directly)
**WP:** TRAN-48 "Hybrid post-quantum key exchange in `euc_tls`" (`docs/game-engine/build/networking/transport.md`), P5, M, depends on TRAN-40 (done)
**Base:** origin/main `5d0069379`. The highest WP number in the transport build spec there is TRAN-48.
**Verdict:** TRAN-48 is **not blocked**. Add RustCrypto `ml-kem` 0.3.8 under the conditions below and build X25519MLKEM768 (RFC 10024) in `euc_tls` on top of ring's provider. Crypto and handshake changes need a person's review (module rule 3). That review is still required before `done` (point 5).

This file is the crate ruling the WP asks for. The implementer copies it to `reviews/tran48-ruling.md` in the PR.

---

## Facts checked (2026-12-19/20)

| Question | Finding | Source |
|---|---|---|
| Latest `ml-kem` | **0.3.8**, released 2026-12-12. It is a stable release, not an rc or pre-release; the 0.3.0 line went stable on 2026-04-28. Licence `Apache-2.0 OR MIT`. MSRV 1.89, which is below our 1.99; the crate's policy lets a patch release raise the MSRV. Features: `alloc` (default), `getrandom`, `hazmat`, `pem`, `pkcs8`, `zeroize`. | [crates.io/ml-kem](https://crates.io/crates/ml-kem), [docs.rs](https://docs.rs/crate/ml-kem/latest/) |
| Audit | The README says: "The implementation contained in this crate has never been independently audited!" Its tests run NIST ACVP keyGen and encapDecap vectors, Wycheproof, and an "accumulated" vector test. | `ml-kem-0.3.8/README.md`, `tests/` |
| Constant time | Decapsulation's implicit rejection uses `ctutils` `ct_eq`/`ct_select`. 0.3.3 removed secret-dependent CBD table lookups. 0.3.4 hardened reduction, equality and zeroisation. 0.3.5 and 0.3.7 fixed timing on Cortex-M3 and RV32I, which are not our targets. 0.3.8 adds runtime-detected AVX2 and NEON NTTs: about 730 lines of `unsafe` intrinsics in `src/algebra/montgomery{,/avx2,/neon}.rs`, with no opt-out feature. | `ml-kem-0.3.8/CHANGELOG.md`, source |
| Advisories | RustSec has none for `ml-kem`, `kem` or `module-lattice` (advisory-db `c5d0516`, 2026-12-19), and RustCrypto/KEMs has no GitHub security advisories. The advisories that touch its tree are all patched below the versions we lock: `keccak` RUSTSEC-2026-0012 (fixed at ≥ 0.1.6; we lock 0.2.4), `cmov` RUSTSEC-2026-0003 (≥ 0.4.4; we lock 0.5.4), `ctutils` RUSTSEC-2026-0385 (≥ 0.4.4; we lock 0.4.7). | [RustSec advisory-db](https://github.com/RustSec/advisory-db), [KEMs advisories](https://github.com/RustCrypto/KEMs/security/advisories) |
| Adoption | `ml-kem`: 24.8 M downloads and 300 reverse dependencies, including `age`, `pgp` and `hpke`. `libcrux-ml-kem`: 6.4 M and 48. | crates.io API |
| wasm32 | `ml-kem` 0.3.8 with features `zeroize,hazmat` passes `cargo check --target wasm32-unknown-unknown` (scratch copy). | local check |
| Does rustls 0.23.49 offer X25519MLKEM768 without aws-lc-rs? | **No.** `X25519MLKEM768` exists only in `rustls::crypto::aws_lc_rs`. `rustls-post-quantum` 0.2.4 and 0.3.0-dev.2 both depend on `aws-lc-rs`, which we ban. ring 0.17.14 (the latest) has no ML-KEM. rustls 0.23.48 deprecated `ring::default_provider()` for "no support for post-quantum algorithms". | rustls 0.23.49 source, [rustls-post-quantum](https://crates.io/crates/rustls-post-quantum) |
| Does rustls 0.24 drop ring? | **No.** 0.24 is still pre-release (0.24.0-dev.4, 2026-12-18; the stable line is 0.23.49). It moves ring's provider into a separate crate, [`rustls-ring`](https://crates.io/crates/rustls-ring) (0.24.0-dev.3), maintained in the rustls repository. The WP's "taken sooner if rustls 0.24 drops ring" trigger has not fired. The move is follow-up TRAN-49 (point 6). | crates.io API |
| Codepoint and status | X25519MLKEM768 = **0x11EC** (4588). Published as **RFC 10024**, Proposed Standard, August 2026 (formerly draft-ietf-tls-ecdhe-mlkem-05). The client share is the ML-KEM-768 encapsulation key (1184 bytes) then X25519 (32 bytes), 1216 bytes in all. The server share is the ML-KEM ciphertext (1088) then X25519 (32), 1120 in all. The secret is the ML-KEM shared secret (32) then the X25519 secret (32). The server MUST run the FIPS 203 §7.2 encapsulation key check. Both sides MUST check the ciphertext length and run the X25519 all-zero check. | [RFC 10024](https://www.rfc-editor.org/info/rfc10024), [datatracker](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/) |
| Downgrade via key-share hints | RUSTSEC-2026-0349: an unauthenticated ServerHello could pin later connections to X25519. Fixed in rustls ≥ 0.23.46; we are on 0.23.49. A rustls 0.23.49 server ranks hybrid groups first and sends a HelloRetryRequest when the client supports the hybrid but sent only an X25519 share (checked in the prototype below). | [RUSTSEC-2026-0349](https://github.com/rustls/rustls/pull/3355) |

**Prototype (scratch, not for the repo).** I resolved `ml-kem` into a copy of `5d0069379` and built the design in point 2 as a test: `/tmp/tran48-scratch/engine/crates/networking/euc_tls/tests/pq_proto.rs`. All of these passed:

- Both sides ours: X25519MLKEM768, no HelloRetryRequest.
- Server with only the hybrid: X25519MLKEM768.
- Server with only X25519: X25519, no HelloRetryRequest.
- Client with only the hybrid, and client with only X25519, against ours: each completes on its group.
- Server with only P-384: completes after a HelloRetryRequest.
- Client that supports the hybrid but sends only an X25519 share: our server's HelloRetryRequest moves it to X25519MLKEM768.
- Every wrong-length share, and an encapsulation key that fails the modulus check, gives `Err` with no panic.

Release timing on a 4-vCPU Xeon @ 2.30 GHz: a client `start` takes about 35 µs and a server `start_and_complete` about 70 µs. ring's X25519 `start` alone takes about 20 µs.

`cargo deny check` (0.20.2) with the `deny.toml` changes in point 1 reports `advisories ok, bans ok, licenses ok, sources ok`.

---

## 1. Crate decision: add `ml-kem` 0.3.8

**Decided.** RustCrypto `ml-kem`, pinned to the 0.3 minor line from 0.3.8: `ml-kem = { version = "0.3.8", default-features = false, features = ["zeroize", "hazmat"] }` in `[workspace.dependencies]`. `Cargo.lock` holds 0.3.8.

**Why not an `=` pin.** AGENTS.md keeps `=` pins for crates whose output bytes are goldens. ML-KEM output is randomised and no golden depends on it. Instead, **any change to the locked `ml-kem`, `module-lattice` or `keccak` version is a crypto change**: it needs a person's review (module rule 3), like a rustls bump. Write that in the `Cargo.toml` comment.

**Why an unaudited crate is acceptable here, and only here.**

- **The hybrid limits what a weak ML-KEM can do.** In X25519MLKEM768 the secret is `K_mlkem ‖ ss_x25519`, fed into TLS 1.3's key schedule. Suppose `ml-kem` had a timing leak, wrong output or a weak key. The connection would then be exactly as strong as today's ring X25519, which is audited. A wrong output fails the handshake at `Finished`; it does not weaken the connection silently.
- **The remaining real risk is memory safety** in its `unsafe` SIMD paths. That code is small and bounded (about 730 lines on fixed-size arrays), and the person reviewer reads it (point 5).
- **Hence the scope limit.** `ml-kem` may be used **only** inside `euc_tls`'s hybrid group. It must never stand alone as a KEM, and must never carry the game's own handshake, connect tokens or anything else.

**Alternatives rejected.**

- *`rustls-post-quantum` or the aws-lc-rs provider.* aws-lc-rs is banned (TELE-03), and TRAN-40 confirmed the ban.
- *`libcrux-ml-kem` 0.0.13.* Its core is formally verified, which is attractive, and Apache-2.0 is allowed. But it is still 0.0.x and brings five exactly-pinned `libcrux-*` crates. Its unverified glue had four advisories in 13 months: `libcrux-sha3` RUSTSEC-2026-0074, -0207 and -0208 (wrong SHAKE output, AVX2 panic), and `libcrux-intrinsics` RUSTSEC-2025-0133 (wrong results on aarch64). It also shares nothing with our tree, whereas `ml-kem` reuses the RustCrypto stack we already lock. Revisit it if it reaches 0.1 with a clean year.
- *Switching provider (for example graviola).* Replacing ring contradicts TRAN-40's ruling and is a bigger decision than this WP.
- *Waiting.* ring has no ML-KEM plan, and the default-provider deprecation already ships.

**Features.**

- `zeroize`: wipes `DecapsulationKey` on drop.
- `hazmat`: makes `EncapsulationKey::encapsulate_deterministic` a documented API. See the encapsulation step in point 2 for why.
- **Off:** `alloc` (a cached 4.5 KiB matrix that a one-shot key never reuses), `getrandom` (randomness comes from ring), `pkcs8`, `pem`.

**In `euc_tls/Cargo.toml`:**

- `ml-kem = { workspace = true, optional = true }`.
- `client` gains `"dep:ml-kem", "dep:zeroize"`.
- `server` gains `"dep:ml-kem"` (it already has `zeroize`).
- **Not** `aead`. The transport's packet AEAD, the only `euc_tls` code a browser build links, must not pull it.

**Packages this adds to `Cargo.lock`** (resolved on the scratch copy). Every one is `Apache-2.0 OR MIT` or `MIT OR Apache-2.0`, and every one is RustCrypto:

| Package | Version |
|---|---|
| `ml-kem` | 0.3.8 |
| `kem` | 0.3.0 |
| `module-lattice` | 0.2.7 |
| `keccak` | 0.2.4 |
| `sha3` | 0.12.0 |
| `shake` | 0.1.0 |
| `sponge-cursor` | 0.1.0 |

- **Already locked and reused:** `hybrid-array` 0.4.15, `rand_core` 0.10.1, `digest` 0.11.3, `crypto-common` 0.2.2, `ctutils` 0.4.7, `cmov` 0.5.4, `typenum`, `zeroize` 1.9.1, `cfg-if`, `libc`.
- **One patch bump:** `cpufeatures` 0.3.1 → 0.3.2.
- **Nothing else may move in `Cargo.lock`.** If anything else moves, the PR says why.

**Licences and bans.** No new licence, no exception, and no change to `[licenses]`. Make these `deny.toml` changes, with a `TRAN-48 (reviews/tran48-ruling.md)` comment:

- Add to `[bans] deny`: `{ crate = "ml-kem", wrappers = ["euc_tls"], reason = "TRAN-48: ML-KEM only inside euc_tls's X25519MLKEM768 (reviews/tran48-ruling.md)" }`.
- Add this block:
  ```toml
  [[bans.features]]
  crate = "ml-kem"
  allow = ["zeroize", "hazmat"]
  exact = true
  ```
- Keep `prefer-post-quantum` in the rustls feature denials. It is obsolete and pulls `aws_lc_rs`.
- The aws-lc-rs and aws-lc-sys bans stay as they are.

## 2. Design

**Module.** Add `euc_tls/src/kx.rs`, private and `#[cfg(any(feature = "client", feature = "server"))]`. It defines `X25519MLKEM768: &'static dyn rustls::crypto::SupportedKxGroup`. The public API does not change, and no rustls type enters it. `unsafe_code = "forbid"` stays.

**The two halves.**

- **Classical:** `rustls::crypto::ring::kx_group::X25519`. That is ring's agreement API through rustls's own ring group, and it is not deprecated. It already checks lengths and runs ring's X25519 all-zero (small-order) check, which RFC 10024 requires. It also makes `hybrid_component` possible. Do not hand-roll `ring::agreement` calls.
- **Post-quantum:** `ml_kem::ml_kem_768`.

**Client `start()`:**

1. Start the classical X25519.
2. Fill 64 bytes from `ring::rand::SystemRandom`. On failure return `Error::FailedToGetRandomBytes`.
3. `DecapsulationKey768::from_seed(seed)` (FIPS 203 KeyGen from `d‖z`; the crate's own `generate` does exactly this).
4. Zeroize the seed.
5. The share is `ek (1184) ‖ x25519_pub (32)` = 1216 bytes.

**Client `complete(peer)`:**

1. `peer.len() != 1120` → `Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare)`.
2. Split at 1088. Convert the ciphertext with `try_into()` (fallible, so no panic). Complete X25519.
3. `decapsulate` (implicit rejection: it never errors, so a bad ciphertext surfaces as a failed `Finished`).
4. The secret is `K (32) ‖ ss (32)`, built in a `Vec::with_capacity(64)` and moved into `SharedSecret`, which zeroizes on drop. Then zeroize `K`.

**`hybrid_component()` and `complete_hybrid_component()`** expose and complete the X25519 half, so one X25519 key serves both offered shares.

**Server `start_and_complete(client_share)`:**

1. `len != 1216` → `InvalidKeyShare`.
2. `EncapsulationKey768::new` (FIPS 203 §7.2 type and modulus check). On `Err` → `InvalidKeyShare`.
3. X25519 `start_and_complete` on the last 32 bytes.
4. Draw `m` (32 bytes) from `SystemRandom`. Call `encapsulate_deterministic(&m)`: **the only call of it, and the reason for `hazmat`**. It is exactly what `encapsulate_with_rng` does inside the crate, but it lets a failed RNG return an error instead of panicking through `UnwrapErr`. Zeroize `m`.
5. The server share is `ct (1088) ‖ x25519_pub (32)`. The secret is `K ‖ ss`, built as on the client.

**Other trait methods:** `name()` = `NamedGroup::X25519MLKEM768`. `usable_for_version` is true for TLS 1.3 only: `euc_tls` still offers TLS 1.2, and the hybrid must never be picked there. `fips()` = false. `ffdhe_group()` = `None`.

**No panics on peer bytes.** No `unwrap`, `expect`, `[]` indexing or unchecked `split_at` before the length check (module rule 2). Errors use rustls's `InvalidKeyShare`, as rustls's own hybrid does.

**Randomness.** Use `ring::rand::SystemRandom` everywhere, the same source ring's X25519 and the rest of the provider use. Do not turn on `getrandom` in `ml-kem` or `kem`, and do not write a `rand_core` adapter.

**Zeroisation.**

- The `DecapsulationKey` wipes itself on drop (the `zeroize` feature).
- `kx.rs` wipes the seed, `m` and the ML-KEM `SharedKey` explicitly with `zeroize`.
- The combined secret lives only in rustls's `SharedSecret`.
- Public keys and ciphertexts are not secret.

**`provider()` in `stream.rs`.**

- It still builds ring's provider. The one `#[allow(deprecated)]` stays; update its comment to say post-quantum key exchange now comes from `kx.rs` and that the allowance ends with TRAN-49.
- It then sets `kx_groups = vec![X25519MLKEM768, X25519, SECP384R1, SECP256R1]`.
- **The hybrid goes first** so rustls's default `PostQuantumAndClassical` selector sends the hybrid share plus an X25519 share taken from it (one X25519 key generation, no extra round trip to X25519-only servers).
- **X25519 moves ahead of P-384 for that sharing.** Today ring's default order is `[SECP384R1, X25519, SECP256R1]`. The order only changes which classical share our client sends first. A rustls server picks by its own group rank, which is unchanged. P-384 and P-256 stay offered.
- **Every config takes it**, because every config is built from `provider()`: `TlsClient`, `TlsServer`, `AsyncTlsServer`/`AsyncTlsClient`, `QuicServerTls`/`QuicClientTls` and the platform-verifier builder. There is no per-config opt-out.

**Size.** The ClientHello grows by about 1.25 KB and the ServerHello by about 1.1 KB. Over QUIC the ClientHello spans two Initial packets. Browsers already send hybrid shares that size to the gateway today, and quinn-proto takes them. The gateway's ServerHello stays inside the 3× anti-amplification allowance. No limit or deadline changes.

**Native and wasm32.** Read the WP's "on native and wasm32" this way:

- **Native:** every `euc_tls` TLS config offers the hybrid first.
- **wasm32:** a browser build links no TLS at all (BUILD-31, `xtask check-server`'s `NO_WEB_TLS`), and rustls with `std` does not compile for `wasm32-unknown-unknown` (checked). A browser player's TLS is the browser's own; current Chrome and Firefox offer X25519MLKEM768. Their post-quantum protection therefore comes from the gateway's `QuicServerTls` offering the hybrid as a **server**, which this WP adds.
- **On wasm32 this WP must keep two things true:** `euc_tls`'s `aead`, its only wasm32 use, still builds and does not pull `ml-kem`; and `ml-kem` is added to `NO_WEB_TLS` (`engine/xtask/src/server.rs`, doc comment included), so a browser build that links it fails `check-server`.

## 3. Tests required

Write the in-crate tests in `kx.rs` and `stream.rs` with in-memory rustls connections, the way `quic.rs`'s tests already work. They must be deterministic: no network, and seeded randomness where a sweep needs it.

1. **Handshake against a hybrid-only peer**, both directions. Our client against a server whose provider has only `X25519MLKEM768`, and a hybrid-only client against our server. Each completes with `negotiated_key_exchange_group() == X25519MLKEM768` and `HandshakeKind::Full`. Repeat once with `QuicServerTls`'s config and `QuicClientTls`, both TLS 1.3.
2. **Handshake against an X25519-only peer**, both directions. Each completes on X25519. Our client against an X25519-only server takes **no** HelloRetryRequest, which proves the shared share.
3. **HelloRetryRequest when the server lacks the hybrid.** Our client against a server with only P-256 (and once with only P-384) completes with `FullWithHelloRetryRequest`.
   - **Downgrade resistance, the reverse case:** a test `KeyShareSelector` sends only an X25519 share while still listing the hybrid. Our server answers with a HelloRetryRequest for X25519MLKEM768, and the handshake completes on the hybrid.
4. **TLS 1.2-only peer.** Our client against a TLS 1.2-only server, and the reverse, complete on a classical ECDHE group. The hybrid is never selected.
5. **Known-answer vectors.**
   - One ML-KEM-768 keyGen case: `d‖z` → `ek`, compared byte for byte or by SHA3-256.
   - One encapDecap case: `ek`, `m` → `c`, `K`; then `decapsulate(dk, c) == K`.
   - Both come from NIST ACVP-Server's `ML-KEM-keyGen-FIPS203` and `ML-KEM-encapDecap-FIPS203` internal-projection JSON. Record the commit and `tcId` in the test.
   - Also: flipping one ciphertext byte gives a different `K` and no error (implicit rejection).
   - RFC 10024 has no hybrid test vectors. Since ring's X25519 keys cannot be seeded, the hybrid is covered by test 6 and the interop check in test 9.
6. **Layout.** The client share is 1216 bytes and the server share 1120. Split the server share at 1088: the client's `dk` decapsulates the ciphertext to `secret[..32]`, and the X25519 half equals `secret[32..]`. This pins the ML-KEM-first order from RFC 10024.
7. **Hostile input, no panic.** Each must return `Err` without panicking:
   - `start_and_complete` with lengths 0, 1, 32, 1183, 1184, 1215, 1217, 2304 and 65535.
   - `complete` with lengths 0, 32, 1088, 1119, 1121 and 1216.
   - A 1216-byte share whose encapsulation key fails the modulus check (for example all `0xff`).
   - A share whose X25519 half is a small-order point (all zeros).
   - A seeded sweep of 10,000 random-length, random-content shares through both paths.
   - One ClientHello carrying a truncated hybrid share, through a real `ServerConnection`, ends in a handshake error and no panic.
8. **wasm32 and browser builds.**
   - `cargo run -p xtask -- check-server` passes with `ml-kem` in `NO_WEB_TLS`.
   - `cargo check -p euc_tls --target wasm32-unknown-unknown --no-default-features --features aead` builds.
   - `cargo tree -p euc_tls --no-default-features --features aead -i ml-kem` finds nothing. Record it in the gate log.
9. **Interop with an independent implementation** (`#[ignore]`, needs network, not part of ci). Use our `provider()` client with the platform roots against a public endpoint that serves X25519MLKEM768 (for example `cloudflare.com:443`) and assert the hybrid was negotiated. This proves the byte order against BoringSSL. The implementer runs it once and puts the output in the PR's gate log.
   - If a Chrome is available, record that it negotiates X25519MLKEM768 with a development gateway. This is welcome but does not block.
10. **Existing tests pass unchanged:** `tls.rs`, `async_tls.rs`, `quic.rs`, the gateway end-to-end test (its wtransport ring client is classical-only, so it covers interop with a classical peer), `euc_online`, `euc_ddc_remote`, telemetry.
11. **Gate:**
    - `cargo test -p euc_tls --all-features`
    - `cargo clippy -p euc_tls --all-features --all-targets -- -D warnings`
    - `cargo deny check`, which must run
    - `cargo run -p xtask -- check-server`
    - `cargo run -p xtask -- ci` per the project's CI policy, with the PR's gate log listing the steps run
    - Record the release `start` and `start_and_complete` timings in the PR, as information. No budget row.

## 4. Servers, settings, AGENTS.md and docs

**Servers offer it too.** One provider means:

- The WebTransport gateway (`quic`) and the online services (`tokio`) offer and accept X25519MLKEM768 as servers.
- A dedicated server, whose TLS is client-only (telemetry upload, online calls), offers it as a client like every game client.

No build, role or platform is left out.

**Settings: none.** Nothing here is tunable, and a switch to turn the hybrid off would only be a downgrade lever. Add nothing to `transport.settings.ron`. If a middlebox that breaks large ClientHellos is ever reported from the field, file a WP then. Do not add a setting pre-emptively.

**AGENTS.md.** The implementer adds this sentence after the TLS sentence in "Licences", because this ruling decides it:

> Post-quantum key exchange is decided: `euc_tls` offers X25519MLKEM768 (RFC 10024) first, built on the ring provider with its ML-KEM-768 half from RustCrypto `ml-kem` (Apache-2.0 OR MIT), features `zeroize` and `hazmat` only, used only through `euc_tls` and only inside the hybrid; `ml-kem` has never been independently audited, so a change to its locked version is a crypto change for a person's review, and it is revisited when ring or rustls' ring provider gains ML-KEM, an independent audit is published, or a RustSec advisory names it. aws-lc-rs and `rustls-post-quantum` stay banned. Ruling: reviews/tran48-ruling.md.

**Docs to update in the same PR:**

- `docs/game-engine/build/networking/transport.md`, TRAN-48:
  - Status `review`.
  - Add a **Ruling** line citing `reviews/tran48-ruling.md`.
  - Restate *Done when*'s "wasm32 builds" as test 8: browser builds link neither TLS nor `ml-kem`, and the gateway offers the hybrid to browsers.
  - Add a **Built** paragraph.
- `docs/game-engine/modules/networking/transport.md`:
  - The `euc_tls` paragraph of **Implementation status**: X25519MLKEM768 first, `ml-kem`, server and client, TLS 1.3 only.
  - The `rustls` row in "Open-source starting points": "Keep; X25519MLKEM768 offered since TRAN-48".
  - Add an `ml-kem` row there.
  - Do not touch "Risks and open questions", and mark no Open section Decided.
- `progress.md`: one clause on the Transport row, "X25519MLKEM768 in `euc_tls` (TRAN-48, review)".
- `docs/game-engine/modules/build-ops/telemetry-liveops.md`: the `rustls` row's last cell says post-quantum is offered since TRAN-48.
- `engine/Cargo.toml`: the rustls comment ("until post-quantum key exchange is scheduled (TRAN-40)") now names TRAN-48 and TRAN-49, plus the new `ml-kem` line and its comment.
- `engine/deny.toml` and `engine/xtask/src/server.rs`, as in points 1 and 2.
- `reviews/tran48-ruling.md`: this file.
- On the engine board: set the task to `in_progress` while working and to `review` at the end.
- The developer guide and the `make-a-game` skill do not change: no game-facing API changes.

## 5. Review

Module rule 3 (and the module spec's "Human review required": crypto, handshake and dependency additions) applies in full.

- The implementer sets TRAN-48 to **`review`**, never to `done`.
- **The person's review is still required before `done`. Nothing in this ruling replaces it or counts as it.** This ruling decides the crate and the design so the code can be written; it does not review that code.
- The reviewer reads all of `kx.rs` and the `provider()` change.
- The reviewer also reads `ml-kem` 0.3.8's `unsafe` blocks: `src/algebra/montgomery.rs`, `montgomery/avx2.rs` and `montgomery/neon.rs`. That is the one part of the new tree where a bug could do more than lose the post-quantum half.
- **Correction (2026-12-22, from the review notes):** the line above, and point 1's "about 730 lines", miss `unsafe` code in two other new packages that also runs in every hybrid handshake. The reviewer also reads:
  - `keccak` 0.2.4: `src/lib.rs` (the run-time dispatch), `src/backends/x86.rs`, `src/backends/x86/times4.rs` and `src/backends/aarch64_sha3.rs`. `ml-kem` turns on its `parallel` feature, so the four-way AVX2, AVX-512 or ARM SHA-3 code is chosen at run time.
  - `sponge-cursor` 0.1.0: `src/lib.rs` and `src/u64_le_utils.rs`.

## 5a. Delegated review ruling (2026-12-23)

**By:** Decision Maker (an AI model, Claude Opus 5.6), on the owner's instruction of 2026-12-23 that approvals and decisions go to another agent where possible. **No person has read this code. This sign-off is the Decision Maker's, not Ollie's, and it is not an audit.** It replaces one sentence of point 5: "The person's review is still required before `done`. Nothing in this ruling replaces it or counts as it."

**Reviewed:** commit `a37a2e542` (PR 1136).

- **a. Sound?** Yes, as far as it was read and tested: nothing critical, high or medium. Low findings:
  - The server half of `a_seeded_sweep_of_hostile_shares_never_panics` almost never gets past the ML-KEM key check, because random keys fail it.
  - Point 5's reading list also misses `cmov`, `hybrid-array` and `cpufeatures`, which contain `unsafe`.
  - Nothing in xtask enforces review of a change to the locked crypto versions.
- **b. May it stand in for the person's review?** Yes, as a delegated agent review, on these conditions:
  1. It covers exactly the reviewed `kx.rs` and these locked versions: `ml-kem` 0.3.8, `module-lattice` 0.2.7, `keccak` 0.2.4, `sponge-cursor` 0.1.0, `sha3` 0.12.0, `shake` 0.1.0, `kem` 0.3.0, `ctutils` 0.4.7, `cmov` 0.5.4, `hybrid-array` 0.4.15, `cpufeatures` 0.3.2.
  2. It is never recorded as an audit, a cargo-vet entry or a person's sign-off.
  3. It openly replaces the sentence quoted above.
  4. The owner's instruction is confirmed in the project chat (confirmed 2026-12-23). It is authority to delegate, not evidence that the code is safe.
- **c. Status.** `done` once PR 1136 merges after the full gate with cargo-deny run, the `euc_tls` tests pass on aarch64 Linux under QEMU with and without SHA-3 instructions, and this is recorded. The Apple silicon Mac run is a follow-up.
- **d. Later version changes.** Any change to a version listed in b.1 needs a fresh independent review of the upstream diff before merge. The ruling lets a delegated reviewer who did not make the change do it; `AGENTS.md` still asks for a person, and that stands until `AGENTS.md` changes. A person is needed in any case to record an audit, to use ML-KEM outside the hybrid, or to unban `aws-lc-rs`.

**Accepted risk.** The hybrid keeps a connection as strong as X25519 if ML-KEM's maths or secrecy fails. It does not contain a memory-safety bug in the unaudited `unsafe` SIMD code. This is AI-written code reviewed by AI, so both could share a blind spot.

**What the reviewer ran** (x86-64, AVX2 and AVX-512): the `euc_tls` tests; 40,000 cases of `ml-kem` against Go 1.27.5's `crypto/mlkem`, all identical; TLS against Go in both directions; valgrind with secrets marked undefined, which found no secret-dependent branch or index in encapsulation or decapsulation on the AVX2 path. Not checked: timing on hardware, independent interop over QUIC, the full text of RFC 10024.

**QEMU runs** (`qemu-aarch64` 8.2.2, Rust 1.99, `cargo test --locked -p euc_tls --all-features --target aarch64-unknown-linux-gnu`, commit `a37a2e542`): all pass, with the network test ignored, on `-cpu max` (SHA-3 detected), on `-cpu cortex-a72` (SHA-3 not detected), and on `-cpu max` built with `-C target-feature=+sha3`.

**Merge.** PR 1136 merged on 2026-12-23 as `8043a14ca`, in a batch gated together at `73a1cd775`, whose tree is main's after the batch. Every step passed, cargo-deny included, and none was skipped (the gate record is on the PR). `kx.rs` is byte-identical to the reviewed commit and the versions in b.1 are unchanged.

## 6. Follow-ups

- **File TRAN-49: "rustls 0.24 and `rustls-ring`".** P5, S, depends on TRAN-48, outline. It starts when rustls 0.24.0 is released stable.
  - Move `euc_tls` to rustls 0.24 with the `rustls-ring` provider crate, dropping the `#[allow(deprecated)]`.
  - Port `kx.rs` to 0.24's kx traits, with the classical half from `rustls-ring`'s X25519.
  - Extend the deny wrappers to `rustls-ring`.
  - It needs a person's review (rule 3).
  - TRAN-48 is the highest number on origin/main at `5d0069379`. Re-check `git show origin/main:docs/game-engine/build/networking/transport.md | grep '^### TRAN-'` when filing, and take the next free number if another branch has used 49.
- **No WP, but revisit conditions** (carried in the AGENTS.md sentence):
  - ring or `rustls-ring` gains ML-KEM: drop `ml-kem` for it.
  - An independent audit of `ml-kem` is published.
  - A RustSec advisory names `ml-kem`, `module-lattice` or `keccak`. cargo-deny will fail ci then.
  - `libcrux-ml-kem` reaches 0.1 with a clean advisory year.
- **Not in this WP:** post-quantum protection for the game's own connect-token and Noise handshakes (TRAN-47, and the module spec's v3 "post-quantum hybrid handshake"). This ruling does not extend `ml-kem` to them. That would be its own crate ruling.

## Sources

- [RFC 10024: Post-Quantum Traditional (PQ/T) Hybrid Key Agreement Mechanisms for TLS 1.3](https://www.rfc-editor.org/info/rfc10024); [datatracker, draft-ietf-tls-ecdhe-mlkem](https://datatracker.ietf.org/doc/draft-ietf-tls-ecdhe-mlkem/)
- [ml-kem on crates.io](https://crates.io/crates/ml-kem); [ml-kem docs.rs](https://docs.rs/crate/ml-kem/latest/); [RustCrypto/KEMs security advisories](https://github.com/RustCrypto/KEMs/security/advisories)
- [RustSec advisory-db](https://github.com/RustSec/advisory-db) (`c5d0516`, 2026-12-19): RUSTSEC-2026-0349 ([rustls PR 3355](https://github.com/rustls/rustls/pull/3355)), RUSTSEC-2026-0012, RUSTSEC-2026-0003, RUSTSEC-2026-0385, RUSTSEC-2026-0074, RUSTSEC-2026-0207, RUSTSEC-2026-0208, RUSTSEC-2025-0133 ([GHSA-2cgv-28vr-rv6j](https://advisories.gitlab.com/cargo/libcrux-ml-kem/GHSA-2cgv-28vr-rv6j/))
- [rustls-post-quantum](https://crates.io/crates/rustls-post-quantum) ([docs](https://docs.rs/rustls-post-quantum/latest/)); [rustls-ring](https://crates.io/crates/rustls-ring); [rustls on crates.io](https://crates.io/crates/rustls)
- rustls 0.23.49 source: `crypto/mod.rs` (`SupportedKxGroup`, `hybrid_component`), `crypto/aws_lc_rs/pq/` (reference hybrid), `crypto/ring/mod.rs` (deprecation, `kx_group`), `client/client_conn.rs` (`PostQuantumAndClassical`), `server/hs.rs` (rank-based choice), `msgs/enums.rs` (0x11EC)
- In-repo: `AGENTS.md`; `engine/deny.toml`; `engine/Cargo.toml`; `engine/crates/networking/euc_tls/`; `docs/game-engine/modules/networking/transport.md` (euc_tls); TRAN-40's ruling in the transport build spec and `reviews/done-sweep/sweep9-ruling.md` row 4; `engine/xtask/src/server.rs` (BUILD-31 `NO_WEB_TLS`)
