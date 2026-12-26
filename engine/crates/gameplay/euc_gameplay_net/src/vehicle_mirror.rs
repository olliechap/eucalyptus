//! What of a vehicle goes over the wire (VEH-17).
//!
//! The mirrors are the state that a client's prediction keeps and rolls back; the server works
//! from its own exact state and only publishes them.

use euc_asset_db::AssetId;
use euc_ecs::Component;
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_netcode::{hermite, BodyPose, Interpolated, PredictedComponent, VisualError};
use euc_reflect::Reflect;
use euc_replication::Replicated;
use euc_transport::{BitError, BitReader, BitWriter, NetCodec};
use euc_vehicles::{
    AssistMask, ChassisKinematics, ShownWheel, TyreModelKind, VehicleDamage, VehicleDamageNetState,
    VehicleError, VehicleModel, VehicleNetState, VehicleRules, VehicleShown, MAX_WHEELS,
};

/// How far a prediction may be from the server before it is corrected. On the wire, to its owner,
/// the numbers are exact.
const NEAR_M: f32 = 0.02;
const NEAR_RAD: f32 = 0.0035;
const NEAR_MPS: f32 = 0.05;
const NEAR_RAD_S: f32 = 0.02;

/// How far from the origin a vehicle's place can be sent.
pub(crate) const REACH_M: f64 = 8192.0;

/// A vehicle's chassis: its pose and its motion, for everybody. Its owner predicts it and gets it
/// bit for bit; to the others positions go in steps of 2 mm, within ±8192 m.
///
/// The velocity is the centre of mass's, as physics has it, and the position the chassis'
/// origin's. The rotation has one sign (`w` is not negative).
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq)]
#[replicated(stream = snapshot, condition = All, owner_exact)]
pub struct NetVehicle {
    #[net(range = -8192.0..=8191.998046875, bits = 23)]
    pub x: f32,
    #[net(range = -8192.0..=8191.998046875, bits = 23)]
    pub y: f32,
    #[net(range = -8192.0..=8191.998046875, bits = 23)]
    pub z: f32,
    #[net(range = -1.0..=1.0, bits = 12)]
    pub qx: f32,
    #[net(range = -1.0..=1.0, bits = 12)]
    pub qy: f32,
    #[net(range = -1.0..=1.0, bits = 12)]
    pub qz: f32,
    #[net(range = -1.0..=1.0, bits = 12)]
    pub qw: f32,
    #[net(range = -128.0..=127.99609375, bits = 16)]
    pub vx: f32,
    #[net(range = -128.0..=127.99609375, bits = 16)]
    pub vy: f32,
    #[net(range = -128.0..=127.99609375, bits = 16)]
    pub vz: f32,
    #[net(range = -32.0..=31.9921875, bits = 13)]
    pub wx: f32,
    #[net(range = -32.0..=31.9921875, bits = 13)]
    pub wy: f32,
    #[net(range = -32.0..=31.9921875, bits = 13)]
    pub wz: f32,
}

impl Component for NetVehicle {}

impl NetVehicle {
    pub fn capture(at: WorldPos, rotation: Quat, linear: Vec3, angular: Vec3) -> Self {
        // `q` and `-q` are one rotation, and a change of sign would send all four numbers.
        let sign = if rotation.w < 0.0 { -1.0 } else { 1.0 };
        Self {
            x: at.0.x as f32,
            y: at.0.y as f32,
            z: at.0.z as f32,
            qx: rotation.x * sign,
            qy: rotation.y * sign,
            qz: rotation.z * sign,
            qw: rotation.w * sign,
            vx: linear.x,
            vy: linear.y,
            vz: linear.z,
            wx: angular.x,
            wy: angular.y,
            wz: angular.z,
        }
    }

    pub fn position(&self) -> WorldPos {
        WorldPos(DVec3::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.z),
        ))
    }

    pub fn rotation(&self) -> Quat {
        Quat {
            x: self.qx,
            y: self.qy,
            z: self.qz,
            w: self.qw,
        }
        .normalize_or_identity()
    }

    pub fn linear(&self) -> Vec3 {
        Vec3::new(self.vx, self.vy, self.vz)
    }

    pub fn angular(&self) -> Vec3 {
        Vec3::new(self.wx, self.wy, self.wz)
    }

    /// The chassis as a vehicle's step takes it.
    pub fn chassis(&self) -> ChassisKinematics {
        ChassisKinematics {
            position: self.position(),
            rotation: self.rotation(),
            linear: self.linear(),
            angular: self.angular(),
            body: None,
        }
    }
}

