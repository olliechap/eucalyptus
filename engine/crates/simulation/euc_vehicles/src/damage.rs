//! What damage does to a vehicle (vehicles spec, What to build item 13): the health of the parts its
//! description names, and what the step makes of it.
//!
//! [`VehicleDamage`] is the state. [`DamageEffects`] is what a step reads of it: a pure function of
//! the description and of each part's health in 256 steps, which is how a server sends it, so an
//! owner that predicts its vehicle feels exactly what the server's does.

use euc_ecs::{Component, Entity, QueryState, Resource, World};
use euc_math::{Vec3, WorldPos};
use euc_physics::{CollisionEvent, PhysicsWorld, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::desc::{DamagePart, WheelDesc, MAX_DAMAGE_COMPONENTS};
use crate::model::vec3;
use crate::plugin::{KeptWheels, Pairing};
use crate::ride::mounts;
use crate::{
    ChassisForces, Fidelity, Vehicle, VehicleDesc, VehicleError, VehicleEvent, VehicleModel,
    VehicleModels, VehicleSettings, VehicleTelemetry, MAX_WHEELS,
};

/// A damage component of a model: its place in [`crate::DamageDesc::components`].
/// [`VehicleModel::damage_component`] finds one by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DamageComponentId(pub u8);

/// How far gone a vehicle is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DamagePhase {
    #[default]
    Whole,
    /// Its fuel tank gave way. It explodes `explode_after_s` later, if that is not 0.
    Burning,
    /// Nothing in it works any more.
    Exploded,
}

/// Which side the steering was struck on, and so which way it now pulls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StruckSide {
    #[default]
    None,
    Left,
    Right,
}

/// The health of a vehicle's parts. The plugin gives one to every vehicle whose description names
/// parts that can be damaged. [`damage_vehicle`] and [`crate::repair_vehicle`] change it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VehicleDamage {
    /// Which parts these are: a model reloaded with others starts whole.
    layout: u64,
    count: u8,
    /// As shares of `max_health`.
    health: [f32; MAX_DAMAGE_COMPONENTS],
    side: StruckSide,
    phase: DamagePhase,
    burnt_ticks: u32,
}

impl Component for VehicleDamage {}

/// A share of health in 256 steps: 0 only for none and 255 only for all of it.
fn byte(share: f32) -> u8 {
    if share >= 1.0 {
        255
    } else if share > 0.0 {
        (share * 255.0).round().clamp(1.0, 254.0) as u8
    } else {
        0
    }
}

impl VehicleDamage {
    pub(crate) fn whole(model: &VehicleModel) -> Self {
        Self {
            layout: model.damage_layout(),
            count: model.desc().damage.components.len() as u8,
            health: [1.0; MAX_DAMAGE_COMPONENTS],
            side: StruckSide::None,
            phase: DamagePhase::Whole,
            burnt_ticks: 0,
        }
    }

    pub(crate) fn layout(&self) -> u64 {
        self.layout
    }

    /// Each component's health as a share of its `max_health`, in the description's order.
    pub fn shares(&self) -> &[f32] {
        &self.health[..usize::from(self.count).min(MAX_DAMAGE_COMPONENTS)]
    }

    /// The same as the step reads them.
    fn bytes(&self) -> impl ExactSizeIterator<Item = u8> + '_ {
        self.shares().iter().map(|share| byte(*share))
    }

    pub fn phase(&self) -> DamagePhase {
        self.phase
    }

    pub fn struck_side(&self) -> StruckSide {
        self.side
    }

    pub fn is_whole(&self) -> bool {
        self.phase == DamagePhase::Whole && self.bytes().all(|b| b == 255)
    }
}

/// What a vehicle's damage does to its step. The default is a whole vehicle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DamageEffects {
    engine: f32,
    lock: f32,
    misaligned_rad: f32,
    tyre_grip: [f32; MAX_WHEELS],
    brake: [f32; MAX_WHEELS],
    hull: f32,
    burst: u16,
    lost: u16,
}

