//! Spoken dialogue (NARR-04, NARR-09): conversations as graphs of lines, choices, conditions and
//! events, played by a [`DialogueRunner`] on the fixed tick, and barks, short ambient lines with
//! cooldowns.
//!
//! The runner never touches the mixer or a widget. It emits [`DialogueEvent`]s: a
//! [`SubtitleLine`] for the UI when a line starts, the line's voice as a [`SoundEventId`] for the
//! client's audio bridge `narrative.subtitle_lead_s` later (and [`DialogueEvent::VoiceCut`] when a
//! voiced line stops early), the options of a choice, the answer to a choice with an id, gameplay
//! events and the end of a conversation. A runner owns at most one foreground conversation;
//! barks play between conversations and lose to them.
//!
//! Version 2 graphs (NARR-09) branch on [`DialogueCondition`]s over [`DialogueFacts`]: condition
//! nodes, line variants drawn among those whose conditions pass, and options offered only when
//! their condition holds. Line timing is always the authored duration; nothing reads audio.

mod condition;
mod system;

pub use condition::{
    Cmp, DialogueCondition, DialogueFacts, FactTable, NoFacts, WorldFacts, MAX_CONDITION_DEPTH,
};
pub use system::{
    add_dialogue_system, choose_in_conversation, start_conversation, Conversations, DIALOGUE_SYSTEM,
};

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use euc_audio_types::SoundEventId;
use euc_ecs::Entity;
use euc_math::{Rng, StreamId};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::LocKey;
use serde::{Deserialize, Serialize};

use crate::quest::ChoiceId;
use crate::NarrativeError;
use condition::WithAnswers;

/// The dialogue graph format this build reads. Version 2 added conditions, line variants,
/// conditional options, choice ids and voice channels; version 1 files still load.
pub const DIALOGUE_VERSION: u16 = 2;

/// Most variants in one [`DialogueNode::Lines`].
pub const MAX_VARIANTS: usize = 16;
/// Most arms in one [`DialogueNode::Condition`].
pub const MAX_ARMS: usize = 16;

/// Settings keys the runner reads.
pub const SETTING_BARK_COOLDOWN_S: &str = "narrative.bark_cooldown_s";
pub const SETTING_SUBTITLE_LEAD_S: &str = "narrative.subtitle_lead_s";

/// Most barks waiting behind the one playing; later ones are dropped.
pub const BARK_QUEUE: usize = 4;

/// Who speaks a line: a role in the conversation, cast to an entity when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SpeakerId(pub u64);

impl SpeakerId {
    pub const fn from_name(name: &str) -> Self {
        Self(StreamId::from_name(name).0)
    }
}

/// Where a voice line plays: on the speaker, or on a bus of its own a bridge picks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceChannel {
    /// On the speaker's emitter, or 2D without one.
    #[default]
    Spoken,
    Radio,
    Phone,
    Narration,
}

impl VoiceChannel {
    fn is_spoken(&self) -> bool {
        *self == VoiceChannel::Spoken
    }
}

/// One spoken line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DialogueLine {
    pub id: u32,
    pub speaker: SpeakerId,
    pub text: LocKey,
    /// The recorded voice, posted when the line's subtitle has led it by the lead time.
    #[serde(default)]
    pub voice: Option<SoundEventId>,
    pub duration_s: f32,
    #[serde(default, skip_serializing_if = "VoiceChannel::is_spoken")]
    pub channel: VoiceChannel,
}

/// One answer of a [`DialogueNode::Choice`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub text: LocKey,
    /// The node it leads to; `None` ends the conversation.
    pub next: Option<u32>,
    /// Offered only when this holds as the choice opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<DialogueCondition>,
}

/// One line a [`DialogueNode::Lines`] may say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LineVariant {
    pub line: DialogueLine,
    #[serde(default = "one")]
    pub weight: f32,
    #[serde(default)]
    pub when: Option<DialogueCondition>,
}

/// One arm of a [`DialogueNode::Condition`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConditionArm {
    pub when: DialogueCondition,
    pub next: Option<u32>,
}

