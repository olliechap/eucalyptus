# A server your players can host

How do I give players a server to download, set up and run?

`euc_server::hosted` is the part around your dedicated server that a player works with: a settings file, a ban file, a
console, and Steam, which lists the server and vouches for who comes in. No online service of yours is needed. How players
find and join it is in [Find and join a game](joining.md).

**Tested with a stand-in for Steam; never run against Steam, and never on a real Windows computer.**

## The program

A server crate of its own, with `side = "server"`, that turns on `euc_server`'s `hosted-steam` feature:

```rust
use std::error::Error;
use std::process::ExitCode;
use euc_kernel::SystemLoopClock;
use euc_server::hosted::{beside_program, BanFile, GameKey, HostedGame, HostedServer, HostedSettings};
use euc_server::DedicatedServerHost;
use euc_transport::Endpoint;

fn main() -> ExitCode {
    let Err(why) = run() else { return ExitCode::SUCCESS };
    // A window that was opened by a double click closes with the program.
    eprintln!("{why}\nPress Enter to close.");
    let _ = std::io::stdin().read_line(&mut String::new());
    ExitCode::FAILURE
}

fn run() -> Result<(), Box<dyn Error>> {
    // First of all: Steam's library looks for the app id outside the program.
    euc_platform::steam::run_with_app_id(MY_APP_ID)?;
    let game = HostedGame {
        app_id: MY_APP_ID,
        protocol_id: PROTOCOL_ID,
        version: "1.4.0.0".into(),
        description: "My Game".into(),
        most_players: 100,
        map: "harbour".into(),
        port: 7777,
        query_port: 7778,
        keys: vec![GameKey { key: "round_minutes", help: "How long a round lasts.", default: "10" }],
    };
    let settings = HostedSettings::load_or_create(&beside_program("server.txt")?, &game)?;
    let hosted = HostedServer::start(settings, BanFile::at(beside_program("bans.txt")?), game)?;
    let endpoint = Endpoint::bind_udp(hosted.endpoint_desc(layout()), hosted.bind_address())?;
    let mut host = DedicatedServerHost::new(my_server_desc(endpoint, hosted.settings()))?;
    hosted.run(&mut host, &mut SystemLoopClock::new(euc_platform::now_ns), |hosted, tick| {
        // Once a tick, after the engine's own work.
    })?;
    Ok(())
}
```

- `hosted.settings().game["round_minutes"]` is the game's own setting, as text. Check it yourself and say what is wrong.
- `hosted.player(connection)` says who a connection is. Call `hosted.set_name(connection, name)` when a player tells you
  their name, so that the operator sees it in `players`.
- `hosted.set_match(map, bots)` keeps the list right when the map or the bots change.
- An error from `load_or_create` or `start` names the file and the line, so show it as above.

Both files lie beside the program, wherever it was started from, and the server says at its start where they are.

## What the operator does

At its first start the server writes `server.txt`, each setting under a line that says what it is for:

```text
# The server's name in the list.
name = My server

# What players type to come in. Leave it empty to let everyone in.
password =
```

They stop it, change what they want and start it again. In the server's window they type commands: `players`, `kick`, `ban`,
`unban`, `password`, `reload`, `status`, `stop` and `help`. Bans go to `bans.txt` at once, one player a line with a note. Players'
ids are shown there and in the window, and nowhere else.

To let players in from outside their home, they forward both ports (UDP) in their router and let the program through
their firewall. Tell them that players see the server's network address, and that they see the players'.

## The package

```bash
cargo run -p xtask -- package --hosted-server --game my_server --platform windows \
    --runtime steam-server-files/windows --content build/content/windows \
    --product my-game-server --out dist --key ../keys/release.key --shipping
```

It builds the server as it ships, refuses one that links a client or tool crate, and makes a signed archive for Windows or Linux
with the notices. Put Steam's library for that system in `--runtime`. A computer without Steam may need more of
Valve's files for servers beside it: see Valve's pages on dedicated servers, and try it on such a computer. Build each system's package on that system, or give
a binary built there with `--binary`. The package holds no settings file, so a newer version unpacked over the old one keeps what
the operator wrote.

To hand it out on Steam, make a tool app for it on the Steamworks site and upload the unpacked folder.

## Work on it without Steam

`HostedServer::start_in_town(settings, bans, game, town.open_server(target))` runs the same server in one process with the
stand-in from [Find and join a game](joining.md).

## Not there

Commands from afar (anyone who can type in the window runs the server), a change of settings while it runs except the
password, and Windows closing the server cleanly when its window is shut: type `stop`. Bans are safe either way.