const _: () = assert!(MAX_WHEELS <= 16);

impl Default for DamageEffects {
    fn default() -> Self {
        Self {
            engine: 1.0,
            lock: 1.0,
            misaligned_rad: 0.0,
            tyre_grip: [1.0; MAX_WHEELS],
            brake: [1.0; MAX_WHEELS],
            hull: 1.0,
            burst: 0,
            lost: 0,
        }
    }
}

impl DamageEffects {
    /// Of several components that stand for one part, the one that works least counts. A damage
    /// state of another description is taken for a whole vehicle's.
    pub fn of(desc: &VehicleDesc, damage: &VehicleDamage) -> Self {
        let mut out = Self::default();
        let components = &desc.damage.components;
        if damage.shares().len() != components.len() || damage.is_whole() {
            return out;
        }
        for (component, health) in components.iter().zip(damage.bytes()) {
            let least = component.function_at_zero;
            let works = least + (1.0 - least) * (f32::from(health) / 255.0);
            match component.part {
                DamagePart::Engine => out.engine = out.engine.min(works),
                DamagePart::Steering => out.lock = out.lock.min(works),
                DamagePart::Wheel(wheel) => {
                    let wheel = usize::from(wheel);
                    if let Some(brake) = out.brake.get_mut(wheel) {
                        *brake = brake.min(works);
                        if works <= 0.0 {
                            out.lost |= 1 << wheel;
                        }
                    }
                }
                // A tyre holds as it did until it bursts.
                DamagePart::Tyre(wheel) if health == 0 => {
                    let wheel = usize::from(wheel);
                    if let Some(grip) = out.tyre_grip.get_mut(wheel) {
                        *grip = grip.min(least);
                        out.burst |= 1 << wheel;
                    }
                }
                DamagePart::Hull => out.hull = out.hull.min(works),
                // The rotor has nothing to weaken yet; the tank is in the phase.
                DamagePart::Tyre(_) | DamagePart::Rotor | DamagePart::FuelTank => {}
            }
        }
        // Whatever its engine does at zero health, and if it has no health of its own.
        if damage.phase == DamagePhase::Exploded {
            out.engine = 0.0;
        }
        let off = desc.damage.misalign_rad * (1.0 - out.lock);
        out.misaligned_rad = match damage.side {
            StruckSide::None => 0.0,
            StruckSide::Left => -off,
            StruckSide::Right => off,
        };
        out
    }

    /// How much of the engine's driving torque is left, 0 to 1.
    pub fn engine(&self) -> f32 {
        self.engine
    }

    /// The engine gives nothing and does not idle.
    pub fn engine_is_dead(&self) -> bool {
        self.engine <= 0.0
    }

    /// How much of the steering's lock is left, 0 to 1.
    pub fn steering(&self) -> f32 {
        self.lock
    }

    /// How much of a hull's buoyancy is left, 0 to 1. With too little it sinks.
    pub fn hull(&self) -> f32 {
        self.hull
    }

    /// How far to the right the steered wheels point with the steering straight.
    pub fn misaligned_rad(&self) -> f32 {
        self.misaligned_rad
    }

    /// How much of its grip a wheel's tyre has: less than 1 only for one that burst.
    pub fn tyre_grip(&self, wheel: usize) -> f32 {
        self.tyre_grip.get(wheel).copied().unwrap_or(1.0)
    }

    /// How much of a wheel's brake is left; nothing on a lost one.
    pub fn brake(&self, wheel: usize) -> f32 {
        if self.is_lost(wheel) {
            0.0
        } else {
            self.brake.get(wheel).copied().unwrap_or(1.0)
        }
    }

    /// The tyre has burst: the wheel rolls on its rim.
    pub fn is_burst(&self, wheel: usize) -> bool {
        wheel < MAX_WHEELS && self.burst >> wheel & 1 == 1
    }

