//! `pokered-import`: makes the data pack from a local clone of the pret/pokered disassembly.
//!
//! It reads the disassembly's data tables (maps, tilesets, text, species, moves) and its PNG
//! graphics, and writes them in the engine's formats: PNG images, `euc_tilemap` tilesets, and
//! RON files of the types in [`crate::pack`]. Nothing it reads or writes is part of this
//! repository; the player runs it on their own clone and keeps the pack outside the repo.

pub mod asm;
mod audio;
pub mod text;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use euc_asset_pipeline::{decode_png, encode_png};
use euc_narrative::dialogue::Dialogue;
use euc_tilemap::{Metatiles, TileAnimation, TileSet};
use serde::Serialize;

use crate::pack::{
    self, flags, paths, Connection, DexEntry, Encounters, FontMap, HiddenEvent, Items, LedgeRule,
    MapData, MapIndex, MapObject, Move, PackInfo, Palettes, Sign, Species, Speech, StoryData,
    TextTable, TilesetRules, TrainerClass, TrainerHeader, Trainers, TypeChart, Warp,
};
use asm::{consts, label_bodies, local_body, number, parse, unquote, Line};
use text::{convert, is_text, Charset, Part, TextBody};

/// What an import made, and what it could not read.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub maps: usize,
    pub tilesets: usize,
    pub texts: usize,
    pub species: usize,
    pub moves: usize,
    pub sprites: usize,
    /// Songs, sound effects and cries.
    pub sounds: usize,
    pub trainers: usize,
    pub dex: usize,
    pub files: usize,
    pub warnings: Vec<String>,
}

/// The disassembly on disk.
struct Source {
    root: PathBuf,
}

impl Source {
    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn read(&self, rel: &str) -> Result<String, String> {
        fs::read_to_string(self.path(rel)).map_err(|e| format!("{rel}: {e}"))
    }

    fn lines(&self, rel: &str) -> Result<Vec<Line>, String> {
        Ok(parse(&self.read(rel)?))
    }

    /// Every `.asm` file under `dir`, recursively.
    fn asm_files(&self, dir: &str) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![self.path(dir)];
        while let Some(d) = stack.pop() {
            let Ok(entries) = fs::read_dir(&d) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|e| e == "asm") {
                    out.push(p);
                }
            }
        }
        out.sort();
        out
    }

    /// Label bodies across every `.asm` file under each of `dirs`.
    fn labels(&self, dirs: &[&str]) -> HashMap<String, Vec<Line>> {
        let mut out = HashMap::new();
        for dir in dirs {
            for file in self.asm_files(dir) {
                if let Ok(src) = fs::read_to_string(&file) {
                    out.extend(label_bodies(&parse(&src)));
                }
            }
        }
        out
    }

    fn png(&self, rel: &str) -> Result<Image, String> {
        let bytes = fs::read(self.path(rel)).map_err(|e| format!("{rel}: {e}"))?;
        let img = decode_png(&bytes).map_err(|e| format!("{rel}: {e}"))?;
        Ok(Image {
            width: img.width,
            height: img.height,
            rgba: img.rgba,
        })
    }

    /// The git revision of the clone, when it can be read.
    fn revision(&self) -> Option<String> {
        let head = fs::read_to_string(self.path(".git/HEAD")).ok()?;
        let head = head.trim();
        match head.strip_prefix("ref: ") {
            Some(r) => fs::read_to_string(self.path(&format!(".git/{r}")))
                .ok()
                .map(|s| s.trim().to_string())
                .or_else(|| {
                    let packed = fs::read_to_string(self.path(".git/packed-refs")).ok()?;
                    packed
                        .lines()
                        .find(|l| l.ends_with(r))
                        .and_then(|l| l.split_whitespace().next())
                        .map(str::to_string)
                }),
            None => Some(head.to_string()),
        }
    }
}

/// An RGBA8 image.
#[derive(Clone, Debug)]
struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Image {
    fn blank(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![255; (width * height * 4) as usize],
        }
    }

    /// Copies `src` with its top-left corner at `x`, `y`.
    fn blit(&mut self, src: &Image, x: u32, y: u32) {
        for sy in 0..src.height {
            for sx in 0..src.width {
                let (dx, dy) = (x + sx, y + sy);
                if dx >= self.width || dy >= self.height {
                    continue;
                }
                let s = ((sy * src.width + sx) * 4) as usize;
                let d = ((dy * self.width + dx) * 4) as usize;
                self.rgba[d..d + 4].copy_from_slice(&src.rgba[s..s + 4]);
            }
        }
    }

    /// The 8x8 tile `index`, tiles counted row by row.
    fn tile(&self, index: u32) -> Image {
        let cols = self.width / 8;
        let (tx, ty) = ((index % cols) * 8, (index / cols) * 8);
        let mut out = Image::blank(8, 8);
        for y in 0..8 {
            for x in 0..8 {
                let s = (((ty + y) * self.width + tx + x) * 4) as usize;
                let d = ((y * 8 + x) * 4) as usize;
                if s + 4 <= self.rgba.len() {
                    out.rgba[d..d + 4].copy_from_slice(&self.rgba[s..s + 4]);
                }
            }
        }
        out
    }

    /// The same 8-pixel-wide tile with every row turned `by` pixels to the right (left when
    /// negative), wrapping round, as the water animation does.
    fn rotated(&self, by: i32) -> Image {
        let mut out = self.clone();
        for y in 0..self.height {
            for x in 0..self.width {
                let sx = (x as i32 - by).rem_euclid(self.width as i32) as u32;
                let s = ((y * self.width + sx) * 4) as usize;
                let d = ((y * self.width + x) * 4) as usize;
                out.rgba[d..d + 4].copy_from_slice(&self.rgba[s..s + 4]);
            }
        }
        out
    }
}

/// Writes the pack.
struct Out {
    root: PathBuf,
    files: usize,
}

impl Out {
    fn bytes(&mut self, rel: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join(rel);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        self.files += 1;
        Ok(())
    }

    fn ron<T: Serialize>(&mut self, rel: &str, value: &T) -> Result<(), String> {
        let text =
            ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default().new_line("\n"))
                .map_err(|e| format!("{rel}: {e}"))?;
        self.bytes(rel, text.as_bytes())
    }

    fn png(&mut self, rel: &str, img: &Image) -> Result<(), String> {
        let png =
            encode_png(img.width, img.height, &img.rgba).map_err(|e| format!("{rel}: {e}"))?;
        self.bytes(rel, &png)
    }

    fn copy(&mut self, src: &Path, rel: &str) -> Result<(), String> {
        let bytes = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
        self.bytes(rel, &bytes)
    }
}

