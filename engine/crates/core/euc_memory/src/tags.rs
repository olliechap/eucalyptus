//! Memory tags: the engine's fixed tags, and the dynamic tags plugins and games register at
//! startup, each with a name and an optional parent (MEM-13).
//!
//! A tag is one byte. Ids 0 to 63 are the engine's ([`MemTag::FIXED`] uses 0 to 24), and 64 to
//! 255 are dynamic, handed out by [`MemTag::register`] until [`MemorySystem::seal`]. A dynamic
//! tag's name and parent sit in a `OnceLock` per id, so reading them takes no lock and never
//! allocates; registering takes the registry's mutex, which is never held with the budget lock.
//!
//! Names are the tree: a tag with a parent is named `<parent>.<leaf>`, one without has no dot,
//! so `Renderer.Textures` sits under `Renderer` and a report sorted by name reads as the tree.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::{MemTag, MemorySystem};

/// Why [`MemTag::register`] refused a tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagError {
    /// [`MemorySystem::seal`] has run.
    Sealed,
    /// All 192 dynamic tags are taken.
    Full,
    /// Empty, not ASCII letters, digits, `_` and `.`, or not `<parent>.<leaf>` under its parent
    /// (no dot without one).
    BadName(&'static str),
    /// Another tag has this name: a fixed one, or a dynamic one with another parent.
    NameTaken(&'static str),
}

impl std::fmt::Display for TagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sealed => write!(f, "the tag registry is sealed"),
            Self::Full => write!(f, "all 192 dynamic tags are registered"),
            Self::BadName(name) => write!(
                f,
                "{name:?} is not a tag name: letters, digits and _, and <parent>.<leaf> under a parent"
            ),
            Self::NameTaken(name) => write!(f, "a tag named {name:?} already exists"),
        }
    }
}

impl std::error::Error for TagError {}

/// The fixed tags' names and parents, by id.
const FIXED: [(&str, Option<MemTag>); 25] = [
    ("Untagged", None),
    ("Kernel", None),
    ("Ecs", None),
    ("Reflect", None),
    ("Platform", None),
    ("Diagnostics", None),
    ("Editor", None),
    ("Tools", None),
    ("World", None),
    ("Streaming", None),
    ("Assets", None),
    ("Renderer", None),
    ("Renderer.Textures", Some(MemTag::Renderer)),
    ("Renderer.Geometry", Some(MemTag::Renderer)),
    ("GpuStaging", None),
    ("Physics", None),
    ("Animation", None),
    ("Audio", None),
    ("Ai", None),
    ("Network", None),
    ("Gameplay", None),
    ("Script", None),
    ("Ui", None),
    ("World.Terrain", Some(MemTag::World)),
    ("World.Nav", Some(MemTag::World)),
];

#[derive(Clone, Copy)]
struct Dynamic {
    name: &'static str,
    parent: Option<MemTag>,
}

const DYNAMIC_COUNT: usize = 256 - MemTag::FIRST_DYNAMIC as usize;

static DYNAMIC: [OnceLock<Dynamic>; DYNAMIC_COUNT] = [const { OnceLock::new() }; DYNAMIC_COUNT];
/// How many dynamic tags are registered; held while one is.
static REGISTRY: Mutex<usize> = Mutex::new(0);
static SEALED: AtomicBool = AtomicBool::new(false);

#[allow(non_upper_case_globals)]
impl MemTag {
    pub const Untagged: Self = Self(0);
    pub const Kernel: Self = Self(1);
    pub const Ecs: Self = Self(2);
    pub const Reflect: Self = Self(3);
    pub const Platform: Self = Self(4);
    pub const Diagnostics: Self = Self(5);
    pub const Editor: Self = Self(6);
    pub const Tools: Self = Self(7);
    /// World partition's manifest, spatial index and per-cell staging.
    pub const World: Self = Self(8);
    /// Streamed payload bytes: in flight, and resident under the IO residency budget.
    pub const Streaming: Self = Self(9);
    /// Loaded assets outside streaming's residency: the asset database, handles, decoded data.
    pub const Assets: Self = Self(10);
    /// The renderer's CPU-side memory; its children are textures and geometry.
    pub const Renderer: Self = Self(11);
    /// `Renderer.Textures`, under [`MemTag::Renderer`].
    pub const RendererTextures: Self = Self(12);
    /// `Renderer.Geometry`, under [`MemTag::Renderer`].
    pub const RendererGeometry: Self = Self(13);
    /// CPU-visible GPU upload buffers.
    pub const GpuStaging: Self = Self(14);
    pub const Physics: Self = Self(15);
    pub const Animation: Self = Self(16);
    pub const Audio: Self = Self(17);
    pub const Ai: Self = Self(18);
    pub const Network: Self = Self(19);
    pub const Gameplay: Self = Self(20);
    pub const Script: Self = Self(21);
    pub const Ui: Self = Self(22);
    /// `World.Terrain`, under [`MemTag::World`]: terrain's CPU data kept outside cell arenas
    /// (TERR-33). What terrain stages in a cell's arena is charged to the arena's tag and
    /// reported by payload kind; this tag holds the rest, so its budget row reads both.
    pub const WorldTerrain: Self = Self(23);
    /// `World.Nav`, under [`MemTag::World`]: navigation's CPU data kept outside cell arenas
    /// (NAV-20): tiles staged with no arena and every tile's off-mesh links. What navigation
    /// stages in a cell's arena is charged to the arena's tag and reported by payload kind.
    pub const WorldNav: Self = Self(24);

