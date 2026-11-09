//! Weapon data assets (`.weapon.ron`) and the library that resolves them.

use std::collections::BTreeMap;

use euc_ecs::Resource;
use euc_gameplay::{GameplayError, TagId, TagRegistry};
use serde::{Deserialize, Serialize};

use crate::{RecoilPattern, SpreadModel};

/// How the trigger turns into shots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FireMode {
    /// One shot per press.
    Single,
    /// `count` shots per press, at the weapon's rate.
    Burst { count: u16 },
    /// Shots while held, at the weapon's rate.
    Auto,
}

/// How a shot reaches what it hits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Delivery {
    /// A trace through the query snapshot, hitting at once.
    Hitscan { range_m: f32 },
    /// A projectile entity that flies under gravity and drag, swept each tick in one batch.
    Projectile {
        speed_mps: f32,
        /// Multiplies the physics world's gravity; 0 flies straight.
        #[serde(default = "one")]
        gravity_scale: f32,
        /// Linear drag per second: each tick the velocity is divided by `1 + drag * dt`.
        #[serde(default)]
        drag: f32,
        /// 0 is a point; above it, a sphere.
        #[serde(default)]
        radius_m: f32,
        lifetime_s: f32,
    },
    /// A swing: a sphere swept from the eye along the view while the hit window is open. The
    /// window opens and closes on the owner's `melee.open` and `melee.close` animation notifies
    /// when it has an animation graph, and at `window_s` into the swing otherwise.
    Melee {
        reach_m: f32,
        radius_m: f32,
        swing_secs: f32,
        window_s: (f32, f32),
    },
}

fn one() -> f32 {
    1.0
}

/// What a hit does, before the target's resistances, armour and zone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DamageProfile {
    pub base: f32,
    /// A damage-type tag, such as `Damage.Bullet`.
    pub damage_type: String,
    /// `(distance m, multiplier)` points, by distance; linear between them, flat past the ends.
    /// Empty means no falloff.
    #[serde(default)]
    pub falloff: Vec<(f32, f32)>,
    /// Push along the shot, in newton-seconds, for the hit body and the damage event.
    #[serde(default)]
    pub impulse: f32,
}

impl DamageProfile {
    /// The multiplier at `distance`.
    pub fn falloff_at(&self, distance: f32) -> f32 {
        let pts = &self.falloff;
        match pts.len() {
            0 => 1.0,
            _ if distance <= pts[0].0 => pts[0].1,
            n if distance >= pts[n - 1].0 => pts[n - 1].1,
            _ => {
                let i = pts.iter().position(|p| p.0 > distance).unwrap_or(1);
                let (a, b) = (pts[i - 1], pts[i]);
                let t = (distance - a.0) / (b.0 - a.0).max(1e-6);
                a.1 + (b.1 - a.1) * t
            }
        }
    }
}

/// A weapon asset. The numbers are the game's; the engine ships only a neutral example.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WeaponDef {
    pub name: String,
    pub fire_mode: FireMode,
    /// Rounds per minute; the time between shots is `60 / rpm` seconds.
    pub rpm: f32,
    pub delivery: Delivery,
    pub damage: DamageProfile,
    pub mag_size: u16,
    pub reload_secs: f32,
    /// The [`euc_gameplay::Carried`] item a reload takes rounds from. `None` never runs out.
    #[serde(default)]
    pub ammo_item: Option<String>,
    /// The view kick per shot. None by default.
    #[serde(default)]
    pub recoil: RecoilPattern,
    /// The cone shots leave in. A perfectly straight weapon by default.
    #[serde(default)]
    pub spread: SpreadModel,
    /// Traces or projectiles each shot fires, 1 to [`WeaponDef::MAX_PELLETS`], each with its own
    /// spread draw: a shotgun's pellets. 1 by default.
    #[serde(default = "one_pellet")]
    pub pellets: u8,
}

fn one_pellet() -> u8 {
    1
}

impl WeaponDef {
    /// The most pellets a shot fires: a networked shot keys each pellet in 5 bits (GAME-38).
    pub const MAX_PELLETS: u8 = 32;

    pub fn from_ron(text: &str) -> Result<Self, GameplayError> {
        let def: Self = euc_reflect::from_ron(text)
            .map_err(|e| GameplayError::InvalidAsset(format!("weapon: {e}")))?;
        def.validate()?;
        Ok(def)
    }

