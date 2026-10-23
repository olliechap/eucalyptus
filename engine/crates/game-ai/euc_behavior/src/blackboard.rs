//! Typed blackboards (BEH-02): a layout cooked from key names to fixed offsets, inline bytes per
//! brain, and change bits observers read once per change. A squad's blackboard is the same type on
//! the squad entity.

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::Arc;

use euc_ecs::{Component, Entity};
use euc_math::{DVec3, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::BehaviorError;

/// The type of a blackboard key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BbType {
    Bool,
    I32,
    U32,
    F32,
    Vec3,
    Pos,
    Entity,
}

impl BbType {
    pub fn size(self) -> usize {
        match self {
            Self::Bool => 1,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::Entity => 8,
            Self::Vec3 => 12,
            Self::Pos => 24,
        }
    }
}

/// A value of any blackboard type, for conditions and debug views.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BbDyn {
    Bool(bool),
    I32(i32),
    U32(u32),
    F32(f32),
    Vec3(Vec3),
    Pos(WorldPos),
    Entity(Option<Entity>),
}

impl BbDyn {
    pub fn ty(&self) -> BbType {
        match self {
            Self::Bool(_) => BbType::Bool,
            Self::I32(_) => BbType::I32,
            Self::U32(_) => BbType::U32,
            Self::F32(_) => BbType::F32,
            Self::Vec3(_) => BbType::Vec3,
            Self::Pos(_) => BbType::Pos,
            Self::Entity(_) => BbType::Entity,
        }
    }

    /// A number for comparisons: bools as 0 or 1, entities as set or not. Vectors have none.
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Bool(b) => Some(f64::from(u8::from(b))),
            Self::I32(v) => Some(f64::from(v)),
            Self::U32(v) => Some(f64::from(v)),
            Self::F32(v) => Some(f64::from(v)),
            Self::Entity(e) => Some(f64::from(u8::from(e.is_some()))),
            Self::Vec3(_) | Self::Pos(_) => None,
        }
    }

    fn write(&self, out: &mut [u8]) {
        match *self {
            Self::Bool(b) => out[0] = u8::from(b),
            Self::I32(v) => out.copy_from_slice(&v.to_le_bytes()),
            Self::U32(v) => out.copy_from_slice(&v.to_le_bytes()),
            Self::F32(v) => out.copy_from_slice(&v.to_bits().to_le_bytes()),
            Self::Vec3(v) => {
                for (i, c) in [v.x, v.y, v.z].into_iter().enumerate() {
                    out[i * 4..i * 4 + 4].copy_from_slice(&c.to_bits().to_le_bytes());
                }
            }
            Self::Pos(p) => {
                for (i, c) in [p.0.x, p.0.y, p.0.z].into_iter().enumerate() {
                    out[i * 8..i * 8 + 8].copy_from_slice(&c.to_bits().to_le_bytes());
                }
            }
            Self::Entity(e) => out.copy_from_slice(&e.map_or(0, Entity::to_bits).to_le_bytes()),
        }
    }

    fn read(ty: BbType, b: &[u8]) -> Self {
        let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let u64_at = |i: usize| {
            let mut a = [0u8; 8];
            a.copy_from_slice(&b[i..i + 8]);
            u64::from_le_bytes(a)
        };
        match ty {
            BbType::Bool => Self::Bool(b[0] != 0),
            BbType::I32 => Self::I32(u32_at(0) as i32),
            BbType::U32 => Self::U32(u32_at(0)),
            BbType::F32 => Self::F32(f32::from_bits(u32_at(0))),
            BbType::Vec3 => Self::Vec3(Vec3::new(
                f32::from_bits(u32_at(0)),
                f32::from_bits(u32_at(4)),
                f32::from_bits(u32_at(8)),
            )),
            BbType::Pos => Self::Pos(WorldPos(DVec3::new(
                f64::from_bits(u64_at(0)),
                f64::from_bits(u64_at(8)),
                f64::from_bits(u64_at(16)),
            ))),
            BbType::Entity => Self::Entity(Entity::from_bits(u64_at(0))),
        }
    }

    /// The type's zero value.
    pub fn zero(ty: BbType) -> Self {
        Self::read(ty, &[0u8; 24])
    }
}

