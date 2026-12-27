//! How a vehicle reads its driver's `InputFrame` (INPUT-10; the feature `vehicles`).
//!
//! [`VehicleIntent`] turns the actions of `euc_input::driving_actions`, or a game's own, into a
//! [`VehicleInput`]. In an automatic the brake pedal also backs, once the vehicle stands. All of
//! that is here and none of it in the vehicles' step, so a computer driver's input means what it
//! always has.

use euc_ecs::{Entity, World};
use euc_input::{ActionId, InputFrame, InputFrameAssembler, BRAKE, CLUTCH, STEER, THROTTLE};
use euc_input::{GEAR_DOWN, GEAR_UP, HANDBRAKE, STEER_LEFT, STEER_RIGHT};
use euc_physics::PhysicsWorld;
use euc_vehicles::{
    velocity_on_waking, GearRequest, Vehicle, VehicleDesc, VehicleInput, VehicleModels, Wheels,
};

/// A vehicle slower than this, in metres per second, stands: the pedals may change places.
const STANDS_MPS: f32 = 0.5;
/// How far down a pedal is before it says which way to go.
const PRESSED: f32 = 0.1;

/// The frame's actions that drive a vehicle. A button gives all or nothing; the strongest of an
/// action's button and its axis counts.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleBindings {
    pub throttle: ActionId,
    pub brake: ActionId,
    pub steer_left: ActionId,
    pub steer_right: ActionId,
    pub handbrake: ActionId,
    pub clutch: ActionId,
    pub gear_up: ActionId,
    pub gear_down: ActionId,
    /// Axes: a trigger's 0 to 1, and a stick's or a wheel's -1 (left) to 1.
    pub throttle_axis: Option<ActionId>,
    pub brake_axis: Option<ActionId>,
    pub steer_axis: Option<ActionId>,
    pub clutch_axis: Option<ActionId>,
}

impl Default for VehicleBindings {
    /// The actions of `euc_input::driving_actions`. A game whose throttle, brake or clutch of the
    /// same name is a button is read as well.
    fn default() -> Self {
        Self {
            throttle: THROTTLE.id,
            brake: BRAKE.id,
            steer_left: STEER_LEFT.id,
            steer_right: STEER_RIGHT.id,
            handbrake: HANDBRAKE.id,
            clutch: CLUTCH.id,
            gear_up: GEAR_UP.id,
            gear_down: GEAR_DOWN.id,
            throttle_axis: Some(THROTTLE.id),
            brake_axis: Some(BRAKE.id),
            steer_axis: Some(STEER.id),
            clutch_axis: Some(CLUTCH.id),
        }
    }
}

/// How a vehicle reads its driver's `InputFrame`: the same on the server and every client.
#[derive(Clone, Debug)]
pub struct VehicleIntent {
    pub layout: InputFrameAssembler,
    pub bindings: VehicleBindings,
    /// The brake of an automatic that stands backs it, and the throttle then brakes until it
    /// stands. A gear asked for by its button comes first in its tick, but with this on a
    /// vehicle that stands in reverse and is not backed goes to first by itself.
    ///
    /// Nothing sends it: a server and a client that differ in it correct each other all the time.
    pub backs: bool,
}

impl VehicleIntent {
    /// The default bindings, and a brake that backs.
    pub fn new(layout: InputFrameAssembler) -> Self {
        Self {
            layout,
            bindings: VehicleBindings::default(),
            backs: true,
        }
    }

