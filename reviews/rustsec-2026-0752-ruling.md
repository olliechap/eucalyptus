# RUSTSEC-2026-0752: zbus 5.19.3, and the merge of PR 1225

Decision Maker (delegated), Claude Opus 5.6, 2027-01-01. Not the owner's.

**PR 1225 merges first, as it is.** All 66 steps passed at 1e4eddf4f, cargo-deny among them at 00:07 UTC. The advisory
reached us after that. Main fails on it too, and the PR leaves `Cargo.lock` alone, so holding it back protects nobody.
The PR says openly that `cargo deny check` fails now, and why. This holds only while main is 2232283907. The bump
follows at once in a PR of its own, and nothing else merges before it. Bump first would make 1225's check stale. Both
in one PR would mix a shader fix with a security patch. No exception goes into `engine/deny.toml`: a fix exists.

**Accepted:** `zbus` and `zbus_macros` 5.19.3, published 2026-12-31. They are patch bumps within recorded lines that fix
a published advisory, so the 7-day rule does not apply. Nobody audited them. All of the changed source but `zbus`'s own
new tests was read, with two new files that the first diff had left out. It adds no build script and no dependency. In
`zbus_macros` only documentation changed.

**Is the adapter exposed?** By reading, no. The deadlock needs a method that registers, removes or looks up objects
while it answers a call. `accesskit_unix` 0.24.2 does that only from its own event loop, never from an interface. It is
fixed because a fix is out and the check must pass, not because players are at risk.

**What changes for the adapter.** Little. It has no `ObjectManager`, which most of the rework is about. Reading a
property of an object that has just gone now gives an error, not an old value. Setting a value sends no change signal
if the object went meanwhile. Accessibility events take a new path in the code, with the same content.

**The lock.** `cargo update` again moves eight unrelated packages to older versions. There is a better way than last
time's script: take main's lock, delete the blocks of the two packages, and let `cargo metadata` resolve them, online.
Cargo writes every new line and moves nothing else. In a copy, four lines changed and `--locked` accepted the result.

**Standing rule, for the lock only.** That way may be used without a new ruling when all of these hold: the bump fixes a
published advisory; every version is a patch within a recorded line; the diff touches only the packages named in the PR;
Cargo picks no later version than the fix needs; `cargo metadata --locked` passes. Otherwise ask. CONTRIBUTING says so.

**What is run again for the bump.** Every clippy step, the tests of 18 crates, the client's and the adapter's feature
tests, and the steps that read the lock, the vet store or the docs. Only `euc_client`, the six web fixtures and
`euc_platform` with `accessibility` build `zbus`; the other ten have tests that read those files. This is narrower than
`ci --affected`, which is the owner's rule, so it is allowed for this bump only. The daily full run is the backstop.

**Left alone.** `zvariant` 5.15.3 and `zvariant_utils` 4.2.2 came out with it. They have no advisory, so the 7 days
apply. Their fixes are for GVariant, which we do not build, and for formats other than D-Bus.

**Not covered.** No screen reader was run. `a11y_linux` opens no accessibility connection, so it never reaches the code
that changed; the PR says whether the live try on a private bus was made. The deadlock was not reproduced. `zbus`'s new
tests were neither read nor run. Nothing was tried on Windows or macOS, which do not build `zbus`.