    /// The wheel has come off.
    pub fn is_lost(&self, wheel: usize) -> bool {
        wheel < MAX_WHEELS && self.lost >> wheel & 1 == 1
    }

    pub fn lost_wheels(&self) -> usize {
        self.lost.count_ones() as usize
    }

    /// The radius a wheel rolls on.
    pub fn radius_m(&self, wheel: usize, desc: &WheelDesc) -> f32 {
        if self.is_burst(wheel) {
            desc.rim_radius()
        } else {
            desc.radius_m
        }
    }

    /// It cannot follow a path as a whole vehicle does.
    pub(crate) fn is_crippled(&self) -> bool {
        self.burst != 0 || self.lost != 0 || self.engine_is_dead()
    }

    /// Its wheels stand otherwise than they did with `before`.
    fn stands_otherwise(&self, before: &Self) -> bool {
        (self.burst, self.lost) != (before.burst, before.lost)
    }

    /// Of a vehicle in the world; the default for one that has no damage.
    pub(crate) fn in_world(world: &World, vehicle: Entity, model: &VehicleModel) -> Self {
        world
            .get::<VehicleDamage>(vehicle)
            .map_or_else(Self::default, |damage| Self::of(model.desc(), damage))
    }
}

/// A vehicle's damage in [`VehicleTelemetry`], for its looks and sounds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DamageSummary {
    /// The least health share of its components; 1 for a whole vehicle.
    pub worst: f32,
    pub phase: DamagePhase,
    burst: u16,
    lost: u16,
}

impl Default for DamageSummary {
    fn default() -> Self {
        Self {
            worst: 1.0,
            phase: DamagePhase::Whole,
            burst: 0,
            lost: 0,
        }
    }
}

impl DamageSummary {
    fn new(damage: &VehicleDamage, effects: &DamageEffects) -> Self {
        Self {
            worst: damage.shares().iter().fold(1.0, |least, s| s.min(least)),
            phase: damage.phase,
            burst: effects.burst,
            lost: effects.lost,
        }
    }

    pub fn is_burst(&self, wheel: usize) -> bool {
        wheel < MAX_WHEELS && self.burst >> wheel & 1 == 1
    }

    pub fn is_lost(&self, wheel: usize) -> bool {
        wheel < MAX_WHEELS && self.lost >> wheel & 1 == 1
    }
}

/// Where each component takes an impact, from the chassis' origin.
pub(crate) fn places(desc: &VehicleDesc) -> impl Iterator<Item = Option<Vec3>> + '_ {
    desc.damage.components.iter().map(|component| {
        component.position.map(vec3).or(match component.part {
            DamagePart::Wheel(wheel) | DamagePart::Tyre(wheel) => {
                mounts(desc).nth(usize::from(wheel)).map(|(axle, mount)| {
                    mount - Vec3::Y * desc.axles[axle].wheel.suspension.rest_length_m
                })
            }
            _ => None,
        })
    })
}

/// Takes `lost`, a share, off one component's health, with what follows from it. `side` is where a
/// blow came from, if it came from somewhere.
fn hurt(
    damage: &mut VehicleDamage,
    desc: &VehicleDesc,
    vehicle: Entity,
    component: DamageComponentId,
    lost: f32,
    side: Option<StruckSide>,
    events: &mut Vec<VehicleEvent>,
) {
    let index = usize::from(component.0);
    let (Some(part), Some(health)) = (
        desc.damage.components.get(index),
        damage.health.get_mut(index),
    ) else {
        return;
    };
    if lost.is_nan() || lost <= 0.0 || *health <= 0.0 {
        return;
    }
    *health = (*health - lost).max(0.0);
    let left = *health;
    if part.part == DamagePart::Steering
        && let Some(side) = side
    {
        damage.side = side;
    }
    events.push(VehicleEvent::ComponentDamaged {
        vehicle,
        component,
        health: left * part.max_health,
    });
    if left > 0.0 {
        return;
    }
    match part.part {
        // Another component may have burst it already.
        DamagePart::Tyre(wheel)
            if !desc
                .damage
                .components
                .iter()
                .zip(damage.shares())
                .enumerate()
                .any(|(other, (c, share))| {
                    other != index && c.part == part.part && *share <= 0.0
                }) =>
        {
            events.push(VehicleEvent::TyreBurst { vehicle, wheel });
        }
        DamagePart::FuelTank if desc.damage.can_burn && damage.phase == DamagePhase::Whole => {
            damage.phase = DamagePhase::Burning;
            damage.burnt_ticks = 0;
            events.push(VehicleEvent::CaughtFire { vehicle });
        }
        _ => {}
    }
}