/// A Rust type a blackboard key can hold.
pub trait BbValue: Copy + PartialEq + 'static {
    const TYPE: BbType;
    fn into_dyn(self) -> BbDyn;
    fn from_dyn(v: BbDyn) -> Self;
}

macro_rules! bb_value {
    ($t:ty, $variant:ident) => {
        impl BbValue for $t {
            const TYPE: BbType = BbType::$variant;
            fn into_dyn(self) -> BbDyn {
                BbDyn::$variant(self)
            }
            fn from_dyn(v: BbDyn) -> Self {
                match v {
                    BbDyn::$variant(x) => x,
                    _ => unreachable!("the layout checked the key's type"),
                }
            }
        }
    };
}

bb_value!(bool, Bool);
bb_value!(i32, I32);
bb_value!(u32, U32);
bb_value!(f32, F32);
bb_value!(Vec3, Vec3);
bb_value!(WorldPos, Pos);
bb_value!(Option<Entity>, Entity);

/// A key as a brain asset declares it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BbKeyDef {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: BbType,
}

/// A cooked layout: each key's index, type and byte offset.
#[derive(Clone, Debug, PartialEq)]
pub struct BbLayout {
    keys: Vec<(String, BbType, u16)>,
    by_name: BTreeMap<String, u16>,
    size: usize,
}

impl BbLayout {
    /// Cooks a layout. Keys keep their declared order; names must be unique and non-empty.
    pub fn cook(defs: &[BbKeyDef]) -> Result<Self, BehaviorError> {
        let mut keys = Vec::with_capacity(defs.len());
        let mut by_name = BTreeMap::new();
        let mut offset = 0usize;
        for d in defs {
            if d.name.is_empty() || by_name.insert(d.name.clone(), keys.len() as u16).is_some() {
                return Err(BehaviorError::InvalidAsset(format!(
                    "blackboard key `{}` is empty or declared twice",
                    d.name
                )));
            }
            keys.push((d.name.clone(), d.ty, offset as u16));
            offset += d.ty.size();
        }
        if keys.len() > usize::from(u16::MAX) || offset > usize::from(u16::MAX) {
            return Err(BehaviorError::InvalidAsset(
                "blackboard layout too large".into(),
            ));
        }
        Ok(Self {
            keys,
            by_name,
            size: offset,
        })
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Bytes per blackboard.
    pub fn size(&self) -> usize {
        self.size
    }

    pub fn index(&self, name: &str) -> Option<u16> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, index: u16) -> Option<&str> {
        self.keys.get(usize::from(index)).map(|k| k.0.as_str())
    }

    pub fn ty(&self, index: u16) -> Option<BbType> {
        self.keys.get(usize::from(index)).map(|k| k.1)
    }

    /// A typed key, checked against the layout.
    pub fn key<T: BbValue>(&self, name: &str) -> Result<BbKey<T>, BehaviorError> {
        let index = self
            .index(name)
            .ok_or_else(|| BehaviorError::MissingKey(name.into(), "blackboard".into()))?;
        let (_, ty, offset) = self.keys[usize::from(index)];
        if ty != T::TYPE {
            return Err(BehaviorError::InvalidAsset(format!(
                "blackboard key `{name}` is {ty:?}, not {:?}",
                T::TYPE
            )));
        }
        Ok(BbKey {
            index,
            offset,
            _t: PhantomData,
        })
    }
}

/// A typed key resolved against a layout.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct BbKey<T: BbValue> {
    index: u16,
    offset: u16,
    _t: PhantomData<T>,
}

impl<T: BbValue> Clone for BbKey<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: BbValue> Copy for BbKey<T> {}

impl<T: BbValue> BbKey<T> {
    pub fn index(self) -> u16 {
        self.index
    }
}

/// A set of changed keys, one bit per key index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BbChangeMask(pub Vec<u64>);

