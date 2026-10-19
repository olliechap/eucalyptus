//! The data pack: the game's content in the engine's formats (PNG images and RON files), made
//! by `pokered-import` from a local pokered clone. The pack is never part of this repository;
//! the game reads it from where the player keeps it.
//!
//! Every type here is plain data, so the importer writes it and the game reads it with serde.

use std::collections::BTreeMap;

use euc_narrative::dialogue::Dialogue;
use serde::{Deserialize, Serialize};

/// The pack format this build writes and reads.
pub const PACK_FORMAT: u32 = 3;

/// `pack.ron`: what made the pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PackInfo {
    pub format: u32,
    /// What the pack was imported from, such as `pret/pokered`.
    pub source: String,
    /// The source's git revision, when the importer could read it.
    pub revision: Option<String>,
    pub maps: usize,
    pub species: usize,
    pub moves: usize,
}

/// Tile flags in the pack's tilesets (`euc_tilemap::TileSet::flags`).
pub mod flags {
    /// A cell whose foot tile has this can be walked on.
    pub const PASSABLE: u32 = 1;
    /// Tall grass: wild encounters.
    pub const GRASS: u32 = 2;
    /// Water.
    pub const WATER: u32 = 4;
    /// A counter: talk across it.
    pub const COUNTER: u32 = 8;
    /// A door: stepping onto a warp here warps at once.
    pub const DOOR: u32 = 16;
    /// A warp tile (stairs, a mat, a hole): stepping onto a warp here warps at once.
    pub const WARP: u32 = 32;
}

/// `tilesets/<name>.ron` holds a `euc_tilemap::TileSet`; this sits beside it as
/// `tilesets/<name>.blocks.ron`, with the rules a map's cells follow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TilesetRules {
    pub name: String,
    /// 4x4-tile blocks (`euc_tilemap::Metatiles`).
    pub blocks: euc_tilemap::Metatiles,
    /// Whether the tileset is drawn outdoors (a map that uses it connects to its neighbours
    /// and has a border).
    pub outdoor: bool,
}

/// One ledge rule: facing `facing`, standing on `standing`, with `ledge` ahead, the player
/// jumps two cells.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgeRule {
    pub facing: String,
    pub standing: u16,
    pub ledge: u16,
}

/// A connection to a neighbouring map.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    /// `north`, `south`, `west` or `east`.
    pub dir: String,
    pub map: String,
    /// Blocks the neighbour is shifted along the shared edge.
    pub offset: i32,
}

/// A warp: stepping onto cell `x`, `y` goes to warp `dest_warp` (1-based) of `dest_map`, or
/// back to the map the player came from when `dest_map` is `LAST_MAP`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warp {
    pub x: i32,
    pub y: i32,
    pub dest_map: String,
    pub dest_warp: u32,
}

/// What a person or sign says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speech {
    /// A text in `text.ron`, by label.
    Text(String),
    /// A scripted text the importer cannot read (`text_asm`), named by its label. The game
    /// supplies behaviour for the ones it knows; for the rest it shows `fallback`, the first
    /// plain text the script prints, when there is one.
    Script {
        label: String,
        fallback: Option<String>,
    },
    /// One of the shared scripts, such as `pokecenter_nurse`.
    Special(String),
    /// A shop clerk, with the items the shop sells.
    Mart(Vec<String>),
    /// Nothing found.
    None,
}

/// A sign or other thing in the background the player reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sign {
    pub x: i32,
    pub y: i32,
    /// The text constant, such as `TEXT_PALLETTOWN_SIGN`.
    pub text_id: String,
    pub speech: Speech,
}

/// A person or thing on the map.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapObject {
    pub x: i32,
    pub y: i32,
    /// The sprite sheet's name in `sprites/`, such as `girl`.
    pub sprite: String,
    /// `STAY` or `WALK`.
    pub movement: String,
    /// For `WALK`: `ANY_DIR`, `UP_DOWN` or `LEFT_RIGHT`. For `STAY`: the facing (`DOWN`,
    /// `UP`, `LEFT`, `RIGHT`) or `NONE`.
    pub range: String,
    pub text_id: String,
    pub speech: Speech,
    /// Further arguments: an item, or a trainer class and level.
    #[serde(default)]
    pub extra: Vec<String>,
    /// The object's constant, such as `PALLETTOWN_OAK`, when it has one.
    #[serde(default)]
    pub name: String,
    /// Hidden when a new game starts; a story event shows it.
    #[serde(default)]
    pub hidden: bool,
    /// For a trainer who fights when talked to (or seen): the map script's trainer header.
    #[serde(default)]
    pub trainer: Option<TrainerHeader>,
}

/// A map's trainer header: the event set once the trainer is beaten, how far they see, and
/// what they say before, at the end of and after the battle (labels in `text.ron`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrainerHeader {
    pub event: String,
    pub sight: u32,
    pub battle_text: Option<String>,
    pub end_text: Option<String>,
    pub after_text: Option<String>,
}