/// Writes a vehicle's new damage. One whose wheels now stand otherwise has none of its steps cover
/// two ticks for a while, and does not go on as it parked.
pub(crate) fn put(
    world: &mut World,
    vehicle: Entity,
    desc: &VehicleDesc,
    before: &VehicleDamage,
    now: VehicleDamage,
) {
    let (was, is) = (
        DamageEffects::of(desc, before),
        DamageEffects::of(desc, &now),
    );
    if is.stands_otherwise(&was) {
        if let Some(pairing) = world.get_mut::<Pairing>(vehicle) {
            pairing.unsettle();
        }
        let _ = world.remove::<KeptWheels>(vehicle);
    }
    if let Some(slot) = world.get_mut::<VehicleDamage>(vehicle) {
        *slot = now;
    }
    if let Some(telemetry) = world.get_mut::<VehicleTelemetry>(vehicle) {
        telemetry.damage = DamageSummary::new(&now, &is);
    }
}

/// The side a point on a vehicle is on.
fn side_of(local: Vec3) -> Option<StruckSide> {
    match local.x {
        x if x < 0.0 => Some(StruckSide::Left),
        x if x > 0.0 => Some(StruckSide::Right),
        _ => None,
    }
}

/// A vehicle's model and damage, for a call from the game. Refused where damage is not this world's
/// to decide.
pub(crate) fn known(
    world: &World,
    vehicle: Entity,
) -> Result<(VehicleModel, VehicleDamage), VehicleError> {
    if world
        .resource::<VehicleSettings>()
        .is_some_and(|settings| !settings.takes_damage)
    {
        return Err(VehicleError::DamageOff);
    }
    let has = world.get::<Vehicle>(vehicle);
    let model = has.and_then(|v| world.resource::<VehicleModels>()?.get(v.model));
    let damage = world.get::<VehicleDamage>(vehicle);
    match (model, damage) {
        (Some(model), Some(damage)) if damage.layout == model.damage_layout() => {
            Ok((model.clone(), *damage))
        }
        _ => Err(VehicleError::NoDamage(vehicle)),
    }
}

/// Takes `amount` of health off one of a vehicle's components, and says how much is left. `at` is
/// where it was struck, if it was: damaged steering pulls to that side. The next step feels it, and
/// what comes of it is raised as an impact's is ([`VehicleEvent`]).
///
/// A vehicle has its [`VehicleDamage`] from its first tick. Refuses an amount that is negative or
/// not a number, and everything in a world that does not decide damage
/// ([`VehicleSettings::takes_damage`]).
pub fn damage_vehicle(
    world: &mut World,
    vehicle: Entity,
    component: DamageComponentId,
    amount: f32,
    at: Option<WorldPos>,
) -> Result<f32, VehicleError> {
    let (model, before) = known(world, vehicle)?;
    let desc = model.desc();
    let index = usize::from(component.0);
    let Some(part) = desc.damage.components.get(index) else {
        return Err(VehicleError::UnknownDamageComponent(component.0));
    };
    if !(amount >= 0.0 && amount.is_finite()) {
        return Err(VehicleError::InvalidDamage(amount));
    }
    let side = at
        .zip(world.get::<WorldTransform>(vehicle))
        .and_then(|(at, stands)| {
            side_of(
                stands
                    .rotation
                    .inverse()
                    .rotate(at.relative_to(stands.position)),
            )
        });
    let (mut now, mut events) = (before, Vec::new());
    let lost = amount / part.max_health;
    hurt(&mut now, desc, vehicle, component, lost, side, &mut events);
    put(world, vehicle, desc, &before, now);
    for event in events {
        world.send_event(event);
    }
    Ok(now.health[index] * part.max_health)
}

