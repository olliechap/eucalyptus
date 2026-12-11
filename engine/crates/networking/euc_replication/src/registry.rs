//! The replication registry: which components and entity classes replicate, their ids on the
//! wire, and the hashes both ends compare at connect (REPL-02).
//!
//! See [`ReplicationRegistry`].

use std::any::TypeId;
use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::sync::Arc;

use euc_asset_db::{ContentHash, ContentHasher};
use euc_ecs::{ComponentId, Entity, World, WorldId};
use euc_reflect::{FieldInfo, Reflect, TypeInfo, TypeKind};
use euc_replication_attrs::{parse_replicated, AttrError};
use euc_transport::{
    check_net_plan, net_plan, BitReader, BitWriter, CodecError, EntityRefs, FieldCodec, NetCodec,
    NetPlan, OwnedNetPlan,
};
use serde_json::{json, Value};

use crate::rpc::{Deliver, NoValidator, Typed};
use crate::{
    ComponentNetId, NetClass, NetClassDesc, NetEntity, Replicated, ReplicatedDesc,
    ReplicationCondition, ReplicationError, Rpc, RpcDirection, RpcValidator, StreamKind,
};

/// The version of the hash encoding and of [`ReplicationRegistry::export_schema`]'s shape.
/// Version 2 adds the RPC section (REPL-05).
/// Version 3 adds `owner_exact` and the exact codec's sizes (REPL-25).
pub const SCHEMA_ENCODING: u16 = 3;

/// The most RPCs a registry holds.
pub const MAX_RPCS: usize = 4096;

const SCHEMA_DOMAIN: &[u8] = b"euc.replication.schema";
const CLASSES_DOMAIN: &[u8] = b"euc.replication.classes";
/// Ids are `u16`.
const MAX_ENTRIES: usize = 1 << 16;
/// The profile grammar's limit, which class names share.
const MAX_CLASS_NAME: usize = 32;
const MAX_CLASS_HZ: f32 = 128.0;

