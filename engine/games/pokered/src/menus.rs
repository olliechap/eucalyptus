//! The game's menu screens beyond battle and the party: the options, the trainer card, the
//! intro with its naming screen, shops, the PC (creature boxes and item storage), and the
//! party list for using an item in the field. Each draws on the 160-pixel-wide layout of the
//! original; the session places it on a wider screen.

use std::collections::VecDeque;

use euc_narrative::dialogue::{Break, Dialogue, End, TextBox};
use euc_renderer::{CanvasFrame, CanvasQuad};
use euc_ui::{EntryKey, EntryPress, MenuCursor, NameEntry};
use serde::{Deserialize, Serialize};

use crate::data::GameData;
use crate::gfx::{Ink, Palette, Textures};
use crate::input::Pad;
use crate::mon::Mon;
use crate::overworld::Overworld;
use crate::pack::paths;
use crate::party::draw_party_list;
use crate::text_box_params;

/// How fast text appears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextSpeed {
    Fast,
    #[default]
    Medium,
    Slow,
}

impl TextSpeed {
    /// Ticks a character.
    pub fn ticks(self) -> u32 {
        match self {
            TextSpeed::Fast => 1,
            TextSpeed::Medium => 2,
            TextSpeed::Slow => 4,
        }
    }
}

/// The player's options, kept with the save and in the player's settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub text_speed: TextSpeed,
    /// Battle animations (hits blinking).
    pub animation: bool,
    /// Battle style: shift (offered a switch before a trainer's next creature) or set.
    pub shift: bool,
    /// The 16:9 screen; off is the Game Boy's 160 by 144.
    pub widescreen: bool,
    /// Holding B walks twice as fast.
    pub run: bool,
    /// The voxel view of the overworld.
    pub voxel: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            text_speed: TextSpeed::Medium,
            animation: true,
            shift: true,
            widescreen: true,
            run: true,
            voxel: false,
        }
    }
}

/// The OPTION screen.
pub struct OptionsMenu {
    cursor: MenuCursor,
}

const OPTION_ROWS: usize = 7;

impl Default for OptionsMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl OptionsMenu {
    pub fn new() -> Self {
        Self {
            cursor: MenuCursor::list(OPTION_ROWS),
        }
    }

    pub fn row(&self) -> usize {
        self.cursor.index()
    }

    /// One tick; returns true when closed.
    pub fn tick(&mut self, pad: &Pad, o: &mut Options) -> bool {
        if pad.b_pressed || pad.start_pressed {
            return true;
        }
        if let Some((dx, dy)) = pad.dir_pressed() {
            if dy != 0 {
                self.cursor.step(0, dy);
            } else {
                change(o, self.cursor.index(), dx);
            }
        }
        if pad.a_pressed {
            if self.cursor.index() == OPTION_ROWS - 1 {
                return true;
            }
            change(o, self.cursor.index(), 1);
        }
        false
    }

    pub fn draw(&self, frame: &mut CanvasFrame, ink: &Ink, o: &Options) {
        ink.rect(frame, 0, 0, 160, 144, 0);
        let on = |b: bool| if b { "ON" } else { "OFF" };
        let rows: [(&str, String); OPTION_ROWS - 1] = [
            (
                "TEXT SPEED",
                match o.text_speed {
                    TextSpeed::Fast => "FAST",
                    TextSpeed::Medium => "MEDIUM",
                    TextSpeed::Slow => "SLOW",
                }
                .into(),
            ),
            ("BATTLE ANIMATION", on(o.animation).into()),
            ("BATTLE STYLE", if o.shift { "SHIFT" } else { "SET" }.into()),
            ("WIDESCREEN", on(o.widescreen).into()),
            ("RUN WITH B", on(o.run).into()),
            ("VIEW", if o.voxel { "VOXEL" } else { "2D" }.into()),
        ];
        ink.frame_box(frame, 0, 0, 19, 17);
        for (i, (name, value)) in rows.iter().enumerate() {
            let y = 1 + i as i32 * 2;
            ink.text(frame, name, 2, y);
            ink.text(frame, &format!(":{value}"), 11, y + 1);
        }
        ink.text(frame, "CANCEL", 2, 15);
        ink.cursor(frame, 1, 1 + self.cursor.index() as i32 * 2);
    }
}

fn change(o: &mut Options, row: usize, dir: i32) {
    match row {
        0 => {
            let all = [TextSpeed::Fast, TextSpeed::Medium, TextSpeed::Slow];
            let i = all.iter().position(|s| *s == o.text_speed).unwrap_or(1) as i32;
            o.text_speed = all[(i + dir.signum()).clamp(0, 2) as usize];
        }
        1 => o.animation = !o.animation,
        2 => o.shift = !o.shift,
        3 => o.widescreen = !o.widescreen,
        4 => o.run = !o.run,
        5 => o.voxel = !o.voxel,
        _ => {}
    }
}

/// The trainer card: name, money, Pokédex, time played and the badges.
pub struct Card;

impl Card {
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        palette: &Palette,
        name: &str,
        money: u32,
        caught: usize,
        ticks: u64,
        badges: &[String],
    ) -> Result<(), String> {
        ink.rect(frame, 0, 0, 160, 144, 0);
        ink.frame_box(frame, 0, 0, 19, 9);
        ink.text(frame, &format!("NAME/{name}"), 2, 2);
        ink.text(frame, &format!("MONEY/${money}"), 2, 4);
        ink.text(frame, &format!("POKéDEX/{caught}"), 2, 6);
        let mins = ticks / 60 / 60;
        ink.text(
            frame,
            &format!("TIME/{:>3}:{:02}", mins / 60, mins % 60),
            2,
            8,
        );
        if data.content.exists(paths::PLAYER_FRONT) {
            let t = tex.get(&data.content, paths::PLAYER_FRONT, palette, true)?;
            frame.push(CanvasQuad::new(t.id, [0, 0, t.w, t.h], [104, 12]));
        }
        ink.frame_box(frame, 0, 10, 19, 17);
        ink.text(frame, "BADGES", 2, 11);
        // The eight badges in two rows; the badges.png column has each leader's face, then
        // the badge.
        let names = [
            "BOULDERBADGE",
            "CASCADEBADGE",
            "THUNDERBADGE",
            "RAINBOWBADGE",
            "SOULBADGE",
            "MARSHBADGE",
            "VOLCANOBADGE",
            "EARTHBADGE",
        ];
        let sheet = if data.content.exists(paths::BADGES) {
            Some(tex.get(&data.content, paths::BADGES, palette, true)?)
        } else {
            None
        };
        for (i, b) in names.iter().enumerate() {
            let x = 16 + (i as i32 % 4) * 34;
            let y = 98 + (i as i32 / 4) * 20;
            ink.text_px(frame, &(i + 1).to_string(), x - 8, y + 4);
            match (&sheet, badges.iter().any(|h| h == b)) {
                (Some(t), true) => {
                    let src = [0, (i as u32 * 2 + 1) * 16, 16, 16];
                    frame.push(CanvasQuad::new(t.id, src, [x, y]));
                }
                _ => ink.rect(frame, x + 4, y + 4, 8, 8, 1),
            }
        }
        Ok(())
    }
}