/// The wheels whose suspension ran into its bump stop in this tick, and how fast, in entity order.
///
/// Only Full vehicles have any. To a Reduced one's single ray every kerb is a step, however slowly
/// it is driven up, and its steps may cover two ticks; a Kinematic one has no suspension.
#[derive(Default)]
pub(crate) struct StopBlows(Vec<StopBlow>);

#[derive(Clone, Copy)]
struct StopBlow {
    vehicle: Entity,
    wheel: u8,
    mps: f32,
}

impl Resource for StopBlows {}

impl StopBlows {
    pub fn note(&mut self, vehicle: Entity, fidelity: Fidelity, forces: &ChassisForces) {
        if fidelity != Fidelity::Full {
            return;
        }
        // One that is stepped again counts as it went the last time.
        self.0.retain(|blow| blow.vehicle != vehicle);
        for (wheel, mps) in forces.stops_mps.iter().enumerate() {
            if *mps > 0.0 {
                let wheel = wheel as u8;
                let mps = *mps;
                self.0.push(StopBlow {
                    vehicle,
                    wheel,
                    mps,
                });
            }
        }
    }
}

/// The `vehicles.damage` system.
#[derive(Default)]
pub(crate) struct DamageSystem {
    vehicles: Option<QueryState<(Entity, &'static Vehicle, &'static VehicleDamage)>>,
    /// Vehicles that burn, in entity order.
    burning: Vec<Entity>,
    blows: Vec<Blow>,
    stops: Vec<StopBlow>,
    events: Vec<VehicleEvent>,
}

/// An impact on a vehicle.
struct Blow {
    vehicle: Entity,
    point: WorldPos,
    impulse: f32,
}

impl DamageSystem {
    pub fn run(&mut self, world: &mut World) {
        let Some(settings) = world.resource::<VehicleSettings>().copied() else {
            return;
        };
        self.look(world, &settings);
        if settings.takes_damage {
            for index in 0..self.burning.len() {
                self.burn(world, self.burning[index]);
            }
            for index in 0..self.blows.len() {
                self.strike(world, index, settings.impact_damage_scale);
            }
            for index in 0..self.stops.len() {
                self.stop(world, self.stops[index], settings.impact_damage_scale);
            }
        }
        for event in self.events.drain(..) {
            world.send_event(event);
        }
    }

