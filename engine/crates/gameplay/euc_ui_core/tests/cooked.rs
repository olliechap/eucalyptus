//! `.mloc` tables (UI-34, reviews/ui34-ruling.md): the round trip, the exact bytes, and every
//! way a file can be wrong. Strings are the fixtures' or generated here.

use std::path::Path;

use euc_ui_core::{LocArg, LocKey, StringEntry, StringTable, Strings, UiError};

fn fixture(locale: &str) -> StringTable {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/strings")
        .join(locale)
        .join("fixture.ron");
    let text = std::fs::read_to_string(&path).expect("fixture table");
    StringTable::from_ron(locale, &text).expect("fixture table parses")
}

fn table(locale: &str, lines: &[(&str, &str)]) -> StringTable {
    let mut table = StringTable::new(locale);
    for (id, text) in lines {
        table.insert(id, *text).unwrap();
    }
    table
}

fn why(bytes: &[u8]) -> String {
    match StringTable::from_mloc(bytes) {
        Err(UiError::CookedTable(why)) => why,
        other => panic!("expected CookedTable, got {other:?}"),
    }
}

/// A file from its parts, right or wrong: the lengths are the parts' own.
struct Parts {
    flags: u16,
    tag: Vec<u8>,
    index: Vec<(u64, u32, u32)>,
    text: Vec<u8>,
    id_index: Vec<(u32, u32)>,
    ids: Vec<u8>,
}

impl Parts {
    /// `aé` and `bé` under two keys, with their ids.
    fn good() -> Self {
        let mut rows: Vec<(LocKey, &str, &str)> = [("t.one", "aé"), ("t.two", "bé")]
            .map(|(id, text)| (LocKey::from_id(id), id, text))
            .to_vec();
        rows.sort();
        let mut out = Self {
            flags: 1,
            tag: b"en".to_vec(),
            index: Vec::new(),
            text: Vec::new(),
            id_index: Vec::new(),
            ids: Vec::new(),
        };
        for (key, id, text) in rows {
            out.index
                .push((key.0, out.text.len() as u32, text.len() as u32));
            out.text.extend(text.as_bytes());
            out.id_index.push((out.ids.len() as u32, id.len() as u32));
            out.ids.extend(id.as_bytes());
        }
        out
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = b"MLOC".to_vec();
        out.extend(1u16.to_le_bytes());
        out.extend(self.flags.to_le_bytes());
        for len in [
            self.index.len(),
            self.tag.len(),
            self.text.len(),
            self.ids.len(),
        ] {
            out.extend((len as u32).to_le_bytes());
        }
        out.extend(&self.tag);
        for (key, offset, len) in &self.index {
            out.extend(key.to_le_bytes());
            out.extend(offset.to_le_bytes());
            out.extend(len.to_le_bytes());
        }
        out.extend(&self.text);
        for (offset, len) in &self.id_index {
            out.extend(offset.to_le_bytes());
            out.extend(len.to_le_bytes());
        }
        out.extend(&self.ids);
        out
    }

    /// The good file with one change, and why it does not read.
    fn why(change: impl FnOnce(&mut Self)) -> String {
        let mut parts = Self::good();
        change(&mut parts);
        why(&parts.bytes())
    }
}

#[test]
fn mloc_round_trips_every_fixture_locale() {
    let args: [(&str, LocArg); 5] = [
        ("count", LocArg::Int(3)),
        ("name", "Ana".into()),
        ("gender", "female".into()),
        ("km", LocArg::Float(1234.56)),
        ("n", LocArg::Int(2)),
    ];
    for locale in ["en", "fr", "ru", "ar", "ja"] {
        let source = fixture(locale);
        for ids in [false, true] {
            let bytes = source.to_mloc(ids).unwrap();
            let read = StringTable::from_mloc(&bytes).unwrap();
            assert_eq!(read.locale, locale);
            assert_eq!(read.len(), source.len());
            assert_eq!(read.to_mloc(ids).unwrap(), bytes);
            let (mut a, mut b) = (Strings::new(), Strings::new());
            let keys: Vec<LocKey> = source.ids().map(LocKey::from_id).collect();
            a.add(source.clone());
            b.add(read);
            for key in keys {
                assert_eq!(a.format(key, &args), b.format(key, &args), "{locale}");
            }
            assert!(b.take_missing().is_empty());
        }
    }
    let empty = StringTable::new("de").to_mloc(true).unwrap();
    assert!(StringTable::from_mloc(&empty).unwrap().is_empty());
    // The tag is written normalised.
    let tagged = StringTable::new("pt_br").to_mloc(false).unwrap();
    assert_eq!(StringTable::from_mloc(&tagged).unwrap().locale, "pt-BR");
}

