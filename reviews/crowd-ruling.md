# A hundred players in one place: ruling

Decision Maker (delegated), 2027-01-01. Covers PHYS-88, NETC-62, NETC-63, TRAN-53, GAME-85, GAME-86 and VER-81.
The diff, the specs and the code they name were read. No builds or tests were run by the ruling; the measured figures are
the author's.

## A. TRAN-53, the handshake limiter: yes, with changes

1. **Two budgets: accept.** This is the reviewer's sign-off for the handshake change.
   - Requests keep the budget they had, and they are the dearer half: a token open and two seals, and a reply.
   - A junk answer costs one failed cookie open and gets no reply. A replayed good answer costs a second, small open, a
     look through the slots and at most one `Connected` or `Denied`, each smaller than the answer. It opens nothing: the
     token is already used. So there is no amplification, and a junk or
     replayed answer never costs more than a request. A good first answer opens a connection, once for each token.
   - A spoofed source could drain a victim's one budget before. Now it must drain both.
2. **TRAN-14's cap: changed on purpose, not broken.** One address may have up to twice the handshake datagrams handled: 80 at
   once and 40 a second at the defaults. Over all 256 buckets that is 10,240 a second for 5,120. Real joins from one address
   go from at most about 10 a second to 20. The keying, the bucket count and the bans are unchanged.
3. **Two settings: accept,** with the defaults and ranges proposed. How many players share an address depends on the
   deployment, which is the test for a setting in `settings.md`.
4. **The claim about what an answer carries is right only for a good answer.** Anyone can send junk. Write: a good answer
   carries a cookie that only this server can have sealed, for that address and port, in the last 10 s; a bad one costs one
   failed open and keeps nothing.
5. **Required:**
   - `settings.md`, "What stays a constant", names the handshake limiter as a constant. Take it out of that list, and say
     its rate and burst became settings by this ruling while its keying and bucket count stay constants.
   - The help of `net.handshake_burst` says to raise the unconfirmed burst per IP with it. That does nothing: `limits()` in
     `server_io.rs` clamps that burst to 60, which is its default. Say that with network IO threads about 60 datagrams from
     one address get in at once, then `net.io_unconfirmed_ip_per_s`, whatever this is set to.
   - "The IO bucket never binds before the limiter" is no longer always true. Two bursts are 80 against 60, and past about
     100 waiting clients on one address their resends alone pass 1,000 a second, so answers are shed too. They are sent
     again, so this slows a wave and breaks nothing. Correct it in `transport.md` (the join waves note), in the two comments
     and the help beside `net.io_unconfirmed_ip_*` ("20 a second per address"), and in the comment of
     `handshakes_behind_one_address_are_never_shed_before_tran14`. The help should say to raise
     `net.io_unconfirmed_ip_per_s` for a wave of more than 100 from one address.
   - The WP says the limiter's tests hold for both budgets. They call `rate_ok`, which is the requests' alone. Add a short
     test: answers get 40 and then 20 a second, and using up either budget leaves the other full.

## B. GAME-86, swings in the attacker's view: yes, with changes

1. **The rewound sweep on every open tick: accept.** A swing now follows the rule a shot follows, with the same cap and
   cover rule. A client gains little by moving its view time within one swing: each tick's view is held to a band round
   that connection's own lag, and under the ceiling.
2. **The client's immediate `ShotImpact` with no target: accept.** It hurts nobody, is sent on the first prediction only, and
   matches predicted projectiles.
3. **`max_targets` 1 to 16, default 4: accept.** Hits that land together are the better rule. A wide blade in a crowd now
   lands its hits sooner than before, so say in the spec that this is a change of feel for weapons that leave it out.
4. **The first thing that takes no damage stops the swing: accept.** It stops that tick's sweep, not the swing: a later open
   tick sweeps again and may hit somebody nearer. Say so in the WP, the module spec and the guide.
5. **Swings left out of the shot statistics: accept.** Counting every open tick would swell them. Clamped and late view times
   are counted for every frame, whether or not it fires, so a client that lies about its view is still seen.