    /// Finds what burns and what was struck, and says in telemetry how each vehicle does.
    fn look(&mut self, world: &mut World, settings: &VehicleSettings) {
        self.burning.clear();
        self.blows.clear();
        self.stops.clear();
        if let Some(stops) = world.resource_mut::<StopBlows>() {
            self.stops.append(&mut stops.0);
        }
        self.stops
            .sort_unstable_by_key(|blow| (blow.vehicle.to_bits(), blow.wheel));
        let vehicles = self.vehicles.get_or_insert_with(|| {
            world.query::<(Entity, &'static Vehicle, &'static VehicleDamage)>()
        });
        self.burning.extend(
            vehicles
                .iter(world)
                .filter(|(_, _, damage)| !damage.is_whole())
                .map(|(entity, ..)| entity),
        );
        self.burning.sort_unstable_by_key(|entity| entity.to_bits());
        for entity in &self.burning {
            let model = world
                .get::<Vehicle>(*entity)
                .and_then(|v| world.resource::<VehicleModels>()?.get(v.model));
            let (Some(model), Some(damage)) = (model, world.get::<VehicleDamage>(*entity)) else {
                continue;
            };
            let summary = DamageSummary::new(damage, &DamageEffects::of(model.desc(), damage));
            if let Some(telemetry) = world.get_mut::<VehicleTelemetry>(*entity) {
                telemetry.damage = summary;
            }
        }
        self.burning.retain(|entity| {
            world
                .get::<VehicleDamage>(*entity)
                .is_some_and(|damage| damage.phase == DamagePhase::Burning)
        });
        let Some(physics) = world.resource::<PhysicsWorld>() else {
            return;
        };
        if !settings.takes_damage || settings.impact_damage_scale <= 0.0 {
            return;
        }
        for event in physics.events() {
            let CollisionEvent::Impact {
                a,
                b,
                point,
                impulse,
                ..
            } = *event
            else {
                continue;
            };
            for vehicle in [a, b] {
                if world.get::<VehicleDamage>(vehicle).is_some() {
                    self.blows.push(Blow {
                        vehicle,
                        point,
                        impulse,
                    });
                }
            }
        }
    }

    fn burn(&mut self, world: &mut World, vehicle: Entity) {
        let Ok((model, before)) = known(world, vehicle) else {
            return;
        };
        let after_s = model.desc().damage.explode_after_s;
        let Some(dt) = world.resource::<PhysicsWorld>().map(|p| p.desc().tick_dt()) else {
            return;
        };
        if after_s <= 0.0 {
            return;
        }
        let mut now = before;
        now.burnt_ticks = now.burnt_ticks.saturating_add(1);
        // The nearest tick to that time, and never the one it caught fire on.
        if f64::from(now.burnt_ticks) >= (f64::from(after_s) / f64::from(dt)).round().max(1.0) {
            now.phase = DamagePhase::Exploded;
            now.health = [0.0; MAX_DAMAGE_COMPONENTS];
            self.events.push(VehicleEvent::Destroyed { vehicle });
        }
        put(world, vehicle, model.desc(), &before, now);
    }

    fn stop(&mut self, world: &mut World, blow: StopBlow, scale: f32) {
        let Ok((model, before)) = known(world, blow.vehicle) else {
            return;
        };
        let desc = model.desc();
        let mut now = before;
        for (index, component) in desc.damage.components.iter().enumerate() {
            let (DamagePart::Wheel(wheel) | DamagePart::Tyre(wheel)) = component.part else {
                continue;
            };
            let Some(stop) = component.bump_stop.filter(|_| wheel == blow.wheel) else {
                continue;
            };
            hurt(
                &mut now,
                desc,
                blow.vehicle,
                DamageComponentId(index as u8),
                stop.lost(blow.mps) * scale,
                None,
                &mut self.events,
            );
        }
        if now != before {
            put(world, blow.vehicle, desc, &before, now);
        }
    }

    fn strike(&mut self, world: &mut World, index: usize, scale: f32) {
        let Blow {
            vehicle,
            point,
            impulse,
        } = self.blows[index];
        let (Ok((model, before)), Some(at)) = (
            known(world, vehicle),
            world.get::<WorldTransform>(vehicle).copied(),
        ) else {
            return;
        };
        let desc = model.desc();
        let local = at.rotation.inverse().rotate(point.relative_to(at.position));
        let mut now = before;
        for (index, (component, place)) in
            desc.damage.components.iter().zip(places(desc)).enumerate()
        {
            let near = match place {
                Some(place) if component.reach_m > 0.0 => {
                    (1.0 - (local - place).length() / component.reach_m).max(0.0)
                }
                _ => 1.0,
            };
            let points = component.damage_per_impulse
                * (impulse - component.impulse_threshold).max(0.0)
                * near
                * scale;
            hurt(
                &mut now,
                desc,
                vehicle,
                DamageComponentId(index as u8),
                points / component.max_health,
                side_of(local),
                &mut self.events,
            );
        }
        if now != before {
            put(world, vehicle, desc, &before, now);
        }
    }
}

