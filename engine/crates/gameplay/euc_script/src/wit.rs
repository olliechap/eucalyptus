//! The names the WIT package, its generator and the WASM host share (SCRIPT-21, SCRIPT-07): the
//! package, the capability groups, and how a Rust path becomes a WIT name. `euc_script_bindgen`
//! writes the package with them and `euc_script_wasm` links a guest's imports by them, so the
//! two cannot disagree about what a function is called or which group guards it.

use std::fmt;

use euc_reflect::{FnInfo, Pass};
use serde::{Deserialize, Serialize};

/// The attr key a function names its capability group with:
/// `#[script_api(call, attr(capability = "ecs-read"))]`.
pub const CAPABILITY_ATTR: &str = "capability";

/// The WIT package's name, before the version.
pub const WIT_PACKAGE: &str = "euc:game";

/// The one function the `mod` world exports: `func(system: u32, tick: u64, dt: f64)`.
pub const RUN_SYSTEM: &str = "run-system";

/// A capability group: one WIT interface, which a host links into a module only when the
/// module's manifest asks for it and its grant allows it. In a file it is its name, `"ecs-read"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "&'static str")]
pub enum CapabilityGroup {
    EcsRead,
    EcsWrite,
    Spawn,
    Events,
    Ui,
    Audio,
    Net,
    Storage,
    Log,
}

impl CapabilityGroup {
    /// Every group, in the module spec's order.
    pub const ALL: [CapabilityGroup; 9] = [
        CapabilityGroup::EcsRead,
        CapabilityGroup::EcsWrite,
        CapabilityGroup::Spawn,
        CapabilityGroup::Events,
        CapabilityGroup::Ui,
        CapabilityGroup::Audio,
        CapabilityGroup::Net,
        CapabilityGroup::Storage,
        CapabilityGroup::Log,
    ];

    /// The group's WIT interface name.
    pub const fn as_str(self) -> &'static str {
        match self {
            CapabilityGroup::EcsRead => "ecs-read",
            CapabilityGroup::EcsWrite => "ecs-write",
            CapabilityGroup::Spawn => "spawn",
            CapabilityGroup::Events => "events",
            CapabilityGroup::Ui => "ui",
            CapabilityGroup::Audio => "audio",
            CapabilityGroup::Net => "net",
            CapabilityGroup::Storage => "storage",
            CapabilityGroup::Log => "log",
        }
    }

    /// The group a name spells, exactly as [`CapabilityGroup::as_str`] writes it.
    pub fn parse(name: &str) -> Option<CapabilityGroup> {
        Self::ALL.into_iter().find(|group| group.as_str() == name)
    }
}

impl fmt::Display for CapabilityGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<CapabilityGroup> for &'static str {
    fn from(group: CapabilityGroup) -> Self {
        group.as_str()
    }
}

impl TryFrom<String> for CapabilityGroup {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        Self::parse(&name).ok_or_else(|| not_a_group(&name))
    }
}

/// The capability groups' names, in the module spec's order: one WIT interface each.
pub const CAPABILITY_GROUPS: [&str; CapabilityGroup::ALL.len()] = {
    let mut names = [""; CapabilityGroup::ALL.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = CapabilityGroup::ALL[i].as_str();
        i += 1;
    }
    names
};

