# Starter templates

A starter template with code is a game-shaped crate in a repository of its own (MCP-18). The
2D top-down starter is `olliechap/eucalyptus-2d-starter`. Its README lists its placeholders,
the files a game gets and its check script.

`docs/game-engine/new-game.ron` names each starter's repository, the commit games are made
from (`rev`), and the engine commit that starter commit pins (`engine`). `games_create` pins a
new game to `engine` by default, so a game starts from a pair that was tested together.

## Checking a starter against the engine

A starter's own checks run only at the engine commit it pins. Before an engine change that
touches API a starter uses, and before a bump, run from `engine/`:

```bash
cargo run -p xtask -- starter-check 2d_top_down
```

It fetches the starter at its recorded commit (through the cache in `.eucalyptus/templates/`),
points every engine crate at the working tree with a `[patch]` table, starts from the engine's
`Cargo.lock`, and runs `cargo test`, `cargo clippy --all-targets -- -D warnings`, `--shot` and a
`cargo tree -e normal,dev` check against the `euc_client` `LEAN` row. Its output is under
`engine/target/starter-check/<id>/`. `--template-git` and `--template-rev` check another
starter repository or commit, such as a branch before it merges. It needs the network and a
git credential the first time, so it is not a pre-merge step. The nightly pipeline runs it with
`--skip-offline`, which skips it with a message when the starter cannot be fetched.

A skipped run proves nothing: the P3c gate and every bump run starter-check without
--skip-offline, and only `starter-check <id>: ok` counts. --skip-offline covers only fetching the
starter; a Cargo network failure still fails the check.

Every cargo step runs with `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never` and no terminal
input, and the check folder's `.cargo/config.toml` sets `[net] git-fetch-with-cli = true`, so a
fetch that needs a credential fails instead of waiting. A manual run has no overall timeout; the
nightly pipeline gives it 60 minutes.

The check folder also gets the template's settings from `new-game.ron` in `config/`, as a game
made from the starter has them.

### In a browser

```bash
cargo run -p xtask -- starter-check 2d_top_down --web
```

After the steps above, `--web` plays the starter in a browser as a game made from it would be
played (MCP-34). A browser build always fetches the cook's `content.mpak` from beside its page
(IO-16), even when `content/` is empty, so the check first cooks the starter's content with the
working tree's release cook (`eucalyptus-cook cook --project <check folder> --target pc-client
--release`, which reads the template's settings in `config/`) into
`.eucalyptus/cooked/pc-client/content.mpak`. It then builds the starter with `xtask web
--content` into `web/` and plays it with the browser smoke (`xtask web --smoke`): it fails on a
console error or panic, a canvas of one colour, focus leaving the canvas, a wrong drawing size,
or sound before a gesture. The screenshots are `web-shot.png` and the resized one beside it. It
needs what the smoke needs: a Chromium, the `wasm32-unknown-unknown` target, `clang` and the
pinned `wasm-bindgen-cli`; without one it fails at once and names it. A release wasm build
takes several minutes the first time.

When it fails, either change the engine so the starter still builds, or change the starter in
its repository and bump it as below.

## Bumping a starter

1. In the starter's repository, follow its README's bump steps. Move every engine `rev` to one
   pushed engine commit, and copy `version`, `edition`, `rust-version` and `publish` from that
   commit's `engine/Cargo.toml`. Refresh `scripts/check.sh`'s lean list from that commit's
   `euc_client` `LEAN` row. Copy that commit's `engine/Cargo.lock` and build, so Cargo trims it;
   never run a bare `cargo update`. Run `scripts/check.sh`, then merge.
2. In the engine, open a PR that moves the template's `rev` in `new-game.ron` to that merge
   commit and `engine` to the engine commit it pins, together. Change the template's `settings`
   too if the starter's needs changed. `games_create` refuses a starter whose manifest pins
   another engine commit than `new-game.ron` records, so the two cannot drift apart unnoticed.