    /// What `frame` asks of a vehicle; without a frame, nothing. A gear is asked for by the press
    /// of its button, so that one held down asks once.
    pub fn read(&self, frame: Option<&InputFrame>) -> VehicleInput {
        let Some(frame) = frame else {
            return VehicleInput::default();
        };
        let button = |id: ActionId| self.layout.button_of(id);
        let held = |id| f32::from(u8::from(button(id).is_some_and(|b| frame.button(b))));
        let axis = |id: Option<ActionId>| {
            let (x, _) = id.and_then(|id| self.layout.axes_of(id))?;
            frame.axes.get(x).copied()
        };
        let pedal = |by, stick| held(by).max(axis(stick).unwrap_or(0.0));
        let b = &self.bindings;
        let keys = held(b.steer_right) - held(b.steer_left);
        let steer = axis(b.steer_axis)
            .filter(|stick| stick.abs() > keys.abs())
            .unwrap_or(keys);
        let (up, down) = (button(b.gear_up), button(b.gear_down));
        let gear_request = frame.edges.iter().filter(|edge| edge.pressed).fold(
            GearRequest::None,
            |asked, edge| match Some(edge.button) {
                pressed if pressed == up => GearRequest::Up,
                pressed if pressed == down => GearRequest::Down,
                _ => asked,
            },
        );
        VehicleInput {
            throttle: pedal(b.throttle, b.throttle_axis),
            brake: pedal(b.brake, b.brake_axis),
            steer,
            handbrake: held(b.handbrake) > 0.0,
            clutch: pedal(b.clutch, b.clutch_axis),
            gear_request,
            ..VehicleInput::default()
        }
        .sanitised()
    }

    /// [`VehicleIntent::read`] for `vehicle` as it is now, with [`VehicleIntent::backs`]. The
    /// caller writes it to the vehicle before `vehicles.simulate`, and keeps the
    /// `assists_override` that is there.
    pub fn read_for(
        &self,
        world: &World,
        vehicle: Entity,
        frame: Option<&InputFrame>,
    ) -> VehicleInput {
        let input = self.read(frame);
        // Nobody at the wheel changes no gear.
        if !self.backs || frame.is_none() {
            return input;
        }
        backed(world, vehicle, input).unwrap_or(input)
    }
}

/// `input` as a brake that backs makes it; `None` for a vehicle that has no such thing.
fn backed(world: &World, vehicle: Entity, input: VehicleInput) -> Option<VehicleInput> {
    let model = world.get::<Vehicle>(vehicle)?.model;
    let model = world.resource::<VehicleModels>()?.get(model)?;
    // The wheels and the chassis are what a client's prediction puts back. Telemetry is not.
    let wheels = world.get::<Wheels>(vehicle)?;
    let physics = world.resource::<PhysicsWorld>()?;
    let linear = match velocity_on_waking(world, vehicle) {
        Some(parked) => parked.linear,
        None => physics.body_velocity(physics.body_of(vehicle)?)?.0,
    };
    let stands = linear.length() < STANDS_MPS;
    can_back(model.desc()).then(|| pedals(input, wheels, stands))
}

fn can_back(desc: &VehicleDesc) -> bool {
    let gearbox = desc.gearbox.as_ref();
    desc.hull.is_none() && gearbox.is_some_and(|g| g.automatic && g.reverse_ratio > 0.0)
}

fn pedals(input: VehicleInput, wheels: &Wheels, stands: bool) -> VehicleInput {
    let drivetrain = wheels.drivetrain();
    let shifting = drivetrain.shift_left_s > 0.0;
    let (go, stop) = (input.throttle >= PRESSED, input.brake >= PRESSED);
    let mut out = input;
    let wants = if drivetrain.gear >= 0 {
        (stands && !shifting && stop && !go).then_some(-1)
    } else {
        if !shifting {
            (out.throttle, out.brake) = (input.brake, input.throttle);
        }
        // Let go during the shift, it goes back though it has begun to roll.
        ((stands || shifting) && (go || !stop)).then_some(1)
    };
    if let (GearRequest::None, Some(gear)) = (input.gear_request, wants) {
        out.gear_request = GearRequest::Set(gear);
    }
    out
}

#[cfg(test)]
mod tests {
    use euc_vehicles::examples;

    use super::*;

    #[test]
    fn a_boat_does_not_back_by_its_brake() {
        let car = examples::car().unwrap();
        assert!(can_back(&car));
        let boat = examples::boat().unwrap();
        assert!(!can_back(&boat));
        // Whatever its gearbox.
        let hull = boat.hull.clone();
        assert!(hull.is_some() && !can_back(&VehicleDesc { hull, ..car }));
    }
}
