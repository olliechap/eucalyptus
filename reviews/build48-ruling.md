# BUILD-48 cargo-vet policy: ruling (Decision Maker, 2026-12-21)

Delegated ruling for the owner, to be checked in as `reviews/build48-ruling.md`. It amends `reviews/build13-ruling.md` §2 where the two differ.

**Who made this.** The owner's instruction names Opus 5.5 at high effort. This session reports its model as Opus 5.6 (`claude-opus-5-6`), and I cannot see its effort level. If the exact model matters, run the question again before acting on this.

*Checked in with the owner's name and private wording removed, because this repository is public. Nothing else in the ruling was changed.*

## Summary

- **The policy is taken in part.** I decide version bumps, who records what, and the criteria. I do not loosen the written rule that a new third-party crate needs a person's audit (BUILD-D6).
- **BUILD-48 becomes `todo`.** It is built with the strict rule for new crates and does not wait for an answer.
- **One question is left to the owner:** may a new crate enter the tree on something less than a person's audit? It should be asked now, because the strict rule will hold up work.

## What I checked

- **The delegation.** The owner's standing instruction refers decisions to a Decision Maker. On 21 December the owner was told that the vet policy was theirs to set, and agreed to send it to the Decision Maker.
- **The store.** The scratch store's 598 exemptions match the 598 registry packages in `engine/Cargo.lock` exactly (552 crate names). 592 are `safe-to-deploy` and 6 are `safe-to-run`. There are no imports, audits or policy tables.
- **Offline.** `cargo vet --locked --frozen` (0.10.5) passed again in under a second. The source agrees: `--frozen` creates no network client and passes `--frozen` to `cargo metadata`. I did not repeat the network-namespace run.
- **Format.** With `--locked`, cargo-vet rejects store files that differ from its own formatting. Comments in them fail the check, but `notes` is a supported field.
- **Versions.** With `--locked`, a cargo-vet with a newer store version (0.11, say) refuses a 0.10 store. The tool version must therefore be pinned, not only given a floor.
- **How often the rules will bite.** This clone's history starts on 12 December. Since then 18 merges to main changed the lock:

| Kind of change | Merges |
|---|---|
| New crates (31 in all) | 5 |
| A new major or minor line (14 versions, 13 of them in the wgpu 31 upgrade) | 2 |
| Patch bumps | 2 |
| No change to registry packages | 13 |

  Some merges are in more than one row.
- **Review files go missing.** Of 26 `reviews/` files cited by AGENTS.md, `deny.toml`, `engine/ci` and the engine README, 18 are not in this checkout.

## 0. May the Decision Maker take the policy now?

**Yes, in part.**

- **What changed.** On 18 December there was only the general instruction. Now the owner has been told that this policy was theirs to set, and has agreed to send it here. That covers the choices the spec leaves open.
- **What it does not cover.** BUILD-D6, Dependency policy item 14 and invariant 6 already say that a new crate needs a person's audit. BUILD-D6 lists "Agent-recorded audits" as rejected. The message the owner approved did not say that a ruling might drop that, so that agreement is not consent to drop it.
- **What no delegation can cover.** An audit states that someone read the code. Nobody can delegate that having happened.

## (a) Does a new version need a person?

A crate's **line** is its major and minor version. For `0.0.z`, every version is its own line.

| Change | Who may admit it | Record |
|---|---|---|
| **Patch bump** within a recorded line, with the same criteria | An agent, in the PR that makes the bump | Exemption, `notes = "patch: <reason>"` |
| **New major or minor line** of a crate already recorded, or stronger criteria for a recorded version | A person, or a delegated ruling | Exemption, `notes = "line: reviews/<file>.md"` |
| **New crate**, direct or transitive, including one pulled in by a bump | A person only | That person's audit in `audits.toml` |

- **Patch bumps.** The PR gives each version's publish date. The version must be at least 7 days old unless it fixes a published advisory, since a bad release is often found within days. This is a review rule, not an `xtask` check.
- **New lines.** This is looser than the earlier recommendation, which wanted a person. The spec reserves new crates, not new lines, and delegated reviews already sign `deny.toml` changes. The review file names each crate and version. It says what was looked at: the changelog, new build scripts or proc macros, new `unsafe`, and any change of publisher.
- **Stricter rules still win.** Any version change to `ml-kem`, `module-lattice` or `keccak` still needs a person's review (`reviews/tran48-ruling.md`), as do other crypto changes. An exemption does not replace that review.

## (b) Who records audits?

- **Audits: only the person who did the audit**, under their own name in `who`, with `notes` saying what they read. While `agents/people.ron` has no roles, any named person may do this. Once someone holds `security`, only they may.
- **Agents and delegated rulings never record an audit**, not even on someone's behalf. An agent may prepare reading notes or a `cargo vet diff` for a person, labelled as the agent's work.
- **Agents may write exemptions**, in the two forms above. An exemption records that nothing was audited, and no text may describe it otherwise.
- **Commands agents may run:** `check` (always `--locked`), `suggest`, `inspect`, `diff`, `explain-audit`, `add-exemption`, `prune` and `fmt`.
- **Commands agents may not run:** `certify`, `trust`, `import`, `regenerate`, `renew` and `record-violation`. `init` is allowed once, in BUILD-48's PR.