/// The angle between two rotations, in radians.
fn angle(a: Quat, b: Quat) -> f32 {
    euc_math::quant::quat_angle_degrees(a, b).to_radians()
}

/// By hand, for the rotation is one thing and not four numbers.
impl PredictedComponent for NetVehicle {
    const CARRIES_POSE: bool = true;

    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted.position().relative_to(server.position()).length() <= NEAR_M
            && angle(predicted.rotation(), server.rotation()) <= NEAR_RAD
            && (predicted.linear() - server.linear()).length() <= NEAR_MPS
            && (predicted.angular() - server.angular()).length() <= NEAR_RAD_S
    }

    fn visual_error(old: &Self, new: &Self) -> Option<VisualError> {
        Some(VisualError {
            translation: new.position().relative_to(old.position()),
            rotation: (new.rotation() * old.rotation().inverse()).normalize_or_identity(),
        })
    }

    fn body_pose(&self) -> Option<BodyPose> {
        Some(BodyPose {
            position: self.position(),
            rotation: self.rotation(),
            linear: self.linear(),
            angular: self.angular(),
        })
    }
}

/// Another player's vehicle is drawn between the states received, and past the newest goes on as
/// it went and turned.
impl Interpolated for NetVehicle {
    fn interpolate(a: &Self, b: &Self, t: f32, dt_s: f32) -> Self {
        let at = |p0, v0, p1, v1| hermite(p0, v0, p1, v1, t, dt_s);
        let turn = a.rotation().slerp(b.rotation(), t);
        let mut out = Self::capture(
            WorldPos::ORIGIN,
            turn,
            a.linear().lerp(b.linear(), t),
            a.angular().lerp(b.angular(), t),
        );
        out.x = at(a.x, a.vx, b.x, b.vx);
        out.y = at(a.y, a.vy, b.y, b.vy);
        out.z = at(a.z, a.vz, b.z, b.vz);
        out
    }

    fn extrapolate(last: &Self, dt_s: f32) -> Self {
        let turned = last.angular() * dt_s;
        let angle = turned.length();
        let rotation = if angle > 0.0 {
            Quat::from_axis_angle(turned * (1.0 / angle), angle) * last.rotation()
        } else {
            last.rotation()
        };
        Self::capture(
            last.position().offset(last.linear() * dt_s),
            rotation.normalize_or_identity(),
            last.linear(),
            last.angular(),
        )
    }

    fn pose(&self) -> Option<(WorldPos, Quat)> {
        Some((self.position(), self.rotation()))
    }
}

/// A length and as many bytes: a state whose own crate says how it is written. Past the length all
/// are zero, so that equal states are equal mirrors.
macro_rules! bytes_mirror {
    ($(#[$doc:meta])* $name:ident, $inner:ident, $most:expr, $len_bits:literal, $condition:ident) => {
        $(#[$doc])*
        #[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
        #[replicated(stream = snapshot, condition = $condition)]
        pub struct $name {
            state: $inner,
        }

        impl Component for $name {}

        impl $name {
            pub(crate) fn bytes(&self) -> &[u8] {
                self.state.bytes()
            }
        }

        /// The bytes of the mirror, with a codec of their own.
        #[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $inner {
            len: u8,
            bytes: [u8; $most],
        }

        // No entity reference in it.
        euc_transport::no_entity_refs!($inner);

        impl $inner {
            const NONE: Self = Self { len: 0, bytes: [0; $most] };

            /// `None` for more bytes than such a state has.
            fn of(from: &[u8]) -> Option<Self> {
                let mut bytes = [0; $most];
                bytes.get_mut(..from.len())?.copy_from_slice(from);
                Some(Self { len: from.len() as u8, bytes })
            }

            fn bytes(&self) -> &[u8] {
                &self.bytes[..usize::from(self.len).min($most)]
            }
        }

        impl NetCodec for $inner {
            const MAX_BITS: u32 = $len_bits + 8 * $most as u32;

            fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
                if usize::from(self.len) > $most {
                    return Err(BitError::OutOfRange);
                }
                w.write_bits(u64::from(self.len), $len_bits)?;
                for byte in self.bytes() {
                    w.write_bits(u64::from(*byte), 8)?;
                }
                Ok(())
            }

            fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
                let len = r.read_bits($len_bits)? as usize;
                let mut bytes = [0; $most];
                for byte in bytes.get_mut(..len).ok_or(BitError::OutOfRange)? {
                    *byte = r.read_bits(8)? as u8;
                }
                Ok(Self { len: len as u8, bytes })
            }
        }
    };
}

