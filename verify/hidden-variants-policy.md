# Hidden-variant access policy

> **In force, version 1.** Ollie, the repository's owner, approved this policy as written in the
> project chat on 2026-12-08 (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd); an agent recorded the sign-off below. No store is chosen
> and no gate host is signed yet, so for now the policy only sets the rules: until a gate host
> carries a signed marker (`EUC_HIDDEN_VARIANTS_POLICY=1:<signer>`), the engine refuses to open
> any hidden-variant store, and no variant may be stored anywhere.

Policy version: **1** (`euc_verify_harness::hidden::POLICY_VERSION`). A change to anything
below that loosens who may read variants, where they live or what a failure may show bumps
the version in the code and in this file, and every gate host is signed again.

## What hidden variants are

Held-out inputs for the engine's checks: fuzz seeds (`fuzz.<target>`), scenario seeds, maps
and parameters (`scenario.<id>`), and property-test parameters (`prop.<name>`). They exist so
that work written to pass the public tests also has to be correct: an author (a person or an
agent) who could read a variant could write code that passes it and nothing else. The
verification spec's "Anti-gaming", VER-D5 and invariant 5 are the reasons.

## Roles

| Role | Who | May |
|---|---|---|
| Owner | The repository's owner | Sign this policy; name curators and gate hosts; read, add, change and delete variants; rotate credentials |
| Curator | People the owner names in writing (none yet) | Add and change variants; read the variants they curate |
| Gate host | Machines the owner names (none yet) | Read variants, read-only, while running a gate that declares `hidden_variants` |
| Everyone else | Every other person, every agent, every CI runner not named | Nothing: not read, list or count variants |

- **No agent is a curator or reads a variant**, including agents that work on the engine,
  review it or run its checks outside a named gate host. An agent sees that a hidden variant
  failed, its opaque id (`fuzz.<target>#<n>`), the failure's kind and its place in the engine's
  code.
- A curator does not implement or review the code their variants test in the same change.
- A person who debugs a hidden-variant failure does it on a gate host, and does not copy the
  variant, a value from it or a reproducer of it into the repository, an issue, a pull request,
  a chat or an agent's context.

## Where the store may live

- **Never in this repository**, in any branch, history, fixture, cache, package or build
  artefact, or in any repository an agent can read (VER-D5).
- In one store the owner picks when signing, with its own access control separate from the
  repository's: a private object store bucket, a private HTTPS endpoint or a folder on the gate
  host that only the gate's service account can read. The engine reads
  `file:///absolute/folder` today; a remote store's client is built once this policy names it,
  reusing the derived-data cache's client and credential rules (APIPE-22).
- Layout: `<store>/<family>/<file>`, files numbered by name. File names carry no meaning an
  agent should see; the engine never shows them.

## How a gate host holds its access

- Everything is in the gate host's environment, never in a file in the repository or a
  settings file: `EUC_HIDDEN_VARIANTS` (where the store is), `EUC_HIDDEN_VARIANTS_TOKEN` (a
  remote store's read-only token), `EUC_HIDDEN_VARIANTS_POLICY` (the signed marker).
- The token is read-only and scoped to the hidden-variant store, and is rotated every
  _[90 days — owner to set]_ and at once when a gate host is retired or a leak is suspected.
- The marker is set by the owner, or by a person the owner names, after signing this version.
- The gate runner passes the variables only to a gate that declares `hidden_variants: true`;
  every other gate's process runs without them.
- Agents running on a gate host (if any) run without these variables in their environment.

## What a failure may show

- The target or scenario id, the variant's opaque id (family and index), the kind of failure
  (`panic`, `alloc`, `hang`, `store`, `withheld`) and the place in the engine's code a panic was
  raised.
- Never: the variant's bytes or any part of them, in any encoding; a value computed from them
  (a panic message, an allocation size, a decoded field, a seed derived from it); a file name
  from the store; where the store is; the token.
- The engine enforces this: a hidden failure prints without its message and sizes, a hidden
  input is never written to a trace folder or reproducer, and a guard checks every run file,
  finding, report and context pack built from a hidden-variant run, withholding what holds a
  variant or the store's address and failing the gate (fail closed).

## Adding and changing variants

- Only the owner and curators add, change or remove variants, through the store's own access
  control, never through a pull request.
- Every change is recorded in the store's own log: who, when, which family, how many variants.
  The record holds no variant content.
- A variant that becomes public (it leaked, or was committed) is retired from the store and
  replaced; the public copy becomes an ordinary public seed if it is still useful.

## When a leak happens

1. Retire the leaked variants and replace them.
2. Rotate the gate host's token.
3. Remove the leaked content where it landed if possible (history rewrite needs the owner).
4. File a finding against the path that leaked it, and fix the guard or the withholding so the
   same path is caught.
5. Record what happened and when in the store's own log.

## Review

The owner reviews this policy and the store's access list _[every six months — owner to set]_,
and whenever a curator or gate host is added or removed.

## Sign-off

Signed for version 1. The store and the gate hosts are chosen later, by the owner, and written
here when they are; each gate host is signed then.

| Version | Signed by | Date | Store chosen | Gate hosts |
|---|---|---|---|---|
| 1 | Ollie (owner), approved in the project chat 2026-12-08, recorded by an agent (cmsg_01LTfZgig7JEGHXLqUk7Vi14VwUJE3Y7E7oCd6sQfqfsEd) | 2026-12-08 | none yet | none yet |
