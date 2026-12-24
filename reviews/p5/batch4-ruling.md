# Phase 5 batch 4 ruling (Decision Maker, delegated, 2026-12-23)

Made by `claude-opus-5-6`. Read at `044f51a9d`, on `ba0b02871`. Nothing was built, so timings are
the builders'.

1. **ECS-43: accept all four.** An unknown kind is refused by a strict restore and named by a swap,
   as an unknown component is. The name clash panics because silence would drop a column. No engine
   crate uses relations, and world snapshots are not a persistent format, so a rename needs no alias.
   The replaced test pinned the gap this WP closes.
2. **ADB-16: accept.** The sidecar wins, and dropping the record of an unparseable one is what
   protects its file. A warning is enough for a glTF whose buffer was read, since the buffer has its
   own error and a packaged cook refuses. File ADB-17 for both open points.
3. **WPART-48: accept.** Leaving proxy-only cells out is right: activating one reads nothing, so its
   deadline said nothing about its proxy. Two misses have no measure, one of them older than this WP:
   a late proxy beyond the content radius, and a want let go after its deadline passed. File WPART-49.
   1 mm is right. It widens the search box, not the radius; the distance test still decides.
4. **WPART-40: accept with one fix.** Invariant 2 holds: a cell drops only to a resident proxy, and is
   held until that has faded in. The 40 m rule, whole proxy regions, servers dropping nothing and "too
   many portals" all err towards keeping cells. The spec's design text must state the 40 m rule. The
   pop-in change is not a weakened check. Cells in plain sight count at once, and all count once the
   source is out. **Fix now:** 40 m is a walker's margin. At 300 km/h it is 0.5 s, against 4 s of
   look-ahead, and look-ahead asks for none of the dropped cells. A source that could be out within
   its look-ahead drops nothing. Test an exit at 300 km/h with no pop-in or missed deadline.
5. **WTHR-17: accept.** Each mask still has the other roof, so no per-texel rule can know. A layer
   cooked for both states is the answer. TERR-42 also warns where active layers combine to something
   other than the cook with all of them on. **TILE-20: accept.** `map()` is documented as the cooked
   map.
6. **MCP flake: file MCP-44,** built now and shipped with this batch, because a flake can cost a whole
   gate.
7. **Shipping: one PR,** pushed after 1142 merges **and** 1143 is retargeted to `main`. Not into 1142:
   that changes a queued head and the base of 1143. Not two in turn: ECS-43 selects most tests even
   under a smaller per-merge check, so a split buys a second long gate. This exceeds the six-WP cap,
   this once. Merge `main`, rerun the batching ruling's point 3 checks, then follow the gate rule on
   `main` that day. Revert a WP whose red gate one fix does not clear. Until then, keep a verified git
   bundle outside the container, renewed after every commit.
8. **Batch 5: three WPs, one per builder,** after the fixes: ADB-17, WPART-49, ECS-41. Then stop
   building until the twelve merge. ECS-41 stops for a ruling if it needs new `unsafe`. Waiting:
   TERR-42: PR 1146 changes the world cook command. UI-29, UI-30, UI-39, PLAT-42: 1143. IO-34: the
   world cook does not write cells into packages. MEM-22: Miri and loom logs. MEM-27: the reference
   machine. SET-07: split first.

## Filed

- **ADB-17 Outside sidecar edits are kept and cooked** (P5, M, ADB-16). Before replacing a `.meta`, a
  commit compares it with what the record holds. If it differs, it takes the edit in and applies the
  change on top, or refuses if it does not parse. A sidecar edit that changes importer settings cooks
  its source again; the database's own writes do not.
- **WPART-49 Late proxies and abandoned wants** (P5, S, WPART-48). Count proxies in range that are not
  resident, teleports included, and gate them on the HLOD gap row. A want let go after its deadline is
  a miss. A proxy exactly at its radius is found on either side.
- **MCP-44 Long netsim test steps outlast a loaded host** (P5, XS, MCP-36). Likely cause: the test's
  2,400-tick `session_step` hit its 30 s wall budget, which stops at multiples of 16 ticks (2416 - 2272
  = 9 x 16), and the test ignores `truncated`. In `tests/netsim.rs` and `tests/process.rs`, give these
  projects a 600 s `mcp.netsim_call_budget_s` and assert that long steps are not truncated. The default
  budget and the equality assertions stay.

All WPs stay at `review`. Person checks stand.

Note at the merge (2026-12-24): TERR-42 was taken on `main` meanwhile. The shelter cook command this
ruling calls TERR-42 is TERR-43.