#[test]
fn mloc_bytes_do_not_depend_on_insert_order() {
    let lines = [("a.a", "One"), ("a.b", "Two"), ("a.c", "Three"), ("d", "")];
    let mut reversed = lines;
    reversed.reverse();
    for ids in [false, true] {
        assert_eq!(
            table("en", &lines).to_mloc(ids).unwrap(),
            table("en", &reversed).to_mloc(ids).unwrap()
        );
    }
}

#[test]
fn mloc_leaves_out_comments_and_ids() {
    let mut full = StringTable::new("en");
    full.insert_entry(
        "secret.place",
        StringEntry {
            text: "Shown".into(),
            comment: "a note".into(),
            max_chars: Some(12),
            context: "a screen".into(),
        },
    )
    .unwrap();
    let bytes = full.to_mloc(false).unwrap();
    assert_eq!(
        bytes,
        table("en", &[("secret.place", "Shown")])
            .to_mloc(false)
            .unwrap()
    );
    let holds = |bytes: &[u8], text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(holds(&bytes, "Shown"));
    for hidden in ["secret.place", "a note", "a screen"] {
        assert!(!holds(&bytes, hidden), "{hidden}");
    }
    let read = StringTable::from_mloc(&bytes).unwrap();
    assert_eq!(read.ids().count(), 0);
    let entry = read.entry(LocKey::from_id("secret.place")).unwrap();
    assert_eq!(*entry, StringEntry::new("Shown"));
    // The ids are gone, so they cannot be asked for again.
    assert!(matches!(read.to_mloc(true), Err(UiError::CookedTable(_))));
}

#[test]
fn mloc_with_ids_names_missing_keys() {
    let en = table("en", &[("shop.title", "Shop"), ("shop.sell", "Sell")]);
    let fr = table("fr", &[("shop.title", "Boutique")]);
    let audit = |ids: bool| {
        let mut strings = Strings::new();
        for t in [&en, &fr] {
            strings.add(StringTable::from_mloc(&t.to_mloc(ids).unwrap()).unwrap());
        }
        strings.audit("fr")
    };
    assert_eq!(audit(true), ["shop.sell"]);
    let key = LocKey::from_id("shop.sell");
    assert_eq!(audit(false), [format!("{:016x}", key.0)]);
    // A key no table knows still draws as its hash.
    let nowhere = LocKey::from_id("shop.nowhere");
    let mut strings = Strings::new();
    strings.add(StringTable::from_mloc(&en.to_mloc(false).unwrap()).unwrap());
    assert_eq!(strings.get(nowhere), format!("⟦{:016x}⟧", nowhere.0));
}