/// A vehicle's damage in as few bytes as its next step needs, for whoever predicts or shows it: a
/// bit for each component of its description that is not whole, a byte for the struck side and the
/// phase, and a byte for each damaged component. It changes seldom, so it is not part of
/// [`crate::VehicleNetState`]; a client restores both for the same tick.
///
/// How long a vehicle has burnt is not in it: only the server's clock makes it explode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleDamageNetState {
    count: u8,
    health: [u8; MAX_DAMAGE_COMPONENTS],
    side: StruckSide,
    phase: DamagePhase,
}

impl VehicleDamageNetState {
    /// The most bytes a state takes on the wire.
    pub const MAX_BYTES: usize = MAX_DAMAGE_COMPONENTS.div_ceil(8) + 1 + MAX_DAMAGE_COMPONENTS;

    pub fn pack(damage: &VehicleDamage) -> Self {
        let mut health = [255; MAX_DAMAGE_COMPONENTS];
        for (slot, byte) in health.iter_mut().zip(damage.bytes()) {
            *slot = byte;
        }
        Self {
            count: damage.shares().len() as u8,
            health,
            side: damage.side,
            phase: damage.phase,
        }
    }

    /// The damage it was packed from, as far as a step can tell. Refused for a model with another
    /// number of components.
    pub fn unpack(&self, model: &VehicleModel) -> Result<VehicleDamage, VehicleError> {
        if usize::from(self.count) != model.desc().damage.components.len() {
            return Err(VehicleError::NetStateMismatch);
        }
        Ok(VehicleDamage {
            health: self.health.map(|byte| f32::from(byte) / 255.0),
            side: self.side,
            phase: self.phase,
            ..VehicleDamage::whole(model)
        })
    }

    pub fn to_bytes(&self, out: &mut Vec<u8>) {
        let health = &self.health[..usize::from(self.count)];
        let mut mask = 0u32;
        for (index, byte) in health.iter().enumerate() {
            mask |= u32::from(*byte != 255) << index;
        }
        out.extend(&mask.to_le_bytes()[..health.len().div_ceil(8)]);
        out.push(self.side as u8 | (self.phase as u8) << 2);
        out.extend(health.iter().filter(|byte| **byte != 255));
    }

    /// Reads back what [`Self::to_bytes`] wrote for a vehicle of this model. Refuses anything it
    /// would not have written.
    pub fn from_bytes(bytes: &[u8], model: &VehicleModel) -> Result<Self, VehicleError> {
        let count = model.desc().damage.components.len();
        let read = || {
            let (mask_bytes, rest) = bytes.split_at_checked(count.div_ceil(8))?;
            let mut mask = [0; 4];
            mask[..mask_bytes.len()].copy_from_slice(mask_bytes);
            let mask = u32::from_le_bytes(mask);
            let (flags, damaged) = rest.split_first()?;
            if u64::from(mask) >> count != 0 || mask.count_ones() as usize != damaged.len() {
                return None;
            }
            let side = match flags & 3 {
                0 => StruckSide::None,
                1 => StruckSide::Left,
                2 => StruckSide::Right,
                _ => return None,
            };
            let phase = match flags >> 2 {
                0 => DamagePhase::Whole,
                1 => DamagePhase::Burning,
                2 => DamagePhase::Exploded,
                _ => return None,
            };
            let mut health = [255; MAX_DAMAGE_COMPONENTS];
            let set = (0..count).filter(|index| mask >> index & 1 == 1);
            for (index, byte) in set.zip(damaged) {
                if *byte == 255 {
                    return None;
                }
                health[index] = *byte;
            }
            Some(Self {
                count: count as u8,
                health,
                side,
                phase,
            })
        };
        read().ok_or(VehicleError::NetStateMismatch)
    }
}