type EncodeFn = fn(&World, Entity, &mut BitWriter<'_>) -> Result<bool, ReplicationError>;
type DecodeInsertFn = fn(&mut World, Entity, &mut BitReader<'_>) -> Result<(), ReplicationError>;
type RemoveFn = fn(&mut World, Entity) -> Result<bool, ReplicationError>;
type SkipFn = fn(&mut BitReader<'_>) -> Result<(), ReplicationError>;
type ApplyFn =
    fn(&mut World, Entity, &mut BitReader<'_>, &mut Vec<u8>) -> Result<bool, ReplicationError>;
type BindFn = fn(&mut World) -> ComponentId;
type DeltaEncodeFn = fn(&[u8], &[u8], &mut BitWriter<'_>) -> Result<(), ReplicationError>;
type DeltaDecodeFn = fn(&[u8], &mut BitReader<'_>, &mut Vec<u8>) -> Result<u32, ReplicationError>;
type ReadValueFn = fn(&mut BitReader<'_>, &mut Vec<u8>) -> Result<u32, ReplicationError>;
/// Decodes a value, calls `EntityRefs::map_entity_refs` with the closure, and appends the
/// result's encoding to the `Vec`, zero-padded to whole bytes; returns its bits (REPL-38).
pub(crate) type MapRefsFn =
    fn(&mut BitReader<'_>, &mut Vec<u8>, &mut dyn FnMut(&mut u32)) -> Result<u32, ReplicationError>;
type DecodeWithFn =
    fn(&mut BitReader<'_>, &mut dyn FnMut(&dyn std::any::Any)) -> Result<(), ReplicationError>;
type HasFn = fn(&World, Entity) -> bool;
type NotifyFn = fn(&mut World, Entity, crate::NetEntity, u64);

/// What [`ReplicationRegistryBuilder`] refuses.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RegistryError {
    /// `TypeInfo::attrs` does not start with the `replicated` marker: `Replicated` was written by
    /// hand without `#[replicated]`.
    #[error(
        "`{name}` implements `Replicated` but its reflected attributes have no `replicated` \
         marker; derive it with `#[derive(Replicated)]` and `#[replicated(..)]`"
    )]
    NotReplicated { name: &'static str },
    /// `NAME` is not the type's reflected path, `TypeInfo::path` (ECS-22).
    #[error(
        "`{name}` is not a replicated component name: `NAME` must be the type's reflected path \
         (`TypeInfo::path`), as `derive(Replicated)` writes it"
    )]
    BadName { name: &'static str },
    /// `DESC.condition` is `Custom`, which cannot be registered until REPL-17.
    #[error("`{name}` uses a custom condition; custom conditions arrive with REPL-17")]
    CustomCondition { name: &'static str },
    /// The runtime parse of the stored `replicated` keys refused them.
    #[error("`{name}`: {error}")]
    Attr {
        name: &'static str,
        error: AttrError,
    },
    /// `Replicated::DESC` differs from the parse of the stored keys in `field`.
    #[error("`{name}`: `Replicated::DESC.{field}` disagrees with the type's `#[replicated]` keys")]
    DescMismatch {
        name: &'static str,
        field: &'static str,
    },
    /// `euc_transport::check_net_plan` refused the type's `NetCodec`, a hand-written one
    /// included.
    #[error("`{name}`: {error}")]
    Codec {
        name: &'static str,
        error: CodecError,
    },
    /// Two different types with one `NAME`.
    #[error("two replicated types are named `{name}`")]
    Duplicate { name: &'static str },
    /// Two classes with one name.
    #[error("net class `{name}` is registered twice")]
    DuplicateClass { name: String },
    /// A class's name or values are outside what `register_class` accepts; `reason` says which.
    #[error("net class `{name}`: {reason}")]
    BadClass { name: String, reason: &'static str },
    /// More than 65,536 components, or classes: ids are `u16`.
    #[error("more than 65,536 replicated components or net classes")]
    TooMany,
    /// Two RPCs with one `NAME`, or one RPC registered twice.
    #[error("two RPCs are named `{name}`, or it is registered twice")]
    DuplicateRpc { name: &'static str },
    /// `Rpc::NAME` is not a `::`-separated path of at least two non-empty segments, as
    /// `#[rpc]` writes it.
    #[error("`{name}` is not an RPC name: `NAME` is `module::path::Type`, as `#[rpc]` writes it")]
    BadRpcName { name: &'static str },
    /// A `ToServer` RPC given to `register_rpc`: it needs a validator
    /// (`register_rpc_validated`).
    #[error("`{name}` goes to the server and needs a validator; use `register_rpc_validated`")]
    RpcNeedsValidator { name: &'static str },
    /// `register_rpc_validated` with a `ToClient` or `Multicast` RPC, which nothing validates.
    #[error("`{name}` does not go to the server, so it takes no validator; use `register_rpc`")]
    RpcValidatorUnused { name: &'static str },
    /// A `ToServer` RPC whose `MAX_PER_SECOND` is 0, as a hand-written `Rpc` can have.
    #[error("`{name}` goes to the server with no rate limit; `MAX_PER_SECOND` must be above 0")]
    RpcWithoutLimit { name: &'static str },
    /// More than [`MAX_RPCS`] RPCs.
    #[error("more than 4,096 RPCs")]
    TooManyRpcs,
    /// A type whose `EntityRefs` says it holds no entity reference, while its reflected fields
    /// reach a `NetEntity` at `field` (REPL-38): a recording would keep the server's id there.
    #[error(
        "`{name}` says it holds no entity reference (`EntityRefs::ENTITY_REFS` is false), but \
         `{field}` is a `NetEntity`; derive `NetCodec` or implement `EntityRefs` to visit it"
    )]
    HiddenEntityRef { name: &'static str, field: String },
}

/// A registered RPC, in [`ReplicationRegistry`].
#[derive(Clone)]
#[non_exhaustive]
pub struct RegisteredRpc {
    /// Its id on the wire: its index in `NAME` order.
    pub id: u16,
    /// [`Rpc::NAME`].
    pub name: &'static str,
    pub direction: RpcDirection,
    pub reliable: bool,
    pub max_per_second: u16,
    pub max_bits: u32,
    /// The derived codec plan; `None` for a hand-written codec.
    pub plan: Option<&'static NetPlan>,
    /// [`Rpc::FIELDS`]: the words the replay privacy check reads.
    pub fields: Option<&'static [&'static str]>,
    /// [`Rpc::field_types`]: each field's type, which the privacy check walks.
    pub field_types: Option<Vec<crate::RpcFieldType>>,
    /// [`euc_transport::EntityRefs::ENTITY_REFS`]: its arguments can hold a `NetEntity`, which a
    /// replay recording maps (REPL-38). Not part of the schema.
    pub entity_refs: bool,
    pub(crate) map_refs: MapRefsFn,
    pub(crate) type_id: TypeId,
    pub(crate) deliver: Arc<dyn Deliver>,
}

impl std::fmt::Debug for RegisteredRpc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredRpc")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("direction", &self.direction)
            .field("reliable", &self.reliable)
            .field("max_per_second", &self.max_per_second)
            .field("max_bits", &self.max_bits)
            .finish_non_exhaustive()
    }
}

/// A registered component, in [`ReplicationRegistry`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RegisteredComponent {
    pub net_id: ComponentNetId,
    /// The id in the world this registry was finished in.
    pub component: ComponentId,
    /// [`Replicated::NAME`].
    pub name: &'static str,
    pub type_info: &'static TypeInfo,
    pub desc: ReplicatedDesc,
    pub max_bits: u32,
    pub max_delta_bits: u32,
    /// Whether its deltas are written from two encodings without decoding them (TRAN-22).
    /// Not part of the schema: it changes no byte on the wire.
    pub delta_bits: bool,
    /// The plan read from reflection, which `register` checked against the derived one.
    pub(crate) plan: OwnedNetPlan,
    /// Writes the entity's value; `Ok(false)` when the entity has none.
    pub(crate) encode: EncodeFn,
    /// Decodes a value and inserts it. Untrusted input: errors, never panics.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) decode_insert: DecodeInsertFn,
    /// Removes the component; `Ok(false)` when the entity had none.
    pub(crate) remove: RemoveFn,
    /// Decodes a value and drops it, to validate a message before applying any of it.
    pub(crate) skip: SkipFn,
    /// Decodes a value and inserts it only when the entity holds none, or one that encodes
    /// differently; `Ok(true)` when it inserted. The `Vec` is scratch space.
    pub(crate) apply: ApplyFn,
    /// Writes `target`'s delta against `base`, both encodings of the value (REPL-04): from
    /// the encodings' bits when the type has `NetCodec::DELTA_BITS` (TRAN-22), else by decoding
    /// both and calling `NetCodec::encode_delta`. The two give the same bits or the same
    /// refusal for any input. Today's callers pass the server's own encodings.
    pub(crate) delta_encode: DeltaEncodeFn,
    /// Reads a delta against the encoding `base` and appends the new value's encoding to the
    /// arena, zero-padded to whole bytes; returns its bits. Untrusted input: errors, never panics,
    /// and validation is the decode.
    pub(crate) delta_decode: DeltaDecodeFn,
    /// Decodes a value and appends its encoding to the arena, zero-padded to whole bytes;
    /// returns its bits. Untrusted input, like `delta_decode`.
    pub(crate) read_value: ReadValueFn,
    /// Decodes a value on the stack and passes it to `f` (REPL-22 sinks). Untrusted input:
    /// errors, never panics.
    pub(crate) decode_with: DecodeWithFn,
    /// The exact codec's functions, which an entity's owner gets on the snapshot stream
    /// (REPL-25): `Some` when the component is `owner_exact` on the snapshot stream and
    /// `NetCodec::EXACT` (its exact encoding differs from the quantised one).
    pub(crate) exact: Option<ExactCodec>,
    /// [`euc_transport::EntityRefs::ENTITY_REFS`]: its value can hold a `NetEntity`, which a
    /// replay recording maps (REPL-38). Not part of the schema: it changes no byte on the wire.
    pub entity_refs: bool,
    /// Decodes a value, maps its entity references and re-encodes it (REPL-38).
    pub(crate) map_refs: MapRefsFn,
    /// Whether the entity holds the component.
    pub(crate) has: HasFn,
    /// Sends its [`crate::NetReplicated`] change event (REPL-23).
    pub(crate) notify: NotifyFn,
}

/// The exact codec of an `owner_exact` component (REPL-25): the functions of
/// [`RegisteredComponent`] of the same names, over `NetCodec::encode_exact` and its kin.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExactCodec {
    pub max_bits: u32,
    pub max_delta_bits: u32,
    pub encode: EncodeFn,
    pub decode_insert: DecodeInsertFn,
    pub apply: ApplyFn,
    pub delta_encode: DeltaEncodeFn,
    pub delta_decode: DeltaDecodeFn,
    pub read_value: ReadValueFn,
    pub decode_with: DecodeWithFn,
}

impl RegisteredComponent {
    /// Whether an entity's owner gets this component's exact codec (REPL-25).
    pub fn owner_exact(&self) -> bool {
        self.exact.is_some()
    }

    /// The codec of a state that is exact (`true`) or not: the exact one only for an
    /// `owner_exact` component.
    pub(crate) fn codec(&self, exact: bool) -> ExactCodec {
        match self.exact {
            Some(x) if exact => x,
            _ => ExactCodec {
                max_bits: self.max_bits,
                max_delta_bits: self.max_delta_bits,
                encode: self.encode,
                decode_insert: self.decode_insert,
                apply: self.apply,
                delta_encode: self.delta_encode,
                delta_decode: self.delta_decode,
                read_value: self.read_value,
                decode_with: self.decode_with,
            },
        }
    }
}

#[derive(Clone, Debug)]
struct Pending {
    type_id: TypeId,
    bind: BindFn,
    entry: RegisteredComponent,
}

/// Registers replicated components and classes, then [`finish`](Self::finish)es into a
/// [`ReplicationRegistry`].
#[derive(Clone, Debug, Default)]
pub struct ReplicationRegistryBuilder {
    components: Vec<Pending>,
    classes: Vec<NetClassDesc>,
    rpcs: Vec<RegisteredRpc>,
}

impl ReplicationRegistryBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks `T` and records it. Registering the same type again does nothing.
    ///
    /// The checks, in order: the `replicated` marker comes first in `TypeInfo::attrs`
    /// ([`RegistryError::NotReplicated`]); `NAME` is non-empty `::`-separated segments equal to
    /// `TypeInfo::path` ([`RegistryError::BadName`]); the condition is built in
    /// ([`RegistryError::CustomCondition`]); the stored keys parse ([`RegistryError::Attr`]);
    /// `DESC` equals the parse ([`RegistryError::DescMismatch`]); the derived codec matches
    /// reflection ([`RegistryError::Codec`]); and no other type has `NAME`
    /// ([`RegistryError::Duplicate`]).
    pub fn register<T: Replicated>(&mut self) -> Result<(), RegistryError> {
        let type_id = TypeId::of::<T>();
        if self.components.iter().any(|p| p.type_id == type_id) {
            return Ok(());
        }
        let name = T::NAME;
        let info = T::type_info();
        if !matches!(info.attrs.first(), Some(a) if a.key == "replicated" && a.value.is_none()) {
            return Err(RegistryError::NotReplicated { name });
        }
        let segments_ok = name.split("::").all(|s| !s.is_empty());
        if !segments_ok || name != info.path {
            return Err(RegistryError::BadName { name });
        }
        if T::DESC.condition.builtin().is_none() {
            return Err(RegistryError::CustomCondition { name });
        }
        let keys = info
            .attrs
            .iter()
            .filter_map(|a| a.key.strip_prefix("replicated.").map(|k| (k, a.value)));
        let parsed = ReplicatedDesc::from(
            parse_replicated(keys).map_err(|error| RegistryError::Attr { name, error })?,
        );
        if let Some(field) = desc_mismatch(T::DESC, parsed) {
            return Err(RegistryError::DescMismatch { name, field });
        }
        check_net_plan::<T>().map_err(|error| RegistryError::Codec { name, error })?;
        let plan = net_plan(info).map_err(|error| RegistryError::Codec { name, error })?;
        if !T::ENTITY_REFS
            && let Some(field) = entity_ref_field(info, "", &mut Vec::new())
        {
            return Err(RegistryError::HiddenEntityRef { name, field });
        }
        if self.components.iter().any(|p| p.entry.name == name) {
            return Err(RegistryError::Duplicate { name });
        }
        if self.components.len() >= MAX_ENTRIES {
            return Err(RegistryError::TooMany);
        }
        self.components.push(Pending {
            type_id,
            bind: bind::<T>,
            entry: RegisteredComponent {
                net_id: ComponentNetId::new(0),
                component: ComponentId(0),
                name,
                type_info: info,
                desc: T::DESC,
                max_bits: T::MAX_BITS,
                max_delta_bits: T::MAX_DELTA_BITS,
                delta_bits: T::DELTA_BITS,
                plan,
                encode: encode::<T, false>,
                decode_insert: decode_insert::<T, false>,
                remove: remove::<T>,
                skip: skip::<T>,
                apply: apply::<T, false>,
                delta_encode: delta_encode::<T, false>,
                delta_decode: delta_decode::<T, false>,
                read_value: read_value::<T, false>,
                decode_with: decode_with::<T, false>,
                // Snapshot stream only: events go to every client alike.
                exact: (T::DESC.owner_exact && T::EXACT && T::DESC.stream == StreamKind::Snapshot)
                    .then_some(ExactCodec {
                        max_bits: T::MAX_EXACT_BITS,
                        max_delta_bits: T::MAX_EXACT_DELTA_BITS,
                        encode: encode::<T, true>,
                        decode_insert: decode_insert::<T, true>,
                        apply: apply::<T, true>,
                        delta_encode: delta_encode::<T, true>,
                        delta_decode: delta_decode::<T, true>,
                        read_value: read_value::<T, true>,
                        decode_with: decode_with::<T, true>,
                    }),
                entity_refs: T::ENTITY_REFS,
                map_refs: map_refs::<T>,
                has: has::<T>,
                notify: notify::<T>,
            },
        });
        Ok(())
    }

    /// Checks a class and records it. Refuses a name that is not `[a-z][a-z0-9_]*` of at most
    /// 32 bytes or is taken; a radius, base priority or rate that is not finite and above 0;
    /// `max_hz` above 128; `min_hz` above `max_hz`; and a dormancy that is not finite or has its
    /// sign bit set.
    pub fn register_class(&mut self, class: NetClassDesc) -> Result<(), RegistryError> {
        if !is_class_name(&class.name) {
            return Err(bad_class(
                class,
                "a class name is `[a-z][a-z0-9_]*`, at most 32 bytes",
            ));
        }
        if self.classes.iter().any(|c| c.name == class.name) {
            return Err(RegistryError::DuplicateClass { name: class.name });
        }
        let positive = |v: f32| v.is_finite() && v > 0.0;
        let reason = if !positive(class.relevancy_radius_m) {
            Some("`relevancy_radius_m` must be finite and above 0")
        } else if !positive(class.base_priority) {
            Some("`base_priority` must be finite and above 0")
        } else if !positive(class.min_hz) {
            Some("`min_hz` must be finite and above 0")
        } else if !positive(class.max_hz) {
            Some("`max_hz` must be finite and above 0")
        } else if class.max_hz > MAX_CLASS_HZ {
            Some("`max_hz` is at most 128")
        } else if class.min_hz > class.max_hz {
            Some("`min_hz` is above `max_hz`")
        } else if !class.dormancy_after_s.is_finite() || class.dormancy_after_s.is_sign_negative() {
            Some("`dormancy_after_s` must be finite and not negative, `-0.0` included")
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err(bad_class(class, reason));
        }
        if self.classes.len() >= MAX_ENTRIES {
            return Err(RegistryError::TooMany);
        }
        self.classes.push(class);
        Ok(())
    }

    /// Registers a `ToClient` or `Multicast` RPC. A `ToServer` RPC is refused
    /// ([`RegistryError::RpcNeedsValidator`]): it goes through
    /// [`register_rpc_validated`](Self::register_rpc_validated), so every client-to-server RPC
    /// has a validator.
    ///
    /// Refuses, besides: a `NAME` that is not `module::Type` ([`RegistryError::BadRpcName`]), a
    /// second RPC with one `NAME` or the same type twice ([`RegistryError::DuplicateRpc`]), and
    /// more than [`MAX_RPCS`] ([`RegistryError::TooManyRpcs`]).
    pub fn register_rpc<R: Rpc>(&mut self) -> Result<(), RegistryError> {
        if R::DIRECTION == RpcDirection::ToServer {
            return Err(RegistryError::RpcNeedsValidator { name: R::NAME });
        }
        self.push_rpc::<R>(Arc::new(Typed::<R, NoValidator> {
            validator: None,
            _rpc: PhantomData,
        }))
    }

    /// Registers a `ToServer` RPC with the validator the server runs on every arrival, after
    /// the id, direction, size, rate limit and decode checks. Both ends register it the same
    /// way; only the server calls the validator. Refuses a `ToClient` or `Multicast` RPC
    /// ([`RegistryError::RpcValidatorUnused`]) and a `MAX_PER_SECOND` of 0
    /// ([`RegistryError::RpcWithoutLimit`]), then what [`register_rpc`](Self::register_rpc)
    /// refuses.
    ///
    /// The validator must not panic: it runs inside the replication receive, where a panic
    /// poisons the world's lock under the plugin. Refuse with a [`crate::RpcRejectReason`]
    /// instead.
    /// An RPC with a hand-written `NetCodec` parses a client's bytes with the game's own code;
    /// the derived codec is checked against its declared ranges and is the one to use here.
    pub fn register_rpc_validated<R: Rpc>(
        &mut self,
        validator: impl RpcValidator<R>,
    ) -> Result<(), RegistryError> {
        if R::DIRECTION != RpcDirection::ToServer {
            return Err(RegistryError::RpcValidatorUnused { name: R::NAME });
        }
        if R::MAX_PER_SECOND == 0 {
            return Err(RegistryError::RpcWithoutLimit { name: R::NAME });
        }
        self.push_rpc::<R>(Arc::new(Typed::<R, _> {
            validator: Some(validator),
            _rpc: PhantomData,
        }))
    }

    fn push_rpc<R: Rpc>(&mut self, deliver: Arc<dyn Deliver>) -> Result<(), RegistryError> {
        let name = R::NAME;
        let segments: Vec<&str> = name.split("::").collect();
        if segments.len() < 2 || segments.iter().any(|s| s.is_empty()) {
            return Err(RegistryError::BadRpcName { name });
        }
        let type_id = TypeId::of::<R>();
        if self
            .rpcs
            .iter()
            .any(|r| r.name == name || r.type_id == type_id)
        {
            return Err(RegistryError::DuplicateRpc { name });
        }
        if self.rpcs.len() >= MAX_RPCS {
            return Err(RegistryError::TooManyRpcs);
        }
        let field_types = R::field_types();
        if !R::ENTITY_REFS
            && let Some(field) = field_types.iter().flatten().find_map(|f| match f.info {
                Some(info) if info.path == NetEntity::type_info().path => Some(f.at.to_string()),
                Some(info) => entity_ref_field(info, f.at, &mut Vec::new()),
                None => {
                    (f.type_name.rsplit("::").next() == Some("NetEntity")).then(|| f.at.to_string())
                }
            })
        {
            return Err(RegistryError::HiddenEntityRef { name, field });
        }
        self.rpcs.push(RegisteredRpc {
            id: 0,
            name,
            direction: R::DIRECTION,
            reliable: R::RELIABLE,
            max_per_second: R::MAX_PER_SECOND,
            max_bits: R::MAX_BITS,
            plan: R::NET_PLAN,
            fields: R::FIELDS,
            field_types,
            entity_refs: R::ENTITY_REFS,
            map_refs: map_refs::<R>,
            type_id,
            deliver,
        });
        Ok(())
    }

    /// Sorts components by [`Replicated::NAME`] and classes by name (byte order), assigns ids,
    /// registers each component in `world` and computes both hashes.
    ///
    /// Each component is registered under `NAME`, its reflected path, in net id order (ECS-22).
    /// A component its owner already registered, with `World::register_reflect` or otherwise,
    /// keeps its id and storage, so run `finish` after every plugin that owns a replicated
    /// component has registered it.
    pub fn finish(self, world: &mut World) -> Result<ReplicationRegistry, RegistryError> {
        let Self {
            mut components,
            mut classes,
            mut rpcs,
        } = self;
        // The counts first, so no `bind` runs before a step that can fail.
        if components.len() > MAX_ENTRIES || classes.len() > MAX_ENTRIES {
            return Err(RegistryError::TooMany);
        }
        if rpcs.len() > MAX_RPCS {
            return Err(RegistryError::TooManyRpcs);
        }
        components.sort_by(|a, b| a.entry.name.cmp(b.entry.name));
        classes.sort_by(|a, b| a.name.cmp(&b.name));
        rpcs.sort_by(|a, b| a.name.cmp(b.name));
        let mut rpc_by_type = BTreeMap::new();
        for (index, rpc) in rpcs.iter_mut().enumerate() {
            // `MAX_RPCS` keeps every index within `u16`.
            rpc.id = index as u16;
            rpc_by_type.insert(rpc.type_id, rpc.id);
        }
        let mut by_type = BTreeMap::new();
        let mut by_component: Vec<Option<ComponentNetId>> = Vec::new();
        let mut entries = Vec::with_capacity(components.len());
        for (index, pending) in components.into_iter().enumerate() {
            // The count check above keeps every index within `u16`.
            let net_id = ComponentNetId::new(index as u16);
            let component = (pending.bind)(world);
            let slot = usize::from(component.0);
            if by_component.len() <= slot {
                by_component.resize(slot + 1, None);
            }
            by_component[slot] = Some(net_id);
            by_type.insert(pending.type_id, net_id);
            entries.push(RegisteredComponent {
                net_id,
                component,
                ..pending.entry
            });
        }
        let schema_hash = schema_hash(&entries, &rpcs);
        let class_table_hash = class_table_hash(&classes);
        Ok(ReplicationRegistry {
            world: world.id(),
            components: entries,
            by_type,
            by_component,
            classes,
            rpcs,
            rpc_by_type,
            schema_hash,
            class_table_hash,
        })
    }
}

/// Which replicated components and classes a world has, their ids, and the hashes both ends
/// compare. Immutable. One per world; the same registrations give the same ids and hashes in
/// every world and on every peer, while `ComponentId`s may differ. To serve another world,
/// clone the builder and `finish` it there; a registry's `ComponentId`s belong to its own world.
///
/// Build it in two steps. [`ReplicationRegistryBuilder::register`] and
/// [`ReplicationRegistryBuilder::register_class`] check and record;
/// [`ReplicationRegistryBuilder::finish`] sorts, assigns ids, binds each component to the world's
/// `ComponentId` and returns the immutable [`ReplicationRegistry`]. Nothing registers after
/// `finish`: a new plugin, mod or hot-reloaded replicated type needs a new registry and a new
/// session. Each world has its own registry, built from the same registrations, so ids and
/// hashes match on every peer while `ComponentId`s may differ.
///
/// **Order.** Components sort by [`Replicated::NAME`] and classes by [`NetClassDesc::name`], in
/// byte order. `std::any::type_name` is never used, and `TypeId` only for lookups.
///
/// **Codecs.** A replicated component's own `NetCodec` must be derived: `register` compares the
/// derived plan with reflection (`euc_transport::check_net_plan`) and refuses a hand-written
/// codec, which has no plan. Hand-written codecs go on field types.
///
/// **The hashes** are the first 8 bytes, little-endian, of blake3 (`euc_asset_db::ContentHash`)
/// over a versioned encoding ([`SCHEMA_ENCODING`]), each with its own domain string. All integers
/// are little-endian at a fixed width, floats are hashed by their bits, and `field(x)` is a `u64`
/// length then the bytes:
///
/// ```text
/// schema_hash = ContentHash prefix_u64 of:
///   field(b"euc.replication.schema")   u16 version = 3   u32 component count
///   per component, in ComponentNetId order:
///     field(NAME)
///     u8  stream       Snapshot 0, Event 1
///     u8  condition    All 0, OwnerOnly 1, SkipOwner 2, TeamOnly 3
///     u32 priority.to_bits()
///     u16 max_hz       0 for none
///     field(profile)   empty for none
///     u32 MAX_BITS     u32 MAX_DELTA_BITS
///     u8  owner_exact                                                   (version 3)
///     u8  exact codec  1 when owner_exact and NetCodec::EXACT, then
///                      u32 MAX_EXACT_BITS, u32 MAX_EXACT_DELTA_BITS; else 0
///     u8  is_enum      u32 shape count (1 for a struct; enum variants in declaration order)
///     per shape: u32 field count, then per field:
///       u8 codec       Inner 0, IntRange 1, UintBits 2, FloatRange 3
///       Inner:         field(FieldInfo::type_name)
///       IntRange:      i128 min, i128 max, u32 bits
///       UintBits:      u32 bits
///       FloatRange:    u32 min.to_bits(), u32 max.to_bits(), u32 bits
///   u32 RPC count                                                       (version 2)
///   per RPC, in id order (NAME order):
///     field(NAME)
///     u8  direction    ToServer 0, ToClient 1, Multicast 2
///     u8  reliable     u16 max_per_second     u32 MAX_BITS
///     u8  has_plan     0 for a hand-written codec, then nothing more
///     u8  is_enum      u32 shape count, per shape: u32 field count, then per field the
///                      codec as above, except that Inner hashes no type name (an RPC need
///                      not reflect, so only `MAX_BITS` covers an inner field's type)
///
/// class_table_hash = ContentHash prefix_u64 of:
///   field(b"euc.replication.classes")  u16 version = 3   u32 class count
///   per class, in NetClass order:
///     field(name)
///     u32 relevancy_radius_m, base_priority, min_hz, max_hz, dormancy_after_s (each to_bits)
///     u8  always_relevant_to_owner
/// ```
///
/// Field and variant names are not hashed: renaming one does not change the wire.
/// **Nested codecs are a gap:** `TypeInfo` does not link a field to its type's `TypeInfo`, so a
/// nested type's own codec reaches the hash only through the outer `MAX_BITS` and the field's
/// spelled type name. A nested type's range change of the same width is not detected until the
/// encoding recurses under version 2. Any encoding change bumps [`SCHEMA_ENCODING`].
#[derive(Debug)]
pub struct ReplicationRegistry {
    /// The world `finish` bound the components in.
    world: WorldId,
    /// In net id order.
    components: Vec<RegisteredComponent>,
    /// Lookup only; never iterated for order.
    by_type: BTreeMap<TypeId, ComponentNetId>,
    /// Indexed by `ComponentId`.
    by_component: Vec<Option<ComponentNetId>>,
    /// In `NetClass` order, which is name order.
    classes: Vec<NetClassDesc>,
    /// In id order, which is name order.
    rpcs: Vec<RegisteredRpc>,
    /// Lookup only.
    rpc_by_type: BTreeMap<TypeId, u16>,
    schema_hash: u64,
    class_table_hash: u64,
}

impl ReplicationRegistry {
    pub fn builder() -> ReplicationRegistryBuilder {
        ReplicationRegistryBuilder::new()
    }

    /// The world this registry was finished in. Its `ComponentId`s are that world's, so
    /// replication refuses the registry with any other world (`ReplicationError::WrongWorld`).
    pub fn world_id(&self) -> WorldId {
        self.world
    }

    /// `WrongWorld` unless `world` is the one this registry was finished in.
    pub(crate) fn check_world(&self, world: &World) -> Result<(), ReplicationError> {
        if world.id() == self.world {
            Ok(())
        } else {
            Err(ReplicationError::WrongWorld)
        }
    }

    pub fn net_id<T: Replicated>(&self) -> Option<ComponentNetId> {
        self.by_type.get(&TypeId::of::<T>()).copied()
    }

    /// The net id of a component in the world this registry was finished in.
    pub fn net_id_of(&self, id: ComponentId) -> Option<ComponentNetId> {
        self.by_component.get(usize::from(id.0)).copied().flatten()
    }

    pub fn component(&self, id: ComponentNetId) -> Option<&RegisteredComponent> {
        self.components.get(usize::from(id.index()))
    }

    /// In net id order.
    pub fn components(&self) -> impl ExactSizeIterator<Item = &RegisteredComponent> + '_ {
        self.components.iter()
    }

    pub fn class(&self, name: &str) -> Option<NetClass> {
        let index = self
            .classes
            .binary_search_by(|c| c.name.as_str().cmp(name))
            .ok()?;
        Some(NetClass::new(u16::try_from(index).ok()?))
    }

    pub fn class_desc(&self, class: NetClass) -> Option<&NetClassDesc> {
        self.classes.get(usize::from(class.index()))
    }

    /// In `NetClass` order.
    pub fn classes(&self) -> impl ExactSizeIterator<Item = (NetClass, &NetClassDesc)> + '_ {
        // `finish` refuses more than `u16` can count, so the index always fits.
        self.classes
            .iter()
            .enumerate()
            .map(|(i, c)| (NetClass::new(i as u16), c))
    }

    /// The id of RPC `R`, when registered.
    pub fn rpc_id<R: Rpc>(&self) -> Option<u16> {
        self.rpc_by_type.get(&TypeId::of::<R>()).copied()
    }

    pub fn rpc(&self, id: u16) -> Option<&RegisteredRpc> {
        self.rpcs.get(usize::from(id))
    }

    /// In id order, which is `NAME` order.
    pub fn rpcs(&self) -> impl ExactSizeIterator<Item = &RegisteredRpc> + '_ {
        self.rpcs.iter()
    }

    pub fn schema_hash(&self) -> u64 {
        self.schema_hash
    }

    pub fn class_table_hash(&self) -> u64 {
        self.class_table_hash
    }

    /// Compares a peer's hashes with ours: [`ReplicationError::SchemaMismatch`] or
    /// [`ReplicationError::ClassTableMismatch`], each with both values.
    pub fn check_remote(
        &self,
        schema_hash: u64,
        class_table_hash: u64,
    ) -> Result<(), ReplicationError> {
        if schema_hash != self.schema_hash {
            return Err(ReplicationError::SchemaMismatch {
                local: self.schema_hash,
                remote: schema_hash,
            });
        }
        if class_table_hash != self.class_table_hash {
            return Err(ReplicationError::ClassTableMismatch {
                local: self.class_table_hash,
                remote: class_table_hash,
            });
        }
        Ok(())
    }

    /// The registry as JSON, which `net.repl.registry` returns (REPL-11): the encoding version,
    /// both hashes as `0x`-prefixed 16-digit hex strings, components in net id order, classes
    /// in `NetClass` order, and (since version 2) RPCs in id order, each with its `id`, `name`,
    /// `direction` (`to_server`, `to_client` or `multicast`), `reliable`, `max_per_second`,
    /// `max_bits` and, for a derived codec, its `plan` (`is_enum` and the codec of each field of
    /// each shape, as for components but without field names).
    pub fn export_schema(&self) -> Value {
        let components: Vec<Value> = self.components.iter().map(component_json).collect();
        let rpcs: Vec<Value> = self.rpcs.iter().map(rpc_json).collect();
        let classes: Vec<Value> = self
            .classes()
            .map(|(id, c)| {
                json!({
                    "net_class": id.index(),
                    "name": c.name,
                    "relevancy_radius_m": f64::from(c.relevancy_radius_m),
                    "base_priority": f64::from(c.base_priority),
                    "min_hz": f64::from(c.min_hz),
                    "max_hz": f64::from(c.max_hz),
                    "dormancy_after_s": f64::from(c.dormancy_after_s),
                    "always_relevant_to_owner": c.always_relevant_to_owner,
                })
            })
            .collect();
        json!({
            "encoding": SCHEMA_ENCODING,
            "schema_hash": format!("{:#018x}", self.schema_hash),
            "class_table_hash": format!("{:#018x}", self.class_table_hash),
            "components": components,
            "classes": classes,
            "rpcs": rpcs,
        })
    }
}

/// Keeps the world's registration of `T` when it has one; otherwise registers `T` under its
/// [`Replicated::NAME`], which is unique per registry where the reflected name is not (a world
/// refuses one name for two types, ECS-11).
///
/// `NAME` is the reflected path, the name `World::register_reflect` uses, so the two can run in
/// either order and give one id and one name (ECS-22).
fn bind<T: Replicated>(world: &mut World) -> ComponentId {
    world
        .component_id_of::<T>()
        .unwrap_or_else(|| world.register_component::<T>(T::NAME, false))
}

/// `World::get` only: a replicated component may be immutable, and `get_mut` on one fails to
/// build.
fn encode<T: Replicated, const X: bool>(
    world: &World,
    entity: Entity,
    w: &mut BitWriter<'_>,
) -> Result<bool, ReplicationError> {
    match world.get::<T>(entity) {
        Some(value) => {
            enc::<T, X>(value, w)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn decode_insert<T: Replicated, const X: bool>(
    world: &mut World,
    entity: Entity,
    r: &mut BitReader<'_>,
) -> Result<(), ReplicationError> {
    let value = dec::<T, X>(r)?;
    world.insert(entity, value)?;
    Ok(())
}

fn remove<T: Replicated>(world: &mut World, entity: Entity) -> Result<bool, ReplicationError> {
    if world.get::<T>(entity).is_none() {
        return Ok(false);
    }
    world.remove::<T>(entity)?;
    Ok(true)
}

fn skip<T: Replicated>(r: &mut BitReader<'_>) -> Result<(), ReplicationError> {
    T::decode(r)?;
    Ok(())
}

/// `value`'s encoding, exact when `X` (REPL-25).
#[inline]
fn enc<T: NetCodec, const X: bool>(
    value: &T,
    w: &mut BitWriter<'_>,
) -> Result<(), euc_transport::BitError> {
    if X {
        value.encode_exact(w)
    } else {
        value.encode(w)
    }
}

/// A value read from its encoding, exact when `X` (REPL-25).
#[inline]
fn dec<T: NetCodec, const X: bool>(r: &mut BitReader<'_>) -> Result<T, euc_transport::BitError> {
    if X {
        T::decode_exact(r)
    } else {
        T::decode(r)
    }
}

/// The most bits of `T`'s encoding, exact when `X`.
const fn max_bits_of<T: NetCodec, const X: bool>() -> u32 {
    if X {
        T::MAX_EXACT_BITS
    } else {
        T::MAX_BITS
    }
}

/// The bytes `value` encodes to, into `scratch`, which is resized to fit.
fn encode_into<T: Replicated, const X: bool>(
    value: &T,
    scratch: &mut Vec<u8>,
    at: usize,
) -> Result<usize, ReplicationError> {
    let len = (max_bits_of::<T, X>() as usize).div_ceil(8) + 1;
    if scratch.len() < at + len {
        scratch.resize(at + len, 0);
    }
    let buf = &mut scratch[at..at + len];
    buf.fill(0);
    let mut w = BitWriter::new(buf);
    enc::<T, X>(value, &mut w)?;
    Ok(w.finish())
}

fn apply<T: Replicated, const X: bool>(
    world: &mut World,
    entity: Entity,
    r: &mut BitReader<'_>,
    scratch: &mut Vec<u8>,
) -> Result<bool, ReplicationError> {
    let value = dec::<T, X>(r)?;
    if let Some(held) = world.get::<T>(entity) {
        let len = (max_bits_of::<T, X>() as usize).div_ceil(8) + 1;
        let new = encode_into::<T, X>(&value, scratch, 0)?;
        let old = encode_into::<T, X>(held, scratch, len)?;
        if new == old && scratch[..new] == scratch[len..len + old] {
            return Ok(false);
        }
    }
    world.insert(entity, value)?;
    Ok(true)
}

fn delta_encode<T: Replicated, const X: bool>(
    base: &[u8],
    target: &[u8],
    w: &mut BitWriter<'_>,
) -> Result<(), ReplicationError> {
    // The exact codec (REPL-25) goes to one owner per entity, and writes by value.
    if X {
        let base = T::decode_exact(&mut BitReader::new(base))?;
        let target = T::decode_exact(&mut BitReader::new(target))?;
        target.encode_delta_exact(&base, w)?;
        return Ok(());
    }
    // TRAN-22: a type whose fields are fixed-width words writes its delta from the two
    // encodings, with no decode and no float work. The branch is a constant per component.
    if T::DELTA_BITS {
        #[cfg(feature = "test-faults")]
        if value_deltas::forced() {
            return delta_encode_value::<T>(base, target, w);
        }
        T::encode_delta_bits(&mut BitReader::new(base), &mut BitReader::new(target), w)?;
        return Ok(());
    }
    delta_encode_value::<T>(base, target, w)
}

/// The delta by value: decode both encodings, then `NetCodec::encode_delta`. What every
/// component used before TRAN-22, and what one without a bitwise delta still uses.
fn delta_encode_value<T: Replicated>(
    base: &[u8],
    target: &[u8],
    w: &mut BitWriter<'_>,
) -> Result<(), ReplicationError> {
    let base = T::decode(&mut BitReader::new(base))?;
    let target = T::decode(&mut BitReader::new(target))?;
    target.encode_delta(&base, w)?;
    Ok(())
}

/// A test-only switch (TRAN-22): makes every component write its deltas by value on this
/// thread, so a test can compare a whole send against the bitwise path's.
#[cfg(feature = "test-faults")]
pub mod value_deltas {
    use std::cell::Cell;

    thread_local! {
        static FORCED: Cell<bool> = const { Cell::new(false) };
    }

    /// Turns the value path on or off for this thread.
    pub fn force(on: bool) {
        FORCED.with(|f| f.set(on));
    }

    pub(crate) fn forced() -> bool {
        FORCED.with(Cell::get)
    }
}

fn delta_decode<T: Replicated, const X: bool>(
    base: &[u8],
    r: &mut BitReader<'_>,
    arena: &mut Vec<u8>,
) -> Result<u32, ReplicationError> {
    let base = dec::<T, X>(&mut BitReader::new(base))?;
    let value = if X {
        T::decode_delta_exact(&base, r)?
    } else {
        T::decode_delta(&base, r)?
    };
    append_encoding::<T, X>(&value, arena)
}

fn read_value<T: Replicated, const X: bool>(
    r: &mut BitReader<'_>,
    arena: &mut Vec<u8>,
) -> Result<u32, ReplicationError> {
    let value = dec::<T, X>(r)?;
    append_encoding::<T, X>(&value, arena)
}

fn decode_with<T: Replicated, const X: bool>(
    r: &mut BitReader<'_>,
    f: &mut dyn FnMut(&dyn std::any::Any),
) -> Result<(), ReplicationError> {
    let value = dec::<T, X>(r)?;
    f(&value);
    Ok(())
}

fn has<T: Replicated>(world: &World, entity: Entity) -> bool {
    world.get::<T>(entity).is_some()
}

fn notify<T: Replicated>(world: &mut World, entity: Entity, net: crate::NetEntity, tick: u64) {
    world.send_event(crate::NetReplicated::<T>::new(entity, net, tick));
}

fn map_refs<T: NetCodec + EntityRefs>(
    r: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    f: &mut dyn FnMut(&mut u32),
) -> Result<u32, ReplicationError> {
    let mut value = T::decode(r)?;
    value.map_entity_refs(f);
    append_encoding::<T, false>(&value, out)
}

/// The first field under `info` that is a `NetEntity`, as `at.field.field` (REPL-38's second
/// check, behind `EntityRefs` having no defaults). It reads reflection, so it is blind where
/// reflection describes nothing: inside `Option` and arrays (reflected as leaves) and `Opaque`
/// types. `seen` holds the types on the current path, so a recursive type is read once.
fn entity_ref_field(
    info: &'static TypeInfo,
    at: &str,
    seen: &mut Vec<&'static str>,
) -> Option<String> {
    let entity = NetEntity::type_info().path;
    if seen.contains(&info.path) || seen.len() >= 16 {
        return None;
    }
    seen.push(info.path);
    let variants: Vec<(Option<&str>, &'static [FieldInfo])> = if info.kind == TypeKind::Enum {
        info.variants
            .iter()
            .map(|v| (Some(v.name), v.fields))
            .collect()
    } else {
        vec![(None, info.fields)]
    };
    let mut found = None;
    'all: for (variant, fields) in variants {
        for field in fields {
            let mut path = at.to_string();
            if let Some(v) = variant {
                path = if path.is_empty() {
                    v.to_string()
                } else {
                    format!("{path}::{v}")
                };
            }
            path = if path.is_empty() {
                field.name.to_string()
            } else {
                format!("{path}.{}", field.name)
            };
            let Some(nested) = field.field_type() else {
                continue;
            };
            if nested.path == entity {
                found = Some(path);
                break 'all;
            }
            if let Some(hit) = entity_ref_field(nested, &path, seen) {
                found = Some(hit);
                break 'all;
            }
        }
    }
    seen.pop();
    found
}

fn append_encoding<T: NetCodec, const X: bool>(
    value: &T,
    arena: &mut Vec<u8>,
) -> Result<u32, ReplicationError> {
    let at = arena.len();
    let len = (max_bits_of::<T, X>() as usize).div_ceil(8) + 1;
    arena.resize(at + len, 0);
    let mut w = BitWriter::new(&mut arena[at..at + len]);
    let written = enc::<T, X>(value, &mut w);
    let bits = w.bits_written();
    let used = w.finish();
    if let Err(error) = written {
        arena.truncate(at);
        return Err(error.into());
    }
    arena.truncate(at + used);
    Ok(u32::try_from(bits).unwrap_or(u32::MAX))
}

/// The first field of `desc` that differs from `parsed`, in the order stream, condition,
/// priority (by bits), max_hz, profile, owner_exact. The destructure is exhaustive on purpose: a field added
/// to `ReplicatedDesc` fails to build here until it is compared, and then hashed.
fn desc_mismatch(desc: ReplicatedDesc, parsed: ReplicatedDesc) -> Option<&'static str> {
    let ReplicatedDesc {
        stream,
        condition,
        priority,
        max_hz,
        profile,
        owner_exact,
    } = desc;
    if stream != parsed.stream {
        Some("stream")
    } else if condition != parsed.condition {
        Some("condition")
    } else if priority.to_bits() != parsed.priority.to_bits() {
        Some("priority")
    } else if max_hz != parsed.max_hz {
        Some("max_hz")
    } else if profile != parsed.profile {
        Some("profile")
    } else if owner_exact != parsed.owner_exact {
        Some("owner_exact")
    } else {
        None
    }
}

fn is_class_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() <= MAX_CLASS_NAME
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

fn bad_class(class: NetClassDesc, reason: &'static str) -> RegistryError {
    RegistryError::BadClass {
        name: class.name,
        reason,
    }
}

/// Fixed-width little-endian writes into a [`ContentHasher`].
struct Enc(ContentHasher);

impl Enc {
    fn new(domain: &[u8], count: usize) -> Self {
        let mut enc = Self(ContentHash::hasher());
        enc.field(domain);
        enc.u16(SCHEMA_ENCODING);
        enc.count(count);
        enc
    }

    fn u8(&mut self, v: u8) {
        self.0.update(&[v]);
    }

    fn u16(&mut self, v: u16) {
        self.0.update(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.0.update(&v.to_le_bytes());
    }

    fn i128(&mut self, v: i128) {
        self.0.update(&v.to_le_bytes());
    }

    /// Counts are at most 65,536 components or classes, or a type's fields and variants.
    fn count(&mut self, n: usize) {
        self.u32(u32::try_from(n).unwrap_or(u32::MAX));
    }

    fn field(&mut self, bytes: &[u8]) {
        self.0.field(bytes);
    }

    fn finish(&self) -> u64 {
        self.0.finish().prefix_u64()
    }
}

fn stream_code(stream: StreamKind) -> u8 {
    match stream {
        StreamKind::Snapshot => 0,
        StreamKind::Event => 1,
    }
}

fn condition_code(condition: ReplicationCondition) -> u8 {
    match condition {
        ReplicationCondition::All => 0,
        ReplicationCondition::OwnerOnly => 1,
        ReplicationCondition::SkipOwner => 2,
        ReplicationCondition::TeamOnly => 3,
        // `register` refuses custom conditions, so none is ever hashed.
        ReplicationCondition::Custom(_) => u8::MAX,
    }
}

fn stream_text(stream: StreamKind) -> &'static str {
    match stream {
        StreamKind::Snapshot => "snapshot",
        StreamKind::Event => "event",
    }
}

fn condition_text(condition: ReplicationCondition) -> &'static str {
    match condition {
        ReplicationCondition::All => "All",
        ReplicationCondition::OwnerOnly => "OwnerOnly",
        ReplicationCondition::SkipOwner => "SkipOwner",
        ReplicationCondition::TeamOnly => "TeamOnly",
        ReplicationCondition::Custom(_) => "Custom",
    }
}

/// Each shape's `FieldInfo`s: one shape for a struct, one per variant for an enum, matching
/// `net_plan`.
fn shapes(info: &'static TypeInfo) -> Vec<&'static [FieldInfo]> {
    if info.kind == TypeKind::Enum {
        info.variants.iter().map(|v| v.fields).collect()
    } else {
        vec![info.fields]
    }
}

fn direction_code(direction: RpcDirection) -> u8 {
    match direction {
        RpcDirection::ToServer => 0,
        RpcDirection::ToClient => 1,
        RpcDirection::Multicast => 2,
    }
}

fn direction_text(direction: RpcDirection) -> &'static str {
    match direction {
        RpcDirection::ToServer => "to_server",
        RpcDirection::ToClient => "to_client",
        RpcDirection::Multicast => "multicast",
    }
}

/// A field codec's parameters, after its code; `Inner` hashes `inner` when given.
fn hash_codec(enc: &mut Enc, codec: FieldCodec, inner: Option<&str>) {
    match codec {
        FieldCodec::Inner => {
            enc.u8(0);
            if let Some(name) = inner {
                enc.field(name.as_bytes());
            }
        }
        FieldCodec::IntRange { min, max, bits } => {
            enc.u8(1);
            enc.i128(min);
            enc.i128(max);
            enc.u32(bits);
        }
        FieldCodec::UintBits { bits } => {
            enc.u8(2);
            enc.u32(bits);
        }
        FieldCodec::FloatRange { min, max, bits } => {
            enc.u8(3);
            enc.u32(min.to_bits());
            enc.u32(max.to_bits());
            enc.u32(bits);
        }
    }
}

fn schema_hash(components: &[RegisteredComponent], rpcs: &[RegisteredRpc]) -> u64 {
    let mut enc = Enc::new(SCHEMA_DOMAIN, components.len());
    for c in components {
        let ReplicatedDesc {
            stream,
            condition,
            priority,
            max_hz,
            profile,
            owner_exact,
        } = c.desc;
        enc.field(c.name.as_bytes());
        enc.u8(stream_code(stream));
        enc.u8(condition_code(condition));
        enc.u32(priority.to_bits());
        enc.u16(max_hz.unwrap_or(0));
        enc.field(profile.unwrap_or("").as_bytes());
        enc.u32(c.max_bits);
        enc.u32(c.max_delta_bits);
        // Version 3 (REPL-25): the key, and the exact codec's sizes when it has one.
        enc.u8(u8::from(owner_exact));
        match c.exact {
            Some(x) => {
                enc.u8(1);
                enc.u32(x.max_bits);
                enc.u32(x.max_delta_bits);
            }
            None => enc.u8(0),
        }
        enc.u8(u8::from(c.plan.is_enum));
        enc.count(c.plan.variants.len());
        for (codecs, fields) in c.plan.variants.iter().zip(shapes(c.type_info)) {
            enc.count(codecs.len());
            for (codec, field) in codecs.iter().zip(fields) {
                hash_codec(&mut enc, *codec, Some(field.type_name));
            }
        }
    }
    enc.count(rpcs.len());
    for r in rpcs {
        enc.field(r.name.as_bytes());
        enc.u8(direction_code(r.direction));
        enc.u8(u8::from(r.reliable));
        enc.u16(r.max_per_second);
        enc.u32(r.max_bits);
        enc.u8(u8::from(r.plan.is_some()));
        if let Some(plan) = r.plan {
            enc.u8(u8::from(plan.is_enum));
            enc.count(plan.variants.len());
            for codecs in plan.variants {
                enc.count(codecs.len());
                for codec in *codecs {
                    hash_codec(&mut enc, *codec, None);
                }
            }
        }
    }
    enc.finish()
}

fn class_table_hash(classes: &[NetClassDesc]) -> u64 {
    let mut enc = Enc::new(CLASSES_DOMAIN, classes.len());
    for c in classes {
        enc.field(c.name.as_bytes());
        enc.u32(c.relevancy_radius_m.to_bits());
        enc.u32(c.base_priority.to_bits());
        enc.u32(c.min_hz.to_bits());
        enc.u32(c.max_hz.to_bits());
        enc.u32(c.dormancy_after_s.to_bits());
        enc.u8(u8::from(c.always_relevant_to_owner));
    }
    enc.finish()
}

/// A number when it fits `i64` or `u64`, decimal text otherwise (the reflection spec's rule).
fn int_json(v: i128) -> Value {
    if let Ok(v) = i64::try_from(v) {
        Value::from(v)
    } else if let Ok(v) = u64::try_from(v) {
        Value::from(v)
    } else {
        Value::from(v.to_string())
    }
}

fn fields_json(codecs: &[FieldCodec], fields: &[FieldInfo]) -> Vec<Value> {
    codecs
        .iter()
        .zip(fields)
        .map(|(codec, field)| {
            let mut entry = json!({ "name": field.name, "type": field.type_name });
            let extra = codec_json(*codec);
            if let (Some(entry), Value::Object(extra)) = (entry.as_object_mut(), extra) {
                entry.extend(extra);
            }
            entry
        })
        .collect()
}

fn codec_json(codec: FieldCodec) -> Value {
    match codec {
        FieldCodec::Inner => json!({ "codec": "inner" }),
        FieldCodec::IntRange { min, max, bits } => json!({
            "codec": "int_range", "min": int_json(min), "max": int_json(max), "bits": bits,
        }),
        FieldCodec::UintBits { bits } => json!({ "codec": "uint_bits", "bits": bits }),
        FieldCodec::FloatRange { min, max, bits } => json!({
            "codec": "float_range",
            "min": f64::from(min),
            "max": f64::from(max),
            "bits": bits,
        }),
    }
}

fn rpc_json(r: &RegisteredRpc) -> Value {
    let plan = r.plan.map(|plan| {
        let shapes: Vec<Value> = plan
            .variants
            .iter()
            .map(|codecs| Value::from(codecs.iter().map(|c| codec_json(*c)).collect::<Vec<_>>()))
            .collect();
        json!({ "is_enum": plan.is_enum, "shapes": shapes })
    });
    json!({
        "id": r.id,
        "name": r.name,
        "direction": direction_text(r.direction),
        "reliable": r.reliable,
        "max_per_second": r.max_per_second,
        "max_bits": r.max_bits,
        "plan": plan,
    })
}

fn component_json(c: &RegisteredComponent) -> Value {
    let mut entry = json!({
        "net_id": c.net_id.index(),
        "name": c.name,
        "type": c.type_info.name,
        "stream": stream_text(c.desc.stream),
        "condition": condition_text(c.desc.condition),
        "priority": f64::from(c.desc.priority),
        "max_hz": c.desc.max_hz,
        "profile": c.desc.profile,
        "max_bits": c.max_bits,
        "max_delta_bits": c.max_delta_bits,
        "owner_exact": c.desc.owner_exact,
        "max_exact_bits": c.exact.map(|x| x.max_bits),
        "max_exact_delta_bits": c.exact.map(|x| x.max_delta_bits),
    });
    let shapes = shapes(c.type_info);
    let (key, shape) = if c.plan.is_enum {
        let variants: Vec<Value> = c
            .plan
            .variants
            .iter()
            .zip(c.type_info.variants)
            .zip(shapes)
            .map(|((codecs, variant), fields)| {
                json!({ "name": variant.name, "fields": fields_json(codecs, fields) })
            })
            .collect();
        ("variants", Value::from(variants))
    } else {
        let fields = c
            .plan
            .variants
            .first()
            .zip(shapes.first())
            .map(|(codecs, fields)| fields_json(codecs, fields))
            .unwrap_or_default();
        ("fields", Value::from(fields))
    };
    if let Some(entry) = entry.as_object_mut() {
        entry.insert(key.to_string(), shape);
    }
    entry
}

#[cfg(test)]
mod tests;