bytes_mirror!(
    /// The state of a vehicle's wheels and drivetrain, for its owner alone:
    /// [`VehicleNetState::to_bytes`]. 32 to 40 bytes for a car.
    NetVehicleWheels, WheelBytes, VehicleNetState::MAX_BYTES, 8, OwnerOnly
);

bytes_mirror!(
    /// A vehicle's damage, for everybody: [`VehicleDamageNetState::to_bytes`]. A few bytes, when
    /// it changes.
    NetVehicleDamage, DamageBytes, VehicleDamageNetState::MAX_BYTES, 6, All
);

impl NetVehicleWheels {
    /// `scratch` is written over.
    pub fn capture(state: &VehicleNetState, scratch: &mut Vec<u8>) -> Self {
        scratch.clear();
        state.to_bytes(scratch);
        // No state is larger than its own limit.
        Self {
            state: WheelBytes::of(scratch).unwrap_or(WheelBytes::NONE),
        }
    }

    pub fn load(&self) -> Result<VehicleNetState, VehicleError> {
        VehicleNetState::from_bytes(self.bytes())
    }
}

impl PredictedComponent for NetVehicleWheels {
    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted == server
            || match (predicted.load(), server.load()) {
                (Ok(predicted), Ok(server)) => predicted.is_near(&server),
                // Nothing to agree with. Bytes that say nothing are refused where they are loaded.
                _ => false,
            }
    }
}

impl NetVehicleDamage {
    pub fn capture(damage: &VehicleDamage, scratch: &mut Vec<u8>) -> Self {
        scratch.clear();
        VehicleDamageNetState::pack(damage).to_bytes(scratch);
        Self {
            state: DamageBytes::of(scratch).unwrap_or(DamageBytes::NONE),
        }
    }

    pub fn load(&self, model: &VehicleModel) -> Result<VehicleDamage, VehicleError> {
        VehicleDamageNetState::from_bytes(self.bytes(), model)?.unpack(model)
    }
}

impl PredictedComponent for NetVehicleDamage {
    fn matches(predicted: &Self, server: &Self) -> bool {
        predicted == server
    }
}

const STEER_BITS: u32 = 8;
const ENGINE_BITS: u32 = 8;
const GEAR_BITS: u32 = 6;
const PEDAL_BITS: u32 = 3;
const COUNT_BITS: u32 = 5;
const WHEEL_BITS: u32 = 3;
/// The one count of wheels that says more: whether the vehicle fell.
const TWO_WHEELS: usize = 2;
/// The engine's range as a share of its redline, a wheel's slip from locked, and the lowest gear.
const MOST_ENGINE: f32 = 1.25;
const MOST_SLIP: f32 = 2.5;
const LOWEST_GEAR: i8 = -1;

/// How a vehicle's wheels, engine and pedals look and sound to those who do not drive it: what its
/// step found that they cannot work out ([`VehicleShown`]). The server changes it 15 times a second
/// at most. It has no `max_hz`: that would hold back all of its entity.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, Default, PartialEq)]
#[replicated(stream = snapshot, condition = SkipOwner)]
pub struct NetVehicleShown {
    pub state: ShownState,
}

impl Component for NetVehicleShown {}

/// The numbers of a [`NetVehicleShown`], with a codec of their own: only the wheels that the
/// vehicle has are sent.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq)]
pub struct ShownState {
    pub steer: f32,
    pub engine: f32,
    pub gear: i8,
    pub throttle: f32,
    pub brake: f32,
    pub count: u8,
    /// On the wire only for two wheels.
    pub fallen: bool,
    pub skid: [f32; MAX_WHEELS],
    pub slip: [f32; MAX_WHEELS],
}

