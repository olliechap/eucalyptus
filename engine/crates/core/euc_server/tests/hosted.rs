//! The files a player edits to run a server: settings and bans.

use std::fs;

use euc_server::hosted::{BanFile, GameKey, HostedGame, HostedSettings};
use euc_transport::PlayerIdentity;
use euc_verify_harness::scratch_dir;

fn game() -> HostedGame {
    HostedGame {
        app_id: 480,
        protocol_id: 7,
        version: "1.0.0.0".into(),
        description: "A test".into(),
        most_players: 100,
        map: "harbour".into(),
        port: 7777,
        query_port: 7778,
        keys: vec![GameKey {
            key: "round_minutes",
            help: "How long a round lasts.",
            default: "10",
        }],
    }
}

#[test]
fn a_new_settings_file_says_what_each_key_is_and_reads_back() {
    let dir = scratch_dir("hosted_settings");
    let path = dir.path().join("server.txt");
    let first = HostedSettings::load_or_create(&path, &game()).unwrap();
    assert_eq!(first, HostedSettings::defaults(&game()));
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("\n# How long a round lasts.\nround_minutes = 10\n"));
    assert!(text.contains("\npassword = \n"));

    // What Notepad may make of it, edited.
    let text = text
        .replace("name = My server", "name =  North = best ")
        .replace("password = ", "password = open sesame")
        .replace("tags = ", "tags = duel, eu-west,")
        .replace("listed = yes", "listed = no")
        .replace("round_minutes = 10", "round_minutes=5")
        .replace('\n', "\r\n");
    fs::write(&path, format!("\u{feff}{text}")).unwrap();
    let read = HostedSettings::load_or_create(&path, &game()).unwrap();
    assert_eq!(read.name, "North = best");
    assert_eq!(read.password, "open sesame");
    assert_eq!(read.tags, ["duel", "eu-west"]);
    assert!(!read.listed);
    assert_eq!(read.game["round_minutes"], "5");
    assert!(!format!("{read:?}").contains("sesame"));
    // Written out, it is the same again.
    let again = HostedSettings::parse(&read.to_text(&game()), &game());
    assert_eq!(again, Ok(read));
}

#[test]
fn a_slip_in_the_settings_is_named_with_its_line() {
    let wrong = |text: &str| HostedSettings::parse(text, &game()).unwrap_err();
    for (text, line, why) in [
        ("name = a\n\nplayers = 5", 3, "no setting `players`"),
        ("max_players = 101", 1, "from 1 to 100"),
        ("max_players = 0", 1, "from 1 to 100"),
        ("# note\nport = 70000", 2, "from 1 to 65535"),
        ("port = 5\nquery_port = 5", 2, "must differ"),
        ("listed = maybe", 1, "yes or no"),
        ("tags = Two Words", 1, "small letters"),
        ("name = a\nname = b", 2, "twice"),
        ("hello", 1, "key = value"),
        ("password: my=secret", 1, "no such setting"),
    ] {
        let (at, said) = wrong(text);
        assert_eq!(at, line, "{text}");
        assert!(said.contains(why), "{text}: {said}");
    }
    let long = format!("password = {}", "x".repeat(65));
    assert!(!wrong(&long).1.contains("xx"), "a secret in an error");

    let mut game = game();
    game.keys[0].key = "map";
    let dir = scratch_dir("hosted_clash");
    let clash = HostedSettings::load_or_create(&dir.path().join("server.txt"), &game);
    assert!(clash.unwrap_err().to_string().contains("`map`"));
}

#[test]
fn the_ban_file_keeps_what_its_operator_wrote() {
    let dir = scratch_dir("hosted_bans");
    let bans = BanFile::at(dir.path().join("bans.txt"));
    assert_eq!(bans.read().unwrap(), []);
    let (a, b) = (PlayerIdentity::Steam(1234), PlayerIdentity::Steam(5678));
    bans.add(a, "first\nsteam:99").unwrap();
    bans.add(a, "again").unwrap();
    assert_eq!(bans.read().unwrap(), [a], "a note is one line");

    let mut text = fs::read_to_string(bans.path()).unwrap();
    text.push_str("\n# friends of the first\nsteam:5678 by hand");
    fs::write(bans.path(), text).unwrap();
    let c = PlayerIdentity::Steam(9);
    bans.add(c, "").unwrap();
    assert_eq!(bans.read().unwrap(), [a, b, c]);
    assert!(bans.remove(a).unwrap() && !bans.remove(a).unwrap());
    let text = fs::read_to_string(bans.path()).unwrap();
    assert!(text.ends_with("# friends of the first\nsteam:5678 by hand\nsteam:9\n"));

    fs::write(bans.path(), "steam:1\n76561 no store named\n").unwrap();
    let wrong = bans.read().unwrap_err().to_string();
    assert!(wrong.contains("line 2"), "{wrong}");
}
