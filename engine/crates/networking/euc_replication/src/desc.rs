//! What `#[replicated(..)]` declares, and the conversions from the key table's enums.

use euc_reflect::{FromReflect, Reflect};
use euc_replication_attrs::{Condition, ReplicatedSpec, Stream};

/// Which stream a replicated component goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamKind {
    /// State: the latest value, delta-encoded against what the client acked.
    Snapshot,
    /// Reliable and ordered: every change arrives.
    Event,
}

/// A custom per-client condition. Custom conditions arrive with REPL-17, which decides what
/// this holds; nothing outside this crate can make one until then, reflection included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConditionId(pub(crate) u16);

impl Reflect for ConditionId {
    fn type_name(&self) -> &'static str {
        "ConditionId"
    }

    fn type_info() -> &'static euc_reflect::TypeInfo {
        static INFO: euc_reflect::TypeInfo =
            euc_reflect::TypeInfo::leaf("ConditionId", euc_reflect::TypeKind::Opaque);
        &INFO
    }

    fn to_value(&self) -> euc_reflect::Value {
        euc_reflect::Value::I64(i64::from(self.0))
    }
}

impl FromReflect for ConditionId {
    /// Always refused until REPL-17.
    fn from_value(value: &euc_reflect::Value) -> Result<Self, euc_reflect::ReflectError> {
        Err(euc_reflect::ReflectError::Type {
            name: "ConditionId".to_string(),
            expected: "a built-in condition; custom conditions arrive with REPL-17".to_string(),
            found: value.kind_name().to_string(),
        })
    }
}

/// Which clients receive a replicated component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Reflect)]
#[non_exhaustive]
pub enum ReplicationCondition {
    All,
    OwnerOnly,
    SkipOwner,
    TeamOnly,
    /// Not written by `#[replicated]` until REPL-17.
    Custom(ConditionId),
}

/// A replicated component's declaration: [`crate::Replicated::DESC`]. Build one from
/// [`ReplicatedDesc::DEFAULT`] with the `with_*` methods, so fields added later break nobody.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ReplicatedDesc {
    pub stream: StreamKind,
    pub condition: ReplicationCondition,
    /// Multiplies the class's base priority.
    pub priority: f32,
    pub max_hz: Option<u16>,
    /// The quantisation profile's name.
    pub profile: Option<&'static str>,
    /// `owner_exact` (REPL-25): the entity's owner gets the component's exact codec
    /// (`NetCodec::encode_exact`) on the snapshot stream; every other client the quantised one.
    pub owner_exact: bool,
}

impl ReplicatedDesc {
    /// What a bare `#[replicated]` gives: snapshot, all clients, priority 1, no cap, no profile.
    pub const DEFAULT: ReplicatedDesc = ReplicatedDesc {
        stream: StreamKind::Snapshot,
        condition: ReplicationCondition::All,
        priority: 1.0,
        max_hz: None,
        profile: None,
        owner_exact: false,
    };

    pub const fn with_stream(mut self, v: StreamKind) -> Self {
        self.stream = v;
        self
    }

    pub const fn with_condition(mut self, v: ReplicationCondition) -> Self {
        self.condition = v;
        self
    }

    pub const fn with_priority(mut self, v: f32) -> Self {
        self.priority = v;
        self
    }

    pub const fn with_max_hz(mut self, v: u16) -> Self {
        self.max_hz = Some(v);
        self
    }

    pub const fn with_profile(mut self, v: &'static str) -> Self {
        self.profile = Some(v);
        self
    }

    pub const fn with_owner_exact(mut self) -> Self {
        self.owner_exact = true;
        self
    }
}

impl From<Stream> for StreamKind {
    fn from(v: Stream) -> Self {
        match v {
            Stream::Snapshot => Self::Snapshot,
            Stream::Event => Self::Event,
        }
    }
}

impl From<StreamKind> for Stream {
    fn from(v: StreamKind) -> Self {
        match v {
            StreamKind::Snapshot => Self::Snapshot,
            StreamKind::Event => Self::Event,
        }
    }
}