/// One thing the intro does.
#[derive(Clone, Debug, PartialEq)]
enum Beat {
    /// Shows a picture (a pack path), or none.
    Pic(Option<String>),
    Say(Dialogue),
    /// Picks the player's (false) or the rival's (true) name.
    Name(bool),
}

/// The new game's intro: the professor's welcome and the two names, picked from a default or
/// typed on the letter grid.
pub struct Intro {
    beats: VecDeque<Beat>,
    pic: Option<String>,
    text: Option<TextBox>,
    /// Choosing between NEW NAME and the default, for the player (false) or rival (true).
    choosing: Option<(bool, MenuCursor)>,
    entry: Option<(bool, NameEntry)>,
    pub player: String,
    pub rival: String,
}

impl Intro {
    pub fn new(data: &GameData) -> Self {
        let say = |label: &str, own: &str| {
            if data.texts.contains_key(label) {
                data.text(label)
            } else {
                Dialogue::line(own)
            }
        };
        let mut oak2 = say("_OakSpeechText2A", "This world is home to");
        oak2.append(&say("_OakSpeechText2B", "creatures of every kind."));
        let beats = VecDeque::from([
            Beat::Pic(Some(paths::trainer_pic("prof.oak"))),
            Beat::Say(say("_OakSpeechText1", "Welcome! I study creatures.")),
            Beat::Pic(Some(paths::front("nidorino"))),
            Beat::Say(oak2),
            Beat::Pic(Some(paths::PLAYER_FRONT.to_string())),
            Beat::Say(say("_IntroducePlayerText", "First, what is your name?")),
            Beat::Name(false),
            Beat::Pic(Some(paths::trainer_pic("rival1"))),
            Beat::Say(say("_IntroduceRivalText", "And this boy's name?")),
            Beat::Name(true),
            Beat::Pic(Some(paths::PLAYER_FRONT.to_string())),
            Beat::Say(say("_OakSpeechText3", "{PLAYER}! Your journey starts now!")),
        ]);
        Self {
            beats,
            pic: None,
            text: None,
            choosing: None,
            entry: None,
            player: "RED".into(),
            rival: "BLUE".into(),
        }
    }

    /// Whether the naming grid is open, for bots and tests.
    pub fn naming(&self) -> Option<&NameEntry> {
        self.entry.as_ref().map(|(_, e)| e)
    }

    /// Whether the NEW NAME or default menu is open.
    pub fn choosing(&self) -> Option<usize> {
        self.choosing.as_ref().map(|(_, m)| m.index())
    }

    /// One tick; returns true when the intro is over.
    pub fn tick(&mut self, pad: &Pad) -> bool {
        if let Some(tb) = &mut self.text {
            tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
            if tb.done() {
                self.text = None;
            }
            return false;
        }
        if let Some((rival, menu)) = &mut self.choosing {
            if let Some((_, dy)) = pad.dir_pressed() {
                menu.step(0, dy);
            }
            if pad.a_pressed {
                let rival = *rival;
                if menu.index() == 0 {
                    self.entry = Some((rival, NameEntry::letters(7)));
                } else if rival {
                    self.rival = "BLUE".into();
                } else {
                    self.player = "RED".into();
                }
                self.choosing = None;
            }
            return false;
        }
        if let Some((rival, entry)) = &mut self.entry {
            if let Some((dx, dy)) = pad.dir_pressed() {
                entry.step(dx, dy);
            }
            if pad.b_pressed {
                entry.delete();
            }
            let done = if pad.start_pressed {
                true
            } else if pad.a_pressed {
                entry.press() == EntryPress::Done
            } else {
                false
            };
            if done {
                let name = entry.name().trim().to_string();
                let rival = *rival;
                let fallback = if rival { "BLUE" } else { "RED" };
                let name = if name.is_empty() {
                    fallback.into()
                } else {
                    name
                };
                if rival {
                    self.rival = name;
                } else {
                    self.player = name;
                }
                self.entry = None;
            }
            return false;
        }
        match self.beats.pop_front() {
            None => true,
            Some(Beat::Pic(p)) => {
                self.pic = p;
                false
            }
            Some(Beat::Say(d)) => {
                let (p, r) = (self.player.clone(), self.rival.clone());
                let d = d.fill(|k| match k {
                    "PLAYER" => Some(p.clone()),
                    "RIVAL" => Some(r.clone()),
                    _ => None,
                });
                self.text = Some(TextBox::new(d, text_box_params()));
                false
            }
            Some(Beat::Name(rival)) => {
                self.choosing = Some((rival, MenuCursor::list(2)));
                false
            }
        }
    }

    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        tex: &mut Textures,
        data: &GameData,
        palette: &Palette,
    ) -> Result<(), String> {
        ink.rect(frame, 0, 0, 160, 144, 0);
        if let Some((rival, entry)) = &self.entry {
            draw_entry(frame, ink, entry, *rival);
            return Ok(());
        }
        if let Some(p) = &self.pic {
            if data.content.exists(p) {
                let t = tex.get(&data.content, p, palette, true)?;
                let x = if self.choosing.is_some() { 100 } else { 80 } - t.w as i32 / 2;
                frame.push(CanvasQuad::new(
                    t.id,
                    [0, 0, t.w, t.h],
                    [x, 88 - t.h as i32],
                ));
            }
        }
        if let Some((rival, menu)) = &self.choosing {
            ink.frame_box(frame, 0, 0, 10, 5);
            ink.text(frame, "NEW NAME", 2, 2);
            ink.text(frame, if *rival { "BLUE" } else { "RED" }, 2, 4);
            ink.cursor(frame, 1, 2 + menu.index() as i32 * 2);
        }
        if let Some(tb) = &self.text {
            Overworld::draw_text_box(frame, ink, tb.rows(), tb.waiting(), 20);
        }
        Ok(())
    }
}

