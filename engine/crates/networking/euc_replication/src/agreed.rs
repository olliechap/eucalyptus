//! Settings that a client and its server must have the same, told in the `Hello` (NETC-59).
//!
//! The schema hashes say that both ends read the same messages. They do not say that both work out the same tick from them, and
//! a client that predicts with another setting than the server's is put right for ever. So what decides a tick goes
//! along by name and value, and an end that finds another value refuses the other, naming it.

use euc_ecs::World;

use crate::{ReplicationError, WIRE_VERSION};

/// The most settings a `Hello` carries.
pub const MAX_AGREED_SETTINGS: usize = 16;
/// The longest name or value of one, in bytes.
pub const MAX_AGREED_BYTES: usize = 48;

/// A setting that both ends must have the same, such as `physics.backend` and `engine`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AgreedSetting {
    pub name: String,
    /// As it is told to a person. Two are the same when their texts are.
    pub value: String,
}

/// Two ends that have a setting differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingMismatch {
    pub name: String,
    pub local: String,
    pub remote: String,
}

/// Adds the settings that a world has.
pub type AgreedSource = fn(&World, &mut Vec<AgreedSetting>);

/// A resource: where the settings come from that this end's `Hello` tells and that the other's is held against. They are read
/// when a `Hello` goes out or comes in. Netcode adds what decides a physics tick; a game may add its own. A setting that only one
/// end tells of is not compared.
///
/// Every peer reads them as they are, so nothing secret belongs here. A client can tell what is not so: this is against
/// mistakes and not against cheats.
#[derive(Debug, Default)]
pub struct AgreedSettings {
    /// The first count for most: where two tell of one name, and where there are more settings than fit.
    sources: Vec<AgreedSource>,
}

impl euc_ecs::Resource for AgreedSettings {}

impl AgreedSettings {
    /// Adds a game's `source` to the world's, once.
    pub fn add_to(world: &mut World, source: AgreedSource) {
        if let Some(sources) = Self::without(world, source) {
            sources.push(source);
        }
    }

    /// Adds `source` before all that are there: for the engine's own settings, which a game's must not crowd out.
    pub fn add_first_to(world: &mut World, source: AgreedSource) {
        if let Some(sources) = Self::without(world, source) {
            sources.insert(0, source);
        }
    }

    /// The world's sources, unless `source` is one of them.
    fn without(world: &mut World, source: AgreedSource) -> Option<&mut Vec<AgreedSource>> {
        if world.resource::<Self>().is_none() {
            world.insert_resource(Self::default());
        }
        let sources = &mut world.resource_mut::<Self>()?.sources;
        let is_there = sources.iter().any(|s| std::ptr::fn_addr_eq(*s, source));
        (!is_there).then_some(sources)
    }

    /// The settings of `world` in order of their names, the first of each name. What does not fit in a `Hello` is left out with
    /// a warning.
    pub(crate) fn of(world: &World) -> Vec<AgreedSetting> {
        let mut told = Vec::new();
        for source in world.resource::<Self>().iter().flat_map(|s| &s.sources) {
            source(world, &mut told);
        }
        let mut all: Vec<AgreedSetting> = Vec::new();
        for setting in told {
            if !is_text(setting.name.as_bytes()) || !is_text(setting.value.as_bytes()) {
                tracing::warn!(
                    name = setting.name,
                    "a setting that does not fit in a `Hello`"
                );
                continue;
            }
            if all.iter().any(|s| s.name == setting.name) {
                continue;
            }
            if all.len() == MAX_AGREED_SETTINGS {
                tracing::warn!(
                    name = setting.name,
                    "left out: more settings than fit in a `Hello`"
                );
                continue;
            }
            all.push(setting);
        }
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }
}

/// 1 to [`MAX_AGREED_BYTES`] printable ASCII bytes, for they come from outside and are logged.
fn is_text(bytes: &[u8]) -> bool {
    (1..=MAX_AGREED_BYTES).contains(&bytes.len()) && bytes.iter().all(|b| (b' '..=b'~').contains(b))
}

/// The first setting that `remote` has otherwise.
pub(crate) fn check(
    local: &[AgreedSetting],
    remote: &[AgreedSetting],
) -> Result<(), SettingMismatch> {
    for own in local {
        if let Some(other) = remote.iter().find(|o| o.name == own.name)
            && other.value != own.value
        {
            return Err(SettingMismatch {
                name: own.name.clone(),
                local: own.value.clone(),
                remote: other.value.clone(),
            });
        }
    }
    Ok(())
}

/// A count, then for each the length and the bytes of its name and of its value.
pub(crate) fn encode(all: &[AgreedSetting], out: &mut Vec<u8>) {
    out.push(all.len() as u8);
    for text in all.iter().flat_map(|s| [&s.name, &s.value]) {
        out.push(text.len() as u8);
        out.extend_from_slice(text.as_bytes());
    }
}

