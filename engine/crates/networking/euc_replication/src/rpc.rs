//! The `Rpc` trait `#[rpc(..)]` implements.

use euc_replication_attrs::Direction;
use euc_transport::NetCodec;

/// Which way an RPC goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpcDirection {
    ToServer,
    ToClient,
    /// To every client for which the entity it is about is relevant.
    Multicast,
}

/// A typed message, from `#[rpc(..)]` on a struct or enum. Its codec is its `NetCodec`.
/// Sending, validating and rate limits arrive with REPL-05.
pub trait Rpc: NetCodec + Send + Sync + 'static {
    /// `module_path!()` and the type's name, such as `my_game::weapons::RequestReload`.
    const NAME: &'static str;
    const DIRECTION: RpcDirection;
    const RELIABLE: bool;
    /// Enforced per connection on receipt. 0: no receive limit (to_client and multicast only).
    const MAX_PER_SECOND: u16;
}

impl From<Direction> for RpcDirection {
    fn from(v: Direction) -> Self {
        match v {
            Direction::ToServer => Self::ToServer,
            Direction::ToClient => Self::ToClient,
            Direction::Multicast => Self::Multicast,
        }
    }
}

impl From<RpcDirection> for Direction {
    fn from(v: RpcDirection) -> Self {
        match v {
            RpcDirection::ToServer => Self::ToServer,
            RpcDirection::ToClient => Self::ToClient,
            RpcDirection::Multicast => Self::Multicast,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_direction_maps_to_the_variant_of_the_same_name() {
        for (attr, ours) in [
            (Direction::ToServer, RpcDirection::ToServer),
            (Direction::ToClient, RpcDirection::ToClient),
            (Direction::Multicast, RpcDirection::Multicast),
        ] {
            assert_eq!(RpcDirection::from(attr), ours);
            assert_eq!(Direction::from(ours), attr);
            assert_eq!(format!("{attr:?}"), format!("{ours:?}"));
        }
    }
}
