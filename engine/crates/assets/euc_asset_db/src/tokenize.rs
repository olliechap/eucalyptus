//! The asset-aware tokenizer (ADB-11): the words asset names, paths, tags and descriptions are
//! made of, for [`crate::TextIndex`] and the fuzzy name index.

/// Units a number keeps, so `2048px` and `10m` stay one word.
const UNITS: [&str; 20] = [
    "px", "k", "m", "cm", "mm", "km", "s", "ms", "hz", "khz", "b", "kb", "mb", "gb", "g", "kg",
    "deg", "fps", "bit", "db",
];
/// The longest file extension that is one word.
const MAX_EXTENSION: usize = 8;

/// One word of a text, in lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    pub whole: String,
    /// Its runs of letters and of digits (`lod`, `0`), when it has more than one.
    pub parts: Vec<String>,
}

/// The words of `text`, in lower case:
/// - anything that is not a letter or a digit ends a word, and so does a capitalised word:
///   `CraneJib` is `crane`, `jib`, and `HDRSky` is `hdr`, `sky`;
/// - a word of letters and digits is kept whole and followed by its runs: `lod0` is `lod0`,
///   `lod`, `0`;
/// - sizes and numbers with a unit are one word: `2048px`, `4k`, `1024x1024`, `10m`;
/// - a file extension is one word: `.ktx2` is `ktx2`.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for word in indexed_words(text) {
        out.push(word.whole);
        out.extend(word.parts);
    }
    out
}

/// The words of a text to index, with file extensions kept whole.
pub(crate) fn indexed_words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    for item in text.split_whitespace() {
        // A sub-asset's path is `truck.glb#mesh/Body`: the extension is before the `#`.
        let (path, rest) = item.split_once('#').unwrap_or((item, ""));
        match extension(path) {
            Some(ext) => {
                out.extend(plain_words(&path[..path.len() - ext.len()]));
                out.push(Word {
                    whole: ext.to_lowercase(),
                    parts: Vec::new(),
                });
            }
            None => out.extend(plain_words(path)),
        }
        out.extend(plain_words(rest));
    }
    out
}

/// The words of `text` with no extension rule. A query uses it: [`crate::TextIndex`] takes a
/// word's whole or its parts, so `mp3` finds the extension without being told it is one.
pub(crate) fn plain_words(text: &str) -> Vec<Word> {
    let mut out = Vec::new();
    for segment in text.split(|c: char| !c.is_alphanumeric()) {
        let chars: Vec<char> = segment.chars().collect();
        let mut start = 0;
        for at in 1..chars.len() {
            let next_is_lower = chars.get(at + 1).is_some_and(|c| c.is_lowercase());
            if chars[at].is_uppercase() && (chars[at - 1].is_lowercase() || next_is_lower) {
                out.push(word(&chars[start..at]));
                start = at;
            }
        }
        if start < chars.len() {
            out.push(word(&chars[start..]));
        }
    }
    out
}

/// The extension of a file path: what follows the last dot of its last component, when that is
/// 1 to [`MAX_EXTENSION`] ASCII letters and digits of one case, not only digits.
fn extension(path: &str) -> Option<&str> {
    let file = path.rsplit(['/', '\\']).next()?;
    let (stem, ext) = file.rsplit_once('.')?;
    let one_case = ext
        .chars()
        .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        || ext
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    (!stem.is_empty()
        && (1..=MAX_EXTENSION).contains(&ext.len())
        && one_case
        && ext.chars().any(|c| c.is_ascii_alphabetic()))
    .then_some(ext)
}

/// A word from its characters, with its runs of letters and of digits.
fn word(chars: &[char]) -> Word {
    let lower =
        |chars: &[char]| -> String { chars.iter().flat_map(|c| c.to_lowercase()).collect() };
    let mut parts = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let digits = chars[at].is_ascii_digit();
        let end = if digits && is_size(&lower(&chars[at..])) {
            chars.len()
        } else {
            chars[at..]
                .iter()
                .position(|c| c.is_ascii_digit() != digits)
                .map_or(chars.len(), |run| at + run)
        };
        parts.push(lower(&chars[at..end]));
        at = end;
    }
    if parts.len() == 1 {
        parts.clear();
    }
    Word {
        whole: lower(chars),
        parts,
    }
}