/// A node of a conversation. `next` is an index into the graph's nodes; `None` ends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DialogueNode {
    Line {
        line: DialogueLine,
        next: Option<u32>,
    },
    /// One line, drawn by weight among the variants whose `when` holds; with none holding it is
    /// passed over to `next` and nothing is said (version 2).
    Lines {
        variants: Vec<LineVariant>,
        next: Option<u32>,
    },
    /// Waits for [`DialogueRunner::choose`], or picks `default` after `timeout_s` (0 waits). An
    /// `id` reports the answer as [`DialogueEvent::Chose`] (version 2).
    Choice {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<ChoiceId>,
        options: Vec<ChoiceOption>,
        default: usize,
        #[serde(default)]
        timeout_s: f32,
    },
    /// Takes the first arm whose `when` holds, else `otherwise`; it does not wait (version 2).
    Condition {
        arms: Vec<ConditionArm>,
        #[serde(default)]
        otherwise: Option<u32>,
    },
    /// A gameplay event by name, raised as the runner passes.
    Event { name: String, next: Option<u32> },
}

/// A conversation: nodes from `start`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DialogueGraph {
    pub version: u16,
    pub name: String,
    pub start: u32,
    pub nodes: Vec<DialogueNode>,
}

fn line_ok(line: &DialogueLine) -> bool {
    line.duration_s.is_finite() && line.duration_s > 0.0
}

impl DialogueNode {
    /// Every edge out of it, in authored order.
    fn edges(&self, out: &mut Vec<Option<u32>>) {
        out.clear();
        match self {
            Self::Line { next, .. } | Self::Lines { next, .. } | Self::Event { next, .. } => {
                out.push(*next)
            }
            Self::Choice { options, .. } => out.extend(options.iter().map(|o| o.next)),
            Self::Condition { arms, otherwise } => {
                out.extend(arms.iter().map(|a| a.next));
                out.push(*otherwise);
            }
        }
    }

    /// Whether it uses anything version 1 does not have.
    fn needs_version_2(&self) -> bool {
        match self {
            Self::Lines { .. } | Self::Condition { .. } => true,
            Self::Line { line, .. } => line.channel != VoiceChannel::Spoken,
            Self::Choice { id, options, .. } => {
                id.is_some() || options.iter().any(|o| o.when.is_some())
            }
            Self::Event { .. } => false,
        }
    }
}

impl DialogueGraph {
    pub fn from_ron(text: &str) -> Result<Self, NarrativeError> {
        let graph: Self =
            euc_reflect::from_ron(text).map_err(|e| NarrativeError::Parse(e.to_string()))?;
        graph.validate()?;
        Ok(graph)
    }

    pub fn to_ron(&self) -> Result<String, NarrativeError> {
        euc_reflect::to_ron(self).map_err(|e| NarrativeError::Parse(e.to_string()))
    }