// Only numbers.
euc_transport::no_entity_refs!(ShownState);

/// `value` out of `low` to `high` in steps, as the wire has it. What is no number is `low`.
fn steps(value: f32, low: f32, high: f32, bits: u32) -> u64 {
    let most = ((1u64 << bits) - 1) as f32;
    let share = ((value - low) / (high - low)).clamp(0.0, 1.0);
    // A NaN casts to 0.
    (share * most).round() as u64
}

fn from_steps(steps: u64, low: f32, high: f32, bits: u32) -> f32 {
    low + steps as f32 / ((1u64 << bits) - 1) as f32 * (high - low)
}

/// [`steps`] about a middle that is a step of its own: 0 for `low`, one short of all.
fn about(value: f32, bits: u32) -> u64 {
    let half = ((1u64 << (bits - 1)) - 1) as f32;
    (value.clamp(-1.0, 1.0) * half + half).round() as u64
}

fn from_about(steps: u64, bits: u32) -> f32 {
    let half = ((1u64 << (bits - 1)) - 1) as f32;
    ((steps as f32 - half) / half).min(1.0)
}

/// A slip in 8 steps: locked, half, a little, rolling (3), and spinning by 4 more.
fn slip_step(slip: f32) -> u64 {
    if slip < 0.0 {
        3 - (slip.max(-1.0) * -3.0).round() as u64
    } else {
        3 + (slip.min(MOST_SLIP) / MOST_SLIP * 4.0).round() as u64
    }
}

fn from_slip_step(step: u64) -> f32 {
    if step < 3 {
        (step as f32 - 3.0) / 3.0
    } else {
        (step as f32 - 3.0) / 4.0 * MOST_SLIP
    }
}

impl NetVehicleShown {
    pub fn capture(shown: &VehicleShown, wheels: usize) -> Self {
        Self {
            state: ShownState::capture(shown, wheels),
        }
    }

    pub fn load(&self) -> VehicleShown {
        self.state.load()
    }
}

impl ShownState {
    /// `shown` as the wire has it, so that a mirror changes only when what is sent does.
    pub fn capture(shown: &VehicleShown, wheels: usize) -> Self {
        let count = wheels.min(MAX_WHEELS);
        let pedal = |value| from_steps(steps(value, 0.0, 1.0, PEDAL_BITS), 0.0, 1.0, PEDAL_BITS);
        let engine = steps(shown.engine, 0.0, MOST_ENGINE, ENGINE_BITS);
        let mut out = Self {
            steer: from_about(about(shown.steer, STEER_BITS), STEER_BITS),
            engine: from_steps(engine, 0.0, MOST_ENGINE, ENGINE_BITS),
            gear: shown.gear,
            throttle: pedal(shown.throttle),
            brake: pedal(shown.brake),
            count: count as u8,
            fallen: shown.fallen && count == TWO_WHEELS,
            ..Self::default()
        };
        for (index, wheel) in shown.wheels[..count].iter().enumerate() {
            let skid = steps(wheel.skid, 0.0, 1.0, WHEEL_BITS);
            out.skid[index] = from_steps(skid, 0.0, 1.0, WHEEL_BITS);
            out.slip[index] = from_slip_step(slip_step(wheel.slip));
        }
        out
    }

    pub fn load(&self) -> VehicleShown {
        let mut out = VehicleShown {
            steer: self.steer,
            engine: self.engine,
            gear: self.gear,
            throttle: self.throttle,
            brake: self.brake,
            fallen: self.fallen,
            ..VehicleShown::default()
        };
        for (index, wheel) in out.wheels.iter_mut().enumerate() {
            *wheel = ShownWheel {
                skid: self.skid[index],
                slip: self.slip[index],
            };
        }
        out
    }
}

