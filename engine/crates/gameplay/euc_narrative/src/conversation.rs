//! Spoken dialogue (NARR-04): conversations as graphs of lines, choices and events, played by a
//! [`DialogueRunner`] on the fixed tick, and barks, short ambient lines with cooldowns.
//!
//! The runner never touches the mixer or a widget. It emits [`DialogueEvent`]s: a
//! [`SubtitleLine`] for the UI when a line starts, the line's voice as a [`SoundEventId`] for the
//! client's audio bridge `narrative.subtitle_lead_s` later, the options of a choice, gameplay
//! events and the end of a conversation. A runner owns at most one foreground conversation;
//! barks play between conversations and lose to them.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use euc_audio_types::SoundEventId;
use euc_ecs::Entity;
use euc_math::{Rng, StreamId};
use euc_reflect::settings::{Resolved, SettingValue};
use euc_reflect::LocKey;
use serde::{Deserialize, Serialize};

use crate::NarrativeError;

/// The dialogue graph format this build reads.
pub const DIALOGUE_VERSION: u16 = 1;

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
}

/// One answer of a [`DialogueNode::Choice`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChoiceOption {
    pub text: LocKey,
    /// The node it leads to; `None` ends the conversation.
    pub next: Option<u32>,
}

/// A node of a conversation. `next` is an index into the graph's nodes; `None` ends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DialogueNode {
    Line {
        line: DialogueLine,
        next: Option<u32>,
    },
    /// Waits for [`DialogueRunner::choose`], or picks `default` after `timeout_s` (0 waits).
    Choice {
        options: Vec<ChoiceOption>,
        default: usize,
        #[serde(default)]
        timeout_s: f32,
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
    /// default among them, and that lines have a duration.
    pub fn validate(&self) -> Result<(), NarrativeError> {
        if self.version > DIALOGUE_VERSION {
            return Err(NarrativeError::BadVersion(self.version));
        }
        let n = self.nodes.len();
        let edge = |next: &Option<u32>| next.is_none_or(|i| (i as usize) < n);
        if self.start as usize >= n {
            return Err(NarrativeError::Invalid(format!(
                "{}: start {} past {n} nodes",
                self.name, self.start
            )));
        }
        for (i, node) in self.nodes.iter().enumerate() {
            let ok = match node {
                DialogueNode::Line { line, next } => line_ok(line) && edge(next),
                DialogueNode::Choice {
                    options,
                    default,
                    timeout_s,
                } => {
                    !options.is_empty()
                        && *default < options.len()
                        && timeout_s.is_finite()
                        && *timeout_s >= 0.0
                        && options.iter().all(|o| edge(&o.next))
                }
                DialogueNode::Event { name, next } => !name.is_empty() && edge(next),
            };
            if !ok {
                return Err(NarrativeError::Invalid(format!("{}: node {i}", self.name)));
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
    /// Post this sound event on the speaker (the client's audio bridge does; servers ignore it).
    Voice {
        event: SoundEventId,
        speaker: Option<Entity>,
    },
    /// A choice is open: the options' text and the default.
    Choices {
        options: Vec<LocKey>,
        default: usize,
    },
    /// A gameplay event node.
    Event(String),
    /// A conversation ended.
    Finished {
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

enum Playing {
    /// A line; the voice is due at `voice_at` and the line ends at `ends_at`.
    Line {
        voice: Option<(SoundEventId, Option<Entity>)>,
        voice_at: f64,
        ends_at: f64,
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

/// The bark playing: its voice until posted, when the voice is due, and when it ends.
struct BarkPlaying {
    voice: Option<(SoundEventId, Entity)>,
    voice_at: f64,
    ends_at: f64,
}

/// Plays one foreground conversation and a queue of barks on the fixed tick.
pub struct DialogueRunner {
    pub settings: DialogueSettings,
    clock: f64,
    foreground: Option<Foreground>,
    /// The node of the open choice.
    open_choice: Option<usize>,
    bark: Option<BarkPlaying>,
    queue: VecDeque<Bark>,
    /// When each bark line (by set name and line id) last started.
    last_said: BTreeMap<(String, u32), f64>,
    rng: Rng,
    events: Vec<DialogueEvent>,
}

impl DialogueRunner {
    /// Barks draw from the `narrative.bark` stream of `seed` (the mission seed).
    pub fn new(settings: DialogueSettings, seed: u64) -> Self {
        Self {
            settings,
            clock: 0.0,
            foreground: None,
            open_choice: None,
            bark: None,
            queue: VecDeque::new(),
            last_said: BTreeMap::new(),
            rng: Rng::stream(seed, StreamId::from_name("narrative.bark")),
            events: Vec::new(),
        }
    }

    /// Seconds of ticks so far.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    pub fn in_conversation(&self) -> bool {
        self.foreground.is_some()
    }

    /// Starts a conversation, with `cast` naming the entity for each speaker. Fails if one is
    /// already running. A bark playing is cut; queued barks are dropped.
    pub fn start(
        &mut self,
        graph: Arc<DialogueGraph>,
        cast: &[(SpeakerId, Entity)],
    ) -> Result<(), NarrativeError> {
        if self.foreground.is_some() {
            return Err(NarrativeError::Invalid(format!(
                "{}: a conversation is already running",
                graph.name
            )));
        }
        graph.validate()?;
        self.bark = None;
        self.queue.clear();
        let start = graph.start;
        self.foreground = Some(Foreground {
            graph,
            cast: cast.to_vec(),
            playing: None,
        });
        self.enter(Some(start));
        Ok(())
    }

    /// Answers the open choice with option `index`.
    pub fn choose(&mut self, index: usize) -> Result<(), NarrativeError> {
        let Some(fg) = &self.foreground else {
            return Err(NarrativeError::Invalid("no conversation".into()));
        };
        if self.open_choice.is_none() || !matches!(fg.playing, Some(Playing::Choice { .. })) {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        }
        self.pick(index)
    }

    fn pick(&mut self, index: usize) -> Result<(), NarrativeError> {
        let (Some(fg), Some(node)) = (&self.foreground, self.open_choice) else {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        };
        let Some(DialogueNode::Choice { options, .. }) = fg.graph.nodes.get(node) else {
            return Err(NarrativeError::Invalid("no choice is open".into()));
        };
        let Some(option) = options.get(index) else {
            return Err(NarrativeError::Invalid(format!(
                "option {index} of {}",
                options.len()
            )));
        };
        let next = option.next;
        self.enter(next);
        Ok(())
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

    /// Advances `dt_s` seconds and raises what falls due.
    pub fn tick(&mut self, dt_s: f64) {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.clock += dt_s;
        }
        // Foreground: voices due, lines ending, a choice timing out. One step per tick at most
        // for line ends, so each line's subtitle shows for at least one tick.
        let mut step: Option<Option<u32>> = None;
        let mut timeout: Option<usize> = None;
        if let Some(fg) = &mut self.foreground {
            match &mut fg.playing {
                Some(Playing::Line {
                    voice,
                    voice_at,
                    ends_at,
                    next,
                }) => {
                    if self.clock >= *voice_at
                        && let Some((event, speaker)) = voice.take()
                    {
                        self.events.push(DialogueEvent::Voice { event, speaker });
                    }
                    if self.clock >= *ends_at {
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
            self.enter(next);
        }
        if let Some(default) = timeout {
            let _ = self.pick(default);
        }
        // Barks.
        if let Some(bark) = &mut self.bark {
            if self.clock >= bark.voice_at
                && let Some((event, speaker)) = bark.voice.take()
            {
                self.events.push(DialogueEvent::Voice {
                    event,
                    speaker: Some(speaker),
                });
            }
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

    fn next_bark(&mut self) {
        let Some(bark) = self.queue.pop_front() else {
            return;
        };
        let lead = self.lead();
        let line = &bark.line;
        self.events.push(DialogueEvent::Subtitle(SubtitleLine {
            line: line.id,
            speaker: line.speaker,
            entity: Some(bark.speaker),
            text: line.text,
            duration_s: (lead + f64::from(line.duration_s)) as f32,
            bark: true,
        }));
        self.bark = Some(BarkPlaying {
            voice: line.voice.map(|v| (v, bark.speaker)),
            voice_at: self.clock + lead,
            ends_at: self.clock + lead + f64::from(line.duration_s),
        });
    }

    /// Runs nodes from `node` until one waits (a line or a choice) or the conversation ends.
    fn enter(&mut self, mut node: Option<u32>) {
        self.open_choice = None;
        let lead = self.lead();
        // Event nodes do not wait, so a loop of them would never end: past one visit per node
        // the conversation ends.
        let mut steps = 0usize;
        loop {
            steps += 1;
            let Some(fg) = &mut self.foreground else {
                return;
            };
            let Some(index) = node.filter(|_| steps <= fg.graph.nodes.len()) else {
                let name = fg.graph.name.clone();
                self.foreground = None;
                self.events.push(DialogueEvent::Finished { name });
                return;
            };
            let graph = Arc::clone(&fg.graph);
            match &graph.nodes[index as usize] {
                DialogueNode::Line { line, next } => {
                    let entity = fg
                        .cast
                        .iter()
                        .find(|(s, _)| *s == line.speaker)
                        .map(|(_, e)| *e);
                    self.events.push(DialogueEvent::Subtitle(SubtitleLine {
                        line: line.id,
                        speaker: line.speaker,
                        entity,
                        text: line.text,
                        duration_s: (lead + f64::from(line.duration_s)) as f32,
                        bark: false,
                    }));
                    fg.playing = Some(Playing::Line {
                        voice: line.voice.map(|v| (v, entity)),
                        voice_at: self.clock + lead,
                        ends_at: self.clock + lead + f64::from(line.duration_s),
                        next: *next,
                    });
                    if lead == 0.0
                        && let Some(Playing::Line { voice, .. }) = &mut fg.playing
                        && let Some((event, speaker)) = voice.take()
                    {
                        self.events.push(DialogueEvent::Voice { event, speaker });
                    }
                    return;
                }
                DialogueNode::Choice {
                    options,
                    default,
                    timeout_s,
                } => {
                    self.events.push(DialogueEvent::Choices {
                        options: options.iter().map(|o| o.text).collect(),
                        default: *default,
                    });
                    fg.playing = Some(Playing::Choice {
                        default: *default,
                        deadline: (*timeout_s > 0.0).then(|| self.clock + f64::from(*timeout_s)),
                    });
                    self.open_choice = Some(index as usize);
                    return;
                }
                DialogueNode::Event { name, next } => {
                    self.events.push(DialogueEvent::Event(name.clone()));
                    node = *next;
                }
            }
        }
    }
}