    /// Checks the version, that every edge names a node, that choices have options and a
    /// default among them, and that lines have a duration. Version 2 graphs are also checked
    /// for variant and arm counts, condition depth, a default option with no condition, unique
    /// choice and line ids, and every node reachable from `start`.
    pub fn validate(&self) -> Result<(), NarrativeError> {
        if self.version > DIALOGUE_VERSION {
            return Err(NarrativeError::BadVersion(self.version));
        }
        let v2 = self.version >= 2;
        let n = self.nodes.len();
        let bad = |i: usize, why: &str| {
            NarrativeError::Invalid(format!("{}: node {i}: {why}", self.name))
        };
        let edge = |next: &Option<u32>| next.is_none_or(|i| (i as usize) < n);
        let cond_ok = |c: &Option<DialogueCondition>| c.as_ref().is_none_or(|c| c.check());
        if self.start as usize >= n {
            return Err(NarrativeError::Invalid(format!(
                "{}: start {} past {n} nodes",
                self.name, self.start
            )));
        }
        let mut choice_ids = BTreeSet::new();
        let mut line_ids = BTreeSet::new();
        for (i, node) in self.nodes.iter().enumerate() {
            if !v2 && node.needs_version_2() {
                return Err(bad(i, "uses a version 2 feature in a version 1 graph"));
            }
            let ok = match node {
                DialogueNode::Line { line, next } => {
                    if v2 && !line_ids.insert(line.id) {
                        return Err(bad(i, "line id used twice"));
                    }
                    line_ok(line) && edge(next)
                }
                DialogueNode::Lines { variants, next } => {
                    if variants.is_empty() || variants.len() > MAX_VARIANTS {
                        return Err(bad(i, "needs 1 to 16 variants"));
                    }
                    for v in variants {
                        if !line_ids.insert(v.line.id) {
                            return Err(bad(i, "line id used twice"));
                        }
                        if !(v.weight.is_finite() && v.weight > 0.0) {
                            return Err(bad(i, "a variant's weight must be above 0"));
                        }
                        if !cond_ok(&v.when) {
                            return Err(bad(i, "a condition is empty or too deep"));
                        }
                    }
                    variants.iter().all(|v| line_ok(&v.line)) && edge(next)
                }
                DialogueNode::Choice {
                    id,
                    options,
                    default,
                    timeout_s,
                } => {
                    if let Some(id) = id
                        && !choice_ids.insert(*id)
                    {
                        return Err(bad(i, "choice id used twice"));
                    }
                    if options.iter().any(|o| !cond_ok(&o.when)) {
                        return Err(bad(i, "a condition is empty or too deep"));
                    }
                    if options.get(*default).is_some_and(|o| o.when.is_some()) {
                        return Err(bad(i, "the default option has a condition"));
                    }
                    !options.is_empty()
                        && *default < options.len()
                        && timeout_s.is_finite()
                        && *timeout_s >= 0.0
                        && options.iter().all(|o| edge(&o.next))
                }
                DialogueNode::Condition { arms, otherwise } => {
                    if arms.is_empty() || arms.len() > MAX_ARMS {
                        return Err(bad(i, "needs 1 to 16 arms"));
                    }
                    if arms.iter().any(|a| !a.when.check()) {
                        return Err(bad(i, "a condition is empty or too deep"));
                    }
                    arms.iter().all(|a| edge(&a.next)) && edge(otherwise)
                }
                DialogueNode::Event { name, next } => !name.is_empty() && edge(next),
            };
            if !ok {
                return Err(bad(i, "a bad line, option or edge"));
            }
        }
        if v2 {
            let mut seen = vec![false; n];
            let mut stack = vec![self.start];
            let mut edges = Vec::new();
            seen[self.start as usize] = true;
            while let Some(i) = stack.pop() {
                self.nodes[i as usize].edges(&mut edges);
                for next in edges.iter().flatten() {
                    if !seen[*next as usize] {
                        seen[*next as usize] = true;
                        stack.push(*next);
                    }
                }
            }
            if let Some(i) = seen.iter().position(|s| !s) {
                return Err(bad(i, "not reachable from start"));
            }
        }
        Ok(())
    }
}

/// The text the UI shows for a line, from the frame it starts.
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLine {
    pub line: u32,
    pub speaker: SpeakerId,
    /// The entity cast as the speaker, when there is one.
    pub entity: Option<Entity>,
    pub text: LocKey,
    /// How long it stays up: the subtitle lead plus the line.
    pub duration_s: f32,
    /// A bark rather than a line of a conversation.
    pub bark: bool,
}

/// What the runner tells the game, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum DialogueEvent {
    Subtitle(SubtitleLine),
    /// Post this sound event for line `line` on `channel` (the client's audio bridge does;
    /// servers ignore it).
    Voice {
        event: SoundEventId,
        speaker: Option<Entity>,
        line: u32,
        channel: VoiceChannel,
    },
    /// A line whose voice was raised stopped before its end: the bridge stops it.
    VoiceCut {
        line: u32,
        speaker: Option<Entity>,
    },
    /// A choice is open: the offered options' text, each one's authored index, and the
    /// default's authored index.
    Choices {
        options: Vec<LocKey>,
        indices: Vec<u32>,
        default: usize,
    },
    /// A choice with an id was answered with authored option `option` (a timeout's default too).
    Chose {
        choice: ChoiceId,
        option: u32,
    },
    /// A gameplay event node.
    Event(String),
    /// A conversation ended.
    Finished {
        name: String,
    },
    /// A conversation was stopped before its end; it does not count as finished.
    Stopped {
        name: String,
    },
}

/// The runner's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DialogueSettings {
    pub bark_cooldown_s: f32,
    pub subtitle_lead_s: f32,
}

impl Default for DialogueSettings {
    fn default() -> Self {
        Self {
            bark_cooldown_s: 8.0,
            subtitle_lead_s: 0.05,
        }
    }
}