/// The letter grid for typing a name.
fn draw_entry(frame: &mut CanvasFrame, ink: &Ink, e: &NameEntry, rival: bool) {
    ink.text(
        frame,
        if rival { "RIVAL's NAME?" } else { "YOUR NAME?" },
        0,
        1,
    );
    let mut shown = e.name().to_string();
    let len = shown.chars().count();
    if len < e.max_len() {
        shown.push_str(&"_".repeat(e.max_len() - len));
    }
    ink.text(frame, &shown, 10, 3);
    ink.frame_box(frame, 0, 4, 19, 15);
    for (i, key) in e.keys().iter().enumerate() {
        let (col, row) = ((i % e.columns()) as i32, (i / e.columns()) as i32);
        let (x, y) = (2 + col * 2, 5 + row * 2);
        let label = match key {
            EntryKey::Char(_) => e.shown(*key).map(String::from).unwrap_or_default(),
            EntryKey::Done => "ED".into(),
            EntryKey::Delete => "DEL".into(),
            EntryKey::Case => if e.lower() {
                "UPPER CASE"
            } else {
                "lower case"
            }
            .into(),
        };
        ink.text(frame, &label, x, y);
        if i == e.index() {
            ink.cursor(frame, x - 1, y);
        }
    }
}

/// A count chosen with up and down (one) and left and right (ten).
fn step_count(pad: &Pad, n: &mut u32, max: u32) {
    if let Some((dx, dy)) = pad.dir_pressed() {
        let by = if dx != 0 { 10 * dx } else { -dy };
        *n = (*n as i32 + by).clamp(1, max.max(1) as i32) as u32;
    }
}

/// A box with a text box's rows: the menu's own messages.
struct Talk {
    text: Option<TextBox>,
    held: Vec<String>,
}

impl Talk {
    fn new() -> Self {
        Self {
            text: None,
            held: Vec::new(),
        }
    }

    fn say(&mut self, d: Dialogue) {
        self.text = Some(TextBox::new(d, text_box_params()));
    }

    /// Ticks the text; returns true while it is showing.
    fn tick(&mut self, pad: &Pad) -> bool {
        let Some(tb) = &mut self.text else {
            return false;
        };
        tb.tick(pad.a_pressed || pad.b_pressed, pad.a || pad.b);
        if tb.done() {
            self.held = tb.rows().to_vec();
            self.text = None;
        }
        true
    }

    fn draw(&self, frame: &mut CanvasFrame, ink: &Ink) {
        match &self.text {
            Some(tb) => Overworld::draw_text_box(frame, ink, tb.rows(), tb.waiting(), 20),
            None if !self.held.is_empty() => {
                Overworld::draw_text_box(frame, ink, &self.held, false, 20)
            }
            None => {}
        }
    }
}

/// A list of `(label, right)` in a box from tile (`c0`, `r0`) to (`c1`, `r1`), with the
/// cursor and CANCEL last.
fn draw_list(
    frame: &mut CanvasFrame,
    ink: &Ink,
    rows: &[(String, String)],
    cursor: &MenuCursor,
    (c0, r0, c1, r1): (i32, i32, i32, i32),
) {
    ink.frame_box(frame, c0, r0, c1, r1);
    for (row, i) in cursor.visible().enumerate() {
        let y = r0 + 2 + row as i32 * 2;
        match rows.get(i) {
            Some((label, right)) => {
                ink.text(frame, label, c0 + 2, y);
                if !right.is_empty() {
                    let w = right.chars().count() as i32;
                    ink.text(frame, right, c1 - w, y + 1);
                }
            }
            None => ink.text(frame, "CANCEL", c0 + 2, y),
        }
    }
    ink.cursor(frame, c0 + 1, r0 + 2 + cursor.visible_index() as i32 * 2);
}

/// Adds `count` of an item to a bag of `limit` kinds; false when there is no room.
pub fn add_item(bag: &mut Vec<(String, u32)>, item: &str, count: u32, limit: usize) -> bool {
    if let Some(entry) = bag.iter_mut().find(|(id, _)| id == item) {
        if entry.1 + count > 99 {
            return false;
        }
        entry.1 += count;
        return true;
    }
    if bag.len() >= limit {
        return false;
    }
    bag.push((item.to_string(), count));
    true
}

/// Takes `count` of an item; false when there are not that many.
pub fn take_items(bag: &mut Vec<(String, u32)>, item: &str, count: u32) -> bool {
    let Some(i) = bag.iter().position(|(id, _)| id == item) else {
        return false;
    };
    if bag[i].1 < count {
        return false;
    }
    bag[i].1 -= count;
    if bag[i].1 == 0 {
        bag.remove(i);
    }
    true
}

/// How many kinds of item the bag holds, as the original.
pub const BAG_KINDS: usize = 20;
/// How many kinds the PC's item storage holds.
pub const PC_KINDS: usize = 50;
/// Boxes and creatures a box holds.
pub const BOXES: usize = 12;
pub const BOX_SIZE: usize = 20;

#[derive(Clone, Debug, PartialEq)]
enum MartView {
    Top,
    Buy,
    Sell,
    Count { item: String, buying: bool },
    Confirm { item: String, n: u32, buying: bool },
    Leaving,
}

/// A shop: BUY, SELL or QUIT, with the shop's items and the bag.
pub struct Mart {
    items: Vec<String>,
    view: MartView,
    top: MenuCursor,
    list: MenuCursor,
    yes_no: MenuCursor,
    count: u32,
    talk: Talk,
    /// Items bought, for checks.
    pub bought: u32,
}