/// Refuses more than fit, what is no printable text, names out of order, and what is left over.
pub(crate) fn decode(bytes: &[u8]) -> Result<Vec<AgreedSetting>, ReplicationError> {
    let bad = || crate::wire::protocol("a `Hello` with malformed settings");
    let (count, mut rest) = bytes.split_first().ok_or_else(bad)?;
    let count = usize::from(*count);
    if count > MAX_AGREED_SETTINGS {
        return Err(bad());
    }
    let mut text = || {
        let (len, more) = rest.split_first().ok_or_else(bad)?;
        let (text, more) = more.split_at_checked(usize::from(*len)).ok_or_else(bad)?;
        rest = more;
        match std::str::from_utf8(text) {
            Ok(s) if is_text(text) => Ok(s.to_owned()),
            _ => Err(bad()),
        }
    };
    let mut all: Vec<AgreedSetting> = Vec::with_capacity(count);
    for _ in 0..count {
        let (name, value) = (text()?, text()?);
        if all.last().is_some_and(|last| last.name >= name) {
            return Err(bad());
        }
        all.push(AgreedSetting { name, value });
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(all)
}

const _: () = assert!(WIRE_VERSION >= 8 && MAX_AGREED_SETTINGS < 256 && MAX_AGREED_BYTES < 256);

#[cfg(test)]
mod tests {
    use super::*;
    use euc_ecs::WorldDesc;

    fn setting(name: &str, value: &str) -> AgreedSetting {
        AgreedSetting {
            name: name.into(),
            value: value.into(),
        }
    }

    #[test]
    fn settings_go_there_and_back_and_bad_ones_are_refused() {
        let all = vec![setting("a", "1"), setting("b.c", "0.0 -9.81 0.0")];
        let mut bytes = Vec::new();
        encode(&all, &mut bytes);
        assert_eq!(decode(&bytes).unwrap(), all);
        assert_eq!(decode(&[0]).unwrap(), []);
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err(), "cut at {end}");
        }
        let bad: [&[u8]; 9] = [
            // Something after them, and more of them than there may be.
            &[0, 0],
            &[17],
            // No name, no value, a line's end, and what is no ASCII.
            &[1, 0, 1, b'1'],
            &[1, 1, b'a', 0],
            &[1, 1, b'a', 1, b'\n'],
            &[1, 1, b'a', 2, 0xc3, 0xa9],
            // The same name twice, and out of order.
            &[2, 1, b'a', 1, b'1', 1, b'a', 1, b'1'],
            &[2, 1, b'b', 1, b'1', 1, b'a', 1, b'1'],
            // Longer than it is.
            &[1, 1, b'a', 200, b'1'],
        ];
        for bytes in bad {
            assert!(decode(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn a_world_tells_each_setting_once_in_order() {
        fn some(_: &World, out: &mut Vec<AgreedSetting>) {
            out.push(setting("b", "1"));
            out.push(setting("a", "1"));
            out.push(setting("", "1"));
            out.push(setting("long", &"x".repeat(MAX_AGREED_BYTES + 1)));
        }
        fn more(_: &World, out: &mut Vec<AgreedSetting>) {
            out.push(setting("b", "2"));
            out.extend((0..20).map(|i| setting(&format!("c{i:02}"), "1")));
        }
        let mut world = World::new(WorldDesc::default());
        assert_eq!(AgreedSettings::of(&world), []);
        AgreedSettings::add_to(&mut world, some);
        AgreedSettings::add_to(&mut world, some);
        assert_eq!(
            AgreedSettings::of(&world),
            [setting("a", "1"), setting("b", "1")]
        );
        AgreedSettings::add_to(&mut world, more);
        let all = AgreedSettings::of(&world);
        assert_eq!(all.len(), MAX_AGREED_SETTINGS);
        assert_eq!(all[1], setting("b", "1"));
    }

    #[test]
    fn a_game_does_not_crowd_the_engines_settings_out() {
        fn game(_: &World, out: &mut Vec<AgreedSetting>) {
            out.extend((0..MAX_AGREED_SETTINGS).map(|i| setting(&format!("a{i:02}"), "1")));
            out.push(setting("physics.backend", "mine"));
        }
        fn engine(_: &World, out: &mut Vec<AgreedSetting>) {
            out.push(setting("physics.backend", "engine"));
        }
        let mut world = World::new(WorldDesc::default());
        AgreedSettings::add_to(&mut world, game);
        AgreedSettings::add_first_to(&mut world, engine);
        AgreedSettings::add_first_to(&mut world, engine);
        let all = AgreedSettings::of(&world);
        assert_eq!(all.len(), MAX_AGREED_SETTINGS);
        assert_eq!(all.last(), Some(&setting("physics.backend", "engine")));
        assert!(check(&all, &[setting("physics.backend", "rapier")]).is_err());
    }

    #[test]
    fn only_what_both_tell_is_compared() {
        let own = [setting("a", "1"), setting("b", "1")];
        assert_eq!(check(&own, &[]), Ok(()));
        assert_eq!(check(&own, &[setting("b", "1"), setting("z", "9")]), Ok(()));
        let differs = check(&own, &[setting("b", "2")]).unwrap_err();
        assert_eq!(
            (&*differs.name, &*differs.local, &*differs.remote),
            ("b", "1", "2")
        );
    }
}