/// One trainer class: its name, picture, prize money and AI, and its parties in order (a map
/// object's `OPP_<CLASS>, <n>` picks party `n`, counting from 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrainerClass {
    /// The constant without `OPP_`, such as `YOUNGSTER`.
    pub id: String,
    pub name: String,
    /// `trainers/<pic>.png`.
    pub pic: String,
    /// Base prize money; the prize is this times the last creature's level, over 100.
    pub money: u32,
    /// The move-choice modifications the AI applies (1, 2 and 3).
    pub move_choices: Vec<u32>,
    /// How many times per creature the class's AI routine may act, and the routine's name
    /// (such as `BrockAI`).
    pub ai_uses: u32,
    pub ai: String,
    /// Each party: level and species of each creature.
    pub parties: Vec<Vec<(u32, String)>>,
}

/// `trainers.ron`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Trainers {
    pub classes: Vec<TrainerClass>,
    /// Gym leaders' signature moves, picked by a script: the party slot (from 1) and the
    /// move that replaces its third move.
    pub lone_moves: Vec<(u32, String)>,
    /// Classes whose fifth creature always gets a move in its third slot.
    pub team_moves: Vec<(String, String)>,
}

/// `dex.ron` entries: what the Pokédex says about a species.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DexEntry {
    pub species: String,
    /// Its kind, such as `SEED` (shown as "SEED POKéMON").
    pub kind: String,
    /// Feet and inches.
    pub height: (u32, u32),
    /// Tenths of a pound.
    pub weight: u32,
    pub text: Dialogue,
}

/// Wild encounters in one place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Encounters {
    /// Out of 256, per step on grass (or water).
    pub rate: u32,
    /// Ten slots of level and species, from most to least likely.
    pub slots: Vec<(u32, String)>,
}

/// `maps/<Name>.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapData {
    /// CamelCase name, such as `PalletTown`.
    pub name: String,
    /// The constant, such as `PALLET_TOWN`.
    pub id: String,
    /// The map's place in the map list, which picks its palette.
    pub index: u32,
    pub tileset: String,
    /// Size in 4x4-tile blocks; cells are half a block.
    pub width: u32,
    pub height: u32,
    pub blocks: Vec<u16>,
    pub border_block: u16,
    pub connections: Vec<Connection>,
    pub warps: Vec<Warp>,
    pub signs: Vec<Sign>,
    pub objects: Vec<MapObject>,
    pub grass: Option<Encounters>,
    pub water: Option<Encounters>,
    /// Things hidden in the background: items, PCs and the like.
    #[serde(default)]
    pub hidden: Vec<HiddenEvent>,
}

/// Something in the background the player finds by pressing A facing it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenEvent {
    pub x: i32,
    pub y: i32,
    /// The routine it runs, such as `HiddenItems`, `OpenPokemonCenterPC` or `OpenRedsPC`.
    pub kind: String,
    /// Its argument: an item for `HiddenItems`, a text label for a printed text.
    pub arg: String,
}

/// `story.ron`: what the story layer needs from the disassembly's tables.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoryData {
    /// Every event flag constant, in bit order.
    pub events: Vec<String>,
    /// Objects a story event shows or hides, by map name and object constant, and whether
    /// each is shown when a new game starts.
    pub toggles: Vec<(String, String, bool)>,
    /// Where a fly (or a blackout) to a town lands: map name and cell.
    pub fly_warps: Vec<(String, i32, i32)>,
}

/// Facts about the map list the game needs: which maps are towns, routes and indoors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapIndex {
    /// Map constants in list order.
    pub order: Vec<String>,
    /// Constant to CamelCase name, for maps that have data.
    pub names: BTreeMap<String, String>,
    pub first_route: u32,
    pub first_indoor: u32,
}

/// `species.ron` entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Species {
    /// The constant, such as `PIDGEY`.
    pub id: String,
    pub name: String,
    pub dex: u32,
    /// HP, attack, defense, speed, special.
    pub base: [u32; 5],
    pub types: [String; 2],
    pub catch_rate: u32,
    pub base_exp: u32,
    pub start_moves: Vec<String>,
    pub growth: String,
    /// Level and move.
    pub learnset: Vec<(u32, String)>,
    /// How it evolves: method (`LEVEL`, `ITEM`, `TRADE`), level or item, and into what.
    pub evolutions: Vec<(String, String, String)>,
    /// `mons/<pic>.png` and `mons/<pic>b.png`.
    pub pic: String,
    /// The palette the battle draws it with, such as `PAL_GREENMON`.
    pub palette: String,
    /// The moves it can learn from machines.
    #[serde(default)]
    pub tmhm: Vec<String>,
}