fn groups_list() -> String {
    CAPABILITY_GROUPS
        .iter()
        .map(|group| format!("`{group}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn not_a_group(name: &str) -> String {
    format!(
        "`{name}` is not a capability group: give one of {}",
        groups_list()
    )
}

/// The capability group `info` names, or why no module may call it: it names none, an unknown
/// one, or `ecs-read` while taking a host context as `&mut`, which a reader never needs.
pub fn capability_group(info: &FnInfo) -> Result<CapabilityGroup, String> {
    let group = match info.attr(CAPABILITY_ATTR) {
        None => {
            return Err(format!(
                "it has no capability group: mark it `attr(capability = \"...\")` with one of {}",
                groups_list()
            ))
        }
        Some(None) => {
            return Err(format!(
                "its `capability` attr has no value: give one of {}",
                groups_list()
            ))
        }
        Some(Some(name)) => CapabilityGroup::parse(name).ok_or_else(|| not_a_group(name))?,
    };
    if group == CapabilityGroup::EcsRead
        && let Some(slot) = info.context.iter().find(|slot| slot.pass == Pass::Mut)
    {
        return Err(format!(
            "it is in `ecs-read` but takes its host context `{}` as `&mut`, and a reader takes no `&mut` host context",
            slot.name
        ));
    }
    Ok(group)
}

/// A Rust path or name as a WIT identifier, without the `%` a keyword is written with.
///
/// Each `::` and `_` separates words, as does each camel-case boundary (`WorldClock` is
/// `world-clock`, `HTTPServer` `http-server`); words are lower case. A word that starts with a
/// digit joins the word before it (`foo_2d` is `foo2d`), since a WIT word cannot start with one.
/// A leading `r#` on a segment is dropped. `None` when the text holds a character other than an
/// ASCII letter, digit, `_` or `:`, has no word, or starts with a digit.
pub fn wit_name(rust: &str) -> Option<String> {
    let mut words: Vec<String> = Vec::new();
    for segment in rust.split("::") {
        let segment = segment.strip_prefix("r#").unwrap_or(segment);
        for part in segment.split('_') {
            if !part.chars().all(|ch| ch.is_ascii_alphanumeric()) {
                return None;
            }
            for word in camel_words(part) {
                let word = word.to_ascii_lowercase();
                if word.starts_with(|ch: char| ch.is_ascii_digit()) {
                    words.last_mut()?.push_str(&word);
                } else {
                    words.push(word);
                }
            }
        }
    }
    if words.is_empty() {
        None
    } else {
        Some(words.join("-"))
    }
}

/// The camel-case words of `part` (ASCII letters and digits only): a boundary before an upper
/// case letter after a lower case letter or digit, and before the last of a run of upper case
/// letters followed by a lower case one.
fn camel_words(part: &str) -> Vec<&str> {
    let bytes = part.as_bytes();
    let mut words = Vec::new();
    let mut start = 0;
    for i in 1..bytes.len() {
        let (prev, cur) = (bytes[i - 1], bytes[i]);
        let next_lower = bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
        let boundary = cur.is_ascii_uppercase()
            && (prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower));
        if boundary {
            words.push(&part[start..i]);
            start = i;
        }
    }
    if start < bytes.len() {
        words.push(&part[start..]);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_round_trip_by_name() {
        for group in CapabilityGroup::ALL {
            assert_eq!(CapabilityGroup::parse(group.as_str()), Some(group));
        }
        assert_eq!(CapabilityGroup::parse("Ecs-Read"), None);
        assert_eq!(CapabilityGroup::parse("all"), None);
        let err = CapabilityGroup::try_from("wasi".to_string()).unwrap_err();
        assert!(err.contains("`wasi` is not a capability group"), "{err}");
    }

    #[test]
    fn paths_become_kebab_case() {
        assert_eq!(
            wit_name("euc_weather::wind::velocity").as_deref(),
            Some("euc-weather-wind-velocity")
        );
        assert_eq!(
            wit_name("euc_weather::clock::WorldClock").as_deref(),
            Some("euc-weather-clock-world-clock")
        );
        assert_eq!(wit_name("euc_math::Vec3").as_deref(), Some("euc-math-vec3"));
        assert_eq!(wit_name("HTTPServer").as_deref(), Some("http-server"));
        assert_eq!(wit_name("altitude_m").as_deref(), Some("altitude-m"));
        assert_eq!(wit_name("r#type").as_deref(), Some("type"));
    }

    #[test]
    fn a_word_starting_with_a_digit_joins_the_one_before() {
        assert_eq!(wit_name("foo_2d").as_deref(), Some("foo2d"));
        assert_eq!(wit_name("Vec3A").as_deref(), Some("vec3-a"));
        assert_eq!(wit_name("2d"), None);
        assert_eq!(wit_name("0"), None);
    }

    #[test]
    fn empty_words_and_other_characters_have_no_name() {
        assert_eq!(wit_name("_leading").as_deref(), Some("leading"));
        assert_eq!(wit_name("a__b").as_deref(), Some("a-b"));
        assert_eq!(wit_name("_"), None);
        assert_eq!(wit_name(""), None);
        assert_eq!(wit_name("Vec<u8>"), None);
        assert_eq!(wit_name("é"), None);
    }
}