impl Mart {
    pub fn new(data: &GameData, items: Vec<String>) -> Self {
        let mut talk = Talk::new();
        talk.say(data.text("_PokemartGreetingText").with_end(End::Hold));
        Self {
            items,
            view: MartView::Top,
            top: MenuCursor::list(3),
            list: MenuCursor::list(1),
            yes_no: MenuCursor::list(2),
            count: 1,
            talk,
            bought: 0,
        }
    }

    /// What the shop shows: `top`, `buy`, `sell`, `count`, `confirm` or `text`, and the cursor.
    pub fn view(&self) -> (&'static str, usize) {
        if self.talk.text.is_some() {
            return ("text", 0);
        }
        match self.view {
            MartView::Top => ("top", self.top.index()),
            MartView::Buy => ("buy", self.list.index()),
            MartView::Sell => ("sell", self.list.index()),
            MartView::Count { .. } => ("count", self.count as usize),
            MartView::Confirm { .. } => ("confirm", self.yes_no.index()),
            MartView::Leaving => ("text", 0),
        }
    }

    /// The items for sale, in order.
    pub fn items(&self) -> &[String] {
        &self.items
    }

    /// One tick; returns true when the player has left.
    pub fn tick(
        &mut self,
        pad: &Pad,
        data: &GameData,
        bag: &mut Vec<(String, u32)>,
        money: &mut u32,
    ) -> bool {
        if self.talk.tick(pad) {
            return false;
        }
        let dy = pad.dir_pressed().map_or(0, |(_, dy)| dy);
        match self.view.clone() {
            MartView::Leaving => return true,
            MartView::Top => {
                self.top.step(0, dy);
                if pad.b_pressed || (pad.a_pressed && self.top.index() == 2) {
                    self.talk.say(data.text("_PokemartThankYouText"));
                    self.view = MartView::Leaving;
                } else if pad.a_pressed && self.top.index() == 0 {
                    self.list = MenuCursor::list(self.items.len() + 1).windowed(4);
                    self.talk
                        .say(data.text("_PokemartBuyingGreetingText").with_end(End::Hold));
                    self.view = MartView::Buy;
                } else if pad.a_pressed {
                    if bag.is_empty() {
                        self.talk.say(data.text("_PokemartItemBagEmptyText"));
                    } else {
                        self.list = MenuCursor::list(bag.len() + 1).windowed(4);
                        self.talk
                            .say(data.text("_PokemonSellingGreetingText").with_end(End::Hold));
                        self.view = MartView::Sell;
                    }
                }
            }
            MartView::Buy | MartView::Sell => {
                let buying = self.view == MartView::Buy;
                self.list.step(0, dy);
                let picked = if buying {
                    self.items.get(self.list.index()).cloned()
                } else {
                    bag.get(self.list.index()).map(|(id, _)| id.clone())
                };
                if pad.b_pressed || (pad.a_pressed && picked.is_none()) {
                    self.talk
                        .say(data.text("_PokemartAnythingElseText").with_end(End::Hold));
                    self.view = MartView::Top;
                } else if let (true, Some(item)) = (pad.a_pressed, picked) {
                    if !buying && data.price(&item) == 0 {
                        self.talk.say(data.text("_PokemartUnsellableItemText"));
                    } else {
                        self.count = 1;
                        self.view = MartView::Count { item, buying };
                    }
                }
            }
            MartView::Count { item, buying } => {
                let price = data.price(&item);
                let max = if buying {
                    (*money / price.max(1)).clamp(1, 99)
                } else {
                    bag.iter()
                        .find(|(id, _)| *id == item)
                        .map_or(1, |(_, n)| *n)
                };
                step_count(pad, &mut self.count, max);
                if pad.b_pressed {
                    self.view = if buying {
                        MartView::Buy
                    } else {
                        MartView::Sell
                    };
                } else if pad.a_pressed {
                    let n = self.count;
                    let name = data.item_name(&item);
                    let total = if buying { price * n } else { price / 2 * n };
                    let label = if buying {
                        "_PokemartTellBuyPriceText"
                    } else {
                        "_PokemartTellSellPriceText"
                    };
                    self.talk.say(
                        data.text(label)
                            .fill(|k| match k {
                                "STRING" => Some(name.clone()),
                                "NUM" => Some(total.to_string()),
                                _ => None,
                            })
                            .with_end(End::Hold),
                    );
                    self.yes_no.select(0);
                    self.view = MartView::Confirm { item, n, buying };
                }
            }
            MartView::Confirm { item, n, buying } => {
                self.yes_no.step(0, dy);
                if !(pad.a_pressed || pad.b_pressed) {
                    return false;
                }
                let yes = pad.a_pressed && self.yes_no.index() == 0;
                let back = if buying {
                    MartView::Buy
                } else {
                    MartView::Sell
                };
                if !yes {
                    self.talk
                        .say(data.text("_PokemartAnythingElseText").with_end(End::Hold));
                    self.view = back;
                    return false;
                }
                let price = data.price(&item);
                if buying {
                    let total = price * n;
                    if *money < total {
                        self.talk.say(data.text("_PokemartNotEnoughMoneyText"));
                    } else if !add_item(bag, &item, n, BAG_KINDS) {
                        self.talk.say(data.text("_PokemartItemBagFullText"));
                    } else {
                        *money -= total;
                        self.bought += n;
                        self.talk.say(data.text("_PokemartBoughtItemText"));
                    }
                } else if take_items(bag, &item, n) {
                    *money = (*money + price / 2 * n).min(999_999);
                    self.list.set_items(bag.len() + 1);
                    self.talk.say(data.text("_PokemartThankYouText"));
                }
                self.view = back;
            }
        }
        false
    }

