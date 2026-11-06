//! The protobuf wire types, generated from `proto/online/*.proto` by `cargo run -p xtask --
//! proto` and checked in. For `euc_online_svc` and tests: games use the crate's own types,
//! which convert to and from these.

#[allow(clippy::all, missing_docs)]
#[rustfmt::skip]
mod online;

pub use online::*;

// Hand-written `Debug` for the messages xtask proto generates without one (its `REDACTED`
// list, ONLN-02): tokens, keys, names, platform accounts, profile bytes and the telemetry id
// never print, so a log of a request or reply cannot leak them.

use std::fmt;

/// `len` bytes, never their content.
struct Len(usize);

impl fmt::Debug for Len {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0)
    }
}

/// Whether a value is set, never the value.
struct Set(bool);

impl fmt::Debug for Set {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0 { "<set>" } else { "<unset>" })
    }
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("platform", &self.platform)
            .field("token", &Len(self.token.len()))
            .finish()
    }
}

impl fmt::Debug for LoginResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginResponse")
            .field("profile", &self.profile)
            .field("auth_token", &Len(self.auth_token.len()))
            .field("telemetry_id", &Set(self.telemetry_id != 0))
            .field("residency_region", &Set(!self.residency_region.is_empty()))
            .finish()
    }
}

impl fmt::Debug for PlatformLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlatformLink")
            .field("platform", &self.platform)
            .field("platform_account", &Len(self.platform_account.len()))
            .finish()
    }
}

impl fmt::Debug for PlayerProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerProfile")
            .field("account", &Len(self.account.len()))
            .field("name", &Len(self.name.len()))
            .field("platforms", &self.platforms)
            .field("ratings", &self.ratings)
            .field("sanctions", &self.sanctions)
            .finish()
    }
}

impl fmt::Debug for ProfileBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileBytes")
            .field("data", &Len(self.data.len()))
            .field("revision", &self.revision)
            .field("stamp_ms", &self.stamp_ms)
            .finish()
    }
}

impl fmt::Debug for PutProfileBytesRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PutProfileBytesRequest")
            .field("data", &Len(self.data.len()))
            .field("expected_revision", &self.expected_revision)
            .finish()
    }
}

impl fmt::Debug for AccountExport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountExport")
            .field("profile", &self.profile)
            .field("profile_bytes", &self.profile_bytes)
            .field("telemetry_id", &Set(self.telemetry_id != 0))
            .field("social", &self.social)
            .field("residency_region", &Set(!self.residency_region.is_empty()))
            .field("session", &self.session)
            .finish()
    }
}

impl fmt::Debug for SessionRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionRecord")
            .field("mode", &self.mode)
            .field("players", &self.players.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ConnectToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectToken")
            .field("protocol_id", &self.protocol_id)
            .field("created", &self.created)
            .field("expires", &self.expires)
            .field("server_addrs", &self.server_addrs)
            .field("timeout_s", &self.timeout_s)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for PartyMember {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyMember")
            .field("account", &Len(self.account.len()))
            .field("name", &Len(self.name.len()))
            .field("joined_at_s", &self.joined_at_s)
            .finish()
    }
}

impl fmt::Debug for PartyInvite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PartyInvite")
            .field("party", &Len(self.party.len()))
            .field("inviter", &Len(self.inviter.len()))
            .field("inviter_name", &Len(self.inviter_name.len()))
            .field("expires_at_s", &self.expires_at_s)
            .finish()
    }
}

// Presence, block lists and the social export print nothing but counts (ONLN-03).

impl fmt::Debug for Presence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Presence").finish_non_exhaustive()
    }
}

impl fmt::Debug for AccountPresence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountPresence")
            .field("account", &Len(self.account.len()))
            .field("presence", &Set(self.presence.is_some()))
            .finish()
    }
}

impl fmt::Debug for BlockedAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockedAccount").finish_non_exhaustive()
    }
}

impl fmt::Debug for SocialExport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SocialExport")
            .field("blocked", &self.blocked.len())
            .field("party", &Set(self.party.is_some()))
            .field("presence", &Set(self.presence.is_some()))
            .field("invites_sent", &self.invites_sent.len())
            .field("invites_received", &self.invites_received.len())
            .finish()
    }
}