impl BbChangeMask {
    pub fn contains(&self, index: u16) -> bool {
        let (w, b) = (usize::from(index) / 64, index % 64);
        self.0.get(w).is_some_and(|x| x & (1 << b) != 0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|w| *w == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = u16> + '_ {
        self.0.iter().enumerate().flat_map(|(w, bits)| {
            (0..64u16)
                .filter(move |b| bits & (1 << b) != 0)
                .map(move |b| w as u16 * 64 + b)
        })
    }
}

/// One brain's (or squad's) blackboard.
#[derive(Clone, Debug, PartialEq)]
pub struct Blackboard {
    layout: Arc<BbLayout>,
    bytes: Vec<u8>,
    /// The tick each key last changed.
    changed_at: Vec<Option<u64>>,
    /// Changes not yet taken by an observer.
    pending: Vec<u64>,
    now: u64,
}

impl Component for Blackboard {}

impl Blackboard {
    /// A blackboard with every key at zero.
    pub fn new(layout: Arc<BbLayout>) -> Self {
        let words = layout.len().div_ceil(64);
        Self {
            bytes: vec![0; layout.size()],
            changed_at: vec![None; layout.len()],
            pending: vec![0; words],
            layout,
            now: 0,
        }
    }

    pub fn layout(&self) -> &Arc<BbLayout> {
        &self.layout
    }

    /// Sets the tick changes are stamped with.
    pub fn begin_tick(&mut self, tick: u64) {
        self.now = tick;
    }

    pub fn get<T: BbValue>(&self, key: BbKey<T>) -> T {
        let o = usize::from(key.offset);
        T::from_dyn(BbDyn::read(T::TYPE, &self.bytes[o..o + T::TYPE.size()]))
    }

    /// Sets a key; true if the value changed (bitwise, so NaN to NaN is no change).
    pub fn set<T: BbValue>(&mut self, key: BbKey<T>, value: T) -> bool {
        self.write(key.index, key.offset, value.into_dyn())
    }

    fn write(&mut self, index: u16, offset: u16, value: BbDyn) -> bool {
        let o = usize::from(offset);
        let n = value.ty().size();
        let mut buf = [0u8; 24];
        value.write(&mut buf[..n]);
        if self.bytes[o..o + n] == buf[..n] {
            return false;
        }
        self.bytes[o..o + n].copy_from_slice(&buf[..n]);
        self.changed_at[usize::from(index)] = Some(self.now);
        self.pending[usize::from(index) / 64] |= 1 << (index % 64);
        true
    }

    /// The value of key `index`.
    pub fn get_dyn(&self, index: u16) -> Option<BbDyn> {
        let (_, ty, offset) = *self.layout.keys.get(usize::from(index))?;
        let o = usize::from(offset);
        Some(BbDyn::read(ty, &self.bytes[o..o + ty.size()]))
    }

    /// Sets key `index` from a value of its type.
    pub fn set_dyn(&mut self, index: u16, value: BbDyn) -> Result<bool, BehaviorError> {
        let (name, ty, offset) = self
            .layout
            .keys
            .get(usize::from(index))
            .cloned()
            .ok_or_else(|| BehaviorError::MissingKey(format!("#{index}"), "blackboard".into()))?;
        if ty != value.ty() {
            return Err(BehaviorError::InvalidAsset(format!(
                "blackboard key `{name}` is {ty:?}, not {:?}",
                value.ty()
            )));
        }
        Ok(self.write(index, offset, value))
    }

    /// Keys changed at or after `tick`.
    pub fn changed_since(&self, tick: u64) -> BbChangeMask {
        let mut m = vec![0u64; self.pending.len()];
        for (i, at) in self.changed_at.iter().enumerate() {
            if at.is_some_and(|at| at >= tick) {
                m[i / 64] |= 1 << (i % 64);
            }
        }
        BbChangeMask(m)
    }

    /// The keys changed since the last call: each change is reported once.
    pub fn take_changes(&mut self) -> BbChangeMask {
        let words = self.pending.len();
        BbChangeMask(std::mem::replace(&mut self.pending, vec![0; words]))
    }
}
