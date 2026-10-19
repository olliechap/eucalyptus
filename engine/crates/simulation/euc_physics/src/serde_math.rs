//! Serde helpers for `euc_math` types, which do not implement serde themselves.
//!
//! Use them with `#[serde(with = "euc_physics::serde_math::vec3")]`. Vectors are written as
//! tuples, rotations as `(x, y, z, w)` and world positions as `f64` tuples, so RON stays short.

use euc_math::{DVec3, Quat, Transform, Vec2, Vec3, WorldPos};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `Vec2` as `(x, y)`.
pub mod vec2 {
    use super::*;

    pub fn serialize<S: Serializer>(v: &Vec2, s: S) -> Result<S::Ok, S::Error> {
        (v.x, v.y).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec2, D::Error> {
        let (x, y) = <(f32, f32)>::deserialize(d)?;
        Ok(Vec2::new(x, y))
    }
}

/// `Vec3` as `(x, y, z)`.
pub mod vec3 {
    use super::*;

    pub fn serialize<S: Serializer>(v: &Vec3, s: S) -> Result<S::Ok, S::Error> {
        (v.x, v.y, v.z).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec3, D::Error> {
        let (x, y, z) = <(f32, f32, f32)>::deserialize(d)?;
        Ok(Vec3::new(x, y, z))
    }
}

/// `Vec<Vec3>` as a list of `(x, y, z)`.
pub mod vec3_list {
    use super::*;

    pub fn serialize<S: Serializer>(v: &[Vec3], s: S) -> Result<S::Ok, S::Error> {
        let list: Vec<(f32, f32, f32)> = v.iter().map(|p| (p.x, p.y, p.z)).collect();
        list.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec3>, D::Error> {
        let list = <Vec<(f32, f32, f32)>>::deserialize(d)?;
        Ok(list
            .into_iter()
            .map(|(x, y, z)| Vec3::new(x, y, z))
            .collect())
    }
}

/// `Quat` as `(x, y, z, w)`.
pub mod quat {
    use super::*;

    pub fn serialize<S: Serializer>(q: &Quat, s: S) -> Result<S::Ok, S::Error> {
        (q.x, q.y, q.z, q.w).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Quat, D::Error> {
        let (x, y, z, w) = <(f32, f32, f32, f32)>::deserialize(d)?;
        Ok(Quat { x, y, z, w })
    }
}

/// `WorldPos` as `(x, y, z)` in `f64` metres.
pub mod world_pos {
    use super::*;

    pub fn serialize<S: Serializer>(p: &WorldPos, s: S) -> Result<S::Ok, S::Error> {
        (p.0.x, p.0.y, p.0.z).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<WorldPos, D::Error> {
        let (x, y, z) = <(f64, f64, f64)>::deserialize(d)?;
        Ok(WorldPos(DVec3::new(x, y, z)))
    }
}

/// `Option<WorldPos>`.
pub mod opt_world_pos {
    use super::*;

    pub fn serialize<S: Serializer>(p: &Option<WorldPos>, s: S) -> Result<S::Ok, S::Error> {
        p.map(|p| (p.0.x, p.0.y, p.0.z)).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<WorldPos>, D::Error> {
        let value = <Option<(f64, f64, f64)>>::deserialize(d)?;
        Ok(value.map(|(x, y, z)| WorldPos(DVec3::new(x, y, z))))
    }
}

#[derive(Serialize, Deserialize)]
struct TransformRepr {
    translation: (f32, f32, f32),
    rotation: (f32, f32, f32, f32),
    scale: (f32, f32, f32),
}

/// `Transform` as `(translation, rotation, scale)` tuples.
pub mod transform {
    use super::*;

    pub fn serialize<S: Serializer>(t: &Transform, s: S) -> Result<S::Ok, S::Error> {
        TransformRepr {
            translation: (t.translation.x, t.translation.y, t.translation.z),
            rotation: (t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w),
            scale: (t.scale.x, t.scale.y, t.scale.z),
        }
        .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Transform, D::Error> {
        let r = TransformRepr::deserialize(d)?;
        Ok(Transform {
            translation: Vec3::new(r.translation.0, r.translation.1, r.translation.2),
            rotation: Quat {
                x: r.rotation.0,
                y: r.rotation.1,
                z: r.rotation.2,
                w: r.rotation.3,
            },
            scale: Vec3::new(r.scale.0, r.scale.1, r.scale.2),
        })
    }
}

/// `Entity` as its raw bits. Only meaningful inside one world or a snapshot of it.
pub mod entity {
    use super::*;
    use euc_ecs::Entity;

    pub fn serialize<S: Serializer>(e: &Entity, s: S) -> Result<S::Ok, S::Error> {
        e.to_bits().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Entity, D::Error> {
        let bits = u64::deserialize(d)?;
        Entity::from_bits(bits).ok_or_else(|| serde::de::Error::custom("entity bits are not valid"))
    }
}

/// `Option<Entity>` as optional raw bits.
pub mod opt_entity {
    use super::*;
    use euc_ecs::Entity;

    pub fn serialize<S: Serializer>(e: &Option<Entity>, s: S) -> Result<S::Ok, S::Error> {
        e.map(Entity::to_bits).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Entity>, D::Error> {
        let bits = <Option<u64>>::deserialize(d)?;
        match bits {
            None => Ok(None),
            Some(bits) => Entity::from_bits(bits)
                .map(Some)
                .ok_or_else(|| serde::de::Error::custom("entity bits are not valid")),
        }
    }
}