/// Imports the disassembly at `source` into a pack folder at `out`. The folder is replaced.
pub fn import(source: &Path, out: &Path) -> Result<Report, String> {
    let src = Source {
        root: source.to_path_buf(),
    };
    if !src.path("constants/charmap.asm").is_file() || !src.path("maps").is_dir() {
        return Err(format!(
            "{} does not look like a pokered clone (no constants/charmap.asm or maps/)",
            source.display()
        ));
    }
    if out.exists() {
        fs::remove_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    let mut w = Out {
        root: out.to_path_buf(),
        files: 0,
    };
    let mut report = Report::default();
    let charset = Charset::from_lines(&src.lines("constants/charmap.asm")?);

    font(&src, &mut w, &charset)?;
    let text_index = src.labels(&["text", "data/text", "data/items", "scripts", "engine"]);
    let mut texts = text_table(&text_index, &charset, &mut report);
    let sprites = sprites(&src, &mut w, &mut report)?;
    let tilesets = tilesets(&src, &mut w, &mut report)?;
    report.tilesets = tilesets.len();
    maps(
        &src,
        &mut w,
        &charset,
        &text_index,
        &mut texts,
        &sprites,
        &mut report,
    )?;
    audio::import(&src, &mut w, &mut report)?;
    report.texts = texts.len();
    w.ron(paths::TEXT, &texts)?;
    let names = species(&src, &mut w, &charset, &mut report)?;
    moves(&src, &mut w, &charset, &mut report)?;
    trainers(&src, &mut w, &charset, &mut report)?;
    dex(&src, &mut w, &charset, &names, &mut report)?;
    types(&src, &mut w)?;
    items(&src, &mut w, &charset)?;
    story(&src, &mut w)?;
    palettes(&src, &mut w)?;
    ledges(&src, &mut w)?;
    w.copy(&src.path("gfx/player/redb.png"), paths::PLAYER_BACK)?;
    w.copy(&src.path("gfx/player/red.png"), paths::PLAYER_FRONT)?;
    w.copy(&src.path("gfx/trainer_card/badges.png"), paths::BADGES)?;
    w.copy(
        &src.path("gfx/overworld/heal_machine.png"),
        paths::HEAL_MACHINE,
    )?;
    for emote in ["shock", "question", "happy"] {
        w.copy(
            &src.path(&format!("gfx/emotes/{emote}.png")),
            &paths::emote(emote),
        )?;
    }
    for file in ["balls", "battle_hud_1", "battle_hud_2", "battle_hud_3"] {
        let p = src.path(&format!("gfx/battle/{file}.png"));
        if p.is_file() {
            w.copy(&p, &format!("gfx/battle/{file}.png"))?;
        }
    }
    w.ron(
        paths::INFO,
        &PackInfo {
            format: pack::PACK_FORMAT,
            source: "pret/pokered".into(),
            revision: src.revision(),
            maps: report.maps,
            species: report.species,
            moves: report.moves,
        },
    )?;
    report.files = w.files;
    Ok(report)
}

/// The font: tiles $60 to $7F from `font_extra.png` and $80 to $FF from `font.png`, on one
/// 16 by 16 page of 8x8 glyphs indexed by tile number.
fn font(src: &Source, w: &mut Out, cs: &Charset) -> Result<(), String> {
    let mut page = Image::blank(128, 128);
    page.blit(&src.png("gfx/font/font_extra.png")?, 0, 6 * 8);
    page.blit(&src.png("gfx/font/font.png")?, 0, 8 * 8);
    w.png(paths::FONT_IMAGE, &page)?;
    w.copy(
        &src.path("gfx/font/font_battle_extra.png"),
        paths::BATTLE_FONT,
    )?;
    w.ron(
        paths::FONT_MAP,
        &FontMap {
            glyphs: cs.font_map(),
        },
    )
}

/// Every text label whose body is text (the `_` labels, and any other a `text_far` names), with
/// `text_far` followed.
fn text_table(index: &HashMap<String, Vec<Line>>, cs: &Charset, report: &mut Report) -> TextTable {
    let mut table = TextTable::new();
    let far: std::collections::HashSet<&str> = index
        .values()
        .flatten()
        .filter(|l| l.op == "text_far")
        .map(|l| l.arg(0))
        .collect();
    let mut labels: Vec<&String> = index
        .keys()
        .filter(|l| l.starts_with('_') || far.contains(l.as_str()))
        .collect();
    labels.sort();
    for label in labels {
        let body = &index[label];
        if !is_text(body) {
            continue;
        }
        if let Some(d) = resolve(index, cs, body, 0) {
            if !d.lines.is_empty() {
                table.insert(label.clone(), d);
            }
        } else {
            report
                .warnings
                .push(format!("text {label} could not be read"));
        }
    }
    table
}

/// The dialogue a text body makes, following `text_far` into other labels.
fn resolve(
    index: &HashMap<String, Vec<Line>>,
    cs: &Charset,
    body: &[Line],
    depth: u32,
) -> Option<Dialogue> {
    if depth > 4 {
        return None;
    }
    match convert(body, cs) {
        TextBody::Parts(parts) => {
            let mut out = Dialogue::default();
            for part in parts {
                let d = match part {
                    Part::Inline(d) => d,
                    Part::Far(label) => resolve(index, cs, index.get(&label)?, depth + 1)?,
                };
                if out.lines.is_empty() {
                    out = d;
                } else {
                    out.append(&d);
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// What a text pointer label says.
fn speech(
    index: &HashMap<String, Vec<Line>>,
    cs: &Charset,
    texts: &mut TextTable,
    label: &str,
) -> Speech {
    let Some(body) = index.get(label) else {
        return Speech::None;
    };
    match convert(body, cs) {
        TextBody::Asm => Speech::Script {
            label: label.to_string(),
            fallback: body
                .iter()
                .filter(|l| l.op == "text_far")
                .map(|l| l.arg(0).to_string())
                .find(|far| texts.contains_key(far)),
        },
        TextBody::Special(name) if name == "mart" => Speech::Mart(
            body.iter()
                .find(|l| l.op == "script_mart")
                .map(|l| l.args.clone())
                .unwrap_or_default(),
        ),
        TextBody::Special(name) => Speech::Special(name),
        TextBody::Parts(parts) => {
            if let [Part::Far(far)] = parts.as_slice() {
                if texts.contains_key(far) {
                    return Speech::Text(far.clone());
                }
            }
            match resolve(index, cs, body, 0) {
                Some(d) if !d.lines.is_empty() => {
                    texts.insert(label.to_string(), d);
                    Speech::Text(label.to_string())
                }
                _ => Speech::None,
            }
        }
    }
}

/// Copies every overworld sprite sheet and maps `SPRITE_*` constants to sheet names.
fn sprites(
    src: &Source,
    w: &mut Out,
    report: &mut Report,
) -> Result<HashMap<String, String>, String> {
    let gfx = label_bodies(&src.lines("gfx/sprites.asm")?);
    let label_file = |label: &str| -> Option<String> {
        let line = gfx.get(label)?.iter().find(|l| l.op == "INCBIN")?;
        let path = unquote(line.arg(0));
        Some(Path::new(path).file_stem()?.to_str()?.to_string())
    };
    let constants = consts(&src.lines("constants/sprite_constants.asm")?);
    let table: Vec<Line> = src
        .lines("data/sprites/sprites.asm")?
        .into_iter()
        .filter(|l| l.op == "overworld_sprite")
        .collect();
    let mut map = HashMap::new();
    for (name, value) in constants.iter().filter(|(n, _)| n.starts_with("SPRITE_")) {
        if *value < 1 {
            continue;
        }
        if let Some(line) = table.get((*value - 1) as usize) {
            if let Some(file) = label_file(line.arg(0)) {
                map.insert(name.clone(), file);
            }
        }
    }
    let dir = src.path("gfx/sprites");
    for entry in fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "png") {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            w.copy(&p, &paths::sprite(&stem))?;
            report.sprites += 1;
        }
    }
    Ok(map)
}

/// The tilesets, with their animation frames added past the last tile.
fn tilesets(src: &Source, w: &mut Out, report: &mut Report) -> Result<Vec<String>, String> {
    let constants: Vec<String> = consts(&src.lines("constants/tileset_constants.asm")?)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    let headers: Vec<Line> = src
        .lines("data/tilesets/tileset_headers.asm")?
        .into_iter()
        .filter(|l| l.op == "tileset")
        .collect();
    let gfx = label_bodies(&src.lines("gfx/tilesets.asm")?);
    let coll = label_bodies(&src.lines("data/tilesets/collision_tile_ids.asm")?);
    let door_lines = src.lines("data/tilesets/door_tile_ids.asm")?;
    let door_body: Vec<Line> = door_lines
        .iter()
        .filter(|l| l.label.is_none())
        .cloned()
        .collect();
    let doors: HashMap<String, Vec<u16>> = door_lines
        .iter()
        .filter(|l| l.op == "dbw")
        .map(|l| {
            (
                l.arg(0).to_string(),
                tiles_of(local_fall(&door_body, l.arg(1))),
            )
        })
        .collect();
    let warp_lines = src.lines("data/tilesets/warp_tile_ids.asm")?;
    let warp_body: Vec<Line> = warp_lines
        .iter()
        .filter(|l| l.label.is_none())
        .cloned()
        .collect();
    let warp_ptrs: Vec<String> = warp_lines
        .iter()
        .filter(|l| l.op == "dw")
        .map(|l| l.arg(0).to_string())
        .collect();
    let incbin = |label: &str| -> Option<String> {
        gfx.get(label)?
            .iter()
            .find(|l| l.op == "INCBIN")
            .map(|l| unquote(l.arg(0)).to_string())
    };
    let flower: Vec<Image> = (1..=3)
        .map(|i| src.png(&format!("gfx/tilesets/flower/flower{i}.png")))
        .collect::<Result<_, _>>()?;
    let mut names = Vec::new();
    for (i, header) in headers.iter().enumerate() {
        let Some(constant) = constants.get(i) else {
            break;
        };
        let name = constant.to_lowercase();
        let base = header.arg(0);
        let (Some(gfx_path), Some(block_path)) = (
            incbin(&format!("{base}_GFX")),
            incbin(&format!("{base}_Block")),
        ) else {
            report
                .warnings
                .push(format!("tileset {base} has no graphics or blocks"));
            continue;
        };
        let mut image = src.png(&gfx_path.replace(".2bpp", ".png"))?;
        let blocks = fs::read(src.path(&block_path)).map_err(|e| format!("{block_path}: {e}"))?;
        let mut count = (image.width / 8) * (image.height / 8);
        // Animation frames go after the last tile.
        let anim = header.arg(5);
        let water = anim.contains("WATER");
        let flowers = anim == "TILEANIM_WATER_FLOWER";
        let period = if flowers { 21 } else { 20 };
        let mut extra: Vec<Image> = Vec::new();
        let mut animations = Vec::new();
        if water {
            let tile = image.tile(0x14);
            let first = count as u16;
            let offsets = [-1, 1, 2, 3];
            for o in offsets {
                extra.push(tile.rotated(o));
            }
            let id = |o: i32| -> u16 {
                if o == 0 {
                    0x14
                } else {
                    first + offsets.iter().position(|&x| x == o).unwrap_or(0) as u16
                }
            };
            animations.push(TileAnimation {
                tile: 0x14,
                frames: [0, 1, 2, 3, 2, 1, 0, -1].into_iter().map(id).collect(),
                ticks_per_frame: period,
            });
        }
        if flowers {
            let first = count as u16 + extra.len() as u16;
            extra.extend(flower.iter().cloned());
            animations.push(TileAnimation {
                tile: 0x03,
                frames: vec![first, first, first + 1, first + 2],
                ticks_per_frame: period,
            });
        }
        if !extra.is_empty() {
            let total = count + extra.len() as u32;
            let mut grown = Image::blank(128, total.div_ceil(16) * 8);
            grown.blit(&image, 0, 0);
            for (k, tile) in extra.iter().enumerate() {
                let t = count + k as u32;
                grown.blit(tile, (t % 16) * 8, (t / 16) * 8);
            }
            image = grown;
            count = total;
        }
        let mut set = TileSet::new(
            &name,
            paths::tileset_image(&name),
            8,
            8,
            image.width / 8,
            count,
        );
        set.flags = vec![0; count as usize];
        let mut flag = |tile: i64, bit: u32| {
            if (0..count as i64).contains(&tile) {
                set.flags[tile as usize] |= bit;
            }
        };
        if let Some(body) = coll.get(&format!("{base}_Coll")) {
            for t in tiles_of(body) {
                flag(i64::from(t), flags::PASSABLE);
            }
        }
        if let Some(g) = number(header.arg(4)) {
            flag(g, flags::GRASS);
        }
        for c in 1..=3 {
            if let Some(t) = number(header.arg(c)) {
                flag(t, flags::COUNTER);
            }
        }
        if water {
            flag(0x14, flags::WATER);
        }
        for t in doors.get(constant).cloned().unwrap_or_default() {
            flag(i64::from(t), flags::DOOR);
        }
        if let Some(ptr) = warp_ptrs.get(i) {
            for t in tiles_of(local_fall(&warp_body, ptr)) {
                flag(i64::from(t), flags::WARP);
            }
        }
        set.animations = animations;
        set.validate().map_err(|e| e.to_string())?;
        let metatiles = Metatiles::new(4, 4, blocks.iter().map(|&b| u16::from(b)).collect())
            .map_err(|e| format!("{name}: {e}"))?;
        w.png(&paths::tileset_image(&name), &image)?;
        w.ron(&paths::tileset(&name), &set)?;
        w.ron(
            &paths::tileset_rules(&name),
            &TilesetRules {
                name: name.clone(),
                blocks: metatiles,
                outdoor: matches!(constant.as_str(), "OVERWORLD" | "PLATEAU"),
            },
        )?;
        names.push(name);
    }
    Ok(names)
}

/// The lines of a local label, or of the next labels when it falls through to them.
fn local_fall<'a>(body: &'a [Line], name: &str) -> &'a [Line] {
    let Some(start) = body.iter().position(|l| l.local.as_deref() == Some(name)) else {
        return &[];
    };
    let mut i = start;
    while i < body.len() {
        if let Some(local) = &body[i].local {
            let lines = local_body(body, local);
            if lines.iter().any(|l| !l.op.is_empty()) {
                return lines;
            }
        }
        i += 1;
    }
    &[]
}

/// Tile numbers in `db`, `coll_tiles`, `door_tiles` and `warp_tiles` lines, stopping at the
/// list's end marker.
fn tiles_of(lines: &[Line]) -> Vec<u16> {
    let mut out = Vec::new();
    for line in lines {
        if !matches!(
            line.op.as_str(),
            "db" | "coll_tiles" | "door_tiles" | "warp_tiles"
        ) {
            continue;
        }
        for arg in &line.args {
            match number(arg) {
                Some(n) if (0..=255).contains(&n) => out.push(n as u16),
                _ => return out,
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn maps(
    src: &Source,
    w: &mut Out,
    cs: &Charset,
    text_index: &HashMap<String, Vec<Line>>,
    texts: &mut TextTable,
    sprites: &HashMap<String, String>,
    report: &mut Report,
) -> Result<(), String> {
    // The map list, with the first route and indoor map.
    let mut order: Vec<(String, u32, u32)> = Vec::new();
    let (mut first_route, mut first_indoor) = (0, 0);
    let mut in_macro = false;
    for line in src.lines("constants/map_constants.asm")? {
        match line.op.as_str() {
            "MACRO" => in_macro = true,
            "ENDM" => in_macro = false,
            _ if in_macro => {}
            "map_const" => order.push((
                line.arg(0).to_string(),
                number(line.arg(1)).unwrap_or(0) as u32,
                number(line.arg(2)).unwrap_or(0) as u32,
            )),
            "DEF" => {
                let def = line.arg(0);
                if def.starts_with("FIRST_ROUTE_MAP ") {
                    first_route = order.len() as u32;
                } else if def.starts_with("FIRST_INDOOR_MAP ") {
                    first_indoor = order.len() as u32;
                }
            }
            _ => {}
        }
    }
    let blocks = label_bodies(&src.lines("maps.asm")?);
    let wild_ptrs: Vec<String> = src
        .lines("data/wild/grass_water.asm")?
        .into_iter()
        .filter(|l| l.op == "dw")
        .map(|l| l.arg(0).to_string())
        .collect();
    let wild = src.labels(&["data/wild/maps"]);
    // Objects a new game starts with hidden.
    let hidden_objects: std::collections::HashSet<String> = src
        .lines("data/maps/toggleable_objects.asm")?
        .into_iter()
        .filter(|l| l.op == "toggle_object_state" && l.arg(1) == "OFF")
        .map(|l| l.arg(0).to_string())
        .collect();
    // Hidden things, by map constant.
    let mut hidden: HashMap<String, Vec<HiddenEvent>> = HashMap::new();
    let mut hidden_map = String::new();
    for l in src.lines("data/events/hidden_events.asm")? {
        match l.op.as_str() {
            "hidden_events_for" => hidden_map = l.arg(0).to_string(),
            "hidden_event" | "hidden_text_predef" if !hidden_map.is_empty() => hidden
                .entry(hidden_map.clone())
                .or_default()
                .push(HiddenEvent {
                    x: number(l.arg(0)).unwrap_or(0) as i32,
                    y: number(l.arg(1)).unwrap_or(0) as i32,
                    kind: l.arg(2).to_string(),
                    arg: l.arg(3).to_string(),
                }),
            _ => {}
        }
    }
    let mut index = MapIndex {
        order: order.iter().map(|(n, _, _)| n.clone()).collect(),
        names: BTreeMap::new(),
        first_route,
        first_indoor,
    };
    for file in src.asm_files("data/maps/headers") {
        let lines = parse(&fs::read_to_string(&file).map_err(|e| e.to_string())?);
        let Some(header) = lines.iter().find(|l| l.op == "map_header") else {
            continue;
        };
        let (name, id, tileset) = (header.arg(0), header.arg(1), header.arg(2).to_lowercase());
        let Some(pos) = order.iter().position(|(n, _, _)| n == id) else {
            report
                .warnings
                .push(format!("map {name}: {id} is not in the map list"));
            continue;
        };
        let (_, width, height) = order[pos].clone();
        let connections = lines
            .iter()
            .filter(|l| l.op == "connection")
            .map(|l| Connection {
                dir: l.arg(0).to_string(),
                map: l.arg(1).to_string(),
                offset: number(l.arg(3)).unwrap_or(0) as i32,
            })
            .collect();
        let blk = blocks
            .get(&format!("{name}_Blocks"))
            .and_then(|b| b.iter().find(|l| l.op == "INCBIN"))
            .map(|l| unquote(l.arg(0)).to_string());
        let Some(blk) = blk else {
            report.warnings.push(format!("map {name} has no blocks"));
            continue;
        };
        let mut block_bytes = fs::read(src.path(&blk)).map_err(|e| format!("{blk}: {e}"))?;
        let need = (width * height) as usize;
        if block_bytes.len() > need || block_bytes.len() + width as usize * 2 < need {
            report.warnings.push(format!(
                "map {name}: {} blocks for {width}x{height}",
                block_bytes.len()
            ));
            continue;
        }
        // A file a row short of its size (one is, in the original) repeats its last row.
        while block_bytes.len() < need {
            let i = block_bytes.len() - width as usize;
            block_bytes.push(block_bytes[i]);
        }
        let objects_file = src.path(&format!("data/maps/objects/{name}.asm"));
        let object_lines = fs::read_to_string(&objects_file)
            .map(|s| parse(&s))
            .unwrap_or_default();
        let pointers = text_pointers(text_index, name);
        let say = |texts: &mut TextTable, text_id: &str| -> Speech {
            match pointers.get(text_id) {
                Some(label) => speech(text_index, cs, texts, label),
                None => Speech::None,
            }
        };
        // Object constants, in the order of the objects they name.
        let object_names: Vec<String> = object_lines
            .iter()
            .filter(|l| l.op == "const_export" || l.op == "const")
            .map(|l| l.arg(0).to_string())
            .collect();
        let mut border_block = 0;
        let mut warps = Vec::new();
        let mut signs = Vec::new();
        let mut objects = Vec::new();
        for l in &object_lines {
            match l.op.as_str() {
                "db" if l.args.len() == 1 && border_block == 0 => {
                    border_block = number(l.arg(0)).unwrap_or(0) as u16
                }
                "warp_event" => warps.push(Warp {
                    x: number(l.arg(0)).unwrap_or(0) as i32,
                    y: number(l.arg(1)).unwrap_or(0) as i32,
                    dest_map: l.arg(2).to_string(),
                    dest_warp: number(l.arg(3)).unwrap_or(1) as u32,
                }),
                "bg_event" => signs.push(Sign {
                    x: number(l.arg(0)).unwrap_or(0) as i32,
                    y: number(l.arg(1)).unwrap_or(0) as i32,
                    text_id: l.arg(2).to_string(),
                    speech: say(texts, l.arg(2)),
                }),
                "object_event" => {
                    let name = object_names.get(objects.len()).cloned().unwrap_or_default();
                    let trainer = pointers
                        .get(l.arg(5))
                        .and_then(|label| trainer_header(text_index, cs, texts, label));
                    objects.push(MapObject {
                        x: number(l.arg(0)).unwrap_or(0) as i32,
                        y: number(l.arg(1)).unwrap_or(0) as i32,
                        sprite: sprites
                            .get(l.arg(2))
                            .cloned()
                            .unwrap_or_else(|| l.arg(2).to_lowercase()),
                        movement: l.arg(3).to_string(),
                        range: l.arg(4).to_string(),
                        text_id: l.arg(5).to_string(),
                        speech: say(texts, l.arg(5)),
                        extra: l.args.iter().skip(6).cloned().collect(),
                        hidden: hidden_objects.contains(&name),
                        name,
                        trainer,
                    })
                }
                _ => {}
            }
        }
        let encounters = |kind: &str| -> Option<Encounters> {
            let label = wild_ptrs.get(pos)?;
            let body = wild.get(label)?;
            let start = body
                .iter()
                .position(|l| l.op == format!("def_{kind}_wildmons"))?;
            let rate = number(body[start].arg(0)).unwrap_or(0) as u32;
            if rate == 0 {
                return None;
            }
            let mut slots = Vec::new();
            let mut skip = false;
            for line in &body[start + 1..] {
                match line.op.as_str() {
                    "IF" => {
                        // The tables for Red and Blue are written inside conditional blocks.
                        // Red's build is the one this importer reads, and lines after the
                        // blocks (Pikachu, in the forest) apply to both.
                        skip = !line.args.join(" ").contains("_RED");
                        continue;
                    }
                    "ELSE" => {
                        skip = !skip;
                        continue;
                    }
                    "ENDC" => {
                        skip = false;
                        continue;
                    }
                    _ => {}
                }
                if line.op.starts_with("end_") || line.op.starts_with("def_") {
                    break;
                }
                if skip || line.op != "db" {
                    continue;
                }
                slots.push((
                    number(line.arg(0)).unwrap_or(1) as u32,
                    line.arg(1).to_string(),
                ));
                if slots.len() == 10 {
                    break;
                }
            }
            Some(Encounters { rate, slots })
        };
        let data = MapData {
            name: name.to_string(),
            id: id.to_string(),
            index: pos as u32,
            tileset,
            width,
            height,
            blocks: block_bytes.iter().map(|&b| u16::from(b)).collect(),
            border_block,
            connections,
            warps,
            signs,
            objects,
            grass: encounters("grass"),
            water: encounters("water"),
            hidden: hidden.remove(id).unwrap_or_default(),
        };
        w.ron(&paths::map(name), &data)?;
        index.names.insert(id.to_string(), name.to_string());
        report.maps += 1;
    }
    w.ron(paths::MAP_INDEX, &index)
}

/// The trainer header a person's text script hands to the talk-to-trainer routine
/// (`ld hl, <Map>TrainerHeaderN`), with its texts put in the text table.
fn trainer_header(
    index: &HashMap<String, Vec<Line>>,
    cs: &Charset,
    texts: &mut TextTable,
    label: &str,
) -> Option<TrainerHeader> {
    let body = index.get(label)?;
    let header = body
        .iter()
        .find(|l| l.op == "ld" && l.arg(0) == "hl" && l.arg(1).contains("TrainerHeader"))?;
    let line = index
        .get(header.arg(1))?
        .iter()
        .find(|l| l.op == "trainer")?
        .clone();
    let mut text = |i: usize| match speech(index, cs, texts, line.arg(i)) {
        Speech::Text(t) => Some(t),
        _ => None,
    };
    Some(TrainerHeader {
        event: line.arg(0).to_string(),
        sight: number(line.arg(1)).unwrap_or(0) as u32,
        battle_text: text(2),
        end_text: text(3),
        after_text: text(4),
    })
}

/// Trainer classes from the trainer constants, names, pictures and money, AI tables and
/// parties, with the class pictures copied to `trainers/`.
fn trainers(src: &Source, w: &mut Out, cs: &Charset, report: &mut Report) -> Result<(), String> {
    let classes: Vec<String> = src
        .lines("constants/trainer_constants.asm")?
        .into_iter()
        .filter(|l| l.op == "trainer_const")
        .map(|l| l.arg(0).to_string())
        .filter(|c| c != "NOBODY")
        .collect();
    let names: Vec<String> = src
        .lines("data/trainers/names.asm")?
        .into_iter()
        .filter(|l| l.op == "li")
        .map(|l| cs.encode(unquote(l.arg(0))))
        .collect();
    let pic_money: Vec<(String, u32)> = src
        .lines("data/trainers/pic_pointers_money.asm")?
        .into_iter()
        .filter(|l| l.op == "pic_money")
        .map(|l| (l.arg(0).to_string(), number(l.arg(1)).unwrap_or(0) as u32))
        .collect();
    let choices: Vec<Vec<u32>> = src
        .lines("data/trainers/move_choices.asm")?
        .into_iter()
        .filter(|l| l.op == "move_choices")
        .map(|l| {
            l.args
                .iter()
                .filter_map(|a| number(a))
                .map(|n| n as u32)
                .collect()
        })
        .collect();
    let ai: Vec<(u32, String)> = src
        .lines("data/trainers/ai_pointers.asm")?
        .into_iter()
        .filter(|l| l.op == "dbw")
        .map(|l| (number(l.arg(0)).unwrap_or(0) as u32, l.arg(1).to_string()))
        .collect();
    let party_lines = src.lines("data/trainers/parties.asm")?;
    let pointers: Vec<String> = party_lines
        .iter()
        .filter(|l| l.op == "dw")
        .map(|l| l.arg(0).to_string())
        .collect();
    let bodies = label_bodies(&party_lines);
    let pics = label_bodies(&src.lines("gfx/pics.asm")?);
    let mut out = Trainers::default();
    for (i, id) in classes.iter().enumerate() {
        let parties = pointers
            .get(i)
            .and_then(|p| bodies.get(p))
            .map(|body| {
                body.iter()
                    .filter(|l| l.op == "db")
                    .map(|l| party_of(&l.args))
                    .collect()
            })
            .unwrap_or_default();
        let (pic_label, money) = pic_money.get(i).cloned().unwrap_or_default();
        let pic = pics
            .get(&pic_label)
            .and_then(|b| b.iter().find(|l| l.op == "INCBIN"))
            .map(|l| unquote(l.arg(0)).replace(".pic", ".png"));
        let mut stem = String::new();
        match pic {
            Some(path) if src.path(&path).is_file() => {
                stem = Path::new(&path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_string();
                w.copy(&src.path(&path), &paths::trainer_pic(&stem))?;
            }
            _ => report
                .warnings
                .push(format!("trainer class {id} has no picture")),
        }
        let (ai_uses, ai_name) = ai.get(i).cloned().unwrap_or((0, "GenericAI".into()));
        out.classes.push(TrainerClass {
            id: id.clone(),
            name: names.get(i).cloned().unwrap_or_else(|| id.clone()),
            pic: stem,
            money,
            move_choices: choices.get(i).cloned().unwrap_or_default(),
            ai_uses,
            ai: ai_name,
            parties,
        });
    }
    let special = label_bodies(&src.lines("data/trainers/special_moves.asm")?);
    let pairs = |label: &str| -> Vec<(String, String)> {
        special
            .get(label)
            .map(|b| {
                b.iter()
                    .filter(|l| l.op == "db" && l.args.len() == 2)
                    .map(|l| (l.arg(0).to_string(), l.arg(1).to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };
    out.lone_moves = pairs("LoneMoves")
        .into_iter()
        .map(|(n, m)| (number(&n).unwrap_or(1) as u32, m))
        .collect();
    out.team_moves = pairs("TeamMoves");
    report.trainers = out.classes.len();
    w.ron(paths::TRAINERS, &out)
}

/// One party line: `level, species..., 0`, or `$FF, level, species, ..., 0`.
fn party_of(args: &[String]) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let Some(first) = args.first() else {
        return out;
    };
    if number(first) == Some(0xff) {
        for pair in args[1..].chunks(2) {
            if let [lv, sp] = pair {
                out.push((number(lv).unwrap_or(1) as u32, sp.clone()));
            }
        }
    } else {
        let level = number(first).unwrap_or(1) as u32;
        for sp in &args[1..] {
            if sp != "0" {
                out.push((level, sp.clone()));
            }
        }
    }
    out
}

/// Pokédex entries: kind, height, weight and text, by species.
fn dex(
    src: &Source,
    w: &mut Out,
    cs: &Charset,
    species: &[String],
    report: &mut Report,
) -> Result<(), String> {
    let internal: HashMap<String, i64> = consts(&src.lines("constants/pokemon_constants.asm")?)
        .into_iter()
        .collect();
    let lines = src.lines("data/pokemon/dex_entries.asm")?;
    let pointers: Vec<String> = lines
        .iter()
        .filter(|l| l.op == "dw" && l.args.len() == 1)
        .map(|l| l.arg(0).to_string())
        .collect();
    let bodies = label_bodies(&lines);
    let texts = label_bodies(&src.lines("data/pokemon/dex_text.asm")?);
    let mut out = Vec::new();
    for id in species {
        let Some(&k) = internal.get(id) else {
            continue;
        };
        let Some(body) = pointers.get((k - 1) as usize).and_then(|p| bodies.get(p)) else {
            continue;
        };
        let db: Vec<&Line> = body.iter().filter(|l| l.op == "db").collect();
        let (Some(kind), Some(size)) = (db.first(), db.get(1)) else {
            continue;
        };
        let weight = body
            .iter()
            .find(|l| l.op == "dw")
            .and_then(|l| number(l.arg(0)))
            .unwrap_or(0) as u32;
        let text = body
            .iter()
            .find(|l| l.op == "text_far")
            .and_then(|l| texts.get(l.arg(0)))
            .and_then(|b| match convert(b, cs) {
                TextBody::Parts(parts) => parts.into_iter().find_map(|p| match p {
                    Part::Inline(d) => Some(d),
                    Part::Far(_) => None,
                }),
                _ => None,
            })
            .unwrap_or_default();
        out.push(DexEntry {
            species: id.clone(),
            kind: cs.encode(unquote(kind.arg(0))),
            height: (
                number(size.arg(0)).unwrap_or(0) as u32,
                number(size.arg(1)).unwrap_or(0) as u32,
            ),
            weight,
            text,
        });
    }
    report.dex = out.len();
    w.ron(paths::DEX, &out)
}

/// A map's text constants and the labels they point to.
fn text_pointers(index: &HashMap<String, Vec<Line>>, map: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for suffix in ["_TextPointers", "_TextPointers2"] {
        if let Some(body) = index.get(&format!("{map}{suffix}")) {
            for l in body.iter().filter(|l| l.op == "dw_const") {
                out.insert(l.arg(1).to_string(), l.arg(0).to_string());
            }
        }
    }
    out
}

fn species(
    src: &Source,
    w: &mut Out,
    cs: &Charset,
    report: &mut Report,
) -> Result<Vec<String>, String> {
    // Internal ids have gaps (unused slots), and the name and evolution tables have an entry
    // for every id from 1, so look entries up by id.
    let internal: Vec<(String, i64)> = consts(&src.lines("constants/pokemon_constants.asm")?)
        .into_iter()
        .filter(|(n, v)| n != "NO_MON" && *v >= 1)
        .collect();
    let names: Vec<String> = src
        .lines("data/pokemon/names.asm")?
        .into_iter()
        .filter(|l| l.op == "dname")
        .map(|l| cs.encode(unquote(l.arg(0))))
        .collect();
    let evo_lines = src.lines("data/pokemon/evos_moves.asm")?;
    let evo_ptrs: Vec<String> = evo_lines
        .iter()
        .filter(|l| l.op == "dw")
        .map(|l| l.arg(0).to_string())
        .collect();
    let evo_bodies = label_bodies(&evo_lines);
    let dex: HashMap<String, i64> = consts(&src.lines("constants/pokedex_constants.asm")?)
        .into_iter()
        .collect();
    let palettes: Vec<String> = src
        .lines("data/pokemon/palettes.asm")?
        .into_iter()
        .filter(|l| l.op == "db")
        .map(|l| l.arg(0).to_string())
        .collect();
    // Picture labels: gfx/pics.asm, and Mew's beside its data.
    let mut pics = label_bodies(&src.lines("gfx/pics.asm")?);
    if let Ok(mew) = src.lines("data/pokemon/mew.asm") {
        pics.extend(label_bodies(&mew));
    }
    let mut by_const: HashMap<String, usize> = HashMap::new();
    for (c, v) in &internal {
        by_const.insert(c.clone(), (*v - 1) as usize);
    }
    let mut out = Vec::new();
    let dir = src.path("data/pokemon/base_stats");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "asm"))
        .collect();
    files.sort();
    for file in files {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let lines = parse(&fs::read_to_string(&file).map_err(|e| e.to_string())?);
        let db: Vec<&Line> = lines.iter().filter(|l| l.op == "db").collect();
        if db.len() < 7 {
            report
                .warnings
                .push(format!("base stats {stem}: too few lines"));
            continue;
        }
        let dex_const = db[0].arg(0);
        let id = dex_const.trim_start_matches("DEX_").to_string();
        let Some(&k) = by_const.get(&id) else {
            report
                .warnings
                .push(format!("base stats {stem}: {id} is not a species"));
            continue;
        };
        let stat = |i: usize| number(db[1].arg(i)).unwrap_or(0) as u32;
        let dex_no = dex.get(dex_const).copied().unwrap_or(0) as u32;
        let (mut evolutions, mut learnset) = (Vec::new(), Vec::new());
        if let Some(body) = evo_ptrs.get(k).and_then(|p| evo_bodies.get(p)) {
            let mut in_moves = false;
            for l in body.iter().filter(|l| l.op == "db") {
                if l.arg(0) == "0" {
                    if in_moves {
                        break;
                    }
                    in_moves = true;
                    continue;
                }
                if in_moves {
                    learnset.push((number(l.arg(0)).unwrap_or(1) as u32, l.arg(1).to_string()));
                } else {
                    let method = l.arg(0).trim_start_matches("EVOLVE_").to_string();
                    let (param, into) = match method.as_str() {
                        "ITEM" => (l.arg(1).to_string(), l.arg(3).to_string()),
                        "TRADE" => (l.arg(1).to_string(), l.arg(2).to_string()),
                        _ => (l.arg(1).to_string(), l.arg(2).to_string()),
                    };
                    evolutions.push((method, param, into));
                }
            }
        }
        // The pictures are named in gfx/pics.asm by the labels the base stats point to.
        let pic_path = |label: &str| -> Option<PathBuf> {
            let line = pics.get(label)?.iter().find(|l| l.op == "INCBIN")?;
            Some(src.path(&unquote(line.arg(0)).replace(".pic", ".png")))
        };
        let pic_line = lines.iter().find(|l| l.op == "dw" && l.args.len() == 2);
        let (front, back) = match pic_line {
            Some(l) => (pic_path(l.arg(0)), pic_path(l.arg(1))),
            None => (None, None),
        };
        let mut stem = stem;
        match (front, back) {
            (Some(front), Some(back)) if front.is_file() && back.is_file() => {
                stem = front
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&stem)
                    .to_string();
                w.copy(&front, &paths::front(&stem))?;
                w.copy(&back, &paths::back(&stem))?;
            }
            _ => report
                .warnings
                .push(format!("{id} has no front or back picture")),
        }
        out.push(Species {
            id: id.clone(),
            name: names.get(k).cloned().unwrap_or_else(|| id.clone()),
            dex: dex_no,
            base: [stat(0), stat(1), stat(2), stat(3), stat(4)],
            types: [db[2].arg(0).to_string(), db[2].arg(1).to_string()],
            catch_rate: number(db[3].arg(0)).unwrap_or(0) as u32,
            base_exp: number(db[4].arg(0)).unwrap_or(0) as u32,
            start_moves: db[5]
                .args
                .iter()
                .filter(|m| *m != "NO_MOVE")
                .cloned()
                .collect(),
            growth: db[6].arg(0).to_string(),
            learnset,
            evolutions,
            pic: stem,
            palette: palettes
                .get(dex_no as usize)
                .cloned()
                .unwrap_or_else(|| "PAL_MEWMON".into()),
            tmhm: lines
                .iter()
                .find(|l| l.op == "tmhm")
                .map(|l| l.args.iter().filter(|a| !a.is_empty()).cloned().collect())
                .unwrap_or_default(),
        });
    }
    out.sort_by_key(|s| s.dex);
    report.species = out.len();
    let names = out.iter().map(|s| s.id.clone()).collect();
    w.ron(paths::SPECIES, &out)?;
    Ok(names)
}

fn moves(src: &Source, w: &mut Out, cs: &Charset, report: &mut Report) -> Result<(), String> {
    let names: Vec<String> = src
        .lines("data/moves/names.asm")?
        .into_iter()
        .filter(|l| l.op == "li")
        .map(|l| cs.encode(unquote(l.arg(0))))
        .collect();
    let mut out = Vec::new();
    for (i, l) in src
        .lines("data/moves/moves.asm")?
        .iter()
        .filter(|l| l.op == "move")
        .enumerate()
    {
        out.push(Move {
            id: l.arg(0).to_string(),
            name: names
                .get(i)
                .cloned()
                .unwrap_or_else(|| l.arg(0).to_string()),
            effect: l.arg(1).to_string(),
            power: number(l.arg(2)).unwrap_or(0) as u32,
            kind: l.arg(3).to_string(),
            accuracy: number(l.arg(4).trim_end_matches("percent").trim()).unwrap_or(100) as u32,
            pp: number(l.arg(5)).unwrap_or(0) as u32,
        });
    }
    report.moves = out.len();
    w.ron(paths::MOVES, &out)
}

fn types(src: &Source, w: &mut Out) -> Result<(), String> {
    let lines = src.lines("constants/type_constants.asm")?;
    let all = consts(&lines);
    let mut names = BTreeMap::new();
    let mut special = Vec::new();
    for (c, v) in &all {
        names.insert(c.clone(), c.trim_end_matches("_TYPE").to_string());
        if *v >= 0x14 {
            special.push(c.clone());
        }
    }
    let mult = |s: &str| match s {
        "SUPER_EFFECTIVE" => 20,
        "NOT_VERY_EFFECTIVE" => 5,
        "NO_EFFECT" => 0,
        other => number(other).unwrap_or(10) as u32,
    };
    let matchups = src
        .lines("data/types/type_matchups.asm")?
        .into_iter()
        .filter(|l| l.op == "db" && l.args.len() == 3)
        .map(|l| (l.arg(0).to_string(), l.arg(1).to_string(), mult(l.arg(2))))
        .collect();
    w.ron(
        paths::TYPES,
        &TypeChart {
            names,
            special,
            matchups,
        },
    )
}

fn items(src: &Source, w: &mut Out, cs: &Charset) -> Result<(), String> {
    let constants = consts(&src.lines("constants/item_constants.asm")?);
    let names: Vec<String> = src
        .lines("data/items/names.asm")?
        .into_iter()
        .filter(|l| l.op == "li")
        .map(|l| cs.encode(unquote(l.arg(0))))
        .collect();
    // Prices are listed in item order from 1, as `bcd3 <price>`.
    let prices: Vec<u32> = src
        .lines("data/items/prices.asm")?
        .into_iter()
        .filter(|l| l.op == "bcd3")
        .map(|l| number(l.arg(0)).unwrap_or(0) as u32)
        .collect();
    let mut out = BTreeMap::new();
    let mut price = BTreeMap::new();
    for (c, v) in constants {
        if v >= 1 {
            if let Some(n) = names.get((v - 1) as usize) {
                out.insert(c.clone(), n.clone());
                price.insert(c, prices.get((v - 1) as usize).copied().unwrap_or(0));
            }
        }
    }
    // Machines: `add_hm MOVE` and `add_tm MOVE` make HM_MOVE and TM_MOVE, numbered from 1,
    // with TM prices in thousands.
    let tm_prices: Vec<u32> = src
        .lines("data/items/tm_prices.asm")?
        .into_iter()
        .filter(|l| l.op == "nybble")
        .map(|l| number(l.arg(0)).unwrap_or(0) as u32 * 1000)
        .collect();
    let mut machines = BTreeMap::new();
    let (mut hm, mut tm) = (0, 0);
    for l in src.lines("constants/item_constants.asm")? {
        let (id, name) = match l.op.as_str() {
            "add_hm" => {
                hm += 1;
                (format!("HM_{}", l.arg(0)), format!("HM{hm:02}"))
            }
            "add_tm" => {
                tm += 1;
                price.insert(
                    format!("TM_{}", l.arg(0)),
                    tm_prices.get(tm - 1).copied().unwrap_or(0),
                );
                (format!("TM_{}", l.arg(0)), format!("TM{tm:02}"))
            }
            _ => continue,
        };
        out.insert(id.clone(), name);
        machines.insert(id, l.arg(0).to_string());
    }
    w.ron(
        paths::ITEMS,
        &Items {
            names: out,
            prices: price,
            machines,
        },
    )
}

/// The event flags, the objects events show and hide, and the towns' fly spots.
fn story(src: &Source, w: &mut Out) -> Result<(), String> {
    let events = consts(&src.lines("constants/event_constants.asm")?)
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with("EVENT_"))
        .collect();
    let index: MapIndex = {
        // The map list was written already; read the names back from the headers.
        let mut names = BTreeMap::new();
        for file in src.asm_files("data/maps/headers") {
            let lines = parse(&fs::read_to_string(&file).map_err(|e| e.to_string())?);
            if let Some(h) = lines.iter().find(|l| l.op == "map_header") {
                names.insert(h.arg(1).to_string(), h.arg(0).to_string());
            }
        }
        MapIndex {
            order: Vec::new(),
            names,
            first_route: 0,
            first_indoor: 0,
        }
    };
    let name = |id: &str| {
        index
            .names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    };
    let mut toggles = Vec::new();
    let mut map = String::new();
    for l in src.lines("data/maps/toggleable_objects.asm")? {
        match l.op.as_str() {
            "toggleable_objects_for" => map = name(l.arg(0)),
            "toggle_object_state" if !map.is_empty() => {
                toggles.push((map.clone(), l.arg(0).to_string(), l.arg(1) == "ON"))
            }
            _ => {}
        }
    }
    let fly_warps = src
        .lines("data/maps/special_warps.asm")?
        .into_iter()
        // The towns' spots are under local labels; the dungeon warps above them are not.
        .filter(|l| l.op == "fly_warp" && l.local.is_some() && l.args.len() == 3)
        .filter_map(|l| {
            Some((
                name(l.arg(0)),
                number(l.arg(1))? as i32,
                number(l.arg(2))? as i32,
            ))
        })
        .collect();
    w.ron(
        paths::STORY,
        &StoryData {
            events,
            toggles,
            fly_warps,
        },
    )
}

fn palettes(src: &Source, w: &mut Out) -> Result<(), String> {
    let order: Vec<String> = consts(&src.lines("constants/palette_constants.asm")?)
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with("PAL_"))
        .collect();
    let rgb: Vec<Line> = src
        .lines("data/sgb/sgb_palettes.asm")?
        .into_iter()
        .filter(|l| l.op == "RGB" && l.args.len() == 12)
        .collect();
    let mut palettes = BTreeMap::new();
    for (name, line) in order.iter().zip(&rgb) {
        let c = |i: usize| (number(line.arg(i)).unwrap_or(0) * 255 / 31) as u8;
        palettes.insert(
            name.clone(),
            [
                [c(0), c(1), c(2)],
                [c(3), c(4), c(5)],
                [c(6), c(7), c(8)],
                [c(9), c(10), c(11)],
            ],
        );
    }
    let order = order.into_iter().take(rgb.len()).collect();
    w.ron(paths::PALETTES, &Palettes { palettes, order })
}

fn ledges(src: &Source, w: &mut Out) -> Result<(), String> {
    let rules: Vec<LedgeRule> = src
        .lines("data/tilesets/ledge_tiles.asm")?
        .into_iter()
        .filter(|l| l.op == "db" && l.args.len() == 4)
        .map(|l| LedgeRule {
            facing: l.arg(0).trim_start_matches("SPRITE_FACING_").to_string(),
            standing: number(l.arg(1)).unwrap_or(0) as u16,
            ledge: number(l.arg(2)).unwrap_or(0) as u16,
        })
        .collect();
    w.ron(paths::LEDGES, &rules)
}

/// Zips the pack folder `dir` into `zip`.
pub fn zip_pack(dir: &Path, zip: &Path) -> Result<usize, String> {
    let file = fs::File::create(zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files.sort();
    for p in &files {
        let rel = p
            .strip_prefix(dir)
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        writer
            .start_file(format!("pokered-data/{rel}"), options)
            .map_err(|e| e.to_string())?;
        let bytes = fs::read(p).map_err(|e| e.to_string())?;
        writer.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())?;
    Ok(files.len())
}