impl NetCodec for ShownState {
    const MAX_BITS: u32 = STEER_BITS
        + ENGINE_BITS
        + GEAR_BITS
        + 2 * PEDAL_BITS
        + COUNT_BITS
        + 1
        + 2 * WHEEL_BITS * MAX_WHEELS as u32;

    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        let count = usize::from(self.count);
        if count > MAX_WHEELS {
            return Err(BitError::OutOfRange);
        }
        let gear = self.gear.clamp(LOWEST_GEAR, 62) - LOWEST_GEAR;
        w.write_bits(about(self.steer, STEER_BITS), STEER_BITS)?;
        w.write_bits(
            steps(self.engine, 0.0, MOST_ENGINE, ENGINE_BITS),
            ENGINE_BITS,
        )?;
        w.write_bits(gear as u64, GEAR_BITS)?;
        for pedal in [self.throttle, self.brake] {
            w.write_bits(steps(pedal, 0.0, 1.0, PEDAL_BITS), PEDAL_BITS)?;
        }
        w.write_bits(count as u64, COUNT_BITS)?;
        if count == TWO_WHEELS {
            w.write_bool(self.fallen)?;
        }
        for (skid, slip) in self.skid.iter().zip(&self.slip).take(count) {
            w.write_bits(steps(*skid, 0.0, 1.0, WHEEL_BITS), WHEEL_BITS)?;
            w.write_bits(slip_step(*slip), WHEEL_BITS)?;
        }
        Ok(())
    }

    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let mut out = Self {
            steer: from_about(r.read_bits(STEER_BITS)?, STEER_BITS),
            engine: from_steps(r.read_bits(ENGINE_BITS)?, 0.0, MOST_ENGINE, ENGINE_BITS),
            gear: r.read_bits(GEAR_BITS)? as i8 + LOWEST_GEAR,
            ..Self::default()
        };
        for pedal in [&mut out.throttle, &mut out.brake] {
            *pedal = from_steps(r.read_bits(PEDAL_BITS)?, 0.0, 1.0, PEDAL_BITS);
        }
        out.count = r.read_bits(COUNT_BITS)? as u8;
        let count = usize::from(out.count);
        if count > MAX_WHEELS {
            return Err(BitError::OutOfRange);
        }
        if count == TWO_WHEELS {
            out.fallen = r.read_bool()?;
        }
        for (skid, slip) in out.skid.iter_mut().zip(&mut out.slip).take(count) {
            *skid = from_steps(r.read_bits(WHEEL_BITS)?, 0.0, 1.0, WHEEL_BITS);
            *slip = from_slip_step(r.read_bits(WHEEL_BITS)?);
        }
        Ok(out)
    }
}

/// Changed 15 times a second at most, it is drawn in between.
impl Interpolated for NetVehicleShown {
    fn interpolate(a: &Self, b: &Self, t: f32, _dt_s: f32) -> Self {
        let mid = |a: f32, b: f32| a + (b - a) * t;
        let (a, b) = (&a.state, &b.state);
        let mut out = *a;
        out.steer = mid(a.steer, b.steer);
        out.engine = mid(a.engine, b.engine);
        out.throttle = mid(a.throttle, b.throttle);
        out.brake = mid(a.brake, b.brake);
        for index in 0..MAX_WHEELS {
            out.skid[index] = mid(a.skid[index], b.skid[index]);
            out.slip[index] = mid(a.slip[index], b.slip[index]);
        }
        Self { state: out }
    }

    fn extrapolate(last: &Self, _dt_s: f32) -> Self {
        *last
    }
}

/// Which model a vehicle is of, and [`euc_vehicles::agreement_hash`] of what the server steps it
/// with: a client with another does not predict it.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = event, condition = All)]
pub struct NetVehicleModel {
    pub model_hi: i64,
    pub model_lo: i64,
    pub agreement: i64,
}

impl Component for NetVehicleModel {}

impl NetVehicleModel {
    pub fn new(model: AssetId, agreement: u64) -> Self {
        Self {
            model_hi: (model.0 >> 64) as i64,
            model_lo: model.0 as i64,
            agreement: agreement as i64,
        }
    }

    pub fn model(&self) -> AssetId {
        AssetId(u128::from(self.model_hi as u64) << 64 | u128::from(self.model_lo as u64))
    }

    pub fn agreement(&self) -> u64 {
        self.agreement as u64
    }
}

