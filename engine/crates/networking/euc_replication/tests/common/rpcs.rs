//! The RPCs the RPC tests send (REPL-05), and a builder that holds them beside the common
//! components.

use euc_ecs::World;
use euc_replication::{rpc, NetEntity, ReplicationRegistryBuilder, Rpc, RpcRejectReason};
use euc_transport::{BitError, BitReader, BitWriter, ConnectionId, NetCodec};

/// A numbered message, reliable, 60 a second.
#[rpc(to_server, reliable, max_per_second = 60)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Chat {
    pub seq: u16,
}

/// Unreliable, 60 a second, with a range the codec checks on decode.
#[rpc(to_server, unreliable, max_per_second = 60)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Aim {
    #[net(range = -90..=90)]
    pub pitch: i16,
}

/// Four a second; the validator refuses slot 3.
#[rpc(to_server, reliable, max_per_second = 4)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Reload {
    #[net(range = 0..=3)]
    pub slot: u8,
}

/// The function form: `Spray { count }`.
#[rpc(to_server, reliable, max_per_second = 60)]
pub fn spray(count: u16) -> u16 {
    count
}

#[rpc(to_client, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Hint {
    pub id: u16,
}

#[rpc(to_client, unreliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Ping {
    pub n: u32,
}

#[rpc(multicast, reliable)]
#[derive(NetCodec, Clone, Debug, PartialEq)]
pub struct Wave {
    pub id: u8,
}

// The hand-written RPCs below hold no entity reference (REPL-38).
euc_transport::no_entity_refs!(Words, Upload, Download);

/// A payload of `count` zero words, with a hand-written codec: its size is chosen at run time.
#[derive(Clone, Debug, PartialEq)]
pub struct Words(pub u16);

impl NetCodec for Words {
    const MAX_BITS: u32 = 16 + 64 * u16::MAX as u32;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        w.write_bits(u64::from(self.0), 16)?;
        for _ in 0..self.0 {
            w.write_bits(0, 64)?;
        }
        Ok(())
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        let n = r.read_bits(16)? as u16;
        for _ in 0..n {
            if r.read_bits(64)? != 0 {
                return Err(BitError::OutOfRange);
            }
        }
        Ok(Self(n))
    }
}

/// `Words` to the server, hand-written.
#[derive(Clone, Debug, PartialEq)]
pub struct Upload(pub Words);

impl NetCodec for Upload {
    const MAX_BITS: u32 = Words::MAX_BITS;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        self.0.encode(w)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Words::decode(r).map(Self)
    }
}

impl Rpc for Upload {
    const NAME: &'static str = "rpc::Upload";
    const DIRECTION: euc_replication::RpcDirection = euc_replication::RpcDirection::ToServer;
    const RELIABLE: bool = true;
    const MAX_PER_SECOND: u16 = 60;
}

/// `Words` to a client, hand-written.
#[derive(Clone, Debug, PartialEq)]
pub struct Download(pub Words);

impl NetCodec for Download {
    const MAX_BITS: u32 = Words::MAX_BITS;
    fn encode(&self, w: &mut BitWriter<'_>) -> Result<(), BitError> {
        self.0.encode(w)
    }
    fn decode(r: &mut BitReader<'_>) -> Result<Self, BitError> {
        Words::decode(r).map(Self)
    }
}

impl Rpc for Download {
    const NAME: &'static str = "rpc::Download";
    const DIRECTION: euc_replication::RpcDirection = euc_replication::RpcDirection::ToClient;
    const RELIABLE: bool = true;
    const MAX_PER_SECOND: u16 = 0;
}

pub fn reload_validator(_: ConnectionId, r: &Reload, _: &World) -> Result<(), RpcRejectReason> {
    if r.slot == 3 {
        Err(RpcRejectReason::Invalid("slot 3 is empty"))
    } else {
        Ok(())
    }
}

/// The common components and classes, and these RPCs.
pub fn rpc_builder() -> ReplicationRegistryBuilder {
    let mut b = super::builder();
    let ok = |_: ConnectionId, _: &Chat, _: &World| Ok(());
    b.register_rpc_validated(ok).unwrap();
    b.register_rpc_validated(|_, _: &Aim, _: &World| Ok(()))
        .unwrap();
    b.register_rpc_validated(reload_validator).unwrap();
    b.register_rpc_validated(|_, _: &Spray, _: &World| Ok(()))
        .unwrap();
    b.register_rpc_validated(|_, _: &Upload, _: &World| Ok(()))
        .unwrap();
    b.register_rpc::<Hint>().unwrap();
    b.register_rpc::<Ping>().unwrap();
    b.register_rpc::<Wave>().unwrap();
    b.register_rpc::<Download>().unwrap();
    b
}

/// An `Rpc` message written by hand: kind 8, tick, id, an optional entity, then `payload`.
pub fn rpc_message(
    tick: u64,
    id: u16,
    about: Option<NetEntity>,
    payload: impl FnOnce(&mut BitWriter<'_>),
) -> Vec<u8> {
    super::message(|w| {
        w.write_bits(8, 8).unwrap();
        w.write_bits(tick, 64).unwrap();
        w.write_bits(u64::from(id), 16).unwrap();
        if let Some(n) = about {
            w.write_bits(u64::from(n.to_bits()), 32).unwrap();
        }
        payload(w);
    })
}