    /// Every fixed tag, by id.
    pub const FIXED: [MemTag; 25] = {
        let mut tags = [MemTag(0); 25];
        let mut id = 0;
        while id < 25 {
            tags[id] = MemTag(id as u8);
            id += 1;
        }
        tags
    };

    /// The first id [`MemTag::register`] hands out; ids below it are the engine's.
    pub const FIRST_DYNAMIC: u8 = 64;

    /// The tag's one-byte id.
    pub const fn id(self) -> u8 {
        self.0
    }

    /// The fixed tag's name, a registered tag's name, or `"Dynamic"` for an id nothing names.
    pub fn name(self) -> &'static str {
        match FIXED.get(usize::from(self.0)) {
            Some((name, _)) => name,
            None => self.dynamic().map_or("Dynamic", |d| d.name),
        }
    }

    /// The tag whose budget also covers this one's, if any.
    pub fn parent(self) -> Option<MemTag> {
        match FIXED.get(usize::from(self.0)) {
            Some((_, parent)) => *parent,
            None => self.dynamic().and_then(|d| d.parent),
        }
    }

    /// The fixed or registered tag with this name.
    pub fn by_name(name: &str) -> Option<MemTag> {
        if let Some(id) = FIXED.iter().position(|(fixed, _)| *fixed == name) {
            return Some(MemTag(id as u8));
        }
        DYNAMIC
            .iter()
            .position(|slot| slot.get().is_some_and(|d| d.name == name))
            .map(|at| MemTag(Self::FIRST_DYNAMIC + at as u8))
    }

    /// A dynamic tag for a plugin or game, named `name` under `parent`, until
    /// [`MemorySystem::seal`]. Registering the same name under the same parent again returns
    /// the tag it already has, so a plugin that reloads keeps its tag.
    pub fn register(name: &'static str, parent: Option<MemTag>) -> Result<MemTag, TagError> {
        let mut count = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
        if SEALED.load(Ordering::Acquire) {
            return Err(TagError::Sealed);
        }
        if let Some(tag) = Self::by_name(name) {
            return if tag.id() >= Self::FIRST_DYNAMIC && tag.parent() == parent {
                Ok(tag)
            } else {
                Err(TagError::NameTaken(name))
            };
        }
        if !valid_name(name, parent) {
            return Err(TagError::BadName(name));
        }
        if *count == DYNAMIC_COUNT {
            return Err(TagError::Full);
        }
        let at = *count;
        // The slot is empty: only this lock's holder fills slots, in order.
        let _ = DYNAMIC[at].set(Dynamic { name, parent });
        *count += 1;
        Ok(MemTag(Self::FIRST_DYNAMIC + at as u8))
    }

    fn dynamic(self) -> Option<Dynamic> {
        let at = usize::from(self.0.checked_sub(Self::FIRST_DYNAMIC)?);
        DYNAMIC[at].get().copied()
    }
}

