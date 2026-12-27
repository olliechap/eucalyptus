//! What vehicles sound like (AUD-07; the feature `vehicles`): the bridge from [`VehicleTelemetry`]
//! to sound events, by ids alone. The sounds are a game's.
//!
//! [`VehicleSounds::update`] runs once a frame on a client, before `euc_audio_world`'s
//! `AudioWorld::update` and the audio engine's own update. It gives sound to the nearest vehicles
//! and tells their loops how fast the engine turns and how the tyres slide. Telemetry is all it
//! goes by, so one's own vehicle, another player's and a computer driver's sound alike.
//!
//! The parameters it sets, each eased over [`EASE_MS`]:
//!
//! | Name | |
//! |---|---|
//! | `vehicle.rpm` | The engine's speed, never negative |
//! | `vehicle.load` | What it gives, 0 to 1; for another player's vehicle, how far its throttle is down |
//! | `vehicle.speed` | Metres per second, either way |
//! | `vehicle.skid` | How fast the worst tyre slides over the ground, in metres per second |
//! | `vehicle.immersed` | How much of a hull is under water, 0 to 1 |
//!
//! A vehicle on a `KinematicPath` has a speed and nothing else, so only its tyres are heard.

use std::collections::BTreeMap;

use euc_asset_db::AssetId;
use euc_audio_types::{AudioEmitter, EventInstance, ParamId, SoundEventId, SoundSink, SwitchId};
use euc_ecs::{Component, Entity, QueryState, Resource, World};
use euc_math::WorldPos;
use euc_physics::{SurfaceType, WorldTransform};
use euc_reflect::settings::SettingValue;
use euc_vehicles::{Fidelity, Vehicle, VehicleTelemetry, MAX_WHEELS};
use serde::{Deserialize, Serialize};

/// The settings row of how many vehicles are heard at once.
pub const VEHICLE_SOUNDS_MAX_KEY: &str = "gameplay.vehicle_sounds_max";
/// How long a parameter takes to follow, so that one that steps at 30 Hz does not rattle.
pub const EASE_MS: u16 = 60;
const FADE_MS: u16 = 100;
/// What is heard stays so until it is this much further away than what is not.
const MARGIN: f64 = 1.1;
/// How often a loop that was refused, or that others drove out, is tried again.
const RETRY_S: f32 = 1.0;
/// Another surface must be under the wheels for this long before their loops change.
const SURFACE_S: f32 = 0.2;
/// An engine this slow, in rpm, stands; after [`STALLED_S`] it is quiet.
const STALLED_RPM: f32 = 30.0;
const STALLED_S: f32 = 0.5;
/// What starts and what stops the sound of tyres, in metres per second.
const STARTS_MPS: f32 = 0.5;
const STOPS_MPS: f32 = 0.25;

const RPM: ParamId = ParamId::from_name("vehicle.rpm");
const LOAD: ParamId = ParamId::from_name("vehicle.load");
const SPEED: ParamId = ParamId::from_name("vehicle.speed");
const SKID: ParamId = ParamId::from_name("vehicle.skid");
const IMMERSED: ParamId = ParamId::from_name("vehicle.immersed");
/// The switch of what is under the wheels.
const SURFACE: SwitchId = SwitchId::from_name("surface");

pub const VEHICLE_SOUND_SET_VERSION: u16 = 1;

/// The sound events of a vehicle model, by name: RON, beside its description. One that is absent
/// is not heard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VehicleSoundSet {
    pub version: u16,
    /// Loops.
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub roll: Option<String>,
    #[serde(default)]
    pub skid: Option<String>,
    #[serde(default)]
    pub horn: Option<String>,
    /// Once for each change of gear.
    #[serde(default)]
    pub gear: Option<String>,
    /// How far away it is heard, in metres. Its events' own curves should end there.
    #[serde(default = "audible_m")]
    pub audible_m: f32,
    /// How large its [`AudioEmitter`] is.
    #[serde(default)]
    pub size_m: f32,
}

fn audible_m() -> f32 {
    150.0
}

impl Default for VehicleSoundSet {
    fn default() -> Self {
        Self {
            version: VEHICLE_SOUND_SET_VERSION,
            engine: None,
            roll: None,
            skid: None,
            horn: None,
            gear: None,
            audible_m: audible_m(),
            size_m: 0.0,
        }
    }
}

