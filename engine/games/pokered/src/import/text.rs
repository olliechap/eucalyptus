//! Text: the character map, and text macros turned into `euc_narrative` dialogue.
//!
//! A character the font draws as one tile but writes with several letters (`'s`, `<PK>`) gets
//! a private-use character, U+E000 plus its tile number, so the game's bitmap font has one
//! character per glyph. Names the game fills in become `{PLAYER}`, `{RIVAL}` and the like.

use std::collections::HashMap;

use euc_narrative::dialogue::{Break, Dialogue, DialogueLine, End};

use super::asm::{number, unquote, Line};

/// The first private-use character; glyph `n` written with several letters is this plus `n`.
pub const PRIVATE_BASE: u32 = 0xE000;
/// Tiles below this are control codes, not glyphs.
pub const FIRST_GLYPH: u32 = 0x60;

/// The character map.
#[derive(Clone, Debug, Default)]
pub struct Charset {
    /// Every mapping, longest first, so the longest match wins as the assembler's does.
    tokens: Vec<(String, u32)>,
    by_first: HashMap<char, Vec<usize>>,
}

impl Charset {
    /// From `charmap "X", $NN` lines. The first mapping of a string wins.
    pub fn from_lines(lines: &[Line]) -> Self {
        let mut seen = HashMap::new();
        let mut tokens = Vec::new();
        for line in lines.iter().filter(|l| l.op == "charmap") {
            let token = unquote(line.arg(0)).to_string();
            let Some(code) = number(line.arg(1)) else {
                continue;
            };
            if token.is_empty() || seen.contains_key(&token) {
                continue;
            }
            seen.insert(token.clone(), code as u32);
            tokens.push((token, code as u32));
        }
        tokens.sort_by_key(|t| std::cmp::Reverse(t.0.chars().count()));
        let mut by_first: HashMap<char, Vec<usize>> = HashMap::new();
        for (i, (t, _)) in tokens.iter().enumerate() {
            if let Some(c) = t.chars().next() {
                by_first.entry(c).or_default().push(i);
            }
        }
        Self { tokens, by_first }
    }

    fn code(&self, token: &str) -> Option<u32> {
        self.tokens
            .iter()
            .find(|(t, _)| t == token)
            .map(|(_, c)| *c)
    }

    /// The character a glyph is written with in the pack.
    fn glyph_char(token: &str, code: u32) -> Option<char> {
        let mut chars = token.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => char::from_u32(PRIVATE_BASE + code),
        }
    }

    /// Which glyph each pack character draws, for the font.
    pub fn font_map(&self) -> Vec<(char, u32)> {
        let mut out: Vec<(char, u32)> = Vec::new();
        for (token, code) in &self.tokens {
            if *code < FIRST_GLYPH {
                continue;
            }
            if let Some(c) = Self::glyph_char(token, *code) {
                if !out.iter().any(|(o, _)| *o == c) {
                    out.push((c, *code));
                }
            }
        }
        out.sort_by_key(|(_, code)| *code);
        out
    }

    /// The pack string for a source string: glyphs as pack characters, names in braces, and
    /// nothing after a `@` terminator.
    pub fn encode(&self, src: &str) -> String {
        let chars: Vec<char> = src.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let found = self.by_first.get(&chars[i]).and_then(|cands| {
                cands.iter().find_map(|&k| {
                    let (token, code) = &self.tokens[k];
                    let n = token.chars().count();
                    (i + n <= chars.len() && chars[i..i + n].iter().copied().eq(token.chars()))
                        .then_some((token.as_str(), *code, n))
                })
            });
            let Some((token, code, n)) = found else {
                out.push(chars[i]);
                i += 1;
                continue;
            };
            i += n;
            if token == "@" {
                break;
            }
            if code >= FIRST_GLYPH {
                if let Some(c) = Self::glyph_char(token, code) {
                    out.push(c);
                }
                continue;
            }
            match token {
                "<PLAYER>" => out.push_str("{PLAYER}"),
                "<RIVAL>" => out.push_str("{RIVAL}"),
                "<TARGET>" => out.push_str("{TARGET}"),
                "<USER>" => out.push_str("{USER}"),
                "#" => out.push_str(&self.encode("POKé")),
                "<PKMN>" => out.push_str(&self.encode("<PK><MN>")),
                "<PC>" => out.push_str("PC"),
                "<TM>" => out.push_str("TM"),
                "<TRAINER>" => out.push_str("TRAINER"),
                "<ROCKET>" => out.push_str("ROCKET"),
                t if t.starts_with('<') && t.chars().filter(|c| *c == '…').count() >= 2 => {
                    out.push_str(&self.encode("……"))
                }
                _ => {}
            }
        }
        out
    }

    /// Whether `token` is in the map, for tests and checks.
    pub fn has(&self, token: &str) -> bool {
        self.code(token).is_some()
    }
}