    pub fn draw(
        &self,
        frame: &mut CanvasFrame,
        ink: &Ink,
        data: &GameData,
        bag: &[(String, u32)],
        money: u32,
    ) {
        // The money, top right, always.
        ink.frame_box(frame, 11, 0, 19, 2);
        ink.text(frame, &format!("${money:>6}"), 12, 1);
        let top = |frame: &mut CanvasFrame| {
            ink.frame_box(frame, 0, 0, 10, 6);
            ink.text(frame, "BUY", 2, 1);
            ink.text(frame, "SELL", 2, 3);
            ink.text(frame, "QUIT", 2, 5);
        };
        match &self.view {
            MartView::Top | MartView::Leaving => {
                top(frame);
                if self.talk.text.is_none() && self.view == MartView::Top {
                    ink.cursor(frame, 1, 1 + self.top.index() as i32 * 2);
                }
            }
            view => {
                let buying = matches!(
                    view,
                    MartView::Buy
                        | MartView::Count { buying: true, .. }
                        | MartView::Confirm { buying: true, .. }
                );
                let rows: Vec<(String, String)> = if buying {
                    self.items
                        .iter()
                        .map(|i| (data.item_name(i), format!("${}", data.price(i))))
                        .collect()
                } else {
                    bag.iter()
                        .map(|(i, n)| (data.item_name(i), format!("*{n:>2}")))
                        .collect()
                };
                draw_list(frame, ink, &rows, &self.list, (4, 2, 19, 11));
                if let MartView::Count { item, buying } = view {
                    let price = data.price(item);
                    let each = if *buying { price } else { price / 2 };
                    ink.frame_box(frame, 7, 9, 19, 11);
                    ink.text(frame, &format!("*{:02}", self.count), 8, 10);
                    ink.text(frame, &format!("${:>6}", each * self.count), 12, 10);
                }
            }
        }
        self.talk.draw(frame, ink);
        if matches!(self.view, MartView::Confirm { .. }) && self.talk.text.is_none() {
            crate::learn::draw_yes_no(frame, ink, &self.yes_no);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum PcView {
    Top,
    Boxes,
    Items,
    /// A list to pick from: creatures to withdraw, deposit or release, a box, or items to
    /// withdraw, deposit or toss.
    List(PcList),
    Count(PcList, usize),
    ConfirmRelease(usize),
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcList {
    Withdraw,
    Deposit,
    Release,
    ChangeBox,
    WithdrawItem,
    DepositItem,
    TossItem,
}

/// What the PC works on.
pub struct PcSide<'a> {
    pub party: &'a mut Vec<Mon>,
    pub boxes: &'a mut Vec<Vec<Mon>>,
    pub current_box: &'a mut usize,
    pub bag: &'a mut Vec<(String, u32)>,
    pub items: &'a mut Vec<(String, u32)>,
    /// Whether the player has met the PC's maker (the menu says whose PC it is).
    pub met_bill: bool,
    pub player: &'a str,
}

/// A PC: the creature storage (withdraw, deposit, release, change box) and the player's item
/// storage.
pub struct Pc {
    view: PcView,
    menu: MenuCursor,
    list: MenuCursor,
    yes_no: MenuCursor,
    count: u32,
    talk: Talk,
}

impl Pc {
    pub fn new(data: &GameData, player: &str) -> Self {
        let mut talk = Talk::new();
        let p = player.to_string();
        talk.say(
            data.text("_TurnedOnPC1Text")
                .fill(|k| (k == "PLAYER").then(|| p.clone())),
        );
        Self {
            view: PcView::Top,
            menu: MenuCursor::list(3),
            list: MenuCursor::list(1),
            yes_no: MenuCursor::list(2),
            count: 1,
            talk,
        }
    }

    /// What it shows: `top`, `boxes`, `items`, `list`, `count`, `confirm` or `text`, and the
    /// cursor.
    pub fn view(&self) -> (&'static str, usize) {
        if self.talk.text.is_some() {
            return ("text", 0);
        }
        match self.view {
            PcView::Top => ("top", self.menu.index()),
            PcView::Boxes => ("boxes", self.menu.index()),
            PcView::Items => ("items", self.menu.index()),
            PcView::List(_) => ("list", self.list.index()),
            PcView::Count(..) => ("count", self.count as usize),
            PcView::ConfirmRelease(_) => ("confirm", self.yes_no.index()),
            PcView::Off => ("text", 0),
        }
    }

    fn open(&mut self, list: PcList, side: &PcSide<'_>) {
        let n = match list {
            PcList::Withdraw | PcList::Release => side.boxes[*side.current_box].len(),
            PcList::Deposit => side.party.len(),
            PcList::ChangeBox => BOXES,
            PcList::WithdrawItem | PcList::TossItem => side.items.len(),
            PcList::DepositItem => side.bag.len(),
        };
        self.list = MenuCursor::list(n + 1).windowed(5);
        if list == PcList::ChangeBox {
            self.list.select(*side.current_box);
        }
        self.view = PcView::List(list);
    }

    /// One tick; returns true when the PC is off.
    pub fn tick(&mut self, pad: &Pad, data: &GameData, side: &mut PcSide<'_>) -> bool {
        if self.talk.tick(pad) {
            return false;
        }
        let dy = pad.dir_pressed().map_or(0, |(_, dy)| dy);
        let line = |a: String, b: &str| Dialogue::line(a).then(Break::Next, b.to_string());
        match self.view.clone() {
            PcView::Off => return true,
            PcView::Top => {
                self.menu.step(0, dy);
                if pad.b_pressed || (pad.a_pressed && self.menu.index() == 2) {
                    self.view = PcView::Off;
                    return true;
                }
                if pad.a_pressed && self.menu.index() == 0 {
                    let label = if side.met_bill {
                        "_AccessedBillsPCText"
                    } else {
                        "_AccessedSomeonesPCText"
                    };
                    self.talk.say(data.text(label));
                    self.menu = MenuCursor::list(5);
                    self.view = PcView::Boxes;
                } else if pad.a_pressed {
                    self.talk.say(data.text("_AccessedMyPCText"));
                    self.menu = MenuCursor::list(4);
                    self.view = PcView::Items;
                }
            }
            PcView::Boxes => {
                self.menu.step(0, dy);
                if pad.b_pressed || (pad.a_pressed && self.menu.index() == 4) {
                    self.menu = MenuCursor::list(3);
                    self.view = PcView::Top;
                } else if pad.a_pressed {
                    let list = [
                        PcList::Withdraw,
                        PcList::Deposit,
                        PcList::Release,
                        PcList::ChangeBox,
                    ][self.menu.index()];
                    let empty_box = side.boxes[*side.current_box].is_empty();
                    match list {
                        PcList::Withdraw | PcList::Release if empty_box => self
                            .talk
                            .say(line("What? There are".into(), "no POKéMON here!")),
                        PcList::Withdraw if side.party.len() >= 6 => self
                            .talk
                            .say(line("You can't take any".into(), "more POKéMON.")),
                        _ => self.open(list, side),
                    }
                }
            }
            PcView::Items => {
                self.menu.step(0, dy);
                if pad.b_pressed || (pad.a_pressed && self.menu.index() == 3) {
                    self.menu = MenuCursor::list(3);
                    self.view = PcView::Top;
                } else if pad.a_pressed {
                    let list = [PcList::WithdrawItem, PcList::DepositItem, PcList::TossItem]
                        [self.menu.index()];
                    let empty = match list {
                        PcList::DepositItem => side.bag.is_empty(),
                        _ => side.items.is_empty(),
                    };
                    if empty {
                        self.talk.say(Dialogue::line("There is nothing here."));
                    } else {
                        self.open(list, side);
                    }
                }
            }
            PcView::List(list) => {
                self.list.step(0, dy);
                let i = self.list.index();
                let cancel = i + 1 >= self.list.items();
                if pad.b_pressed || (pad.a_pressed && cancel) {
                    self.view = match list {
                        PcList::WithdrawItem | PcList::DepositItem | PcList::TossItem => {
                            PcView::Items
                        }
                        _ => PcView::Boxes,
                    };
                    return false;
                }
                if !pad.a_pressed {
                    return false;
                }
                let current = *side.current_box;
                match list {
                    PcList::Withdraw => {
                        if side.party.len() >= 6 {
                            self.talk
                                .say(line("You can't take any".into(), "more POKéMON."));
                        } else {
                            let mon = side.boxes[current].remove(i);
                            self.talk
                                .say(line(format!("{} is", mon.nick), "taken out."));
                            side.party.push(mon);
                            self.view = PcView::Boxes;
                        }
                    }
                    PcList::Deposit => {
                        if side.party.len() <= 1 {
                            self.talk
                                .say(line("You can't deposit".into(), "the last POKéMON!"));
                        } else if side.boxes[current].len() >= BOX_SIZE {
                            self.talk
                                .say(line("Oops! This box is".into(), "full of POKéMON."));
                        } else {
                            let mon = side.party.remove(i);
                            self.talk
                                .say(line(format!("{} was", mon.nick), "stored in the box."));
                            side.boxes[current].push(mon);
                            self.view = PcView::Boxes;
                        }
                    }
                    PcList::Release => {
                        self.yes_no.select(1);
                        let nick = side.boxes[current][i].nick.clone();
                        self.talk.say(
                            line(format!("Once released, {nick}"), "is gone forever. OK?")
                                .with_end(End::Hold),
                        );
                        self.view = PcView::ConfirmRelease(i);
                    }
                    PcList::ChangeBox => {
                        *side.current_box = i.min(BOXES - 1);
                        self.talk
                            .say(line(format!("Switched to BOX {}.", i + 1), ""));
                        self.view = PcView::Boxes;
                    }
                    PcList::WithdrawItem | PcList::DepositItem | PcList::TossItem => {
                        self.count = 1;
                        self.view = PcView::Count(list, i);
                    }
                }
            }
            PcView::Count(list, i) => {
                let from: &Vec<(String, u32)> = match list {
                    PcList::DepositItem => side.bag,
                    _ => side.items,
                };
                let Some((item, have)) = from.get(i).cloned() else {
                    self.view = PcView::Items;
                    return false;
                };
                step_count(pad, &mut self.count, have);
                if pad.b_pressed {
                    self.view = PcView::List(list);
                } else if pad.a_pressed {
                    let n = self.count;
                    let name = data.item_name(&item);
                    let done = match list {
                        PcList::WithdrawItem => {
                            if add_item(side.bag, &item, n, BAG_KINDS) {
                                take_items(side.items, &item, n);
                                Some(line(format!("Withdrew {name}."), ""))
                            } else {
                                None
                            }
                        }
                        PcList::DepositItem => {
                            if add_item(side.items, &item, n, PC_KINDS) {
                                take_items(side.bag, &item, n);
                                Some(line(format!("{name} was"), "stored via PC."))
                            } else {
                                None
                            }
                        }
                        _ => {
                            take_items(side.items, &item, n);
                            Some(line(format!("Threw away {name}."), ""))
                        }
                    };
                    match done {
                        Some(d) => self.talk.say(d),
                        None => self
                            .talk
                            .say(line("There's no more".into(), "room for items.")),
                    }
                    self.view = PcView::Items;
                }
            }
            PcView::ConfirmRelease(i) => {
                self.yes_no.step(0, dy);
                if pad.a_pressed || pad.b_pressed {
                    if pad.a_pressed && self.yes_no.index() == 0 {
                        let current = *side.current_box;
                        if i < side.boxes[current].len() {
                            let mon = side.boxes[current].remove(i);
                            self.talk
                                .say(line(format!("{} was released", mon.nick), "outside. Bye!"));
                        }
                    }
                    self.view = PcView::Boxes;
                }
            }
        }
        false
    }

    pub fn draw(&self, frame: &mut CanvasFrame, ink: &Ink, data: &GameData, side: &PcSide<'_>) {
        let menu = |frame: &mut CanvasFrame, items: &[String], cursor: Option<usize>| {
            let w = items.iter().map(|s| s.chars().count()).max().unwrap_or(4) as i32;
            ink.frame_box(frame, 0, 0, w + 3, items.len() as i32 * 2 + 1);
            for (i, s) in items.iter().enumerate() {
                ink.text(frame, s, 2, 1 + i as i32 * 2);
            }
            if let Some(c) = cursor {
                ink.cursor(frame, 1, 1 + c as i32 * 2);
            }
        };
        let idle = self.talk.text.is_none();
        let current = *side.current_box;
        match &self.view {
            PcView::Top | PcView::Off => {
                let whose = if side.met_bill {
                    "BILL's PC"
                } else {
                    "SOMEONE's PC"
                };
                let items = [
                    whose.to_string(),
                    format!("{}'s PC", side.player),
                    "LOG OFF".into(),
                ];
                menu(frame, &items, idle.then(|| self.menu.index()));
            }
            PcView::Boxes => {
                let items = [
                    "WITHDRAW PKMN".to_string(),
                    "DEPOSIT PKMN".into(),
                    "RELEASE PKMN".into(),
                    "CHANGE BOX".into(),
                    "SEE YA!".into(),
                ];
                menu(frame, &items, idle.then(|| self.menu.index()));
                ink.frame_box(frame, 11, 12 - 3, 19, 11);
                ink.text(frame, &format!("BOX {}", current + 1), 12, 10);
            }
            PcView::Items => {
                let items = [
                    "WITHDRAW ITEM".to_string(),
                    "DEPOSIT ITEM".into(),
                    "TOSS ITEM".into(),
                    "LOG OFF".into(),
                ];
                menu(frame, &items, idle.then(|| self.menu.index()));
            }
            PcView::List(list) | PcView::Count(list, _) => {
                let rows: Vec<(String, String)> = match list {
                    PcList::Withdraw | PcList::Release => side.boxes[current]
                        .iter()
                        .map(|m| (m.nick.clone(), format!("L{}", m.level)))
                        .collect(),
                    PcList::Deposit => side
                        .party
                        .iter()
                        .map(|m| (m.nick.clone(), format!("L{}", m.level)))
                        .collect(),
                    PcList::ChangeBox => (1..=BOXES)
                        .map(|b| (format!("BOX {b}"), format!("{}", side.boxes[b - 1].len())))
                        .collect(),
                    PcList::DepositItem => side
                        .bag
                        .iter()
                        .map(|(i, n)| (data.item_name(i), format!("*{n:>2}")))
                        .collect(),
                    _ => side
                        .items
                        .iter()
                        .map(|(i, n)| (data.item_name(i), format!("*{n:>2}")))
                        .collect(),
                };
                draw_list(frame, ink, &rows, &self.list, (4, 0, 19, 11));
                if let PcView::Count(..) = &self.view {
                    ink.frame_box(frame, 14, 9, 19, 11);
                    ink.text(frame, &format!("*{:02}", self.count), 15, 10);
                }
            }
            PcView::ConfirmRelease(_) => {}
        }
        self.talk.draw(frame, ink);
        if matches!(self.view, PcView::ConfirmRelease(_)) && idle {
            crate::learn::draw_yes_no(frame, ink, &self.yes_no);
        }
    }
}

/// The party list for using an item in the field: picks a creature.
pub struct UseOn {
    pub item: String,
    cursor: MenuCursor,
}

impl UseOn {
    pub fn new(item: &str, party: &[Mon]) -> Self {
        Self {
            item: item.to_string(),
            cursor: MenuCursor::list(party.len().max(1)),
        }
    }

    pub fn index(&self) -> usize {
        self.cursor.index()
    }

    /// One tick: `Some(Some(i))` once a creature is picked, `Some(None)` when cancelled.
    pub fn tick(&mut self, pad: &Pad) -> Option<Option<usize>> {
        if let Some((_, dy)) = pad.dir_pressed() {
            self.cursor.step(0, dy);
        }
        if pad.b_pressed {
            return Some(None);
        }
        pad.a_pressed.then_some(Some(self.cursor.index()))
    }

    pub fn draw(&self, frame: &mut CanvasFrame, ink: &Ink, data: &GameData, party: &[Mon]) {
        draw_party_list(
            frame,
            ink,
            data,
            party,
            &self.cursor,
            "Use item on which\nPOKéMON?",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Held;

    fn press(prev: &mut Pad, held: Held) -> Pad {
        let p = Pad::next(prev, held);
        *prev = Pad::next(&p, Held::default());
        p
    }

    fn shop() -> GameData {
        let mut data = crate::fight::tests::fixture();
        for (id, price) in [("POTION", 300), ("POKE_BALL", 200), ("OAKS_PARCEL", 0)] {
            data.items.names.insert(id.into(), id.into());
            data.items.prices.insert(id.into(), price);
        }
        data
    }

    /// Ticks `m` with `held` once and then idle until its text is gone.
    fn run(
        m: &mut Mart,
        data: &GameData,
        bag: &mut Vec<(String, u32)>,
        money: &mut u32,
        held: Held,
    ) -> bool {
        let mut prev = Pad::idle();
        let p = press(&mut prev, held);
        if m.tick(&p, data, bag, money) {
            return true;
        }
        for _ in 0..400 {
            if m.view().0 != "text" {
                return false;
            }
            let p = press(&mut prev, Held::a());
            if m.tick(&p, data, bag, money) {
                return true;
            }
        }
        false
    }

    #[test]
    fn buying_takes_money_and_selling_pays_half() {
        let data = shop();
        let mut m = Mart::new(&data, vec!["POKE_BALL".into(), "POTION".into()]);
        let (mut bag, mut money) = (vec![("OAKS_PARCEL".to_string(), 1)], 1000u32);
        run(&mut m, &data, &mut bag, &mut money, Held::default());
        assert_eq!(m.view().0, "top");
        // BUY, the second item (POTION), three of them.
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view().0, "buy");
        run(
            &mut m,
            &data,
            &mut bag,
            &mut money,
            Held::toward(euc_gameplay::grid::Dir4::Down),
        );
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view().0, "count");
        for _ in 0..2 {
            run(
                &mut m,
                &data,
                &mut bag,
                &mut money,
                Held::toward(euc_gameplay::grid::Dir4::Up),
            );
        }
        assert_eq!(m.view(), ("count", 3));
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view().0, "confirm");
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(money, 100);
        assert!(bag.contains(&("POTION".to_string(), 3)));
        // More than the money allows: the count stops at what can be paid for.
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view(), ("count", 1));
        run(&mut m, &data, &mut bag, &mut money, Held::b());
        run(&mut m, &data, &mut bag, &mut money, Held::b());
        assert_eq!(m.view().0, "top");
        // SELL: the parcel has no price; a potion sells for half.
        run(
            &mut m,
            &data,
            &mut bag,
            &mut money,
            Held::toward(euc_gameplay::grid::Dir4::Down),
        );
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view().0, "sell");
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(m.view().0, "sell", "the parcel cannot be sold");
        run(
            &mut m,
            &data,
            &mut bag,
            &mut money,
            Held::toward(euc_gameplay::grid::Dir4::Down),
        );
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        run(&mut m, &data, &mut bag, &mut money, Held::a());
        assert_eq!(money, 250);
        assert!(bag.contains(&("POTION".to_string(), 2)));
    }

