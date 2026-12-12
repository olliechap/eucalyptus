# Engine feedback

A game tells the engine what it is missing in rounds. Each round is one Markdown file the game
writes and hands to the engine team. The team checks every item against the engine, builds what
is worth building, files the rest as work packages, and answers with what to use. The game then moves to the pinned revision the answer
names and writes the next round from what is still open.

Before you add an item, check this guide, [What to use for X](../what-to-use.md) and the crate's
docs at your pin. In the first round about a third of the items were already in the engine.

## Keep a running list

Keep `docs/engine-improvements.md` in the game's repository as you work: one row for each time
you wrote something the engine should have had, with where the workaround lives. A round is
written from that list. Keep each workaround in one place (one module, one page script) so it
can be deleted when the engine's version lands.

## The round file

Name it `engine-feedback-round<N>.md`. Write about the engine, never about the game's story or
assets: the engine repository takes no game content.

```markdown
# <Engine> feedback, round <N>

What's still open after the engine team's round <N-1> answers (pinned at `<rev>`). Items the team
marked built, or already in the engine, are removed. Filed items keep their ticket number.

<One paragraph: what kind of game and style these notes come from, and the revision it builds on.>

## Not covered by round <N-1>

1. **<Short name>** (`<crate>` / `<crate>`, <high | medium | low>). <What the game needed, what
   the engine has today, and what the game did instead, with where that code lives.> Proposed:
   <the smallest engine change that would remove the workaround: a type, a function, a setting>.
2. ...

## From moving to `<rev>`

These worked as round <N-1> describes, with no changes needed: <list>.

<N>. **<Short name>** (`<crate>`, <priority>). <What broke or surprised, and the fix that would
   have saved the time.>

## Filed by the engine team (still open)

| Ticket | What it covers | Note from use |
|---|---|---|
| <ID> | <one line> | <what the game does meanwhile, or empty> |

## Removed since round <N-1>

<Everything from the last round that is now built or was already there, in one paragraph.>
```

Rules that make a round useful:

- **One item, one need.** Number items across the file, so the answer can refer to them.
- **Say what the engine has and why it was not enough**, naming the type or function. "There
  is no X" when X exists costs a round.
- **Give a priority and the crate.** High means the game is blocked or carries a large
  workaround.
- **Propose, don't prescribe.** A proposed API is a starting point; the team may build a more
  general one.
- **Report what worked**, not only what failed: it tells the team which answers to keep.
- **No secrets, no game assets, no private names** in the file.

## What comes back

The engine team's answer has three parts: **Built now** (each item with the call to use, at a
revision to pin), **Already in the engine** (where to find it), and **Filed** (work package ids,
with their milestone). Move to the pinned revision, try each built item, and start the next
round's "From moving" section with what you find.
