# CHAR-51 code review and CHAR-41 look check (2026-12-27)

Decision Maker (delegated by the project owner). Read: commit `53cf57f8` on `char41`, against
`char51-ruling.md`; and the strips in `/tmp/cape4`: all sixteen, with the folds, the hem and the places where the
cape is nearest the body enlarged. I built and ran nothing; that the tests pass is the builder's report.

**Ruling: CHAR-51's code is accepted. CHAR-41's look is accepted.** No fix is required for either. What remains is
the list under "Before the merge".

## 1. CHAR-51's code: accepted

- `make` takes the culling, not the label. `char.gbuffer` keeps `CullMode::Back`, and `char.gbuffer.two_sided`
  differs from it in label and culling only.
- The draw picks the pipeline by `Draw::two_sided`, which `prepare` reads from the material each frame. Shadow views
  keep their two pipelines. No group is bound again when only the pipeline changes.
- No shader, layout or other crate's source changed. Crowds are untouched, as ruled.
- The nine tests are there and check what the ruling asks.

The two details of the tests:
- **Curvature in the middle columns of a bent sheet: accepted.** Elsewhere the two cameras see different points of
  a bent sheet through one pixel. The middle columns still compare a curvature that is not zero.
- **A two-sided body in both cases of the cape test: accepted.** The control turns off only the cape's flag, and
  then no pixel of the cape is left, so the test shows what it claims.

## 2. CHAR-41's look: accepted

| Shot | Seen |
|---|---|
| Standing | Hangs straight from its top edge, and does not change over the eight frames |
| Walking | Trails behind the legs and sways with the stride, with soft diagonal folds |
| Running | Streams out behind, rises and falls with a travelling wave, twists and shows its inner side |
| Turn | Swings out, wraps round the new heading, then streams behind it; the loose end curls and opens again |
| Stop | Swings in, lies on the back and thighs with folds, and hangs nearly straight at the end |
| Landing | Lifts during the fall, stands up and back at touchdown, folds down on the back, and hangs again |

- **It hangs from the shoulders.** The top edge keeps its line in every frame. The gap to the shoulders is the test
  figure's, which pins the cape 0.2 m behind the spine.
- **It does not cross the body** in any frame. The closest cases are the stop and the landing, where it lies on the
  back and hips. No grey comes through it there.
- **It does not flicker or jump.** In the four strips of ticks in a row every fold can be followed from one tick to
  the next. The cape is in all eight ticks round touchdown, where it was missing before.
- **It settles.** 60 ticks after touchdown it hangs down, with a last slow swing.
- **The whole cape is in every picture.**

Seen, and accepted as limits:
- **Folds near the hem may pass through each other:** small dark slits in the turn (side, frame 3) and a tight
  fold at the tip in running (ticks 1 to 4). I cannot tell crossing from tight folding at this size. It is what
  `self_collision` being off allows. C1 records the limit and the guide gives the remedy.
- **Edges are ragged by a pixel or two, with a few loose specks** where the cloth moves fast or is nearly edge-on.
  They stay beside the edge. The body's edges show it too, so it is the frame's anti-aliasing and not the garment.
- **The inner side is very dark at touchdown,** because the sun is on the other side.

What this check does not cover: a real GPU (VER-23; I take these as lavapipe pictures, like the tests), frames
between two ticks (every picture is at a tick), running faster than 4 m/s, and wind.

## Before the merge

- From `char41-review.md`: C1, with CHAR-41's status, which still says `todo`; C3; and C4, on an idle machine.
- From `char51-ruling.md`: the whole `euc_char_render` suite, also under `EUC_RHI_WEB_PROFILE=1`, and
  `web-storage --update` on the terms of D4.
- If a run makes the draw or the simulation change, the shots it touches are taken and judged again.