    #[test]
    fn bags_stack_to_99_and_hold_twenty_kinds() {
        let mut bag = Vec::new();
        assert!(add_item(&mut bag, "POTION", 98, BAG_KINDS));
        assert!(add_item(&mut bag, "POTION", 1, BAG_KINDS));
        assert!(!add_item(&mut bag, "POTION", 1, BAG_KINDS));
        for i in 0..19 {
            assert!(add_item(&mut bag, &format!("ITEM{i}"), 1, BAG_KINDS));
        }
        assert!(!add_item(&mut bag, "ANOTHER", 1, BAG_KINDS));
        assert!(take_items(&mut bag, "POTION", 99));
        assert!(!take_items(&mut bag, "POTION", 1));
        assert_eq!(bag.len(), 19);
    }

    #[test]
    fn the_pc_deposits_withdraws_and_stores_items() {
        let data = shop();
        let mon = |n: &str| crate::mon::tests::bare(n, 5);
        let mut party = vec![mon("A"), mon("B")];
        let mut boxes = vec![Vec::new(); BOXES];
        let mut current = 0;
        let mut bag = vec![("POTION".to_string(), 3)];
        let mut items = Vec::new();
        let mut pc = Pc::new(&data, "RED");
        let mut prev = Pad::idle();
        let mut go = |pc: &mut Pc, held: Held, side: &mut PcSide<'_>| {
            let p = press(&mut prev, held);
            pc.tick(&p, &data, side);
            for _ in 0..400 {
                if pc.view().0 != "text" {
                    break;
                }
                let p = press(&mut prev, Held::a());
                pc.tick(&p, &data, side);
            }
        };
        let down = Held::toward(euc_gameplay::grid::Dir4::Down);
        {
            let mut side = PcSide {
                party: &mut party,
                boxes: &mut boxes,
                current_box: &mut current,
                bag: &mut bag,
                items: &mut items,
                met_bill: false,
                player: "RED",
            };
            go(&mut pc, Held::default(), &mut side);
            assert_eq!(pc.view(), ("top", 0));
            // The creature storage: deposit the second creature.
            go(&mut pc, Held::a(), &mut side);
            assert_eq!(pc.view(), ("boxes", 0));
            go(&mut pc, down, &mut side);
            go(&mut pc, Held::a(), &mut side);
            go(&mut pc, down, &mut side);
            go(&mut pc, Held::a(), &mut side);
            assert_eq!(side.party.len(), 1);
            assert_eq!(side.boxes[0].len(), 1);
            // The last one cannot be deposited.
            go(&mut pc, Held::a(), &mut side);
            go(&mut pc, Held::a(), &mut side);
            assert_eq!(side.party.len(), 1);
            go(&mut pc, Held::b(), &mut side);
            // Withdraw it again.
            go(
                &mut pc,
                Held::toward(euc_gameplay::grid::Dir4::Up),
                &mut side,
            );
            go(&mut pc, Held::a(), &mut side);
            go(&mut pc, Held::a(), &mut side);
            assert_eq!(side.party.len(), 2);
            assert!(side.boxes[0].is_empty());
            // Item storage: deposit two potions.
            go(&mut pc, Held::b(), &mut side);
            assert_eq!(pc.view().0, "top");
            go(&mut pc, down, &mut side);
            go(&mut pc, Held::a(), &mut side);
            assert_eq!(pc.view(), ("items", 0));
            go(&mut pc, down, &mut side);
            go(&mut pc, Held::a(), &mut side);
            go(&mut pc, Held::a(), &mut side);
            go(
                &mut pc,
                Held::toward(euc_gameplay::grid::Dir4::Up),
                &mut side,
            );
            go(&mut pc, Held::a(), &mut side);
        }
        assert_eq!(bag, vec![("POTION".to_string(), 1)]);
        assert_eq!(items, vec![("POTION".to_string(), 2)]);
    }

    #[test]
    fn options_change_with_left_and_right() {
        let mut o = Options::default();
        let mut m = OptionsMenu::new();
        let mut prev = Pad::idle();
        let p = press(&mut prev, Held::toward(euc_gameplay::grid::Dir4::Left));
        m.tick(&p, &mut o);
        assert_eq!(o.text_speed, TextSpeed::Fast);
        for _ in 0..3 {
            let p = press(&mut prev, Held::toward(euc_gameplay::grid::Dir4::Down));
            m.tick(&p, &mut o);
        }
        let p = press(&mut prev, Held::a());
        assert!(!m.tick(&p, &mut o));
        assert!(!o.widescreen);
        let p = press(&mut prev, Held::b());
        assert!(m.tick(&p, &mut o));
    }

    #[test]
    fn the_intro_names_both_with_defaults_or_typed() {
        let data = shop();
        let mut intro = Intro::new(&data);
        let mut prev = Pad::idle();
        let mut done = false;
        for t in 0..20_000 {
            let held = if let Some(e) = intro.naming() {
                // Type "AB" then finish with START.
                match e.name().len() {
                    0 if e.index() == 0 => Held::a(),
                    1 if e.index() == 0 => Held::toward(euc_gameplay::grid::Dir4::Right),
                    1 => Held::a(),
                    _ => Held {
                        start: true,
                        ..Held::default()
                    },
                }
            } else if let Some(i) = intro.choosing() {
                // NEW NAME for the player, the default for the rival.
                if intro.player == "RED" && i == 0 {
                    Held::a()
                } else if intro.player != "RED" && i == 0 {
                    Held::toward(euc_gameplay::grid::Dir4::Down)
                } else {
                    Held::a()
                }
            } else if t % 2 == 0 {
                Held::a()
            } else {
                Held::default()
            };
            let p = press(&mut prev, held);
            if intro.tick(&p) {
                done = true;
                break;
            }
        }
        assert!(done);
        assert_eq!(intro.player, "AB");
        assert_eq!(intro.rival, "BLUE");
    }
}