6. **A target refused by the cover rule uses up its place: accept.** The blade met it, as a covered hit stops a bullet.
7. **The open question on melee is settled for melee only.** Replace it with these two bullets:
   - "**Melee: decided** (delegated, `reviews/crowd-ruling.md`). A client's swing is swept at the attacker's view time on
     every tick its window is open, under hitscan's cap and cover rule (GAME-86). Before the view times have warmed up, or
     when no view can be built, it is swept in the live world, as a shot is."
   - "**Open question**: whether explosion line-of-sight uses the attacker's view time or the server tick."

   Drop "A mode can pass server time explicitly" for melee: no such switch exists.
8. **86% is fit to ship.** What is left comes from the attacker's own position in a crush, which was there before and which
   NETC-63 carries. With room to move the two sides agree swing for swing, and the guide tells games not to take health off on
   a client. It is not the README's 99% for shots. Say so, so nobody reads it as met.
9. **The bar of 80% is right as a floor for now,** not as a goal. It is never lowered to pass. NETC-63 raises it to its own
   target of 95% when it is done. NETC-63 may not let a shot or a swing start from the eye its client claims without a ruling
   of its own.
10. **Required:** the crowd test also holds the hits given but not shown, which it reports and does not check. Without that, a
    client that shows less passes more easily. At 100 players it is 31 of 529 (6%). Hold it to one in ten. If 12 players do
    not meet that, bring the figure back; do not widen it.

## C. The three budget rows and the baseline file: yes, with changes

The protected path is approved here with the changes below, written by `xtask budgets-sync --write`. These are new rows;
no limit is relaxed.

1. **Server, 12 / 16.6 ms: accept.** The target is README §2.4's figure for P6 and the limit is the tick. But §2.4 asks for
   12 ms with 150 players, and this is 10.1 ms with 100. The row does not show that the P6 budget is met. Say so in VER-81.
2. **Client, 3 ms: accept; the limit becomes 5 ms, not 6.** README §2.3 gives the whole game simulation 5 ms at 60 frames a
   second. The median is 1.7 ms, so there is room. The gate judges the median, so the p99 of 6.0 ms is not judged; keep it in
   the WP.
3. **Downstream, 72 / 96 KB/s: accept as a figure for the crowd's worst seconds, not a session.** It is over the
   session's average (48 / 64) and inside its peak (96 / 128). Name the row so: "over the 3 s measured".
   - 68 KB/s is about the cap, not what the crowd needs. `repl.budget_kbps_avg` is 64 KB of 1,024 bytes, 65.5 KB/s, and
     packet headers add about 2. So the row will pass however much is put off.
   - Required: say that in VER-81, and add to the report how many updates the budget put off (`budget_deferred`).
   - Required: file a `todo` WP in replication to measure how stale pawns within 100 m get in this scene, against that spec's
     limit of two send intervals. It is not measured today and may be missed. It does not block this merge.
4. **Required:** the text above the table says these rows are the cost of verification and that game and network budgets are
   not copied here. Add that the three crowd rows are the exception: they time the whole stack, which no one module owns.

## D. The small crowd test before a merge: yes

23 s in a debug build fits a suite of 12 minutes. It checks counts only, on a simulated clock, so a slow or shared machine
cannot fail it. Write the 12-player figures (hits shown, given and unseen, trees a tick) into VER-81, so that a later failure
shows how near the bar it was. If it ever fails only beside other tests, `reviews/build51-ruling.md` item 1 applies.

## E. The other work packages, and faults found

1. **PHYS-88 and NETC-62: accept.** The lead and the draw-time sweep already asked for statics only (`sweep_statics`), so
   no result changes. The snapshot is dropped when loose statics or batches change.
2. **GAME-85: the code does not do what it says. Required.** The WP says the index is kept between ticks and a steady tick
   allocates nothing for it. `WeaponSlots::of` builds two new lists on every call: in the weapon step, in
   `follow_weapons_with`, and again for every tick simulated again. Keep the lists and refill them, or correct the WP.
3. **`lead.rs`:** the comment on the one snapshot names NETC-63. It is NETC-62.
4. **PHYS-88 with regions:** the outer snapshot is built again on each call; only each region's part is kept. That is cheap,
   and its callers ask once. Say so in the doc comment of `query_statics`.

No fault was found that gives a wrong hit, a wrong refusal or an unsafe handshake.

## F. The host-stall soak test: a changed roll

