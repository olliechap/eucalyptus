//! The data pack, loaded: maps on demand, everything else at start.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use euc_asset_pipeline::Content;
use euc_narrative::dialogue::Dialogue;
use euc_tilemap::{TileLayer, TileSet};
use serde::de::DeserializeOwned;

use crate::pack::{
    paths, DexEntry, FontMap, Items, LedgeRule, MapData, MapIndex, Move, PackInfo, Palettes,
    Species, StoryData, TextTable, TilesetRules, TrainerClass, Trainers, TypeChart, PACK_FORMAT,
};

/// Reads RON from the pack.
pub fn ron<T: DeserializeOwned>(content: &Content, path: &str) -> Result<T, String> {
    let text = content.text(path).map_err(|e| format!("{path}: {e}"))?;
    ron::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

/// A tileset with its blocks.
#[derive(Clone, Debug)]
pub struct Tileset {
    pub set: TileSet,
    pub rules: TilesetRules,
}

/// A map, with its tiles expanded from blocks.
#[derive(Clone, Debug)]
pub struct Map {
    pub data: MapData,
    pub tiles: TileLayer,
}

impl Map {
    /// Width and height in 16-pixel cells.
    pub fn cells(&self) -> (i32, i32) {
        (self.data.width as i32 * 2, self.data.height as i32 * 2)
    }

    /// The tile under a cell's feet: the bottom-left of its four, as the original checks.
    pub fn foot_tile(&self, cell: (i32, i32)) -> Option<u16> {
        self.tiles.get(cell.0 * 2, cell.1 * 2 + 1)
    }
}

/// Everything the game reads from the pack.
pub struct GameData {
    pub content: Content,
    pub info: PackInfo,
    pub index: MapIndex,
    pub texts: TextTable,
    pub species: Vec<Species>,
    pub moves: Vec<Move>,
    pub types: TypeChart,
    pub items: Items,
    pub palettes: Palettes,
    pub ledges: Vec<LedgeRule>,
    pub font: FontMap,
    pub trainers: Trainers,
    pub dex: Vec<DexEntry>,
    /// Event flags, toggled objects and fly spots.
    pub story: StoryData,
    species_by_id: HashMap<String, usize>,
    moves_by_id: HashMap<String, usize>,
    matchups: HashMap<(String, String), u32>,
    tilesets: RefCell<HashMap<String, Rc<Tileset>>>,
    maps: RefCell<HashMap<String, Rc<Map>>>,
}

impl GameData {
    /// Opens the pack in `content`. A pack from another format, or one with files missing,
    /// is an error that says what to do.
    pub fn load(content: Content) -> Result<Self, String> {
        let info: PackInfo = ron(&content, paths::INFO).map_err(|e| {
            format!("{e}\nThis is not a pokered data pack. Make one with pokered-import (see the game's README).")
        })?;
        if info.format != PACK_FORMAT {
            return Err(format!(
                "the data pack is format {}, this build reads {PACK_FORMAT}; make it again with this build's pokered-import",
                info.format
            ));
        }
        let mut data = Self::from_parts(
            ron(&content, paths::SPECIES)?,
            ron(&content, paths::MOVES)?,
            ron(&content, paths::TYPES)?,
            ron(&content, paths::TEXT)?,
        );
        data.info = info;
        data.index = ron(&content, paths::MAP_INDEX)?;
        data.items = ron(&content, paths::ITEMS)?;
        data.palettes = ron(&content, paths::PALETTES)?;
        data.ledges = ron(&content, paths::LEDGES)?;
        data.font = ron(&content, paths::FONT_MAP)?;
        data.trainers = ron(&content, paths::TRAINERS)?;
        data.dex = ron(&content, paths::DEX)?;
        data.story = ron(&content, paths::STORY)?;
        data.content = content;
        Ok(data)
    }

    /// Game data with no pack behind it: the given species, moves, types and texts, and
    /// nothing else. Tests build small fixtures with it.
    pub fn from_parts(
        species: Vec<Species>,
        moves: Vec<Move>,
        types: TypeChart,
        texts: TextTable,
    ) -> Self {
        let species_by_id = species
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id.clone(), i))
            .collect();
        let moves_by_id = moves
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id.clone(), i))
            .collect();
        let matchups = types
            .matchups
            .iter()
            .map(|(a, d, m)| ((a.clone(), d.clone()), *m))
            .collect();
        Self {
            info: PackInfo {
                format: PACK_FORMAT,
                source: String::new(),
                revision: None,
                maps: 0,
                species: species.len(),
                moves: moves.len(),
            },
            index: MapIndex {
                order: Vec::new(),
                names: BTreeMap::new(),
                first_route: 0,
                first_indoor: 0,
            },
            texts,
            items: Items {
                names: BTreeMap::new(),
                prices: BTreeMap::new(),
                machines: BTreeMap::new(),
            },
            palettes: Palettes {
                palettes: BTreeMap::new(),
                order: Vec::new(),
            },
            ledges: Vec::new(),
            font: FontMap { glyphs: Vec::new() },
            trainers: Trainers::default(),
            dex: Vec::new(),
            story: StoryData::default(),
            species,
            moves,
            types,
            species_by_id,
            moves_by_id,
            matchups,
            tilesets: RefCell::new(HashMap::new()),
            maps: RefCell::new(HashMap::new()),
            content: Content::empty(),
        }
    }

    /// A trainer class by constant (`YOUNGSTER`, or `OPP_YOUNGSTER`).
    pub fn trainer_class(&self, id: &str) -> Option<&TrainerClass> {
        let id = id.strip_prefix("OPP_").unwrap_or(id);
        self.trainers.classes.iter().find(|c| c.id == id)
    }

    /// The Pokédex entry of a species.
    pub fn dex_entry(&self, species: &str) -> Option<&DexEntry> {
        self.dex.iter().find(|e| e.species == species)
    }

    /// A move's shown name, or its constant when the pack has no such move.
    pub fn move_name(&self, id: &str) -> String {
        self.move_data(id)
            .map_or_else(|| id.to_string(), |m| m.name.clone())
    }

    /// A species' shown name.
    pub fn species_name(&self, id: &str) -> String {
        self.species(id)
            .map_or_else(|| id.to_string(), |s| s.name.clone())
    }

    /// A text by label, or a stand-in naming it when the pack has none, so a missing text
    /// shows up rather than stopping the game.
    pub fn text(&self, label: &str) -> Dialogue {
        self.texts
            .get(label)
            .cloned()
            .unwrap_or_else(|| Dialogue::line(format!("[{label}]")))
    }

    pub fn species(&self, id: &str) -> Option<&Species> {
        self.species_by_id.get(id).map(|&i| &self.species[i])
    }

    pub fn move_data(&self, id: &str) -> Option<&Move> {
        self.moves_by_id.get(id).map(|&i| &self.moves[i])
    }

    /// The damage multiplier of `attack` against `defend`, in tenths.
    pub fn matchup(&self, attack: &str, defend: &str) -> u32 {
        self.matchups
            .get(&(attack.to_string(), defend.to_string()))
            .copied()
            .unwrap_or(10)
    }

    pub fn is_special(&self, kind: &str) -> bool {
        self.types.special.iter().any(|t| t == kind)
    }

    pub fn item_name(&self, id: &str) -> String {
        self.items
            .names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    /// What an item costs in a shop; 0 when it is not for sale.
    pub fn price(&self, id: &str) -> u32 {
        self.items.prices.get(id).copied().unwrap_or(0)
    }

    /// The move a machine item teaches.
    pub fn machine_move(&self, id: &str) -> Option<&str> {
        self.items.machines.get(id).map(String::as_str)
    }

    /// Where a fly or blackout to a town lands.
    pub fn fly_warp(&self, map: &str) -> Option<(i32, i32)> {
        self.story
            .fly_warps
            .iter()
            .find(|(m, _, _)| m == map)
            .map(|(_, x, y)| (*x, *y))
    }

    pub fn tileset(&self, name: &str) -> Result<Rc<Tileset>, String> {
        if let Some(t) = self.tilesets.borrow().get(name) {
            return Ok(t.clone());
        }
        let set: TileSet = ron(&self.content, &paths::tileset(name))?;
        set.validate().map_err(|e| e.to_string())?;
        let rules: TilesetRules = ron(&self.content, &paths::tileset_rules(name))?;
        let t = Rc::new(Tileset { set, rules });
        self.tilesets
            .borrow_mut()
            .insert(name.to_string(), t.clone());
        Ok(t)
    }

    /// A map by CamelCase name.
    pub fn map(&self, name: &str) -> Result<Rc<Map>, String> {
        if let Some(m) = self.maps.borrow().get(name) {
            return Ok(m.clone());
        }
        let data: MapData = ron(&self.content, &paths::map(name))?;
        let tileset = self.tileset(&data.tileset)?;
        let tiles =
            TileLayer::from_metatiles(&data.blocks, data.width, data.height, &tileset.rules.blocks)
                .map_err(|e| format!("map {name}: {e}"))?;
        let m = Rc::new(Map { data, tiles });
        self.maps.borrow_mut().insert(name.to_string(), m.clone());
        Ok(m)
    }

    /// A map by constant, such as `PALLET_TOWN`.
    pub fn map_by_id(&self, id: &str) -> Result<Rc<Map>, String> {
        let name = self
            .index
            .names
            .get(id)
            .ok_or_else(|| format!("no map {id} in the pack"))?
            .clone();
        self.map(&name)
    }

    /// The palette a map is drawn with: a town's own, the routes' one, and for an indoor map
    /// the palette of the outdoor map the player came from.
    pub fn map_palette(&self, map: &MapData, last_outdoor: u32) -> [[u8; 3]; 4] {
        let index = if map.index >= self.index.first_indoor {
            last_outdoor
        } else {
            map.index
        };
        let name = if index >= self.index.first_route {
            "PAL_ROUTE".to_string()
        } else {
            // Town palettes follow PAL_ROUTE in the list, one per town in map order.
            let base = self
                .palettes
                .order
                .iter()
                .position(|p| p == "PAL_PALLET")
                .unwrap_or(1);
            self.palettes
                .order
                .get(base + index as usize)
                .cloned()
                .unwrap_or_else(|| "PAL_ROUTE".into())
        };
        self.palette(&name)
    }

    pub fn palette(&self, name: &str) -> [[u8; 3]; 4] {
        self.palettes.palettes.get(name).copied().unwrap_or([
            [248, 248, 248],
            [168, 168, 168],
            [88, 88, 88],
            [16, 16, 16],
        ])
    }

    /// Every map's CamelCase name, by constant.
    pub fn map_names(&self) -> &BTreeMap<String, String> {
        &self.index.names
    }
}
