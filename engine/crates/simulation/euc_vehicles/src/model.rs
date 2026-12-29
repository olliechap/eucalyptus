//! The vehicle models a world has loaded: each a [`VehicleDesc`] that passed validation, with
//! what the tick needs from it worked out once.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_asset_db::AssetId;
use euc_ecs::Resource;
use euc_math::{det, Vec3};
use euc_physics::{Ccd, Collider, MassProps, RigidBody, ShapeRef};

use crate::assists::Turning;
use crate::desc::{ChassisDesc, DamageDesc, DamagePart, MAX_BUOYANCY_POINTS};
use crate::drivetrain::Driveline;
use crate::follow::Stance;
use crate::hull::floats;
use crate::ride::{ends, settled, stiffest, Ride};
use crate::{
    DamageComponentId, DamageEffects, LookupTyre, MagicFormulaTyre, VehicleDesc, VehicleError,
};

pub(crate) fn vec3(v: [f32; 3]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// Water that stands at one height all over.
const STILL: [Option<f32>; MAX_BUOYANCY_POINTS] = [Some(0.0); MAX_BUOYANCY_POINTS];

/// How it stands at rest on level ground, or floats on level water if it has no wheels.
fn ride(desc: &VehicleDesc) -> Ride {
    let floats = || floats(desc, 1.0, &STILL);
    (desc.wheel_count() == 0)
        .then(floats)
        .flatten()
        .unwrap_or_else(|| settled(desc, &DamageEffects::default(), &[]).0)
}

/// The chassis body of a description. Every number that changes handling is the description's
/// (module invariant 7), so the body has no damping of its own: drag is the aerodynamics' work.
fn rigid_body(chassis: &ChassisDesc) -> RigidBody {
    RigidBody {
        mass: MassProps::Explicit {
            mass: chassis.mass_kg,
            center_of_mass: vec3(chassis.com_offset),
            inertia: vec3(chassis.inertia),
        },
        linear_damping: 0.0,
        angular_damping: 0.0,
        ccd: Ccd::Swept,
        ..RigidBody::dynamic()
    }
}

/// FNV-1a over all of a description.
fn hash_of(desc: &VehicleDesc) -> u64 {
    format!("{desc:?}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// FNV-1a over what each damage component is called and stands for, in order.
fn damage_layout(damage: &DamageDesc) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |byte: u8| hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
    for component in &damage.components {
        component.name.bytes().for_each(&mut eat);
        let (part, wheel) = match component.part {
            DamagePart::Engine => (0, 0),
            DamagePart::Wheel(wheel) => (1, wheel),
            DamagePart::Tyre(wheel) => (2, wheel),
            DamagePart::Steering => (3, 0),
            DamagePart::Rotor => (4, 0),
            DamagePart::Hull => (5, 0),
            DamagePart::FuelTank => (6, 0),
        };
        // No name holds the first of these.
        [0xff, part, wheel].into_iter().for_each(&mut eat);
    }
    hash
}

/// One vehicle model, ready to spawn from. Cheap to clone: vehicles of one model share it.
#[derive(Clone, Debug)]
pub struct VehicleModel {
    desc: Arc<VehicleDesc>,
    rigid: RigidBody,
    followed: RigidBody,
    collider: Arc<Collider>,
    /// Each axle's tyres as a table of the Magic Formula, for Reduced fidelity.
    tables: Arc<[LookupTyre]>,
    driveline: Arc<Driveline>,
    turning: Turning,
    stance: Stance,
    stiffest: f32,
    damage_layout: u64,
    hash: u64,
}

impl VehicleModel {
    /// A model whose chassis collides as its box, `chassis.half_extents_m`. Refuses a
    /// description that does not validate, and one that names a cooked collider: load that
    /// shape and call [`Self::with_collider`].
    pub fn new(desc: VehicleDesc) -> Result<Self, VehicleError> {
        if let Some(id) = desc.chassis.collider {
            return Err(VehicleError::InvalidDesc(format!(
                "chassis.collider names asset {id}; give the loaded shape with \
                 VehicleModel::with_collider"
            )));
        }
        let shape = ShapeRef::Box {
            half_extents: vec3(desc.chassis.half_extents_m),
        };
        Self::with_collider(desc, Collider::new(shape))
    }

    /// A model that collides as `collider`: the loaded shape the description names, or the box
    /// on a layer or with a material of the game's choosing. The collider's own mass is not
    /// used; the description's is.
    pub fn with_collider(desc: VehicleDesc, collider: Collider) -> Result<Self, VehicleError> {
        desc.validate()?;
        collider
            .shape
            .validate()
            .map_err(|err| VehicleError::InvalidDesc(format!("chassis collider: {err}")))?;
        if collider.sensor {
            return Err(VehicleError::InvalidDesc(
                "chassis collider is a sensor; a chassis is solid".to_string(),
            ));
        }
        let tables = desc
            .axles
            .iter()
            .map(|axle| LookupTyre::bake(&MagicFormulaTyre, &axle.wheel.tyre))
            .collect();
        let rigid = rigid_body(&desc.chassis);
        Ok(Self {
            tables,
            driveline: Arc::new(Driveline::new(&desc)),
            turning: Turning::new(&desc),
            stance: Stance::new(
                ends(&desc),
                ride(&desc),
                vec3(desc.chassis.com_offset),
                desc.class.is_two_wheeler().then_some(desc.lean.most_rad),
            ),
            stiffest: stiffest(&desc),
            damage_layout: damage_layout(&desc.damage),
            hash: hash_of(&desc),
            rigid,
            // With its centre of mass, or its velocity would be that of another point.
            followed: RigidBody {
                mass: rigid.mass,
                ..RigidBody::kinematic()
            },
            collider: Arc::new(collider),
            desc: Arc::new(desc),
        })
    }

    pub fn desc(&self) -> &Arc<VehicleDesc> {
        &self.desc
    }

    /// How high still water stands over the vehicle's origin where it floats at rest, whole and
    /// trimmed as its points and its centre of mass have it. `None` for one without a hull, or one
    /// that sinks.
    pub fn waterline_m(&self) -> Option<f32> {
        floats(&self.desc, 1.0, &STILL).map(|ride| -ride.height_m)
    }

    /// The body a vehicle of this model has at every fidelity but Kinematic.
    pub fn rigid_body(&self) -> &RigidBody {
        &self.rigid
    }

    /// Its body where something else moves it: [`crate::ExternalVehicle::Followed`], or its path.
    pub(crate) fn followed_body(&self) -> &RigidBody {
        &self.followed
    }

    /// The Magic Formula table of an axle's tyres.
    pub(crate) fn tyre_table(&self, axle: usize) -> &LookupTyre {
        &self.tables[axle]
    }

    pub(crate) fn driveline(&self) -> &Driveline {
        &self.driveline
    }

    /// How far its origin is above level ground when it stands on its springs.
    pub fn rest_height_m(&self) -> f32 {
        self.stance.ride().height_m
    }

    /// How far its nose is up when it stands on its springs on level ground, in radians: its load
    /// is not in the middle of its axles.
    pub fn rest_pitch_rad(&self) -> f32 {
        -det::atan2(self.stance.ride().rear, 1.0)
    }

    /// Where the front and the rear axle are along the chassis, and how it stands on its springs on
    /// level ground.
    pub(crate) fn stance(&self) -> Stance {
        self.stance
    }

    /// How stiff the stiffest corner is: its spring's rate over the mass it moves, in 1/s².
    pub(crate) fn stiffest(&self) -> f32 {
        self.stiffest
    }

    /// The damage component with this name.
    pub fn damage_component(&self, name: &str) -> Option<DamageComponentId> {
        let components = &self.desc.damage.components;
        // At most 32 (validation).
        let index = components.iter().position(|c| c.name == name)?;
        Some(DamageComponentId(index as u8))
    }

    /// Tells one model's description from another's.
    pub(crate) fn hash(&self) -> u64 {
        self.hash
    }

    /// Tells one list of damage components from another.
    pub(crate) fn damage_layout(&self) -> u64 {
        self.damage_layout
    }

    pub(crate) fn turning(&self) -> &Turning {
        &self.turning
    }

    /// The chassis collider a vehicle of this model is given.
    pub fn collider(&self) -> &Collider {
        &self.collider
    }
}

/// Every vehicle model loaded, by asset id. [`crate::VehiclesPlugin`] inserts it empty; the
/// game's loader fills it. Putting another model under an id a vehicle already has reloads it:
/// its vehicles take the new body on the next tick and keep their speed.
#[derive(Clone, Debug, Default)]
pub struct VehicleModels {
    models: BTreeMap<AssetId, VehicleModel>,
}

impl Resource for VehicleModels {}

impl VehicleModels {
    /// Adds a model, or replaces the one under `id`, which it returns.
    ///
    /// A vehicle that already has a collider keeps that collider's material and layer when its
    /// model is replaced: respawn the vehicle, or set its [`euc_physics::Collider`], to give it
    /// the new model's.
    pub fn insert(&mut self, id: AssetId, model: VehicleModel) -> Option<VehicleModel> {
        self.models.insert(id, model)
    }

    /// Takes a model out. Vehicles that have it keep the body they have and no longer simulate.
    pub fn remove(&mut self, id: AssetId) -> Option<VehicleModel> {
        self.models.remove(&id)
    }

    pub fn get(&self, id: AssetId) -> Option<&VehicleModel> {
        self.models.get(&id)
    }

    /// Every model, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (AssetId, &VehicleModel)> + '_ {
        self.models.iter().map(|(id, model)| (*id, model))
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}