impl VehicleSoundSet {
    pub fn from_ron(text: &str) -> Result<Self, VehicleSoundError> {
        let set: Self =
            euc_reflect::from_ron(text).map_err(|e| VehicleSoundError::Parse(e.to_string()))?;
        if set.version > VEHICLE_SOUND_SET_VERSION {
            return Err(VehicleSoundError::Version(set.version));
        }
        Ok(set)
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum VehicleSoundError {
    #[error("not a vehicle sound set: {0}")]
    Parse(String),
    #[error("vehicle sound set version {0} is newer than this build reads")]
    Version(u16),
    #[error("a vehicle sound set's {0} must be a number from 0 up")]
    Range(&'static str),
}

/// A set with its names hashed.
#[derive(Clone, Copy, Debug)]
struct Events {
    engine: Option<SoundEventId>,
    roll: Option<SoundEventId>,
    skid: Option<SoundEventId>,
    horn: Option<SoundEventId>,
    gear: Option<SoundEventId>,
    audible_m: f32,
    size_m: f32,
}

/// The [`VehicleSoundSet`] of each vehicle model, and what the surfaces are called.
#[derive(Clone, Debug, Default)]
pub struct VehicleSoundSets {
    sets: BTreeMap<AssetId, Events>,
    surfaces: BTreeMap<SurfaceType, SwitchId>,
}

impl Resource for VehicleSoundSets {}

impl VehicleSoundSets {
    /// Gives a model its sounds. A vehicle that sounds already goes on with what plays.
    pub fn insert(
        &mut self,
        model: AssetId,
        set: &VehicleSoundSet,
    ) -> Result<(), VehicleSoundError> {
        for (name, value) in [("audible_m", set.audible_m), ("size_m", set.size_m)] {
            if !(value >= 0.0 && value.is_finite()) {
                return Err(VehicleSoundError::Range(name));
            }
        }
        let id = |name: &Option<String>| name.as_deref().map(SoundEventId::from_name);
        let events = Events {
            engine: id(&set.engine),
            roll: id(&set.roll),
            skid: id(&set.skid),
            horn: id(&set.horn),
            gear: id(&set.gear),
            audible_m: set.audible_m,
            size_m: set.size_m,
        };
        self.sets.insert(model, events);
        Ok(())
    }

    /// The case of the switch `surface` that a surface under the wheels chooses in the events of
    /// `roll` and `skid`. One without a name takes the switch's default.
    pub fn name_surface(&mut self, surface: SurfaceType, name: &str) {
        self.surfaces.insert(surface, SwitchId::from_name(name));
    }
}

/// What a vehicle's telemetry cannot say. The game sets it; without one the engine is on and the
/// horn is not blown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleSoundState {
    pub engine_on: bool,
    pub horn: bool,
}

impl Default for VehicleSoundState {
    fn default() -> Self {
        Self {
            engine_on: true,
            horn: false,
        }
    }
}

impl Component for VehicleSoundState {}

/// A loop that is kept up while it is wanted.
#[derive(Clone, Copy, Debug)]
struct Loop {
    instance: EventInstance,
    wanted: bool,
    /// Until it is looked at again: refused, stolen or playing.
    check_in_s: f32,
    /// The parameters as last sent.
    sent: [f32; 5],
}

impl Loop {
    const SILENT: Self = Self {
        instance: EventInstance::NONE,
        wanted: false,
        check_in_s: 0.0,
        sent: [f32::NAN; 5],
    };

    fn stop(&mut self, sink: &mut dyn SoundSink) {
        if !self.instance.is_none() {
            sink.stop(self.instance, FADE_MS);
        }
        // One that was refused waits its time out, though its tyre slides on and off.
        let refused = self.instance.is_none();
        let check_in_s = if refused { self.check_in_s } else { 0.0 };
        *self = Self {
            check_in_s,
            ..Self::SILENT
        };
    }

    fn keep(
        &mut self,
        wanted: bool,
        event: Option<SoundEventId>,
        on: Entity,
        params: &[(ParamId, f32); 5],
        dt: f32,
        sink: &mut dyn SoundSink,
    ) {
        self.check_in_s -= dt;
        let Some(event) = event.filter(|_| wanted) else {
            self.stop(sink);
            return;
        };
        self.wanted = true;
        if self.check_in_s <= 0.0 {
            self.check_in_s = RETRY_S;
            if self.instance.is_none() || !sink.is_playing(self.instance) {
                self.instance = sink.post_faded(event, on, params, FADE_MS);
                self.sent = params.map(|(_, value)| value);
                return;
            }
        }
        if self.instance.is_none() {
            return;
        }
        for (sent, (param, value)) in self.sent.iter_mut().zip(params) {
            if *sent != *value {
                *sent = *value;
                sink.set_param(self.instance, *param, *value, EASE_MS);
            }
        }
    }
}

/// One vehicle that is heard.
#[derive(Clone, Copy, Debug)]
struct Heard {
    vehicle: Entity,
    model: AssetId,
    /// The size of an emitter that it was given.
    size_m: f32,
    engine: Loop,
    roll: Loop,
    skid: Loop,
    horn: Loop,
    /// The last change of gear.
    shot: EventInstance,
    /// The last gear it drove in, not neutral. `None` until it is known.
    gear: Option<i8>,
    fidelity: Fidelity,
    stalled_s: f32,
    surface: Option<SurfaceType>,
    /// How long the wheels have been on another one.
    other_s: f32,
    /// It is among the chosen of this frame.
    chosen: bool,
}

impl Heard {
    fn new(vehicle: Entity, model: AssetId) -> Self {
        Self {
            vehicle,
            model,
            size_m: 0.0,
            engine: Loop::SILENT,
            roll: Loop::SILENT,
            skid: Loop::SILENT,
            horn: Loop::SILENT,
            shot: EventInstance::NONE,
            gear: None,
            fidelity: Fidelity::Full,
            stalled_s: STALLED_S,
            surface: None,
            other_s: 0.0,
            chosen: false,
        }
    }

    /// Stops all of it, the last gear too: were the vehicle to go later, that would be heard as if
    /// it were in one's head, like every event whose emitter is gone.
    fn stop(&mut self, sink: &mut dyn SoundSink) {
        self.stop_shot(sink);
        for sound in [
            &mut self.engine,
            &mut self.roll,
            &mut self.skid,
            &mut self.horn,
        ] {
            sound.stop(sink);
        }
    }

    fn stop_shot(&mut self, sink: &mut dyn SoundSink) {
        if !self.shot.is_none() {
            sink.stop(self.shot, FADE_MS);
        }
        self.shot = EventInstance::NONE;
    }

    fn sound(
        &mut self,
        events: &Events,
        is: &VehicleTelemetry,
        state: VehicleSoundState,
        surfaces: &BTreeMap<SurfaceType, SwitchId>,
        dt: f32,
        sink: &mut dyn SoundSink,
    ) {
        let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
        // An electric motor turns backwards in reverse.
        let rpm = finite(is.engine_rpm).abs();
        let speed = finite(is.speed_mps).abs();
        let on_ground = is.wheels().iter().filter(|w| w.grounded);
        let slide = on_ground.map(|w| finite(w.slide_mps)).fold(0.0, f32::max);
        let load = if is.shifting {
            0.0
        } else {
            finite(is.engine_load).clamp(0.0, 1.0)
        };
        let params = [
            (RPM, rpm),
            (LOAD, load),
            (SPEED, speed),
            (SKID, slide),
            (IMMERSED, finite(is.immersed)),
        ];

        self.stalled_s = if rpm > STALLED_RPM {
            0.0
        } else {
            self.stalled_s + dt
        };
        let runs = state.engine_on && self.stalled_s < STALLED_S;
        let on = self.vehicle;
        self.engine.keep(runs, events.engine, on, &params, dt, sink);

        self.stand_on(is, surfaces, dt, sink);
        let past = |now: f32, sound: &Loop| now > if sound.wanted { STOPS_MPS } else { STARTS_MPS };
        let rolls = !is.airborne && past(speed, &self.roll);
        self.roll.keep(rolls, events.roll, on, &params, dt, sink);
        let slides = past(slide, &self.skid);
        self.skid.keep(slides, events.skid, on, &params, dt, sink);
        self.horn
            .keep(state.horn, events.horn, on, &params, dt, sink);

        if is.gear != 0 {
            let before = self.gear.replace(is.gear);
            if before.is_some_and(|before| before != is.gear)
                && let Some(event) = events.gear
            {
                self.stop_shot(sink);
                self.shot = sink.post(event, on, &params);
            }
        }
    }

    /// Follows what most wheels stand on. An event chooses by a switch as it is posted, so for
    /// another surface the tyres' loops are posted again, the one fading into the other.
    fn stand_on(
        &mut self,
        is: &VehicleTelemetry,
        surfaces: &BTreeMap<SurfaceType, SwitchId>,
        dt: f32,
        sink: &mut dyn SoundSink,
    ) {
        let mut under = [None; MAX_WHEELS];
        for (slot, wheel) in under.iter_mut().zip(is.wheels()) {
            *slot = wheel.grounded.then_some(wheel.surface);
        }
        let count = |on: SurfaceType| under.iter().filter(|u| **u == Some(on)).count();
        // Of as many wheels on two, the lower surface.
        let most = under.iter().flatten().copied();
        let most = most.max_by_key(|on| (count(*on), std::cmp::Reverse(*on)));
        let Some(most) = most.filter(|on| Some(*on) != self.surface) else {
            self.other_s = 0.0;
            return;
        };
        self.other_s += dt;
        if self.surface.is_some() && self.other_s < SURFACE_S {
            return;
        }
        self.surface = Some(most);
        self.other_s = 0.0;
        // One that nobody named takes the default.
        let name = surfaces.get(&most).copied();
        let name = name.unwrap_or(SwitchId::from_name(""));
        sink.set_switch(self.vehicle, SURFACE, name);
        for sound in [&mut self.roll, &mut self.skid] {
            let wanted = sound.wanted;
            sound.stop(sink);
            sound.wanted = wanted;
        }
    }
}

type Sounding = QueryState<(
    Entity,
    &'static Vehicle,
    &'static VehicleTelemetry,
    &'static WorldTransform,
)>;

/// The sound of one world's vehicles.
pub struct VehicleSounds {
    max: usize,
    vehicles: Option<Sounding>,
    heard: Vec<Heard>,
    /// How far off each is as it ranks, its entity and its model.
    near: Vec<(f64, u64, Entity, AssetId)>,
}

impl Default for VehicleSounds {
    fn default() -> Self {
        Self::new(24)
    }
}

impl VehicleSounds {
    /// At most `max` vehicles are heard at once.
    pub fn new(max: usize) -> Self {
        Self {
            max,
            vehicles: None,
            heard: Vec::new(),
            near: Vec::new(),
        }
    }

    /// Takes the value of [`VEHICLE_SOUNDS_MAX_KEY`], at start and when settings change. Without
    /// one nothing changes.
    pub fn apply_setting(&mut self, max: Option<SettingValue>) {
        if let Some(SettingValue::Int(max)) = max {
            self.max = max.clamp(0, 64) as usize;
        }
    }

    /// How many vehicles are heard now.
    pub fn heard(&self) -> usize {
        self.heard.len()
    }

    /// Makes `sink` play what the vehicles near `listener` sound like, `dt` seconds of real time
    /// after the last frame. Without a listener all fall silent. It gives a vehicle that is heard
    /// an [`AudioEmitter`] if it has none.
    pub fn update(
        &mut self,
        world: &mut World,
        listener: Option<WorldPos>,
        dt: f32,
        sink: &mut dyn SoundSink,
    ) {
        self.choose(world, listener);
        self.heard.retain_mut(|heard| {
            if !heard.chosen {
                heard.stop(sink);
            }
            heard.chosen
        });
        for heard in &mut self.heard {
            let e = heard.vehicle;
            let Some(sets) = world.resource::<VehicleSoundSets>() else {
                return;
            };
            let vehicle = world.get::<Vehicle>(e);
            let events = vehicle.and_then(|is| Some((*sets.sets.get(&is.model)?, *is)));
            let Some((events, Vehicle { model, fidelity })) = events else {
                continue;
            };
            if std::mem::replace(&mut heard.fidelity, fidelity) != fidelity {
                // The gear it is in then is no change of gear.
                heard.gear = None;
            }
            let size_m = events.size_m;
            let had = world.get::<AudioEmitter>(e).map(|emitter| emitter.size_m);
            if std::mem::replace(&mut heard.model, model) != model {
                // Another vehicle now, as another player's can be.
                heard.stop(sink);
                let was = heard.size_m;
                *heard = Heard {
                    fidelity,
                    ..Heard::new(e, model)
                };
                if had == Some(was)
                    && let Some(emitter) = world.get_mut::<AudioEmitter>(e)
                {
                    emitter.size_m = size_m;
                }
            }
            heard.size_m = size_m;
            if had.is_none() {
                let _ = world.insert(e, AudioEmitter { size_m });
            }
            let (Some(sets), Some(is)) = (
                world.resource::<VehicleSoundSets>(),
                world.get::<VehicleTelemetry>(e),
            ) else {
                continue;
            };
            let state = world.get::<VehicleSoundState>(e).copied();
            heard.sound(
                &events,
                is,
                state.unwrap_or_default(),
                &sets.surfaces,
                dt,
                sink,
            );
        }
    }

    /// Marks the vehicles that are to be heard, the nearest, and makes room for the new.
    fn choose(&mut self, world: &mut World, listener: Option<WorldPos>) {
        for heard in &mut self.heard {
            heard.chosen = false;
        }
        self.near.clear();
        let vehicles = self.vehicles.get_or_insert_with(|| world.query());
        let (Some(listener), Some(sets)) = (listener, world.resource::<VehicleSoundSets>()) else {
            return;
        };
        for (e, is, _, at) in vehicles.iter(world) {
            let Some(events) = sets.sets.get(&is.model) else {
                continue;
            };
            let mut away = at.position.distance(listener);
            if self.heard.iter().any(|heard| heard.vehicle == e) {
                away /= MARGIN;
            }
            if away <= f64::from(events.audible_m) {
                self.near.push((away, e.to_bits(), e, is.model));
            }
        }
        self.near
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (_, _, e, model) in self.near.iter().take(self.max) {
            match self.heard.iter_mut().find(|heard| heard.vehicle == *e) {
                Some(heard) => heard.chosen = true,
                None => self.heard.push(Heard {
                    chosen: true,
                    ..Heard::new(*e, *model)
                }),
            }
        }
    }
}