## (c) Which criteria?

Use cargo-vet's two built-in criteria and its default policy: `safe-to-deploy` for normal and build dependencies, and `safe-to-run` for crates reached only through dev-dependencies. This corrects the earlier "safe-to-deploy for everything". Keep the 6 `safe-to-run` entries that `init` writes. Add no custom criteria and no `[policy]` tables.

## (d) BUILD-48 now

**Status:** `todo`. It stays P5, M, with no dependencies. Replace its Scope and its "For a person to decide" with the following.

### Store

1. Run `cargo vet init` (0.10.5) in `engine/`, giving `engine/supply-chain/`. No imports and no trusted entries.
2. Add `engine/supply-chain/baseline.txt`, with one sorted `<name> <version> <criteria>` line per exemption `init` wrote. Its first line is `# Approved: reviews/build48-ruling.md, security and architect (delegated, 2026-12-21)`. Confirm that cargo-vet ignores the extra file.
3. The baseline is main's lock when the PR merges, so regenerate it if main's lock moves first. The count need not be 598.
4. After that merge the baseline never changes. Pin its BLAKE3 hash as a constant in xtask, which already depends on `blake3`.

### `xtask check-supply-chain`

It needs no cargo-vet, so `--allow-missing vet` does not skip it. It reads the store with `toml_edit`, lists every problem, and refuses:

1. A `baseline.txt` whose hash differs from the constant.
2. Any import, trusted entry, wildcard audit, custom criteria or `[policy]` table.
3. A registry package in `Cargo.lock` with neither an exemption nor an audit for its version.
4. An audit entry with an empty `who` or empty `notes`.
5. An exemption that fits none of these forms:
   - **Baseline:** its name, version and criteria are a line in `baseline.txt`. It needs no notes.
   - **`patch: <reason>`:** the reason is not empty. A lower version in the same line, with the same criteria, is in the baseline, a `line:` exemption or an audit. The crate is not `ml-kem`, `module-lattice` or `keccak`.
   - **`line: reviews/<file>.md`:** the crate's name is in the baseline or has an audit. The file exists and contains `<name> <version>`.

A crate with no baseline line and no audit is new. The message for it says "new crate: needs a person's audit (BUILD-D6)".

Two consequences to document:

- A review file cited by the store must stay in the repository.
- A `line:` exemption must stay while a `patch:` exemption relies on it.

**What the check cannot do.** It reads records, not identities, so it cannot prove that a person wrote an audit. The protected area and PR review cover that.

### Pipeline and tool

- Append these two steps to `engine/ci/pre-merge.ron`, after `cargo deny`:

```ron
        // Every third-party crate version is in the vet store in a form the policy allows
        // (BUILD-48). It needs no cargo-vet, so --allow-missing vet does not skip it.
        // Approved: reviews/build48-ruling.md, qa-lead (delegated, 2026-12-21)
        (name: "supply chain check", step: Xtask(["check-supply-chain"])),
        // Approved: reviews/build48-ruling.md, qa-lead (delegated, 2026-12-21)
        (name: "cargo vet", step: Cargo(["vet", "--locked", "--frozen"]), requires: Some("vet")),
```

- In `euc_build`, add `RECOMMENDED_VET = "0.10.5"` and `tool_floor("vet") = Some((0, 10, 5))`. `install_hint("vet")` becomes `cargo install cargo-vet --locked --version 0.10.5`. Update `cargo_deny_below_0_20_counts_as_missing`, using another tool name for its "no floor" case.
- Install cargo-vet 0.10.5 in `.claude/hooks/session-start.sh`, or every cloud session's gate will fail. Use upstream's prebuilt x86_64 Linux binary with a pinned sha256. I could not reach the release page, so if there is no such binary, print the install command instead.
- Add an install step for the same version to `.github/workflows/engine.yml`.

### Protected area

Add to `agents/protected-areas.ron`, after `engine/ci`:

```ron
        (
            path: "engine/supply-chain",
            owners: ["security", "architect"],
            why: "The cargo-vet store: which third-party code was audited, by whom, and what was let in unaudited.",
        ),
```

### Sign-offs given here (delegated)

- **qa-lead:** the two `pre-merge.ron` steps above, and one `engine.yml` step that installs cargo-vet 0.10.5.
- **architect:** the one `protected-areas.ron` entry above.
- **security and architect:** the initial store as `cargo vet init` writes it, and its `baseline.txt`. This accepts a record that nothing was audited. It is not an audit.

Nothing else is signed off. Later `patch:` exemptions are approved in the PR's normal review and need no ruling of their own.

### Tests

- `the_engine_store_passes_its_check`
- `the_baseline_is_pinned`
- `a_patch_bump_needs_a_recorded_line`
- `a_new_line_needs_a_review_naming_it`
- `a_new_crate_is_refused_without_an_audit`
- `a_crypto_crate_is_never_a_patch_bump`
- `stronger_criteria_need_a_review`
- `imports_trust_and_policy_are_refused`
- `an_audit_needs_who_and_notes`
- `a_locked_package_with_no_record_is_refused`