/// `moves.ron` entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub id: String,
    pub name: String,
    pub effect: String,
    pub power: u32,
    pub kind: String,
    /// Percent.
    pub accuracy: u32,
    pub pp: u32,
}

/// `types.ron`: type names and the matchups that are not neutral, as tenths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeChart {
    /// Constant to shown name.
    pub names: BTreeMap<String, String>,
    /// Types whose moves use special attack and defense.
    pub special: Vec<String>,
    /// Attacker, defender, multiplier in tenths (20, 5 or 0).
    pub matchups: Vec<(String, String, u32)>,
}

/// `font.ron`: which glyph of `gfx/font.png` (16 to a row, 8x8) each character draws.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FontMap {
    pub glyphs: Vec<(char, u32)>,
}

/// `palettes.ron`: the four colours of each palette, lightest first, as 8-bit RGB.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Palettes {
    pub palettes: BTreeMap<String, [[u8; 3]; 4]>,
    /// Palette names in list order, so a town's palette is the first town palette plus the
    /// town's index.
    pub order: Vec<String>,
}

/// `items.ron`: item constants to shown names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Items {
    pub names: BTreeMap<String, String>,
    /// What each item costs in a shop (half of it when sold); 0 for what cannot be sold.
    #[serde(default)]
    pub prices: BTreeMap<String, u32>,
    /// The move each machine (`TM_BIDE`, `HM_CUT`) teaches.
    #[serde(default)]
    pub machines: BTreeMap<String, String>,
}

/// `music.ron`: the sounds the pack has and the song each map plays. Songs are
/// `music/<name>.ron`, sound effects `sfx/<name>.ron` and cries `cries/<species>.ron`, each a
/// `euc_audio::ChipSong`. A pack made before sound was imported has none of these; the game
/// then plays silently.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MusicIndex {
    /// Map name (CamelCase) to song name.
    pub maps: BTreeMap<String, String>,
    pub songs: Vec<String>,
    pub sfx: Vec<String>,
    /// Species constants with a cry.
    pub cries: Vec<String>,
}

/// `text.ron`: every text by label.
pub type TextTable = BTreeMap<String, Dialogue>;

/// Content paths in the pack.
pub mod paths {
    pub const INFO: &str = "pack.ron";
    pub const MAP_INDEX: &str = "maps/index.ron";
    pub const TEXT: &str = "text.ron";
    pub const SPECIES: &str = "species.ron";
    pub const MOVES: &str = "moves.ron";
    pub const TYPES: &str = "types.ron";
    pub const ITEMS: &str = "items.ron";
    pub const FONT_IMAGE: &str = "gfx/font.png";
    pub const FONT_MAP: &str = "font.ron";
    pub const BATTLE_FONT: &str = "gfx/font_battle_extra.png";
    pub const PALETTES: &str = "palettes.ron";
    pub const LEDGES: &str = "ledges.ron";
    pub const PLAYER_BACK: &str = "gfx/player_back.png";
    pub const MUSIC_INDEX: &str = "music.ron";

    pub fn music(name: &str) -> String {
        format!("music/{name}.ron")
    }

    pub fn sfx(name: &str) -> String {
        format!("sfx/{name}.ron")
    }

    /// A species' cry, by its constant.
    pub fn cry(species: &str) -> String {
        format!("cries/{}.ron", species.to_lowercase())
    }

    pub const TRAINERS: &str = "trainers.ron";
    pub const DEX: &str = "dex.ron";
    pub const STORY: &str = "story.ron";
    /// The "!", "?" and happy bubbles over people's heads.
    pub fn emote(name: &str) -> String {
        format!("gfx/emotes/{name}.png")
    }
    /// The player's picture (the intro and the trainer card).
    pub const PLAYER_FRONT: &str = "gfx/player_front.png";
    /// The eight badges, 16 pixels square, in a column.
    pub const BADGES: &str = "gfx/badges.png";
    /// The healing machine's ball, as the centres draw it.
    pub const HEAL_MACHINE: &str = "gfx/heal_machine.png";

    pub fn trainer_pic(pic: &str) -> String {
        format!("trainers/{pic}.png")
    }

    pub fn map(name: &str) -> String {
        format!("maps/{name}.ron")
    }

    pub fn tileset(name: &str) -> String {
        format!("tilesets/{name}.ron")
    }

    pub fn tileset_rules(name: &str) -> String {
        format!("tilesets/{name}.blocks.ron")
    }

    pub fn tileset_image(name: &str) -> String {
        format!("tilesets/{name}.png")
    }

    pub fn sprite(name: &str) -> String {
        format!("sprites/{name}.png")
    }

    pub fn front(pic: &str) -> String {
        format!("mons/{pic}.png")
    }

    pub fn back(pic: &str) -> String {
        format!("mons/{pic}b.png")
    }
}
