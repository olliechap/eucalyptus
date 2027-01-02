# A server that players can host: ruling

Decision Maker (delegated), 2027-01-02. Covers ONLN-35, from reading the code; nothing was built or run by the ruling.
**Accepted with changes**, all made. The new row in `allow.ron` is accepted.

**Shape: accepted.** A module behind a feature in `euc_server`, plain `key = value` files, no online service, no console from afar, and
the archive packer as it was, with no new target.

**Required, and done.**
1. Stopping left every player waiting out the timeout. The server says goodbye to each connection.
2. The endpoint held 150 connections whatever the settings said. It now holds the players and 16 more, and a game that asks for more than an
   endpoint can hold is refused.
3. The files were looked for in the folder the program was started from, so a system service found no bans and no password. `beside_program`
   gives the program's own folder, and the start says where both files are and how many bans were read.
4. One line that was not UTF-8 ended the console in silence.
5. A closed output pipe ended the server.
6. The result of `run_with_app_id` was easy to drop, which on Windows would have run a second server. It now ends the waiting process
   itself. This is the one exception to PLAT-46's rule that the engine never ends the process.
7. The guide's sample showed errors in a form for programmers, in a window that closed at once.

**Also done, from its optional list:** `check-server` covers the `hosted-steam` build; an unknown key that may be a piece of a secret is not
shown; `kick` says when a player is not in; ids of another store are refused, in the ban file too; `reload` keeps bans that could not
be written; a new settings file is for its owner only on Linux; `steam_appid.txt` is refused in a package. **Not done:** a ban file
that is a link to a shared one is replaced by a file of its own.

**For a person to check:** which of Valve's files a computer without Steam needs beside the server; on Windows, whether ending only the
first of the two processes leaves the server running, and whether marking text in the window holds the server up; that the guide's sample
compiles in a real game.
