# IO-25 ruling: block leaves in every signed package, lazy verified mounts

Decision Maker for Ollie (delegated while he is away), 2026-12-18. Recorded by the implementer.

## Approved, with amendments

1. `release_layout` sets `block_leaves: true` for every target; release package bytes and build
   ids change once. The `block leaves` build-id field stays. `PackageWriter`'s default and dev
   cooks stay as they are (`a_package_without_leaves_keeps_its_bytes` keeps its hash).
   Amendment: `sign_package` refuses a package without leaves ("re-cook it with block leaves"),
   so the rule is enforced where signing happens, at packaging time.
2. Verified file and memory mounts check the signature, skip `verify_all` and rely on the
   per-read leaf check. `euc_package`'s check after signing calls `verify_all` explicitly.
3. Hold a digest, not the table bytes: at open, read `0..data_off` once, parse from that buffer,
   and keep the blake3 of `4096..data_off`; `message()` uses that digest and never reads the
   file again. The ranged path the same from what `RangedBytes` holds. Today's gap (forged tables
   parsed, genuine ones swapped back before the signature check) is real, so this is required.
   Under `FirstRead`, data is safe because every read is copied out and checked against a signed
   leaf before decode. Rule: any future source that maps memory or uses DirectStorage must check
   the bytes it decodes after copying them, never bytes a writer can still change.
4. Patch deltas and DirectStorage use of the leaves go to new WPs filed in this change.

## Decisions

- (b) A verified mount of a signed package without leaves is refused ("re-cook it"), on file and
  memory mounts as over HTTP. Nothing has shipped. `verify_package_signature` still accepts
  pre-IO-23 signatures.
- (c) No separate security plan: ruling plus an adversarial security review of the PR, which lists
  every path from a mounted package to decoded bytes and confirms each goes through the leaf check.
- (d) P5 confirmed. IO-23 lands first.

## Tests and conditions

- A file swapped between open and the signature check is refused (a test seam); the old re-read
  fails it.
- A block changed on disk after a verified mount is refused at read, every time (`FirstRead`).
- A signed package without leaves is refused by file and memory mounts, and by `sign_package`.
- A verified file mount reads no block at mount (count reads).
- A corrupt block errors at read with `IoError::Corrupt`, not at mount; existing mount-time tests
  updated.
- Release cooks for a desktop and a console target carry leaves; packaging's self-check still
  catches a bad block.
- Mutants each fail a test: no per-read leaf check, tables re-read in `message`, no no-leaves
  refusal (mount and sign), no post-sign `verify_all`.
- Read throughput of a desktop cook with and without leaves, reported in the PR.
- Docs: io-streaming spec status and verified mount / `FirstRead` text, `io.verify_blocks` help if
  it promises a mount-time check, `progress.md`, the IO-25 Built entry, `docs/guide` if it covers
  signing. Status `review`.