#[test]
fn mloc_rejects_each_malformed_part() {
    let good = Parts::good().bytes();
    let read = StringTable::from_mloc(&good).unwrap();
    assert_eq!(read.to_mloc(true).unwrap(), good);
    assert_eq!(read.get(LocKey::from_id("t.one")), Some("aé"));

    for len in 0..good.len() {
        why(&good[..len]);
    }
    let mut longer = good.clone();
    longer.push(0);
    assert!(why(&longer).contains("after the end"));

    let with = |at: usize, value: &[u8]| {
        let mut bytes = good.clone();
        bytes[at..at + value.len()].copy_from_slice(value);
        why(&bytes)
    };
    assert!(with(0, b"MTCH").contains("not a .mloc"));
    assert!(with(4, &2u16.to_le_bytes()).contains("version 2"));
    assert!(with(4, &0u16.to_le_bytes()).contains("version 0"));
    assert!(with(6, &3u16.to_le_bytes()).contains("flags"));
    // Header lengths the file does not hold, up to the largest.
    for at in [8, 12, 16, 20] {
        for value in [0u32, 1, 1_000_000, 1_000_001, u32::MAX] {
            with(at, &value.to_le_bytes());
        }
    }

    assert!(Parts::why(|p| p.flags = 0).contains("without ids"));
    assert!(Parts::why(|p| p.tag = b"EN".to_vec()).contains("normalised"));
    assert!(Parts::why(|p| p.tag = b"../en".to_vec()).contains("normalised"));
    assert!(Parts::why(|p| p.tag = Vec::new()).contains("normalised"));
    assert!(Parts::why(|p| p.tag = vec![b'a'; 256]).contains("over 255"));
    assert!(Parts::why(|p| p.tag = vec![0xff, 0xff]).contains("UTF-8"));

    assert!(Parts::why(|p| {
        let first = p.index[0].0;
        p.index[0].0 = p.index[1].0;
        p.index[1].0 = first;
        p.id_index.clear();
        p.ids.clear();
        p.flags = 0;
    })
    .contains("ascending"));
    assert!(Parts::why(|p| p.index[1].0 = p.index[0].0).contains("ascending"));
    assert!(Parts::why(|p| p.index[1].1 += 1).contains("offset"));
    assert!(Parts::why(|p| p.index[1].1 = 0).contains("offset"));
    assert!(Parts::why(|p| p.index[1].2 += 1).contains("out of range"));
    assert!(Parts::why(|p| p.index[1].2 -= 2).contains("no string uses"));
    assert!(Parts::why(|p| p.index[1].2 = u32::MAX).contains("over 65536"));
    // The first message ends, and the second starts, inside the first's `é`.
    assert!(Parts::why(|p| {
        p.index[0].2 = 2;
        p.index[1].1 = 2;
        p.index[1].2 = 4;
    })
    .contains("inside a character"));
    assert!(Parts::why(|p| p.text[0] = 0xff).contains("UTF-8"));
    assert!(Parts::why(|p| p.text[0] = b'}').contains("syntax error"));

    assert!(Parts::why(|p| p.id_index[1].0 += 1).contains("offset"));
    assert!(Parts::why(|p| p.id_index[1].1 += 1).contains("out of range"));
    assert!(Parts::why(|p| p.id_index[1].1 -= 1).contains("not that of key"));
    assert!(Parts::why(|p| p.ids[0] = b'x').contains("not that of key"));
    assert!(Parts::why(|p| p.ids[0] = 0xff).contains("UTF-8"));
}

#[test]
fn mloc_refuses_to_write_what_it_could_not_read() {
    let refused = |table: &StringTable| table.to_mloc(false).unwrap_err().to_string();
    assert!(refused(&StringTable::new("not a tag")).contains("not a locale tag"));
    let longest = "x".repeat(64 << 10);
    let mut t = table("en", &[("long", &longest)]);
    let read = StringTable::from_mloc(&t.to_mloc(false).unwrap()).unwrap();
    assert_eq!(read.get(LocKey::from_id("long")), Some(longest.as_str()));
    t.insert("long", format!("{longest}x")).unwrap();
    assert!(refused(&t).contains("long is 65537 bytes"));
    let mut broken = StringTable::new("en");
    broken.read_ron_lenient(r#"{"bad.one": "{"}"#).unwrap();
    assert!(refused(&broken).contains("bad.one"));
}

/// Version 1, byte for byte: a change here is a new version.
#[test]
fn mloc_golden_v1() {
    let table = table("pt_br", &[("g.c", ""), ("g.a", "Olá"), ("g.b", "{$n}")]);
    #[rustfmt::skip]
    let head = [
        b'M', b'L', b'O', b'C', 1, 0, 1, 0,
        3, 0, 0, 0,  5, 0, 0, 0,  8, 0, 0, 0,  9, 0, 0, 0,
        b'p', b't', b'-', b'B', b'R',
        // The keys of g.a, g.b and g.c, each with its message's offset and length.
        0x1b, 0x0f, 0x01, 0xfa, 0x18, 0x6e, 0x1a, 0xd4,  0, 0, 0, 0,  4, 0, 0, 0,
        0xce, 0x10, 0x01, 0xfa, 0x18, 0x6f, 0x1a, 0xd4,  4, 0, 0, 0,  4, 0, 0, 0,
        0x81, 0x12, 0x01, 0xfa, 0x18, 0x70, 0x1a, 0xd4,  8, 0, 0, 0,  0, 0, 0, 0,
        b'O', b'l', 0xc3, 0xa1, b'{', b'$', b'n', b'}',
    ];
    #[rustfmt::skip]
    let ids = [
        0, 0, 0, 0,  3, 0, 0, 0,
        3, 0, 0, 0,  3, 0, 0, 0,
        6, 0, 0, 0,  3, 0, 0, 0,
        b'g', b'.', b'a', b'g', b'.', b'b', b'g', b'.', b'c',
    ];
    assert_eq!(table.to_mloc(true).unwrap(), [&head[..], &ids].concat());
    let mut plain = head;
    plain[6] = 0;
    plain[20] = 0;
    assert_eq!(table.to_mloc(false).unwrap(), plain);
}
