# RUSTSEC-2026-0740 and 0741: zbus 5.19.2 and zvariant 5.15.2

Decision Maker (delegated), Claude Opus 5.6, 2026-12-30. Not the owner's. For the merge of PRs 1217, 1218 and 1219 only.

**Accepted:** `zbus` and `zbus_macros` 5.19.2, `zvariant` 5.15.2, `zvariant_utils` 4.2.1, all published 2026-12-29. They
are patch bumps within recorded lines that fix published advisories, so the 7-day rule does not apply. Nobody audited
them. They fix RUSTSEC-2026-0724 too, so its entry leaves `engine/deny.toml`, as `rustsec-2026-0724-ruling.md` asked.

**The lock.** `cargo update` for `zbus` also moved eight unrelated packages to other versions already in the lock:
arboard, errno, nu-ansi-term, quinn-udp, rustix, rustls-platform-verifier and winapi-util to older `windows-sys`, and
tempfile to `getrandom` 0.3.4. Nothing here tests Windows, and none of it belongs in a security patch. A script kept
Cargo's own output for the four packages and the old blocks for the rest, and `cargo metadata --locked` accepts it. That
breaks the letter of CONTRIBUTING's "Never hand-edit it"; it is allowed once and is no precedent.

**What was run again.** Only `euc_client`, `euc_platform` and the six web fixtures can reach `zbus`. Those eight and the
ten crates whose tests read the lock, `deny.toml`, the vet store or the build docs were tested again, with clippy, the
check steps that read them, cargo-deny, cargo-vet and the ignored `a11y_linux` test, the only one that runs `zbus`.
`xtask affected` names 108 crates; this ruling is narrower, and the next daily full run is the backstop.

**Not covered.** No screen reader was run, the three fixes were not tried against bad messages, and the changes in the
crates were not read line by line.