impl DialogueSettings {
    /// The defaults with the settings `values` holds.
    pub fn from_settings(values: &Resolved) -> Self {
        Self::from_values(|key| values.get(key).cloned())
    }

    /// The defaults with the values `get` gives for the setting keys.
    pub fn from_values(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let mut s = Self::default();
        let num = |key: &str| {
            get(key)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v >= 0.0)
        };
        if let Some(v) = num(SETTING_BARK_COOLDOWN_S) {
            s.bark_cooldown_s = v as f32;
        }
        if let Some(v) = num(SETTING_SUBTITLE_LEAD_S) {
            s.subtitle_lead_s = v as f32;
        }
        s
    }
}

/// One line a bark set can say, with its draw weight and the context tags it needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarkLine {
    pub line: DialogueLine,
    #[serde(default = "one")]
    pub weight: f32,
    /// Tags that must all be in the bark's context, such as `"reloading"`.
    #[serde(default)]
    pub needs: Vec<String>,
}

fn one() -> f32 {
    1.0
}

/// Short ambient lines for one situation. Barks never change quest state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BarkSet {
    pub name: String,
    pub lines: Vec<BarkLine>,
}

/// Why a bark did not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarkRefused {
    /// A conversation is playing; barks lose to it.
    Foreground,
    /// Every line whose needs pass is on cooldown, or none passes.
    NoLine,
    /// The bark queue is full.
    QueueFull,
}

/// A line playing: its voice until raised, when the voice is due and when the line ends.
struct LinePlaying {
    line: u32,
    speaker: Option<Entity>,
    channel: VoiceChannel,
    voice: Option<SoundEventId>,
    /// The voice was raised, so cutting the line must say so.
    voiced: bool,
    voice_at: f64,
    ends_at: f64,
}

impl LinePlaying {
    /// Raises the voice once it is due.
    fn voice_due(&mut self, clock: f64, events: &mut Vec<DialogueEvent>) {
        if clock >= self.voice_at
            && let Some(event) = self.voice.take()
        {
            self.voiced = true;
            events.push(DialogueEvent::Voice {
                event,
                speaker: self.speaker,
                line: self.line,
                channel: self.channel,
            });
        }
    }

    /// Raises the cut when the voice was raised.
    fn cut(&self, events: &mut Vec<DialogueEvent>) {
        if self.voiced {
            events.push(DialogueEvent::VoiceCut {
                line: self.line,
                speaker: self.speaker,
            });
        }
    }
}

enum Playing {
    Line {
        line: LinePlaying,
        next: Option<u32>,
    },
    Choice {
        default: usize,
        deadline: Option<f64>,
    },
}

struct Foreground {
    graph: Arc<DialogueGraph>,
    cast: Vec<(SpeakerId, Entity)>,
    playing: Option<Playing>,
}

struct Bark {
    line: DialogueLine,
    speaker: Entity,
}

/// Plays one foreground conversation and a queue of barks on the fixed tick.
pub struct DialogueRunner {
    pub settings: DialogueSettings,
    clock: f64,
    foreground: Option<Foreground>,
    /// The node of the open choice, and the authored indices it offers.
    open_choice: Option<usize>,
    offered: Vec<u32>,
    bark: Option<LinePlaying>,
    queue: VecDeque<Bark>,
    /// When each bark line (by set name and line id) last started.
    last_said: BTreeMap<(String, u32), f64>,
    rng: Rng,
    /// Line variant draws: a stream of their own, so barks never move them.
    dialogue_rng: Rng,
    answers: Vec<(ChoiceId, u32)>,
    events: Vec<DialogueEvent>,
    passing: Vec<usize>,
}

impl DialogueRunner {
    /// Barks draw from the `narrative.bark` stream of `seed` (the mission seed), line variants
    /// from its `narrative.dialogue` stream.
    pub fn new(settings: DialogueSettings, seed: u64) -> Self {
        Self {
            settings,
            clock: 0.0,
            foreground: None,
            open_choice: None,
            offered: Vec::new(),
            bark: None,
            queue: VecDeque::new(),
            last_said: BTreeMap::new(),
            rng: Rng::stream(seed, StreamId::from_name("narrative.bark")),
            dialogue_rng: Rng::stream(seed, StreamId::from_name("narrative.dialogue")),
            answers: Vec::new(),
            events: Vec::new(),
            passing: Vec::new(),
        }
    }