impl From<Condition> for ReplicationCondition {
    fn from(v: Condition) -> Self {
        match v {
            Condition::All => Self::All,
            Condition::OwnerOnly => Self::OwnerOnly,
            Condition::SkipOwner => Self::SkipOwner,
            Condition::TeamOnly => Self::TeamOnly,
        }
    }
}

impl ReplicationCondition {
    /// The key table's spelling of a built-in condition; `None` for [`Self::Custom`].
    pub fn builtin(self) -> Option<Condition> {
        match self {
            Self::All => Some(Condition::All),
            Self::OwnerOnly => Some(Condition::OwnerOnly),
            Self::SkipOwner => Some(Condition::SkipOwner),
            Self::TeamOnly => Some(Condition::TeamOnly),
            Self::Custom(_) => None,
        }
    }
}

impl From<ReplicatedSpec<'static>> for ReplicatedDesc {
    /// The runtime parse of `TypeInfo::attrs`, as a `DESC` (REPL-02 compares the two).
    fn from(spec: ReplicatedSpec<'static>) -> Self {
        let desc = Self::DEFAULT
            .with_stream(spec.stream.into())
            .with_condition(spec.condition.into())
            .with_priority(spec.priority);
        let desc = match spec.max_hz {
            Some(hz) => desc.with_max_hz(hz),
            None => desc,
        };
        let desc = match spec.profile {
            Some(profile) => desc.with_profile(profile),
            None => desc,
        };
        if spec.owner_exact {
            desc.with_owner_exact()
        } else {
            desc
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_table_variant_maps_to_the_variant_of_the_same_name() {
        for (stream, kind, name) in [
            (Stream::Snapshot, StreamKind::Snapshot, "Snapshot"),
            (Stream::Event, StreamKind::Event, "Event"),
        ] {
            assert_eq!(StreamKind::from(stream), kind);
            assert_eq!(Stream::from(kind), stream);
            assert_eq!(format!("{stream:?}"), name);
            assert_eq!(format!("{kind:?}"), name);
        }
        for (condition, ours) in [
            (Condition::All, ReplicationCondition::All),
            (Condition::OwnerOnly, ReplicationCondition::OwnerOnly),
            (Condition::SkipOwner, ReplicationCondition::SkipOwner),
            (Condition::TeamOnly, ReplicationCondition::TeamOnly),
        ] {
            assert_eq!(ReplicationCondition::from(condition), ours);
            assert_eq!(ours.builtin(), Some(condition));
            assert_eq!(format!("{condition:?}"), format!("{ours:?}"));
        }
        assert_eq!(ReplicationCondition::Custom(ConditionId(3)).builtin(), None);
    }

    #[test]
    fn reflection_never_builds_a_condition_id() {
        assert!(ConditionId::from_value(&ConditionId(3).to_value()).is_err());
        let custom = ReplicationCondition::Custom(ConditionId(3));
        assert!(ReplicationCondition::from_value(&custom.to_value()).is_err());
        for builtin in [
            ReplicationCondition::All,
            ReplicationCondition::OwnerOnly,
            ReplicationCondition::SkipOwner,
            ReplicationCondition::TeamOnly,
        ] {
            assert_eq!(
                ReplicationCondition::from_value(&builtin.to_value()).unwrap(),
                builtin
            );
        }
        let info = <ConditionId as Reflect>::type_info();
        assert_eq!(info.name, "ConditionId");
    }

    #[test]
    fn the_default_is_a_bare_replicated() {
        assert_eq!(
            ReplicatedDesc::from(ReplicatedSpec::DEFAULT),
            ReplicatedDesc::DEFAULT
        );
        let d = ReplicatedDesc::DEFAULT
            .with_stream(StreamKind::Event)
            .with_condition(ReplicationCondition::TeamOnly)
            .with_priority(2.0)
            .with_max_hz(30)
            .with_profile("vehicle")
            .with_owner_exact();
        assert_eq!(
            (
                d.stream,
                d.condition,
                d.priority,
                d.max_hz,
                d.profile,
                d.owner_exact
            ),
            (
                StreamKind::Event,
                ReplicationCondition::TeamOnly,
                2.0,
                Some(30),
                Some("vehicle"),
                true
            )
        );
    }
}