/// The [`VehicleRules`] the server steps a vehicle with, and what its game says of the assists
/// ([`euc_vehicles::VehicleInput::assists_override`]). Sent when they change.
#[derive(Reflect, NetCodec, Replicated, Clone, Copy, Debug, PartialEq, Eq)]
#[replicated(stream = event, condition = All)]
pub struct NetVehicleRules {
    /// By its place in [`TyreModelKind::ALL`].
    #[net(range = 0..=7)]
    pub tyre_model: u8,
    #[net(range = 1..=16)]
    pub substeps: u8,
    /// The assists that a driver may use: a bit each, in the order of [`AssistMask`]'s fields.
    #[net(range = 0..=63)]
    pub assists: u8,
    /// In 255ths.
    pub wetness: u8,
    pub overrides: bool,
    #[net(range = 0..=63)]
    pub override_with: u8,
}

impl Component for NetVehicleRules {}

fn assist_bits(mask: AssistMask) -> u8 {
    let AssistMask {
        abs,
        tcs,
        esc,
        steering,
        countersteer,
        balance,
    } = mask;
    [abs, tcs, esc, steering, countersteer, balance]
        .into_iter()
        .enumerate()
        .fold(0, |bits, (index, on)| bits | u8::from(on) << index)
}

fn assists(bits: u8) -> AssistMask {
    let on = |index: u8| bits >> index & 1 == 1;
    AssistMask {
        abs: on(0),
        tcs: on(1),
        esc: on(2),
        steering: on(3),
        countersteer: on(4),
        balance: on(5),
    }
}

impl NetVehicleRules {
    pub fn capture(rules: &VehicleRules, over: Option<AssistMask>) -> Self {
        let place = TyreModelKind::ALL
            .iter()
            .position(|kind| *kind == rules.tyre_model);
        Self {
            tyre_model: place.unwrap_or(0) as u8,
            substeps: rules.substeps.clamp(1, 16) as u8,
            assists: assist_bits(rules.assists),
            wetness: (rules.wetness.clamp(0.0, 1.0) * 255.0).round() as u8,
            overrides: over.is_some(),
            override_with: over.map_or(0, assist_bits),
        }
    }

    /// `None` for a tyre model that this build does not have.
    pub fn load(&self) -> Option<VehicleRules> {
        Some(VehicleRules {
            tyre_model: *TyreModelKind::ALL.get(usize::from(self.tyre_model))?,
            substeps: u32::from(self.substeps),
            assists: assists(self.assists),
            wetness: f32::from(self.wetness) / 255.0,
        })
    }

    pub fn assists_override(&self) -> Option<AssistMask> {
        self.overrides.then(|| assists(self.override_with))
    }
}

#[cfg(test)]
mod tests {
    use euc_vehicles::examples;

    use super::*;

