# VER-70: should the gate play the packaged web release?

**Who ruled:** a Decision Maker subagent, 2026-12-21, high effort, on Opus 5.6
(`claude-opus-5-6`). The project asks for Opus 5.5, which the session could not select.
**Not a sign-off:** `engine/ci` is protected (owner qa-lead), and the ruling reserves the
`pre-merge.ron` change for a person. **Person's sign-off:** the owner
approved adding it to the gate on a decision card, 2026-12-22.

**Ruling.** Add `xtask web --smoke --package` to the pre-merge pipeline as its own step, straight
after `browser smoke`, in a separate PR after #1130. Keep the dev-folder smoke.

**Reasons.**
- No pipeline step ran it, and it stayed broken on main (`ff383f20d` to `976cf7b`). The fault was
  in the smoke's check, so coverage was lost; no defect shipped.
- Only this run plays hashed names, pins on hashed URLs and compressed delivery together.
  `--no-browser --package` passed while the browser run failed.
- Not nightly: nothing schedules that pipeline. Not a replacement: games use the dev folder.

**Conditions.** A 15-minute limit; binaryen is not required, and a pass without it does not cover
`wasm-opt` output; the step fails without #1130's fix; a full `xtask ci` passes with the browser
steps not skipped, and one cold run finishes well inside the limit.

**Measured (4 cores, no binaryen).** Warm: `browser smoke` 19 s (one run); packaged 38, 37 and 39 s,
and 72 s in a run just after a rebuild. At `976cf7b`, without the fix, the packaged run fails.
Cold: 476 s from an empty target folder, building xtask too, against the 15-minute limit.