    pub fn validate(&self) -> Result<(), GameplayError> {
        let bad = |why: String| {
            Err(GameplayError::InvalidAsset(format!(
                "weapon `{}`: {why}",
                self.name
            )))
        };
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if self.name.is_empty() {
            return bad("has no name".into());
        }
        if !positive(self.rpm) {
            return bad(format!("rpm {} must be above 0", self.rpm));
        }
        if self.mag_size == 0 {
            return bad("mag_size must be at least 1".into());
        }
        if !(self.reload_secs.is_finite() && self.reload_secs >= 0.0) {
            return bad(format!(
                "reload_secs {} must be 0 or more",
                self.reload_secs
            ));
        }
        if !(1..=Self::MAX_PELLETS).contains(&self.pellets) {
            return bad(format!(
                "pellets {} must be 1 to {}",
                self.pellets,
                Self::MAX_PELLETS
            ));
        }
        if let FireMode::Burst { count: 0 } = self.fire_mode {
            return bad("a burst needs at least 1 shot".into());
        }
        let not_negative = |v: f32| v.is_finite() && v >= 0.0;
        match self.delivery {
            Delivery::Hitscan { range_m } if !positive(range_m) => {
                return bad(format!("range {range_m} must be above 0"));
            }
            Delivery::Projectile {
                speed_mps,
                gravity_scale,
                drag,
                radius_m,
                lifetime_s,
            } if !(positive(speed_mps)
                && gravity_scale.is_finite()
                && not_negative(drag)
                && not_negative(radius_m)
                && positive(lifetime_s)) =>
            {
                return bad(
                    "a projectile needs a speed and lifetime above 0, drag and radius 0 or more"
                        .into(),
                );
            }
            Delivery::Melee {
                reach_m,
                radius_m,
                swing_secs,
                window_s: (open, close),
            } if !(positive(reach_m)
                && not_negative(radius_m)
                && positive(swing_secs)
                && not_negative(open)
                && open <= close
                && close <= swing_secs) =>
            {
                return bad(
                    "a swing needs reach and length above 0 and its window inside it".into(),
                );
            }
            _ => {}
        }
        if !(self.damage.base.is_finite() && self.damage.base >= 0.0) {
            return bad(format!("damage {} must be 0 or more", self.damage.base));
        }
        if self.damage.falloff.windows(2).any(|w| w[1].0 <= w[0].0)
            || self
                .damage
                .falloff
                .iter()
                .any(|p| !p.0.is_finite() || !p.1.is_finite())
        {
            return bad("falloff distances must be finite and increasing".into());
        }
        let r = &self.recoil;
        if !(not_negative(r.noise_deg) && not_negative(r.recovery_deg_per_s))
            || r.kicks.iter().any(|k| !k.0.is_finite() || !k.1.is_finite())
        {
            return bad("recoil kicks must be finite, noise and recovery 0 or more".into());
        }
        let sp = &self.spread;
        if ![
            sp.base_deg,
            sp.per_shot_deg,
            sp.max_deg,
            sp.recovery_deg_per_s,
            sp.aim_multiplier,
        ]
        .into_iter()
        .all(not_negative)
            || sp.max_deg.max(sp.base_deg) >= 90.0
        {
            return bad("spread angles must be 0 or more and under 90 degrees".into());
        }
        Ok(())
    }

    /// Seconds between shots.
    pub fn shot_interval(&self) -> f32 {
        60.0 / self.rpm
    }
}

/// A weapon in a [`WeaponLibrary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WeaponId(pub u32);

#[derive(Clone, Debug)]
struct Resolved {
    def: WeaponDef,
    damage_type: TagId,
}

/// Every weapon a game uses, with damage types resolved against its tags.
#[derive(Clone, Debug, Default)]
pub struct WeaponLibrary {
    weapons: Vec<Resolved>,
    by_name: BTreeMap<String, WeaponId>,
}

impl Resource for WeaponLibrary {}

impl WeaponLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, def: WeaponDef, tags: &TagRegistry) -> Result<WeaponId, GameplayError> {
        def.validate()?;
        if self.by_name.contains_key(&def.name) {
            return Err(GameplayError::InvalidAsset(format!(
                "weapon `{}` is already in the library",
                def.name
            )));
        }
        let damage_type = tags.get(&def.damage.damage_type).ok_or_else(|| {
            GameplayError::InvalidAsset(format!(
                "weapon `{}`: unknown damage type `{}`",
                def.name, def.damage.damage_type
            ))
        })?;
        let id = WeaponId(self.weapons.len() as u32);
        self.by_name.insert(def.name.clone(), id);
        self.weapons.push(Resolved { def, damage_type });
        Ok(id)
    }

    pub fn id(&self, name: &str) -> Option<WeaponId> {
        self.by_name.get(name).copied()
    }

    pub fn get(&self, id: WeaponId) -> Option<&WeaponDef> {
        self.weapons.get(id.0 as usize).map(|r| &r.def)
    }

    pub fn damage_type(&self, id: WeaponId) -> Option<TagId> {
        self.weapons.get(id.0 as usize).map(|r| r.damage_type)
    }

    /// How many weapons the library holds.
    pub fn len(&self) -> usize {
        self.weapons.len()
    }

    pub fn is_empty(&self) -> bool {
        self.weapons.is_empty()
    }

    /// Every weapon, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (WeaponId, &WeaponDef)> + '_ {
        self.weapons
            .iter()
            .enumerate()
            .map(|(i, r)| (WeaponId(i as u32), &r.def))
    }
}
