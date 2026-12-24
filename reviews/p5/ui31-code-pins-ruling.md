# UI-31 code-pin rows ruling (Decision Maker, delegated, 2026-12-23)

**Answered: approved.** Ollie, 2026-12-23, chose "Approve these edits" on the decision card "Approve this batch's edits to three
protected engine files?" (project thread, decision cmsg_01Kt3dtgnBRTShQ7WAzorLrEXU9DeetW4W5b46SjhY7ToB): the eight `allow.ron` rows, these four
among them, the two crates in `layers.ron`, and the `cert` entry in `agents/protected-areas.ron`.

By `claude-opus-5-6` (Opus 5.6; I cannot see my effort level), at `fa2885b7c`. No repo edits, no cargo.

## A. Who approves: Ollie, not me

**These rows are not approved.** `held-batch-questions-ruling.md` point 8 signed exact diffs and says any
other change to a protected path goes to a person. These four rows are such a change.

- For delegation: Ollie wrote "any decisions refer to a Decision Maker" (12-17) and "keep going without my
  intervention" (12-18). Read alone, that could cover this, and delegates have signed such rows before.
- Against, and it decides: two rulings since then keep protected paths for a person, and
  `parallel-batching-ruling.md` rule 9 names `code-pins/allow.ron`. On 12-21 Ollie was told that an
  `engine/ci` change needs his sign-off, and he gave it himself. A limit the delegate can lift when a
  check fails is no limit, so only Ollie may relax it.
- `agents/protected-areas.ron` gives `engine/ci` to `qa-lead`. Nobody holds that role in
  `agents/people.ron`, so any named person may approve. `p4m-script32-plan-ruling.md`, which `allow.ron`
  cites, is not in the repository or its history, so I could not weigh it.

**Question for Ollie:** "Menu narration (UI-31) added four places that hold a callback or a voice. The
code-pin check needs a line for each in the protected file `engine/ci/code-pins/allow.ron`. All four are
`host-only`: only the engine or the game's own program sets them, never a reloadable plugin. Do you approve
these four lines?" Options: **Approve these four lines** (recommended) / **Don't approve; I'll look first**.

Until he answers, do not commit the rows, skip the check or merge the batch; other tests may continue.
Record his answer in the pull request. A yes covers these rows only.

## B. Class: `host-only` for all four

Exact rows, the first before `run.rs` `fn run`, the rest before `storage.rs` `Loaded::or_else`:

```ron
        (file: "crates/core/euc_client/src/narration.rs", item: "Narration.screen_reader_running", class: "host-only", reason: "the engine's own function, set in Narration::new; the field is private and only the crate's tests set another (UI-31)"),
        (file: "crates/core/euc_platform/src/speech/mod.rs", item: "Speech.backend", class: "host-only", reason: "the system's voice, or one the game binary gives its Client (Client::set_speech); a plugin gets only the world (UI-31)"),
        (file: "crates/core/euc_platform/src/speech/mod.rs", item: "Speech::with_backend", class: "host-only", reason: "the voice the game binary gives its Client (Client::set_speech); a plugin gets only the world (UI-31)"),
        (file: "crates/core/euc_platform/src/speech/worker.rs", item: "Worker::start", class: "host-only", reason: "runs one of the engine's own voices (SAPI, speech-dispatcher) on the euc-speech thread; private to the speech module (UI-31)"),
```

The built `xtask check-code-pins` passes with these rows in a temporary copy: 197 pending, `pending_max` unchanged.

- **Can a plugin's voice get in?** Not by any path in the engine. `Client` is the only holder of a `Speech`,
  no world type holds one, and `register` gets only `&mut World`. `Speech` is not `Send`, so it cannot be a
  resource as it is. A host that took a voice factory out of the world would break the class, as it would
  for `Client::on_settings_applied`; these rows must then be judged again, as `allow.ron` says.
- **Not `call-only`:** `with_backend` keeps the voice, and `Worker::start`'s thread outlives the call.
- **Not `pinned`, no code change:** it would add a method to a public trait for a path that does not exist.
- **Left over, not blocking:** a plugin could call its own copy of `Speech::system()`. Dropping it waits 200 ms,
  then leaves the thread running, and a speech-dispatcher call can take 2 s. `GamePlugin` already forbids
  threads that outlive `unregister`. Add a line to `Speech::system`'s docs: not for a reloadable plugin.