/// A name of letters, digits and `_` segments joined by dots, which is `<parent>.<leaf>` under
/// a known parent and has no dot without one.
fn valid_name(name: &str, parent: Option<MemTag>) -> bool {
    let leaf = match parent {
        None => name,
        Some(parent) => {
            let known = usize::from(parent.id()) < FIXED.len() || parent.dynamic().is_some();
            if !known {
                return false;
            }
            match name
                .strip_prefix(parent.name())
                .and_then(|rest| rest.strip_prefix('.'))
            {
                Some(leaf) => leaf,
                None => return false,
            }
        }
    };
    !leaf.is_empty() && leaf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl MemorySystem {
    /// Closes the tag registry: [`MemTag::register`] refuses from now on. A game seals once its
    /// plugins have registered, before it loads its budget profile.
    pub fn seal() {
        let _count = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
        SEALED.store(true, Ordering::Release);
    }

    /// Whether [`seal`](Self::seal) has run.
    pub fn is_sealed() -> bool {
        SEALED.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_tags_have_names_parents_and_stable_ids() {
        // Ids 0 to 9 are those MEM-01 and MEM-06 gave; reports and saved gauges use them.
        assert_eq!(MemTag::Untagged.id(), 0);
        assert_eq!(MemTag::Streaming.id(), 9);
        assert_eq!(MemTag::Ui.id(), 22);
        for (id, tag) in MemTag::FIXED.iter().enumerate() {
            assert_eq!(usize::from(tag.id()), id);
            assert_eq!(MemTag::by_name(tag.name()), Some(*tag));
            assert_ne!(tag.name(), "Dynamic");
        }
        assert_eq!(MemTag::RendererTextures.name(), "Renderer.Textures");
        assert_eq!(MemTag::RendererTextures.parent(), Some(MemTag::Renderer));
        assert_eq!(MemTag::RendererGeometry.parent(), Some(MemTag::Renderer));
        assert_eq!(MemTag::WorldTerrain.id(), 23);
        assert_eq!(MemTag::WorldTerrain.name(), "World.Terrain");
        assert_eq!(MemTag::WorldTerrain.parent(), Some(MemTag::World));
        assert_eq!(MemTag::by_name("World.Terrain"), Some(MemTag::WorldTerrain));
        assert_eq!(MemTag::WorldNav.id(), 24);
        assert_eq!(MemTag::WorldNav.name(), "World.Nav");
        assert_eq!(MemTag::WorldNav.parent(), Some(MemTag::World));
        assert_eq!(MemTag::by_name("World.Nav"), Some(MemTag::WorldNav));
        assert_eq!(MemTag::Renderer.parent(), None);
        assert_eq!(MemTag(40).name(), "Dynamic");
        assert_eq!(MemTag(250).parent(), None);
        assert_eq!(MemTag::by_name("Nope"), None);
    }

    // Registration is process-wide and the tests share one registry, so each uses its own
    // names and none seals it (`a_sealed_registry_refuses` runs in its own process).

    #[test]
    fn a_registered_tag_has_its_name_and_parent() {
        let game = MemTag::register("TagTestGame", None).unwrap();
        assert!(game.id() >= MemTag::FIRST_DYNAMIC);
        assert_eq!(game.name(), "TagTestGame");
        assert_eq!(game.parent(), None);
        let inventory = MemTag::register("TagTestGame.Inventory", Some(game)).unwrap();
        assert_eq!(inventory.parent(), Some(game));
        assert_eq!(MemTag::by_name("TagTestGame.Inventory"), Some(inventory));
        let maps = MemTag::register("Renderer.TagTestMaps", Some(MemTag::Renderer)).unwrap();
        assert_eq!(maps.parent(), Some(MemTag::Renderer));
    }

    #[test]
    fn registering_again_returns_the_same_tag() {
        let first = MemTag::register("TagTestAgain", None).unwrap();
        assert_eq!(MemTag::register("TagTestAgain", None), Ok(first));
        assert_eq!(
            MemTag::register("TagTestAgain", Some(MemTag::Audio)),
            Err(TagError::NameTaken("TagTestAgain"))
        );
        assert_eq!(
            MemTag::register("Physics", None),
            Err(TagError::NameTaken("Physics"))
        );
    }

    #[test]
    fn a_child_name_starts_with_its_parent() {
        for (name, parent) in [
            ("", None),
            ("Has.Dot", None),
            ("Spaced name", None),
            ("Audio.Music", Some(MemTag::Physics)),
            ("Audio.", Some(MemTag::Audio)),
            ("Audio.Music.Loops", Some(MemTag::Audio)),
            ("Dynamic.X", Some(MemTag(40))),
            ("Dynamic.X", Some(MemTag(255))),
        ] {
            assert_eq!(
                MemTag::register(name, parent),
                Err(TagError::BadName(name)),
                "{name}"
            );
        }
        assert!(MemTag::register("Audio.TagTestMusic", Some(MemTag::Audio)).is_ok());
    }

    #[test]
    #[cfg_attr(miri, ignore = "spawns a process")]
    fn a_sealed_registry_refuses() {
        // Sealing is for the whole process, so this runs as a child test process.
        if std::env::var_os("EUC_MEMORY_SEAL_CHILD").is_none() {
            let exe = std::env::current_exe().unwrap();
            let status = std::process::Command::new(exe)
                .args(["--exact", "tags::tests::a_sealed_registry_refuses"])
                .env("EUC_MEMORY_SEAL_CHILD", "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let before = MemTag::register("TagTestSealed", None).unwrap();
        assert!(!MemorySystem::is_sealed());
        MemorySystem::seal();
        assert!(MemorySystem::is_sealed());
        assert_eq!(MemTag::register("TagTestLate", None), Err(TagError::Sealed));
        assert_eq!(
            before.name(),
            "TagTestSealed",
            "registered tags keep their names"
        );
    }
}