    /// Seconds of ticks so far.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn in_conversation(&self) -> bool {
        self.foreground.is_some()
    }

    /// No conversation, no bark playing or queued, and no events waiting to be drained.
    pub fn is_idle(&self) -> bool {
        self.foreground.is_none()
            && self.bark.is_none()
            && self.queue.is_empty()
            && self.events.is_empty()
    }

    /// This conversation's answers to choices with ids, in order.
    pub fn answers(&self) -> &[(ChoiceId, u32)] {
        &self.answers
    }

    /// [`Self::start_with`] with no facts.
    pub fn start(
        &mut self,
        graph: Arc<DialogueGraph>,
        cast: &[(SpeakerId, Entity)],
    ) -> Result<(), NarrativeError> {
        self.start_with(graph, cast, &NoFacts)
    }

    /// Starts a conversation, with `cast` naming the entity for each speaker. Fails if one is
    /// already running. A bark playing is cut; queued barks are dropped.
    pub fn start_with(
        &mut self,
        graph: Arc<DialogueGraph>,
        cast: &[(SpeakerId, Entity)],
        facts: &dyn DialogueFacts,
    ) -> Result<(), NarrativeError> {
        if self.foreground.is_some() {
            return Err(NarrativeError::Invalid(format!(
                "{}: a conversation is already running",
                graph.name
            )));
        }
        graph.validate()?;
        if let Some(bark) = self.bark.take() {
            bark.cut(&mut self.events);
        }
        self.queue.clear();
        self.answers.clear();
        let start = graph.start;
        self.foreground = Some(Foreground {
            graph,
            cast: cast.to_vec(),
            playing: None,
        });
        self.enter(Some(start), facts);
        Ok(())
    }

    /// [`Self::choose_with`] with no facts.
    pub fn choose(&mut self, index: usize) -> Result<(), NarrativeError> {
        self.choose_with(index, &NoFacts)
    }

    /// Answers the open choice with authored option `index`, which must be one it offered.
    pub fn choose_with(
        &mut self,
        index: usize,
        facts: &dyn DialogueFacts,
    ) -> Result<(), NarrativeError> {
        let Some(fg) = &self.foreground else {
            return Err(NarrativeError::Invalid("no conversation".into()));
        };
        if self.open_choice.is_none() || !matches!(fg.playing, Some(Playing::Choice { .. })) {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        }
        if !self.offered.iter().any(|o| *o as usize == index) {
            return Err(NarrativeError::Invalid(format!(
                "option {index} is not offered"
            )));
        }
        self.pick(index, facts)
    }

    fn pick(&mut self, index: usize, facts: &dyn DialogueFacts) -> Result<(), NarrativeError> {
        let (Some(fg), Some(node)) = (&self.foreground, self.open_choice) else {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        };
        let Some(DialogueNode::Choice { id, options, .. }) = fg.graph.nodes.get(node) else {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        };
        let Some(option) = options.get(index) else {
            return Err(NarrativeError::Invalid(format!(
                "option {index} of {}",
                options.len()
            )));
        };
        let next = option.next;
        if let Some(choice) = *id {
            self.answers.push((choice, index as u32));
            self.events.push(DialogueEvent::Chose {
                choice,
                option: index as u32,
            });
        }
        self.enter(next, facts);
        Ok(())
    }

    /// Ends the foreground line now (cutting its voice if raised) and enters its next node.
    /// Does nothing, and returns false, with a choice open or no line playing.
    pub fn skip_line(&mut self, facts: &dyn DialogueFacts) -> bool {
        let Some(fg) = &mut self.foreground else {
            return false;
        };
        let Some(Playing::Line { line, next }) = &fg.playing else {
            return false;
        };
        line.cut(&mut self.events);
        let next = *next;
        fg.playing = None;
        self.enter(next, facts);
        true
    }

    /// Ends the conversation now: a voiced line is cut and [`DialogueEvent::Stopped`] is
    /// raised, not `Finished`. Returns false with no conversation.
    pub fn stop(&mut self) -> bool {
        let Some(fg) = self.foreground.take() else {
            return false;
        };
        if let Some(Playing::Line { line, .. }) = &fg.playing {
            line.cut(&mut self.events);
        }
        self.open_choice = None;
        self.offered.clear();
        self.events.push(DialogueEvent::Stopped {
            name: fg.graph.name.clone(),
        });
        true
    }

    /// Asks for a bark from `set` by `speaker` in a situation with the `context` tags. It plays
    /// now, or after the bark playing, as a weighted draw among the lines whose needs pass and
    /// whose cooldown has run out. Returns the line id.
    pub fn bark(
        &mut self,
        set: &BarkSet,
        speaker: Entity,
        context: &[&str],
    ) -> Result<u32, BarkRefused> {
        if self.foreground.is_some() {
            return Err(BarkRefused::Foreground);
        }
        if self.bark.is_some() && self.queue.len() >= BARK_QUEUE {
            return Err(BarkRefused::QueueFull);
        }
        let cooldown = f64::from(self.settings.bark_cooldown_s);
        let ready: Vec<&BarkLine> = set
            .lines
            .iter()
            .filter(|b| b.weight > 0.0 && b.weight.is_finite() && line_ok(&b.line))
            .filter(|b| b.needs.iter().all(|n| context.contains(&n.as_str())))
            .filter(|b| {
                self.last_said
                    .get(&(set.name.clone(), b.line.id))
                    .is_none_or(|t| self.clock - t >= cooldown)
            })
            .collect();
        let total: f32 = ready.iter().map(|b| b.weight).sum();
        if ready.is_empty() || total <= 0.0 {
            return Err(BarkRefused::NoLine);
        }
        let mut pick = self.rng.f32() * total;
        let chosen = ready
            .iter()
            .find(|b| {
                pick -= b.weight;
                pick < 0.0
            })
            .unwrap_or(ready.last().expect("not empty"));
        let line = chosen.line.clone();
        // The cooldown runs from the request, so a queued line is not drawn twice.
        self.last_said
            .insert((set.name.clone(), line.id), self.clock);
        let id = line.id;
        self.queue.push_back(Bark { line, speaker });
        if self.bark.is_none() {
            self.next_bark();
        }
        Ok(id)
    }

    /// [`Self::tick_with`] with no facts.
    pub fn tick(&mut self, dt_s: f64) {
        self.tick_with(dt_s, &NoFacts);
    }

    /// Advances `dt_s` seconds and raises what falls due.
    pub fn tick_with(&mut self, dt_s: f64, facts: &dyn DialogueFacts) {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.clock += dt_s;
        }
        // Foreground: voices due, lines ending, a choice timing out. One step per tick at most
        // for line ends, so each line's subtitle shows for at least one tick.
        let mut step: Option<Option<u32>> = None;
        let mut timeout: Option<usize> = None;
        if let Some(fg) = &mut self.foreground {
            match &mut fg.playing {
                Some(Playing::Line { line, next }) => {
                    line.voice_due(self.clock, &mut self.events);
                    if self.clock >= line.ends_at {
                        step = Some(*next);
                    }
                }
                Some(Playing::Choice { default, deadline })
                    if deadline.is_some_and(|d| self.clock >= d) =>
                {
                    timeout = Some(*default);
                }
                _ => {}
            }
        }
        if let Some(next) = step {
            self.enter(next, facts);
        }
        if let Some(default) = timeout {
            let _ = self.pick(default, facts);
        }
        // Barks.
        if let Some(bark) = &mut self.bark {
            bark.voice_due(self.clock, &mut self.events);
            if self.clock >= bark.ends_at {
                self.bark = None;
                self.next_bark();
            }
        }
    }

    /// Takes the events raised since the last drain, in order.
    pub fn drain_events(&mut self, out: &mut Vec<DialogueEvent>) {
        out.append(&mut self.events);
    }

    fn lead(&self) -> f64 {
        f64::from(self.settings.subtitle_lead_s.max(0.0))
    }

    /// The subtitle for `line` and what plays it, its voice raised at once with no lead.
    fn say(&mut self, line: &DialogueLine, entity: Option<Entity>, bark: bool) -> LinePlaying {
        let lead = self.lead();
        self.events.push(DialogueEvent::Subtitle(SubtitleLine {
            line: line.id,
            speaker: line.speaker,
            entity,
            text: line.text,
            duration_s: (lead + f64::from(line.duration_s)) as f32,
            bark,
        }));
        let mut playing = LinePlaying {
            line: line.id,
            speaker: entity,
            channel: line.channel,
            voice: line.voice,
            voiced: false,
            voice_at: self.clock + lead,
            ends_at: self.clock + lead + f64::from(line.duration_s),
        };
        if lead == 0.0 {
            playing.voice_due(self.clock, &mut self.events);
        }
        playing
    }

    fn next_bark(&mut self) {
        let Some(bark) = self.queue.pop_front() else {
            return;
        };
        let playing = self.say(&bark.line, Some(bark.speaker), true);
        self.bark = Some(playing);
    }

    /// Runs nodes from `node` until one waits (a line or a choice) or the conversation ends.
    fn enter(&mut self, mut node: Option<u32>, facts: &dyn DialogueFacts) {
        self.open_choice = None;
        self.offered.clear();
        // Event, condition and silent line nodes do not wait, so a loop of them would never
        // end: past one visit per node the conversation ends.
        let mut steps = 0usize;
        loop {
            steps += 1;
            let Some(fg) = &self.foreground else {
                return;
            };
            let Some(index) = node.filter(|_| steps <= fg.graph.nodes.len()) else {
                let name = fg.graph.name.clone();
                self.foreground = None;
                self.events.push(DialogueEvent::Finished { name });
                return;
            };
            let graph = Arc::clone(&fg.graph);
            let cast_of = |fg: &Foreground, s: SpeakerId| {
                fg.cast.iter().find(|(c, _)| *c == s).map(|(_, e)| *e)
            };
            let with = WithAnswers {
                answers: &self.answers,
                facts,
            };
            match &graph.nodes[index as usize] {
                DialogueNode::Line { line, next } => {
                    let entity = cast_of(fg, line.speaker);
                    let playing = self.say(line, entity, false);
                    self.play(playing, *next);
                    return;
                }
                DialogueNode::Lines { variants, next } => {
                    self.passing.clear();
                    self.passing.extend(
                        variants
                            .iter()
                            .enumerate()
                            .filter(|(_, v)| v.when.as_ref().is_none_or(|c| c.holds(&with)))
                            .map(|(i, _)| i),
                    );
                    let chosen = match self.passing.len() {
                        0 => None,
                        1 => Some(self.passing[0]),
                        _ => {
                            let total: f32 = self.passing.iter().map(|i| variants[*i].weight).sum();
                            let mut pick = self.dialogue_rng.f32() * total;
                            Some(
                                self.passing
                                    .iter()
                                    .copied()
                                    .find(|i| {
                                        pick -= variants[*i].weight;
                                        pick < 0.0
                                    })
                                    .unwrap_or(*self.passing.last().expect("two or more")),
                            )
                        }
                    };
                    match chosen {
                        Some(v) => {
                            let line = &variants[v].line;
                            let entity = cast_of(fg, line.speaker);
                            let playing = self.say(line, entity, false);
                            self.play(playing, *next);
                            return;
                        }
                        None => node = *next,
                    }
                }
                DialogueNode::Choice {
                    options,
                    default,
                    timeout_s,
                    ..
                } => {
                    let offered: Vec<u32> = options
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.when.as_ref().is_none_or(|c| c.holds(&with)))
                        .map(|(i, _)| i as u32)
                        .collect();
                    self.events.push(DialogueEvent::Choices {
                        options: offered.iter().map(|i| options[*i as usize].text).collect(),
                        indices: offered.clone(),
                        default: *default,
                    });
                    let deadline = (*timeout_s > 0.0).then(|| self.clock + f64::from(*timeout_s));
                    if let Some(fg) = &mut self.foreground {
                        fg.playing = Some(Playing::Choice {
                            default: *default,
                            deadline,
                        });
                    }
                    self.offered = offered;
                    self.open_choice = Some(index as usize);
                    return;
                }
                DialogueNode::Condition { arms, otherwise } => {
                    node = arms
                        .iter()
                        .find(|a| a.when.holds(&with))
                        .map_or(*otherwise, |a| a.next);
                }
                DialogueNode::Event { name, next } => {
                    self.events.push(DialogueEvent::Event(name.clone()));
                    node = *next;
                }
            }
        }
    }

    fn play(&mut self, line: LinePlaying, next: Option<u32>) {
        if let Some(fg) = &mut self.foreground {
            fg.playing = Some(Playing::Line { line, next });
        }
    }
}