/// Whether `text` is a number with a unit, or numbers joined by `x` with or without one.
fn is_size(text: &str) -> bool {
    let mut rest = text;
    let mut numbers = 0;
    loop {
        let after = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if after.len() == rest.len() {
            return false;
        }
        numbers += 1;
        match after.strip_prefix('x') {
            Some(more) => rest = more,
            None => return (after.is_empty() && numbers > 1) || UNITS.contains(&after),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_paths_and_cases() {
        assert_eq!(
            tokenize("art/CraneJib_low.v2.glb"),
            ["art", "crane", "jib", "low", "v2", "v", "2", "glb"]
        );
        assert_eq!(tokenize("  --_ "), [""; 0]);
    }

    #[test]
    fn acronym_runs_split_before_a_capitalised_word() {
        assert_eq!(tokenize("HDRSky"), ["hdr", "sky"]);
        assert_eq!(tokenize("skyHDR"), ["sky", "hdr"]);
        assert_eq!(tokenize("HDR"), ["hdr"]);
        assert_eq!(tokenize("2DMap"), ["2d", "2", "d", "map"]);
    }

    #[test]
    fn letters_and_digits_split_and_keep_the_joined_form() {
        assert_eq!(tokenize("lod0"), ["lod0", "lod", "0"]);
        assert_eq!(tokenize("BoxLOD12"), ["box", "lod12", "lod", "12"]);
        assert_eq!(tokenize("Box01Large"), ["box01", "box", "01", "large"]);
        assert_eq!(tokenize("M4A1"), ["m4a1", "m", "4", "a", "1"]);
    }

    #[test]
    fn sizes_and_units_stay_one_token() {
        for (text, token) in [
            ("2048px", "2048px"),
            ("2048PX", "2048px"),
            ("4k", "4k"),
            ("4K", "4k"),
            ("1024x1024", "1024x1024"),
            ("1024X512", "1024x512"),
            ("10m", "10m"),
        ] {
            assert_eq!(tokenize(text), [token], "{text}");
        }
        assert_eq!(tokenize("4KStone"), ["4k", "stone"]);
        assert_eq!(tokenize("wall_10mTall"), ["wall", "10m", "tall"]);
        assert_eq!(tokenize("wall2048px"), ["wall2048px", "wall", "2048px"]);
        // Not units: a number and letters.
        assert_eq!(tokenize("3zz"), ["3zz", "3", "zz"]);
        assert_eq!(tokenize("12x"), ["12x", "12", "x"]);
        assert_eq!(tokenize("10Metres"), ["10", "metres"]);
    }

    #[test]
    fn a_file_extension_is_one_token() {
        assert_eq!(tokenize("a/box.ktx2"), ["a", "box", "ktx2"]);
        assert_eq!(tokenize("box.lod0.mp3"), ["box", "lod0", "lod", "0", "mp3"]);
        assert_eq!(
            tokenize("BOX.MP3 euc.audio"),
            ["box", "mp3", "euc", "audio"]
        );
        assert_eq!(
            tokenize("box.ktx2#mesh/Lid.lod1"),
            ["box", "ktx2", "mesh", "lid", "lod1", "lod", "1"]
        );
        // Not extensions: a hidden file, digits, and a name after the dot.
        assert_eq!(tokenize(".abc1"), ["abc1", "abc", "1"]);
        assert_eq!(tokenize("Lid.001"), ["lid", "001"]);
        assert_eq!(tokenize("euc.Lid2"), ["euc", "lid2", "lid", "2"]);
    }

    #[test]
    fn other_scripts_and_odd_text_never_panic() {
        assert_eq!(
            tokenize("岩Stein_ÜBERGroß"),
            ["岩", "stein", "über", "groß"]
        );
        assert_eq!(tokenize("x٣y"), ["x٣y"]);
        tokenize("İSTANBUL.İ a.é2 #.# ..#x. 0x0x 99999999999999999999999px");
    }
}