    /// Numbers of no kind in particular, the same ones every time.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn within(&mut self, most: f32) -> f32 {
            (self.next() % 2_000_001) as f32 / 1.0e6 * most - most
        }

        fn vec3(&mut self, most: f32) -> Vec3 {
            Vec3::new(self.within(most), self.within(most), self.within(most))
        }
    }

    fn wire<T: NetCodec>(value: &T) -> T {
        let mut buf = [0u8; 512];
        let mut w = BitWriter::new(&mut buf);
        value.encode(&mut w).unwrap();
        let used = w.finish();
        assert!(used as u32 * 8 <= T::MAX_BITS + 7);
        T::decode(&mut BitReader::new(&buf[..used])).unwrap()
    }

    fn random_mirror(random: &mut Random) -> NetVehicle {
        let axis = (random.vec3(1.0) + Vec3::new(0.0, 0.0, 2.0)).normalize_or_zero();
        let at = random.vec3(8000.0);
        NetVehicle::capture(
            WorldPos(DVec3::new(
                f64::from(at.x),
                f64::from(at.y),
                f64::from(at.z),
            )),
            Quat::from_axis_angle(axis, random.within(6.0)),
            random.vec3(120.0),
            random.vec3(30.0),
        )
    }

    #[test]
    fn a_chassis_is_rounded_as_the_layout_says() {
        let mut random = Random(0x5EED);
        for _ in 0..2000 {
            let sent = random_mirror(&mut random);
            let got = wire(&sent);
            assert!((got.position().relative_to(sent.position())).length() < 0.0018);
            assert!(euc_math::quant::quat_angle_degrees(got.rotation(), sent.rotation()) < 0.08);
            assert!((got.linear() - sent.linear()).length() < 0.0035);
            assert!((got.angular() - sent.angular()).length() < 0.007);
            assert!(got.rotation().is_normalized());
            // Rounded once, it stays as it is.
            let again = wire(&got);
            assert_eq!((again.x, again.y, again.z), (got.x, got.y, got.z));
            assert_eq!((again.qx, again.qw), (got.qx, got.qw));
        }
    }

    #[test]
    fn a_turn_and_the_same_turn_by_its_other_sign_are_one_state() {
        let turn = Quat::from_axis_angle(Vec3::Y, 3.0);
        let other = Quat {
            x: -turn.x,
            y: -turn.y,
            z: -turn.z,
            w: -turn.w,
        };
        let mirror = |q| NetVehicle::capture(WorldPos::default(), q, Vec3::ZERO, Vec3::ZERO);
        assert_eq!(mirror(turn), mirror(other));
    }

    #[test]
    fn what_others_see_is_sent_as_it_is_kept() {
        let mut random = Random(0xD1CE);
        for wheels in 0..=MAX_WHEELS {
            let mut shown = VehicleShown {
                steer: random.within(1.0),
                engine: random.within(1.2).abs(),
                gear: (random.next() % 8) as i8 - 1,
                throttle: random.within(1.0).abs(),
                brake: random.within(1.0).abs(),
                fallen: true,
                ..VehicleShown::default()
            };
            for wheel in &mut shown.wheels {
                wheel.skid = random.within(1.0).abs();
                wheel.slip = random.within(2.5);
            }
            let kept = NetVehicleShown::capture(&shown, wheels);
            assert_eq!(wire(&kept), kept);
            let seen = kept.load();
            assert_eq!(seen.gear, shown.gear);
            assert_eq!(seen.fallen, wheels == TWO_WHEELS);
            assert!((seen.steer - shown.steer).abs() < 0.005);
            assert!((seen.engine - shown.engine).abs() < 0.003);
            for (seen, shown) in seen.wheels.iter().zip(&shown.wheels).take(wheels) {
                assert!((seen.skid - shown.skid).abs() < 0.08);
                assert!((seen.slip - shown.slip.max(-1.0)).abs() < 0.32);
            }
        }
    }

    /// Whatever comes, no codec and no state reads past its end or makes a number of none.
    #[test]
    fn bits_of_any_kind_are_read_or_refused() {
        let model = VehicleModel::new(examples::car().unwrap()).unwrap();
        let mut random = Random(0xF022);
        let (mut read, mut refused) = (0, 0);
        for _ in 0..20_000 {
            let mut bytes = [0u8; 160];
            for chunk in bytes.chunks_mut(8) {
                chunk.copy_from_slice(&random.next().to_le_bytes()[..chunk.len()]);
            }
            let bytes = &bytes[..random.next() as usize % 161];
            if let Ok(chassis) = NetVehicle::decode(&mut BitReader::new(bytes)) {
                let (at, turn) = (chassis.position().0, chassis.rotation());
                assert!(at.x.is_finite() && at.y.is_finite() && at.z.is_finite());
                assert!(turn.is_normalized());
            }
            if let Ok(shown) = NetVehicleShown::decode(&mut BitReader::new(bytes)) {
                let shown = shown.load();
                assert!(shown.steer.abs() <= 1.0 && shown.engine.is_finite());
            }
            if let Ok(wheels) = NetVehicleWheels::decode(&mut BitReader::new(bytes)) {
                match wheels.load() {
                    Ok(_) => read += 1,
                    Err(_) => refused += 1,
                }
            }
            if let Ok(damage) = NetVehicleDamage::decode(&mut BitReader::new(bytes)) {
                match damage.load(&model) {
                    Ok(damage) => assert!(damage.shares().iter().all(|s| (0.0..=1.0).contains(s))),
                    Err(_) => refused += 1,
                }
            }
            if let Ok(rules) = NetVehicleRules::decode(&mut BitReader::new(bytes)) {
                let _ = rules.load();
            }
        }
        assert!(refused > 1000, "{read} read, {refused} refused");
    }
}