/// What a text label holds.
#[derive(Clone, Debug, PartialEq)]
pub enum TextBody {
    /// Text, and texts in other labels to append after it, in order. Each part is either
    /// inline dialogue or a label to look up.
    Parts(Vec<Part>),
    /// Code runs here (`text_asm`): the importer cannot follow it.
    Asm,
    /// A shared script macro, such as `pokecenter_nurse`.
    Special(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Inline(Dialogue),
    Far(String),
}

/// Reads the text commands in `body`.
pub fn convert(body: &[Line], cs: &Charset) -> TextBody {
    let mut parts: Vec<Part> = Vec::new();
    let mut cur = Dialogue::default();
    // Whether the next `text` continues the line a value was just written into.
    let mut open = false;
    // Whether the box was ended (`done`, `prompt`) so the next text starts a page.
    let mut ended = false;
    let mut force_page = false;
    let flush = |parts: &mut Vec<Part>, cur: &mut Dialogue| {
        if !cur.lines.is_empty() {
            parts.push(Part::Inline(std::mem::take(cur)));
        }
    };
    let push_line = |cur: &mut Dialogue, brk: Break, text: String| {
        cur.lines.push(DialogueLine { brk, text });
    };
    for line in body {
        let words = || {
            line.args
                .iter()
                .map(|a| cs.encode(unquote(a)))
                .collect::<String>()
        };
        match line.op.as_str() {
            "text_asm" => return TextBody::Asm,
            op if op.starts_with("script_") => {
                return TextBody::Special(op.trim_start_matches("script_").to_string())
            }
            "text_far" => {
                flush(&mut parts, &mut cur);
                parts.push(Part::Far(line.arg(0).to_string()));
                open = false;
            }
            "text" => {
                let text = words();
                if open {
                    if let Some(last) = cur.lines.last_mut() {
                        last.text.push_str(&text);
                    } else {
                        push_line(&mut cur, Break::Next, text);
                    }
                } else {
                    let brk = if ended || force_page {
                        Break::Page
                    } else {
                        Break::Next
                    };
                    push_line(&mut cur, brk, text);
                }
                open = false;
                ended = false;
                force_page = false;
            }
            "line" | "next" => {
                push_line(&mut cur, Break::Next, words());
                open = false;
            }
            "cont" => {
                push_line(&mut cur, Break::Scroll, words());
                open = false;
            }
            "para" | "page" => {
                push_line(&mut cur, Break::Page, words());
                open = false;
            }
            "text_start" => open = true,
            "text_ram" => {
                let name = match line.arg(0) {
                    "wPlayerName" => "{PLAYER}".to_string(),
                    "wRivalName" => "{RIVAL}".to_string(),
                    "wStringBuffer" | "wcd6d" | "wNameBuffer" => "{STRING}".to_string(),
                    other => format!("{{{other}}}"),
                };
                append(&mut cur, &name);
                open = true;
            }
            "text_decimal" | "text_bcd" => {
                append(&mut cur, "{NUM}");
                open = true;
            }
            "text_promptbutton" | "text_waitbutton" => force_page = true,
            "done" | "prompt" => {
                cur.end = End::Wait;
                ended = true;
                open = false;
            }
            "text_end" | "dex" => break,
            _ => {}
        }
    }
    flush(&mut parts, &mut cur);
    TextBody::Parts(parts)
}

fn append(cur: &mut Dialogue, text: &str) {
    match cur.lines.last_mut() {
        Some(last) => last.text.push_str(text),
        None => cur.lines.push(DialogueLine {
            brk: Break::Next,
            text: text.to_string(),
        }),
    }
}

/// Whether a label's body is text (its first command is a text command).
pub fn is_text(body: &[Line]) -> bool {
    body.iter().find(|l| !l.op.is_empty()).is_some_and(|l| {
        matches!(
            l.op.as_str(),
            "text" | "text_far" | "text_ram" | "text_start"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::asm::parse;
    use super::*;

    fn charset() -> Charset {
        Charset::from_lines(&parse(
            "\tcharmap \"@\", $50\n\tcharmap \"<PLAYER>\", $52\n\tcharmap \"#\", $54\n\
             \tcharmap \"<PK>\", $e1\n\tcharmap \"<MN>\", $e2\n\tcharmap \"<PKMN>\", $4a\n\
             \tcharmap \"'s\", $bd\n\tcharmap \"'\", $e0\n\tcharmap \"s\", $b2\n\
             \tcharmap \"P\", $8f\n\tcharmap \"O\", $8e\n\tcharmap \"K\", $8a\n\tcharmap \"é\", $ba\n\
             \tcharmap \" \", $7f\n",
        ))
    }

    #[test]
    fn the_longest_mapping_wins_and_names_go_in_braces() {
        let cs = charset();
        let s = cs.encode("<PLAYER>'s #@ignored");
        let pk = char::from_u32(PRIVATE_BASE + 0xbd).unwrap();
        assert_eq!(s, format!("{{PLAYER}}{pk} POKé"));
        assert_eq!(cs.encode("<PKMN>").chars().count(), 2);
        let map = cs.font_map();
        assert!(map.contains(&('s', 0xb2)));
        assert!(map.contains(&(pk, 0xbd)));
        assert!(!map.iter().any(|(_, c)| *c < FIRST_GLYPH));
    }

    #[test]
    fn text_macros_become_dialogue_lines_and_breaks() {
        let cs = charset();
        let body = parse(
            "\ttext \"OK\"\n\tline \"KO\"\n\tcont \"P\"\n\tpara \"O\"\n\ttext_ram wPlayerName\n\
             \ttext \"s\"\n\tdone\n",
        );
        let TextBody::Parts(parts) = convert(&body, &cs) else {
            panic!()
        };
        let Part::Inline(d) = &parts[0] else { panic!() };
        let brks: Vec<Break> = d.lines.iter().map(|l| l.brk).collect();
        assert_eq!(brks, [Break::Next, Break::Next, Break::Scroll, Break::Page]);
        assert_eq!(d.lines[3].text, "O{PLAYER}s");
        let far = parse("\ttext_far _Hello\n\ttext_end\n");
        assert_eq!(
            convert(&far, &cs),
            TextBody::Parts(vec![Part::Far("_Hello".into())])
        );
        assert_eq!(convert(&parse("\ttext_asm\n"), &cs), TextBody::Asm);
        assert_eq!(
            convert(&parse("\tscript_pokecenter_nurse\n"), &cs),
            TextBody::Special("pokecenter_nurse".into())
        );
        assert!(is_text(&far));
    }
}