### Done when

- `cargo test -p euc_build -p xtask` passes.
- `cargo vet --locked --frozen` passes with no network.
- `check-supply-chain` and `check-plan` pass.
- `cargo run -p xtask -- ci` ends `ci ok`, with any `--allow-missing` named in the PR.

### Left to a person: the exact question for the owner

> Once the cargo-vet check lands, any third-party crate that is new to the engine fails the build until a person acts. That is the written rule (BUILD-D6). Between 12 and 21 December, five merges added 31 new crates between them. What should a new crate need?
>
> **A. Your audit (the rule today).** You read the crate's code and record it under your name. This is the safest, and work that adds a crate waits for you.
>
> **B. Your approval, without an audit (recommended).** We send you the crate names, licences and reasons, and you reply yes or no. The record says you accepted it and nobody audited it.
>
> **C. The Decision Maker's approval, without an audit.** Nothing waits for you, and no person decides on new crates.
>
> Until you answer, A applies.

I recommend B. It keeps a person in control, as README principle 10 intends, without asking the owner to audit whole dependency trees.

If the owner picks B or C, no further ruling is needed. Add a fourth form, `new: reviews/<file>.md`, where the file contains `<name> <version>`. For B, the file quotes the owner's words with the date. For C, it is the ruling. A `new:` exemption also counts as a recorded line for later bumps. The same PR amends the "new crate" lines listed under (e), citing that answer.

## (e) Spec and doc lines

**In the PR that checks in this ruling:**

- **Build spec, BUILD-48:** the status and text above, citing this file. Put the question under "Left to a person".
- **Module spec, "Still to do":** change "blocked on the vet policy" to "policy in `reviews/build48-ruling.md`".
- **Module spec, "Risks and open questions":** add "**Open question**: may a new third-party crate be accepted without a person's audit? Until a person answers, BUILD-D6 stands (`reviews/build48-ruling.md`)."

**In BUILD-48's PR:**

- **Module spec, Data formats, `vet` audits:** say that the store is `engine/supply-chain/`; that exemptions record versions nobody audited, in the baseline, `patch:` and `line:` forms; that `audits.toml` holds only audits by the person named; and that there are no imports until BUILD-49.
- **Module spec, "Everything needed":** after "recorded by a human", add "(set by delegated ruling, `reviews/build48-ruling.md`; the new-crate rule is still BUILD-D6)".
- **Module spec, Implementation status, and `progress.md`** (row 50 and the P1 debt line): cargo-vet is built.
- **AGENTS.md, Licences:** the table in (a), and the commands agents may not run.
- **CONTRIBUTING.md:** the install line, the two new steps, and how to record a bump.

**Not changed:** BUILD-D6, Dependency policy item 14, invariant 6, module rule 5 in the build spec, the README §4.3 row "Dependency additions and licences", the Evolution path table, and BUILD-49, which stays blocked. The first five are the "new crate" lines that only the owner's answer can change.

## The implementer must not

- Write any entry in `audits.toml`, or describe an exemption as an audit, review or approval of the code.
- Add an import, trusted entry, wildcard audit, custom criteria or `[policy]` table.
- Add to `baseline.txt` after the merge, or change its hash to make a check pass.
- Admit a new crate through a `patch:` or `line:` note, or build the `new:` form before the owner answers.
- Put comments in cargo-vet's own three files.
- Change `deny.toml`, `people.ron`, `Cargo.lock` or any other pipeline step, or add a crate.
- Mark an Open section or decision Decided, or set BUILD-48 past `review`.

## Limits

- An exemption gives no assurance about the code. On day one the whole tree is unaudited. The gain is that every later change of version is recorded and visible.
- A crate that leaves the tree and returns at a version still recorded passes without a new decision.
- `engine/fuzz` is a separate workspace with no committed lock, and games have their own locks. This check covers neither.

## Addendum, 2026-12-22: the owner's answer on new crates

This is a record of the answer, not part of the ruling above. The owner chose option C: from now on
a new third-party crate needs the Decision Maker's approval, without an audit. Where the text above
says a new crate needs a person's audit, this replaces it. As (d) says, no further ruling is needed:

- **The `new:` form.** `check-supply-chain` accepts a fourth exemption form,
  `notes = "new: reviews/<file>.md"`. The file is the Decision Maker's ruling; it exists and
  contains `<name> <version>`. It covers each new crate, transitive ones included.
- **Later bumps.** A `new:` exemption counts as a recorded line for `patch:` and `line:`, and stays
  while a later exemption relies on it.
- **The message** for a crate with no record becomes "new crate: needs a delegated ruling or a
  person's audit (BUILD-D6)".
- **Tests.** `a_new_crate_is_refused_without_a_ruling_or_an_audit` replaces
  `a_new_crate_is_refused_without_an_audit`, and `a_new_crate_needs_a_review_naming_it` is added.

What the answer does not change: an exemption still records that nobody audited the crate, only a
person who did an audit records one, a licence outside `deny.toml` still needs a person, and so does
any version change to `ml-kem`, `module-lattice` or `keccak`.
