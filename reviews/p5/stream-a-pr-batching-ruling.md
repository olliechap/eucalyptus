# Stream A PR batching ruling (Decision Maker, delegated, 2026-12-18)

**Ruling: Option B, with conditions.** Open one PR for the six-commit stack. One full `xtask ci` run on the stack head is its gate.

**Why.** "One work package, one pull request" (docs/agents.md) assumes one branch per WP. With one pushable branch, A costs about 18 hours of CI and adds no assurance. C needs two runs and a merge wait, and leaves five WPs unpushed. The six WPs touch separate modules, so one run on the stack head checks each of them.

**Conditions.**

1. Push the stack now. Stop the DEST-01-only run unless it is past halfway. The PR records the stack-head SHA and its CI result.
2. Keep one commit per WP, titled `<ID> <title>`. Merge with a rebase or merge commit, **never squash**, so each WP can be reverted on its own.
3. The PR body cites this ruling as a recorded deviation. It has one section per WP with what the README requires: what was built, commands and results, what could not be done, out-of-scope notes and provisional dependencies.
4. Review is per WP. The reviewer gives a verdict in each section, and a person marks each WP `done` separately.
5. If a WP fails review, fix it with a follow-up commit named for that WP. If it must come out, rebuild the branch from main without it and set it back to `in_progress`. Either way, rerun full CI before merge.
6. This holds only while stream A has one branch, with at most six WPs per batch.