Decision Maker (delegated; not the owner's own ruling), 2027-01-01, on `bf2f60952`, base `a37d7d4d5`. Diff, code, docs, logs and earlier rulings read; nothing built or run by the ruling.

### F1. A changed roll, not a regression from TRAN-53

Verified:
- `response_limiter` is used in one place outside tests, on `ChallengeResponse` packets, so TRAN-53 acts only while clients join.
- The measured window opens once all 16 clients are synced and own their pawns, plus 180 frames. Each link's random stream has a fixed seed and runs on through the join, so a different join length puts different losses on the stall and the scripted shots.
- States compared since connecting: 33,790 at the head, 34,104 with the old shared budget put back. With only that put back the test passes as on main.
- Shots with no verdict went from 13 of 654 to 14 of 655. The rise from 2 to 4 is in the "unexplained" share only. Fired late is 4 in both.
- The old roll had one confirm at 32 ticks; the new roll's longest is 13.
- The prediction row is clean in both. With no stall, 16 clients pass everything at the head.

Inferred: the old budget of 40 was passed in the join (16 clients resending every 100 ms), some answers were refused and those clients joined later. The rest of the PR changes nothing in this scene.

Required before the merge: this test alone at `a37d7d4d5`, same figures as the old-budget run but for wall times. The merge thread records its result on the PR.

### F2. What the test asserts

Making `hit_confirms` optional is refused (any number of late confirms would pass). Another seed is refused (it picks a roll to suit the test). Pin exactly `["unfired_shots"]` and add a ceiling on its counts.

In `engine/crates/ai-tooling/euc_verify_bots/tests/net_soak.rs`, replace the comment and the `assert_eq!` on `failed`:

```rust
    // The prediction row passes. The stall still fails one other row, not NETC-45's and
    // reported, not fixed, here: unfired shots (verification's open items). The loopback soak
    // is deterministic, so any other row failing is a new regression. Until TRAN-53 one hit
    // confirm was over its hard limit too. Clients now join sooner, so the losses fall on other
    // packets (reviews/crowd-ruling.md, F).
    let mut failed = criteria(&report);
    failed.sort_unstable();
    failed.dedup();
    assert_eq!(
        failed,
        ["unfired_shots"],
        "{:?}\n{summary}",
        report.failures
    );
    // The known fault may not grow: 14 shots with no verdict, 4 of them with no late input
    // beside them. Never raise these without a ruling.
    let u = &report.unfired_shots;
    assert!(u.unfired <= 14 && u.unexplained <= 4, "{u:?}\n{summary}");
```

The prediction, skip-window and `skipped` checks below stay.

`docs/game-engine/build/ai-tooling/verification.md`, the C3 note (lines 38 to 42): keep its opening as far as "unexcused)", then:

> fails `unfired_shots`: 14 shots with no verdict, 4 with no late input beside them. Reported, not fixed; NETC-43 is done and no open WP owns it. The test pins exactly that row and holds both counts as ceilings. Until TRAN-53 it also failed `hit_confirms`, with one confirm over its hard limit (32 ticks). Clients now join sooner, so the losses fall on other packets and this roll does not show it. That is not a fix: whether a confirm's latency limit should excuse a whole-host stall is still open.

`docs/game-engine/build/networking/prediction-lag-compensation.md`, NETC-45 (lines 4593 to 4597): change "the test pins exactly that set" to "the test pinned exactly that set", and add at the end of the paragraph:

> Since TRAN-53 the test pins `unfired_shots` alone (`reviews/crowd-ruling.md`, F).

### F3. What runs again (this merge only)

`euc_script`'s fingerprint does not read `tests/`, and no crate depends on `euc_verify_bots`. Parts 3, 5 and 7 stand from `bf2f60952`, and 2, 4 and 6 if they pass there.

On the final commit: part 1 whole; the tests of every crate `xtask affected --base bf2f60952` lists that is not in part 1; all 21 quick checks.

Conditions: `git diff --name-only bf2f60952` shows only `tests/net_soak.rs`, the two build specs above and files in `reviews/`. Clean tree, nothing skipped, no overlap with another part. `origin/main` still `a37d7d4d5` at the merge. Any new failure goes back to the Decision Maker. The PR records both commits, each part's last line, the `main` comparison and this exception. The daily full check is a backstop, not a replacement.

## Before the merge

Every change marked required, the new limit in C2 and row name in C3, E3, and the wording in A4, B3, B4, B7, B8, C1, D and E4. Then `xtask ci --affected --test-jobs 4`
on the final tree, and `bench_crowd_100` once more, since the report and the rows change. The WPs stay at `review`.
