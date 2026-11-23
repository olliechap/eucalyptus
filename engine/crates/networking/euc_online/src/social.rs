//! The rules for parties, invites, presence and block lists (ONLN-03), as plain data with no
//! IO, no clock and no randomness: the caller passes the time and fresh ids. The service
//! (`euc_online_svc`) keeps one [`Social`] under its store's lock and [`crate::FakeOnline`]
//! keeps one too, so the fake and the service follow the same rules by construction, and the
//! contract suite checks the wire around them. Rulings: reviews/onln03-expansion-review.md.
//!
//! - **Parties.** An account is in at most one. Only the leader invites and kicks. When the
//!   leader leaves, is deleted or is reaped, the earliest remaining member by join sequence
//!   leads; the last member leaving ends the party and its invites. A member with no call for
//!   [`PARTY_IDLE_S`] is removed. [`PartyView::revision`] counts changes of members or leader.
//! - **Invites.** One per inviter and invitee pair, live [`INVITE_LIFE_S`]. Each is recorded on
//!   the party's side whether or not it is delivered: a block, an unknown id or a decline's
//!   quiet skips only the invitee's side, so the inviter sees the same reply, slots, export and
//!   rate-limit charge in every case. Accept re-checks every rule with one answer.
//! - **Blocks.** "A block between A and B" ([`Social::blocked_between`]) means either has
//!   blocked the other. It stops invites and joins both ways. It never removes anyone from a
//!   party, and a later block never changes the other side's view: a list only filters by the
//!   caller's own blocks. Entries naming a deleted account stay, and no reverse index exists.
//! - **Presence.** Only what the client set, live [`PRESENCE_TTL_S`]. It is shown only to the
//!   members of the same party (a block does not hide it while they share one). Every other
//!   case reads as the one [`Presence::OFFLINE`].
//! - **Expiry.** Reads treat an expired invite, presence or idle member as absent whatever the
//!   sweep has done; [`Social::sweep`] deletes them.

use std::collections::BTreeMap;

use crate::{AccountId, Budget, ModeId, Party, PartyId, PartyInvite, PartyMember};

/// How long an invite lives.
pub const INVITE_LIFE_S: u64 = 300;
/// The most invites one account holds; a new one past it drops the oldest.
pub const MAX_PENDING_INVITES: usize = 32;
/// The most live invites one party has out at once, delivered or not.
pub const MAX_PARTY_INVITES: usize = 16;
/// The invites an account may send at once before the bucket runs dry.
pub const INVITE_BURST: u32 = 10;
/// The bucket gains one invite every this many seconds, up to [`INVITE_BURST`].
pub const INVITE_REFILL_S: u64 = 6;
/// The reads (`GetParty`, `ListInvites`, `GetPresence`, `ListBlocked`, `GetSession` and
/// `ListRegions`) an account may make at once before its read bucket runs dry (ONLN-16). A
/// constant, not a setting: it must sit above the SDK's own poll cadence (the party every 2 s,
/// invites every 5 s, presence every 10 s: 0.8 reads a second against a refill of 1), and a
/// test in `euc_online_svc` holds it there.
pub const READ_BURST: u32 = 30;
/// The read bucket gains one read every this many seconds, up to [`READ_BURST`]: a steady
/// read a second.
pub const READ_REFILL_S: u64 = 1;
/// The writes (every authenticated call that changes state: profile bytes, deletion, party,
/// presence, block and session calls) an account may make at once before its write bucket runs
/// dry (ONLN-17). A constant, as [`READ_BURST`] is: the SDK's only steady write is its presence
/// refresh every 30 s, far under the refill, and a test in `euc_online_svc` holds it there.
pub const WRITE_BURST: u32 = 20;
/// The write bucket gains one write every this many seconds, up to [`WRITE_BURST`].
pub const WRITE_REFILL_S: u64 = 2;
/// The `ExportAccount` calls an account may make at once: an export copies the whole account,
/// so it has its own small bucket (ONLN-17).
pub const EXPORT_BURST: u32 = 2;
/// The export bucket gains one export every this many seconds, up to [`EXPORT_BURST`]: an
/// export an hour.
pub const EXPORT_REFILL_S: u64 = 3600;
/// The most accounts one block list holds.
pub const MAX_BLOCKED: usize = 1000;
/// How long a presence lasts unless it is set again.
pub const PRESENCE_TTL_S: u64 = 60;
/// The most accounts one presence query asks about.
pub const MAX_PRESENCE_QUERY: usize = 64;
/// A member with no `Parties` or `Social` call for this long is removed from the party.
pub const PARTY_IDLE_S: u64 = 120;
/// `online.party_cap`'s default.
pub const DEFAULT_PARTY_CAP: u32 = 4;
/// `online.party_cap`'s range.
pub const PARTY_CAP_RANGE: std::ops::RangeInclusive<u32> = 1..=16;

/// The `InvalidArgument` message for an id that is not 16 bytes.
pub const BAD_ID: &str = "an id is not 16 bytes";
/// The `InvalidArgument` message for a presence with no state, `UNSPECIFIED` or one not known.
pub const BAD_PRESENCE: &str = "unknown presence state";

/// Where a player says they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PresenceState {
    #[default]
    Offline,
    Online,
    InMatch,
}

/// What a player shows their party: the state, whether their party takes joins, and a mode.
/// No free text. `Debug` prints nothing but the type's name.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Presence {
    pub state: PresenceState,
    pub joinable: bool,
    pub mode: Option<ModeId>,
}

impl std::fmt::Debug for Presence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presence").finish_non_exhaustive()
    }
}

impl Presence {
    /// The one reply for every presence that is not shown, whatever was stored.
    pub const OFFLINE: Presence = Presence {
        state: PresenceState::Offline,
        joinable: false,
        mode: None,
    };

    /// This presence as a reply: any offline presence is [`Presence::OFFLINE`].
    pub fn shown(self) -> Presence {
        if self.state == PresenceState::Offline {
            Presence::OFFLINE
        } else {
            self
        }
    }
}

/// One member of a party, without a name: the store adds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub account: AccountId,
    pub joined_at_s: u64,
}

/// A party as its members see it, without names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartyView {
    pub id: PartyId,
    pub leader: AccountId,
    /// In join order.
    pub members: Vec<Member>,
    pub cap: u32,
    pub revision: u64,
}

impl PartyView {
    /// The party with each member's name from `name`.
    pub fn with_names(&self, name: impl Fn(AccountId) -> String) -> Party {
        Party {
            id: self.id,
            leader: self.leader,
            members: self
                .members
                .iter()
                .map(|m| PartyMember {
                    account: m.account,
                    name: name(m.account),
                    joined_at_s: m.joined_at_s,
                })
                .collect(),
            cap: self.cap,
            revision: self.revision,
        }
    }
}

/// A live invite, as the invitee sees it, without the inviter's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InviteView {
    pub party: PartyId,
    pub inviter: AccountId,
    pub expires_at_s: u64,
}

impl InviteView {
    /// The invite with the inviter's name from `name`.
    pub fn with_name(&self, name: impl Fn(AccountId) -> String) -> PartyInvite {
        PartyInvite {
            party: self.party,
            inviter: self.inviter,
            inviter_name: name(self.inviter),
            expires_at_s: self.expires_at_s,
        }
    }
}

/// An invite in an export: the party, the other side, and when it expires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InviteRecord {
    pub party: PartyId,
    /// The invitee of a sent invite, the inviter of a received one.
    pub account: AccountId,
    pub expires_at_s: u64,
}

/// The caller's party membership in an export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartyMembership {
    pub party: PartyId,
    pub joined_at_s: u64,
    pub leader: bool,
}

/// One entry of a block list: the account and when it was blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockedAccount {
    pub account: AccountId,
    pub since_s: u64,
}

/// An account's social data when its export is made. Other accounts appear only as ids, and
/// never the accounts that blocked this one. `Debug` prints counts only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SocialExport {
    pub blocked: Vec<BlockedAccount>,
    pub party: Option<PartyMembership>,
    /// As set, while it has not expired.
    pub presence: Option<Presence>,
    pub invites_sent: Vec<InviteRecord>,
    /// Only those the account sees in its list.
    pub invites_received: Vec<InviteRecord>,
}

impl std::fmt::Debug for SocialExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocialExport")
            .field("blocked", &self.blocked.len())
            .field("party", &self.party.is_some())
            .field("presence", &self.presence.is_some())
            .field("invites_sent", &self.invites_sent.len())
            .field("invites_received", &self.invites_received.len())
            .finish()
    }
}

/// Why a call was refused. Each maps to one gRPC status and one fixed message
/// ([`SocialError::message`]), which never names an account, a party or which rule failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocialError {
    /// `NotFound` "not in a party": `GetParty` when the caller is in none.
    NoParty,
    /// `FailedPrecondition` "not in a party": any other call that needs one.
    NotInParty,
    /// `FailedPrecondition`: `CreateParty` while in one.
    AlreadyInParty,
    /// `PermissionDenied`: an invite or kick by a member who does not lead.
    NotLeader,
    /// `FailedPrecondition`: an invite to an account the caller blocked.
    OwnBlock,
    /// `FailedPrecondition`: every accept failure.
    InviteInvalid,
    /// `ResourceExhausted`: the invite bucket is empty, or the party has
    /// [`MAX_PARTY_INVITES`] out.
    TooManyInvites,
    /// `ResourceExhausted`: [`MAX_BLOCKED`] accounts blocked already.
    BlockListFull,
    /// `ResourceExhausted`: the caller's read bucket is empty (ONLN-16).
    TooManyReads,
    /// `ResourceExhausted`: the caller's write bucket is empty (ONLN-17).
    TooManyWrites,
    /// `ResourceExhausted`: the caller's export bucket is empty (ONLN-17).
    TooManyExports,
    /// `InvalidArgument`: a kick or block of the caller.
    SelfTarget,
    /// `InvalidArgument`: more than [`MAX_PRESENCE_QUERY`] ids.
    QueryTooLarge,
}

impl SocialError {
    /// The one message a status for this error carries.
    pub fn message(self) -> &'static str {
        match self {
            SocialError::NoParty | SocialError::NotInParty => "not in a party",
            SocialError::AlreadyInParty => "already in a party",
            SocialError::NotLeader => "only the leader can do that",
            SocialError::OwnBlock => "unblock them first",
            SocialError::InviteInvalid => "invite is no longer valid",
            SocialError::TooManyInvites => "too many invites",
            SocialError::BlockListFull => "block list is full",
            SocialError::TooManyReads => "too many reads",
            SocialError::TooManyWrites => "too many writes",
            SocialError::TooManyExports => "too many exports",
            SocialError::SelfTarget => "that names the caller",
            SocialError::QueryTooLarge => "too many ids",
        }
    }

    /// The gRPC status code for this error.
    pub fn code(self) -> crate::StatusCode {
        use crate::StatusCode::*;
        match self {
            SocialError::NoParty => NotFound,
            SocialError::NotInParty
            | SocialError::AlreadyInParty
            | SocialError::OwnBlock
            | SocialError::InviteInvalid => FailedPrecondition,
            SocialError::NotLeader => PermissionDenied,
            SocialError::TooManyInvites
            | SocialError::BlockListFull
            | SocialError::TooManyReads
            | SocialError::TooManyWrites
            | SocialError::TooManyExports => ResourceExhausted,
            SocialError::SelfTarget | SocialError::QueryTooLarge => InvalidArgument,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct MemberRec {
    account: AccountId,
    joined_at_s: u64,
    /// The join sequence: handover goes to the lowest. A counter, so it never ties.
    seq: u64,
    /// The member's last `Parties`, `Social` or `Sessions` call.
    last_call_s: u64,
}

/// An invite on the party's side, delivered or not.
#[derive(Clone, Copy, Debug)]
struct SentRec {
    inviter: AccountId,
    invitee: AccountId,
    expires_at_s: u64,
}

#[derive(Clone, Debug)]
struct PartyRec {
    leader: AccountId,
    members: Vec<MemberRec>,
    revision: u64,
    invites: Vec<SentRec>,
}

/// An invite on the invitee's side. At most one per inviter.
#[derive(Clone, Copy, Debug)]
struct RecvRec {
    inviter: AccountId,
    party: PartyId,
    expires_at_s: u64,
    /// Declined: hidden from the invitee and quieting the inviter until it expires.
    declined: bool,
}

#[derive(Clone, Copy, Debug)]
struct Bucket {
    tokens: u32,
    at_s: u64,
}

impl Bucket {
    /// Adds a token every `refill_s` seconds since the last one, up to `burst`.
    fn refill(&mut self, now_s: u64, burst: u32, refill_s: u64) {
        let periods = now_s.saturating_sub(self.at_s) / refill_s;
        let room = u64::from(burst - self.tokens);
        if periods >= room {
            self.tokens = burst;
            self.at_s = now_s;
        } else {
            self.tokens += periods as u32;
            self.at_s += periods * refill_s;
        }
    }

    /// Takes one token from `caller`'s bucket in `buckets`, made full on first use.
    fn charge(
        buckets: &mut BTreeMap<AccountId, Bucket>,
        caller: AccountId,
        now_s: u64,
        burst: u32,
        refill_s: u64,
    ) -> bool {
        let bucket = buckets.entry(caller).or_insert(Bucket {
            tokens: burst,
            at_s: now_s,
        });
        bucket.refill(now_s, burst, refill_s);
        if bucket.tokens == 0 {
            return false;
        }
        bucket.tokens -= 1;
        true
    }
}

#[derive(Clone, Copy, Debug)]
struct BlockRec {
    since_s: u64,
    seq: u64,
}

/// Parties, invites, block lists and presence.
#[derive(Clone, Debug)]
pub struct Social {
    cap: u32,
    seq: u64,
    parties: BTreeMap<PartyId, PartyRec>,
    member_of: BTreeMap<AccountId, PartyId>,
    /// (inviter, invitee) to the party holding the sent record.
    sent_by: BTreeMap<(AccountId, AccountId), PartyId>,
    /// By invitee, oldest first.
    received: BTreeMap<AccountId, Vec<RecvRec>>,
    blocks: BTreeMap<AccountId, BTreeMap<AccountId, BlockRec>>,
    /// As set, with when it expires.
    presence: BTreeMap<AccountId, (Presence, u64)>,
    buckets: BTreeMap<AccountId, Bucket>,
    /// Read buckets, by caller (ONLN-16).
    read_buckets: BTreeMap<AccountId, Bucket>,
    /// Each account's write bucket (ONLN-17).
    write_buckets: BTreeMap<AccountId, Bucket>,
    /// Each account's export bucket (ONLN-17).
    export_buckets: BTreeMap<AccountId, Bucket>,
    /// Private sessions, by party (ONLN-04): a party's session ends with the party.
    pub(crate) sessions: crate::session::Sessions,
}

impl Default for Social {
    fn default() -> Self {
        Self::new(DEFAULT_PARTY_CAP)
    }
}

/// Whether a record that expires at `at` is gone at `now_s`.
fn expired(at: u64, now_s: u64) -> bool {
    at <= now_s
}

impl Social {
    /// Rules with a party cap, clamped to [`PARTY_CAP_RANGE`].
    pub fn new(cap: u32) -> Self {
        Self {
            cap: cap.clamp(*PARTY_CAP_RANGE.start(), *PARTY_CAP_RANGE.end()),
            seq: 0,
            parties: BTreeMap::new(),
            member_of: BTreeMap::new(),
            sent_by: BTreeMap::new(),
            received: BTreeMap::new(),
            blocks: BTreeMap::new(),
            presence: BTreeMap::new(),
            buckets: BTreeMap::new(),
            read_buckets: BTreeMap::new(),
            write_buckets: BTreeMap::new(),
            export_buckets: BTreeMap::new(),
            sessions: crate::session::Sessions::default(),
        }
    }

    pub fn cap(&self) -> u32 {
        self.cap
    }

    /// Changes the cap, clamped. Lowering it removes no one; it stops joins until the party is
    /// under it.
    pub fn set_cap(&mut self, cap: u32) {
        self.cap = cap.clamp(*PARTY_CAP_RANGE.start(), *PARTY_CAP_RANGE.end());
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    // ---- blocks ---------------------------------------------------------------------------

    fn has_blocked(&self, a: AccountId, b: AccountId) -> bool {
        self.blocks.get(&a).is_some_and(|l| l.contains_key(&b))
    }

    /// Whether either has blocked the other. Every block check goes through here, so platform
    /// block lists, voice and friends plug into one place.
    pub fn blocked_between(&self, a: AccountId, b: AccountId) -> bool {
        self.has_blocked(a, b) || self.has_blocked(b, a)
    }

    /// The caller blocks `account`, which need not exist. Blocking twice is `Ok` and keeps the
    /// first time. Nothing else changes: invites and parties are checked against blocks when
    /// they are used.
    pub fn block(
        &mut self,
        caller: AccountId,
        account: AccountId,
        now_s: u64,
    ) -> Result<(), SocialError> {
        self.enter(caller, now_s);
        if caller == account {
            return Err(SocialError::SelfTarget);
        }
        if self.has_blocked(caller, account) {
            return Ok(());
        }
        if self.blocks.get(&caller).map_or(0, BTreeMap::len) >= MAX_BLOCKED {
            return Err(SocialError::BlockListFull);
        }
        let seq = self.next_seq();
        self.blocks.entry(caller).or_default().insert(
            account,
            BlockRec {
                since_s: now_s,
                seq,
            },
        );
        Ok(())
    }

    /// The caller unblocks `account`. Unblocking one that is not blocked is `Ok`.
    pub fn unblock(&mut self, caller: AccountId, account: AccountId, now_s: u64) {
        self.enter(caller, now_s);
        if let Some(list) = self.blocks.get_mut(&caller) {
            list.remove(&account);
            if list.is_empty() {
                self.blocks.remove(&caller);
            }
        }
    }

    fn blocked_list(&self, caller: AccountId) -> Vec<BlockedAccount> {
        let mut list: Vec<_> = self
            .blocks
            .get(&caller)
            .into_iter()
            .flatten()
            .map(|(a, r)| {
                (
                    r.seq,
                    BlockedAccount {
                        account: *a,
                        since_s: r.since_s,
                    },
                )
            })
            .collect();
        list.sort_by_key(|(seq, _)| *seq);
        list.into_iter().map(|(_, b)| b).collect()
    }

    /// The caller's block list, oldest first: ids and times only, whether or not each id names
    /// a live account.
    pub fn blocked(&mut self, caller: AccountId, now_s: u64) -> Vec<BlockedAccount> {
        self.enter(caller, now_s);
        self.blocked_list(caller)
    }

    // ---- parties --------------------------------------------------------------------------

    /// Starts a call by `caller`: removes the idle members of the caller's party (the caller
    /// among them, if it was gone that long), then records the call.
    pub(crate) fn enter(&mut self, caller: AccountId, now_s: u64) {
        if let Some(party) = self.member_of.get(&caller).copied() {
            self.expire_party(party, now_s);
        }
        if let Some(party) = self.member_of.get(&caller).copied() {
            let rec = self
                .parties
                .get_mut(&party)
                .expect("member of a live party");
            for m in &mut rec.members {
                if m.account == caller {
                    m.last_call_s = now_s;
                }
            }
        }
    }

    /// Removes `party`'s idle members, with handover, and its expired invites.
    fn expire_party(&mut self, party: PartyId, now_s: u64) {
        let Some(rec) = self.parties.get_mut(&party) else {
            return;
        };
        let mut gone = Vec::new();
        rec.invites.retain(|i| {
            let keep = !expired(i.expires_at_s, now_s);
            if !keep {
                gone.push((i.inviter, i.invitee));
            }
            keep
        });
        for key in gone {
            if self.sent_by.get(&key) == Some(&party) {
                self.sent_by.remove(&key);
            }
        }
        let idle: Vec<AccountId> = self.parties[&party]
            .members
            .iter()
            .filter(|m| expired(m.last_call_s.saturating_add(PARTY_IDLE_S), now_s))
            .map(|m| m.account)
            .collect();
        for account in idle {
            self.remove_member(account);
        }
    }

    /// The live party `account` is in, after removing its idle members.
    pub(crate) fn live_party_of(&mut self, account: AccountId, now_s: u64) -> Option<PartyId> {
        let party = *self.member_of.get(&account)?;
        self.expire_party(party, now_s);
        self.member_of.get(&account).copied()
    }

    fn view(&self, id: PartyId) -> Option<PartyView> {
        self.parties.get(&id).map(|p| PartyView {
            id,
            leader: p.leader,
            members: p
                .members
                .iter()
                .map(|m| Member {
                    account: m.account,
                    joined_at_s: m.joined_at_s,
                })
                .collect(),
            cap: self.cap,
            revision: p.revision,
        })
    }

    /// Makes party `id` (a fresh id the caller drew) with `caller` as leader.
    pub fn create_party(
        &mut self,
        caller: AccountId,
        id: PartyId,
        now_s: u64,
    ) -> Result<PartyView, SocialError> {
        self.enter(caller, now_s);
        if self.member_of.contains_key(&caller) {
            return Err(SocialError::AlreadyInParty);
        }
        let seq = self.next_seq();
        self.parties.insert(
            id,
            PartyRec {
                leader: caller,
                members: vec![MemberRec {
                    account: caller,
                    joined_at_s: now_s,
                    seq,
                    last_call_s: now_s,
                }],
                revision: 1,
                invites: Vec::new(),
            },
        );
        self.member_of.insert(caller, id);
        Ok(self.view(id).expect("just made"))
    }

    /// The caller's own party. There is no read of any other.
    pub fn party(&mut self, caller: AccountId, now_s: u64) -> Result<PartyView, SocialError> {
        self.enter(caller, now_s);
        let party = self.member_of.get(&caller).ok_or(SocialError::NoParty)?;
        Ok(self.view(*party).expect("member of a live party"))
    }

    /// The party `account` is in, as held now (no expiry): for the session rules.
    pub(crate) fn party_of(&self, account: AccountId) -> Option<PartyId> {
        self.member_of.get(&account).copied()
    }

    /// The leader of `party`, if it exists (for the matchmaker's leader check).
    pub fn leader(&self, party: PartyId) -> Option<AccountId> {
        self.parties.get(&party).map(|p| p.leader)
    }

    /// The caller's party, which the caller must lead.
    fn led_party(&self, caller: AccountId) -> Result<PartyId, SocialError> {
        let party = *self.member_of.get(&caller).ok_or(SocialError::NotInParty)?;
        if self.parties[&party].leader != caller {
            return Err(SocialError::NotLeader);
        }
        Ok(party)
    }

    /// Charges one invite to `caller`'s bucket.
    fn charge(&mut self, caller: AccountId, now_s: u64) -> Result<(), SocialError> {
        if Bucket::charge(
            &mut self.buckets,
            caller,
            now_s,
            INVITE_BURST,
            INVITE_REFILL_S,
        ) {
            Ok(())
        } else {
            Err(SocialError::TooManyInvites)
        }
    }

    /// Charges one read to `caller`'s read bucket (ONLN-16): the services call it before every
    /// `Parties`, `Social`, `Sessions` and `Regions` read, under the same lock as the read, so
    /// one account's polling of those reads is bounded to [`READ_BURST`] and then one a
    /// [`READ_REFILL_S`]. It does not bound the `Accounts` reads or any write, which take the
    /// same lock uncharged here: the authenticator charges them through [`Social::charge_budget`]
    /// (ONLN-17). Another account's bucket is its own. [`SocialError::TooManyReads`] when empty.
    pub fn charge_read(&mut self, caller: AccountId, now_s: u64) -> Result<(), SocialError> {
        if Bucket::charge(
            &mut self.read_buckets,
            caller,
            now_s,
            READ_BURST,
            READ_REFILL_S,
        ) {
            Ok(())
        } else {
            Err(SocialError::TooManyReads)
        }
    }

    /// Charges one call of class `budget` to `caller`'s bucket for it (ONLN-17): the read
    /// bucket as [`Social::charge_read`] does, the write bucket ([`WRITE_BURST`], one a
    /// [`WRITE_REFILL_S`]) or the export bucket ([`EXPORT_BURST`], one a [`EXPORT_REFILL_S`]).
    /// [`Budget::Open`] charges nothing. Each bucket runs dry on its own: a caller out of writes
    /// still reads.
    pub fn charge_budget(
        &mut self,
        caller: AccountId,
        budget: Budget,
        now_s: u64,
    ) -> Result<(), SocialError> {
        let (buckets, burst, refill_s, err) = match budget {
            Budget::Open => return Ok(()),
            Budget::Read => return self.charge_read(caller, now_s),
            Budget::Write => (
                &mut self.write_buckets,
                WRITE_BURST,
                WRITE_REFILL_S,
                SocialError::TooManyWrites,
            ),
            Budget::Export => (
                &mut self.export_buckets,
                EXPORT_BURST,
                EXPORT_REFILL_S,
                SocialError::TooManyExports,
            ),
        };
        if Bucket::charge(buckets, caller, now_s, burst, refill_s) {
            Ok(())
        } else {
            Err(err)
        }
    }

    /// The leader invites `invitee` to the caller's party. `invitee_live` says whether the id
    /// names a live account. `Ok` does not mean delivered: an invite to an unknown or deleted
    /// id, to a member, across a block or while a decline quiets the caller is recorded on the
    /// party's side like any other and skips only the invitee's side.
    pub fn invite(
        &mut self,
        caller: AccountId,
        invitee: AccountId,
        invitee_live: bool,
        now_s: u64,
    ) -> Result<(), SocialError> {
        self.enter(caller, now_s);
        let party = self.led_party(caller)?;
        if invitee == caller {
            return Err(SocialError::SelfTarget);
        }
        if self.has_blocked(caller, invitee) {
            return Err(SocialError::OwnBlock);
        }
        self.charge(caller, now_s)?;
        let key = (caller, invitee);
        let expires_at_s = now_s.saturating_add(INVITE_LIFE_S);

        // The party's side: refresh this pair's record, or move it here, or add one.
        let earlier = self.sent_by.get(&key).copied();
        if earlier != Some(party) {
            let rec = &self.parties[&party];
            if rec.invites.len() >= MAX_PARTY_INVITES {
                return Err(SocialError::TooManyInvites);
            }
            if let Some(old) = earlier
                && let Some(rec) = self.parties.get_mut(&old)
            {
                rec.invites
                    .retain(|i| !(i.inviter == caller && i.invitee == invitee));
            }
            self.parties
                .get_mut(&party)
                .expect("led")
                .invites
                .push(SentRec {
                    inviter: caller,
                    invitee,
                    expires_at_s,
                });
            self.sent_by.insert(key, party);
        } else {
            let rec = self.parties.get_mut(&party).expect("led");
            for i in &mut rec.invites {
                if i.inviter == caller && i.invitee == invitee {
                    i.expires_at_s = expires_at_s;
                }
            }
        }

        // The invitee's side.
        let list = self.received.entry(invitee).or_default();
        list.retain(|r| !expired(r.expires_at_s, now_s));
        let quiet = list.iter().any(|r| r.inviter == caller && r.declined);
        let rec = &self.parties[&party];
        let deliver = invitee_live
            && !quiet
            && !rec.members.iter().any(|m| m.account == invitee)
            && !rec
                .members
                .iter()
                .any(|m| self.blocked_between(m.account, invitee));
        let list = self.received.get_mut(&invitee).expect("entered above");
        if deliver {
            if let Some(r) = list.iter_mut().find(|r| r.inviter == caller) {
                r.party = party;
                r.expires_at_s = expires_at_s;
            } else {
                list.push(RecvRec {
                    inviter: caller,
                    party,
                    expires_at_s,
                    declined: false,
                });
                if list.len() > MAX_PENDING_INVITES {
                    list.remove(0);
                }
            }
        } else if !quiet {
            // A record from another party is replaced by this one, which is not delivered.
            list.retain(|r| !(r.inviter == caller && r.party != party));
        }
        if list.is_empty() {
            self.received.remove(&invitee);
        }
        Ok(())
    }

    fn visible_received(&self, caller: AccountId, now_s: u64) -> Vec<InviteView> {
        self.received
            .get(&caller)
            .into_iter()
            .flatten()
            .rev()
            .filter(|r| {
                !r.declined
                    && !expired(r.expires_at_s, now_s)
                    && !self.has_blocked(caller, r.inviter)
            })
            .map(|r| InviteView {
                party: r.party,
                inviter: r.inviter,
                expires_at_s: r.expires_at_s,
            })
            .collect()
    }

    /// The caller's live invites, newest first. Declined ones and those from accounts the
    /// caller blocked are not shown.
    pub fn invites(&mut self, caller: AccountId, now_s: u64) -> Vec<InviteView> {
        self.enter(caller, now_s);
        self.visible_received(caller, now_s)
    }

    /// Joins the party of a live invite. A caller already in that party gets it again; every
    /// failure is [`SocialError::InviteInvalid`].
    pub fn accept(
        &mut self,
        caller: AccountId,
        party: PartyId,
        now_s: u64,
    ) -> Result<PartyView, SocialError> {
        self.enter(caller, now_s);
        let invalid = SocialError::InviteInvalid;
        match self.member_of.get(&caller) {
            Some(p) if *p == party => return Ok(self.view(party).expect("live")),
            Some(_) => return Err(invalid),
            None => {}
        }
        let invite = self
            .received
            .get(&caller)
            .into_iter()
            .flatten()
            .find(|r| r.party == party && !r.declined && !expired(r.expires_at_s, now_s))
            .copied()
            .ok_or(invalid)?;
        if !self.parties.contains_key(&party) {
            return Err(invalid);
        }
        self.expire_party(party, now_s);
        let rec = self.parties.get(&party).ok_or(invalid)?;
        if rec.members.len() >= self.cap as usize
            || rec
                .members
                .iter()
                .any(|m| self.blocked_between(m.account, caller))
        {
            return Err(invalid);
        }
        if let Some(list) = self.received.get_mut(&caller) {
            list.retain(|r| r.inviter != invite.inviter);
            if list.is_empty() {
                self.received.remove(&caller);
            }
        }
        let key = (invite.inviter, caller);
        if self.sent_by.get(&key) == Some(&party) {
            self.sent_by.remove(&key);
        }
        let seq = self.next_seq();
        let rec = self.parties.get_mut(&party).expect("checked");
        rec.invites
            .retain(|i| !(i.inviter == invite.inviter && i.invitee == caller));
        rec.members.push(MemberRec {
            account: caller,
            joined_at_s: now_s,
            seq,
            last_call_s: now_s,
        });
        rec.revision += 1;
        self.member_of.insert(caller, party);
        Ok(self.view(party).expect("exists"))
    }

    /// Declines the caller's invites to `party`. They leave the caller's list at once, stay
    /// recorded until they expire, and quiet their inviter until then. `Ok` if there are none.
    pub fn decline(&mut self, caller: AccountId, party: PartyId, now_s: u64) {
        self.enter(caller, now_s);
        if let Some(list) = self.received.get_mut(&caller) {
            for r in list.iter_mut() {
                if r.party == party && !expired(r.expires_at_s, now_s) {
                    r.declined = true;
                }
            }
        }
    }

    /// Takes `account` out of its party: the earliest by join sequence leads if the leader
    /// left, and the party and its invites go with its last member.
    fn remove_member(&mut self, account: AccountId) {
        let Some(party) = self.member_of.remove(&account) else {
            return;
        };
        let rec = self
            .parties
            .get_mut(&party)
            .expect("member of a live party");
        rec.members.retain(|m| m.account != account);
        rec.revision += 1;
        if rec.members.is_empty() {
            let rec = self.parties.remove(&party).expect("live");
            // The party's private session ends in the same step (ONLN-04).
            self.sessions.end(party);
            for i in rec.invites {
                if self.sent_by.get(&(i.inviter, i.invitee)) == Some(&party) {
                    self.sent_by.remove(&(i.inviter, i.invitee));
                }
            }
            self.received.retain(|_, list| {
                list.retain(|r| r.party != party);
                !list.is_empty()
            });
        } else if rec.leader == account {
            let next = rec.members.iter().min_by_key(|m| m.seq).expect("not empty");
            rec.leader = next.account;
        }
    }

    /// The caller leaves their party. `Ok` if in none.
    pub fn leave(&mut self, caller: AccountId, now_s: u64) {
        self.enter(caller, now_s);
        self.remove_member(caller);
    }

    /// The leader removes `account`. `Ok` if it is not a member.
    pub fn kick(
        &mut self,
        caller: AccountId,
        account: AccountId,
        now_s: u64,
    ) -> Result<(), SocialError> {
        self.enter(caller, now_s);
        let party = self.led_party(caller)?;
        if account == caller {
            return Err(SocialError::SelfTarget);
        }
        if self.member_of.get(&account) == Some(&party) {
            self.remove_member(account);
        }
        Ok(())
    }

    // ---- presence -------------------------------------------------------------------------

    /// Sets the caller's presence, offline included, as set, until the returned time.
    pub fn set_presence(&mut self, caller: AccountId, presence: Presence, now_s: u64) -> u64 {
        self.enter(caller, now_s);
        let expires_at_s = now_s.saturating_add(PRESENCE_TTL_S);
        self.presence.insert(caller, (presence, expires_at_s));
        expires_at_s
    }

    /// Whether `viewer` sees `account`'s presence: itself, or a member of the same party.
    /// Until friends (ONLN-14) nothing else does, so no block check can hide it: inside a party
    /// a block hides nothing, and outside one nothing is shown. Friends will add
    /// [`Social::blocked_between`] here.
    fn sees(&mut self, viewer: AccountId, account: AccountId, now_s: u64) -> bool {
        if viewer == account {
            return true;
        }
        let Some(party) = self.member_of.get(&viewer).copied() else {
            return false;
        };
        self.expire_party(party, now_s);
        self.member_of.get(&account) == Some(&party) && self.member_of.get(&viewer) == Some(&party)
    }

    /// The presence of each account, in order, as `caller` may see it.
    pub fn presence(
        &mut self,
        caller: AccountId,
        accounts: &[AccountId],
        now_s: u64,
    ) -> Result<Vec<Presence>, SocialError> {
        self.enter(caller, now_s);
        if accounts.len() > MAX_PRESENCE_QUERY {
            return Err(SocialError::QueryTooLarge);
        }
        let mut out = Vec::with_capacity(accounts.len());
        for a in accounts {
            let shown = match self.presence.get(a).copied() {
                Some((p, at)) if !expired(at, now_s) && self.sees(caller, *a, now_s) => p.shown(),
                _ => Presence::OFFLINE,
            };
            out.push(shown);
        }
        Ok(out)
    }

    // ---- export, deletion and sweeping ----------------------------------------------------

    /// `account`'s social record (the review's Q5). Not a `Parties` or `Social` call, so it
    /// does not count as activity.
    pub fn export(&mut self, account: AccountId, now_s: u64) -> SocialExport {
        let party = self.live_party_of(account, now_s).map(|id| {
            let rec = &self.parties[&id];
            let me = rec
                .members
                .iter()
                .find(|m| m.account == account)
                .expect("member");
            PartyMembership {
                party: id,
                joined_at_s: me.joined_at_s,
                leader: rec.leader == account,
            }
        });
        let mut invites_sent = Vec::new();
        let sent: Vec<(AccountId, PartyId)> = self
            .sent_by
            .range((account, AccountId(0))..=(account, AccountId(u128::MAX)))
            .map(|((_, invitee), p)| (*invitee, *p))
            .collect();
        for (invitee, p) in sent {
            if let Some(i) = self.parties.get(&p).and_then(|rec| {
                rec.invites
                    .iter()
                    .find(|i| i.inviter == account && i.invitee == invitee)
            }) && !expired(i.expires_at_s, now_s)
            {
                invites_sent.push(InviteRecord {
                    party: p,
                    account: invitee,
                    expires_at_s: i.expires_at_s,
                });
            }
        }
        SocialExport {
            blocked: self.blocked_list(account),
            party,
            presence: self
                .presence
                .get(&account)
                .filter(|(_, at)| !expired(*at, now_s))
                .map(|(p, _)| *p),
            invites_sent,
            invites_received: self
                .visible_received(account, now_s)
                .into_iter()
                .map(|i| InviteRecord {
                    party: i.party,
                    account: i.inviter,
                    expires_at_s: i.expires_at_s,
                })
                .collect(),
        }
    }

    /// Everything about a deleted account: it leaves its party (with handover), the invites it
    /// sent go both ways, those sent to it leave its side (the inviter's records stay until they
    /// expire, holding only the id), and its block list, presence and rate limit go.
    /// Entries naming it in other block lists stay: they hold only an id that is never issued
    /// again, and purging them would tell the blocker the account was deleted.
    pub fn remove_account(&mut self, account: AccountId) {
        self.remove_member(account);
        let sent: Vec<((AccountId, AccountId), PartyId)> = self
            .sent_by
            .range((account, AccountId(0))..=(account, AccountId(u128::MAX)))
            .map(|(k, p)| (*k, *p))
            .collect();
        for ((_, invitee), p) in sent {
            self.sent_by.remove(&(account, invitee));
            if let Some(rec) = self.parties.get_mut(&p) {
                rec.invites
                    .retain(|i| !(i.inviter == account && i.invitee == invitee));
            }
            if let Some(list) = self.received.get_mut(&invitee) {
                list.retain(|r| r.inviter != account);
                if list.is_empty() {
                    self.received.remove(&invitee);
                }
            }
        }
        // Invites sent to it leave its side only. The inviter's records stay until they expire,
        // delivered or not, so its view never shows the deletion or tells a delivered invite
        // from one a block stopped (#303 review, B1).
        self.received.remove(&account);
        self.blocks.remove(&account);
        self.presence.remove(&account);
        self.buckets.remove(&account);
        self.read_buckets.remove(&account);
        self.write_buckets.remove(&account);
        self.export_buckets.remove(&account);
        self.sessions.remove_player(account);
    }

    /// Deletes expired invites and presence, idle members (with handover) and full buckets.
    /// Reads already treat them as absent; this makes them gone.
    pub fn sweep(&mut self, now_s: u64) {
        let parties: Vec<PartyId> = self.parties.keys().copied().collect();
        for p in parties {
            self.expire_party(p, now_s);
        }
        self.received.retain(|_, list| {
            list.retain(|r| !expired(r.expires_at_s, now_s));
            !list.is_empty()
        });
        self.presence.retain(|_, (_, at)| !expired(*at, now_s));
        self.buckets.retain(|_, b| {
            b.refill(now_s, INVITE_BURST, INVITE_REFILL_S);
            b.tokens < INVITE_BURST
        });
        self.read_buckets.retain(|_, b| {
            b.refill(now_s, READ_BURST, READ_REFILL_S);
            b.tokens < READ_BURST
        });
        self.write_buckets.retain(|_, b| {
            b.refill(now_s, WRITE_BURST, WRITE_REFILL_S);
            b.tokens < WRITE_BURST
        });
        self.export_buckets.retain(|_, b| {
            b.refill(now_s, EXPORT_BURST, EXPORT_REFILL_S);
            b.tokens < EXPORT_BURST
        });
    }

    /// How many records of each kind are held, for the sweep's tests.
    #[doc(hidden)]
    pub fn held(&self) -> [usize; 5] {
        [
            self.member_of.len(),
            self.parties.values().map(|p| p.invites.len()).sum(),
            self.received.values().map(Vec::len).sum(),
            self.presence.len(),
            self.buckets.len()
                + self.read_buckets.len()
                + self.write_buckets.len()
                + self.export_buckets.len(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: AccountId = AccountId(1);
    const B: AccountId = AccountId(2);
    const C: AccountId = AccountId(3);
    const D: AccountId = AccountId(4);
    const P: PartyId = PartyId(100);

    fn online() -> Presence {
        Presence {
            state: PresenceState::Online,
            joinable: true,
            mode: Some(ModeId(7)),
        }
    }

    #[test]
    fn the_cap_is_clamped() {
        assert_eq!(Social::new(0).cap(), 1);
        assert_eq!(Social::new(99).cap(), 16);
        assert_eq!(Social::default().cap(), DEFAULT_PARTY_CAP);
    }

    #[test]
    fn invite_caps_and_oldest_dropped() {
        let mut s = Social::new(16);
        for i in 0..(MAX_PENDING_INVITES as u128 + 2) {
            let leader = AccountId(1000 + i);
            s.create_party(leader, PartyId(5000 + i), 0).unwrap();
            s.invite(leader, B, true, 0).unwrap();
        }
        let got = s.invites(B, 1);
        assert_eq!(got.len(), MAX_PENDING_INVITES);
        assert_eq!(
            got[0].party,
            PartyId(5000 + MAX_PENDING_INVITES as u128 + 1)
        );
        assert!(got.iter().all(|i| i.party != PartyId(5000)));

        // Sixteen out per party, delivered or not; a refresh needs no slot; expiry frees one.
        let mut s = Social::new(16);
        s.create_party(A, P, 0).unwrap();
        for i in 0..MAX_PARTY_INVITES as u128 {
            let t = i as u64 * INVITE_REFILL_S;
            s.invite(A, AccountId(10 + i), i % 2 == 0, t).unwrap();
        }
        let t = MAX_PARTY_INVITES as u64 * INVITE_REFILL_S;
        assert_eq!(
            s.invite(A, AccountId(999), true, t),
            Err(SocialError::TooManyInvites)
        );
        s.invite(A, AccountId(10), true, t + INVITE_REFILL_S)
            .unwrap();
        // The leader stays active while the first invites expire.
        s.invites(A, 100);
        s.invites(A, 200);
        s.invites(A, INVITE_LIFE_S);
        s.invite(A, AccountId(999), true, INVITE_LIFE_S + t)
            .unwrap();
    }

    #[test]
    fn the_bucket_refills_one_every_six_seconds() {
        let mut s = Social::new(16);
        s.create_party(A, P, 0).unwrap();
        for i in 0..INVITE_BURST as u128 {
            s.invite(A, AccountId(10 + i), false, 0).unwrap();
        }
        assert_eq!(s.invite(A, B, true, 5), Err(SocialError::TooManyInvites));
        s.invite(A, B, true, 6).unwrap();
        assert_eq!(s.invite(A, B, true, 11), Err(SocialError::TooManyInvites));
        // Leaving and starting over does not reset it.
        s.leave(A, 11);
        s.create_party(A, PartyId(101), 11).unwrap();
        assert_eq!(s.invite(A, B, true, 11), Err(SocialError::TooManyInvites));
    }

    /// ONLN-16: each account has its own read bucket of [`READ_BURST`], a read a second back,
    /// apart from the invite bucket, and the sweep drops a full one.
    #[test]
    fn reads_are_charged_per_account_and_refill_one_a_second() {
        let mut s = Social::default();
        for _ in 0..READ_BURST {
            s.charge_read(A, 0).unwrap();
        }
        assert_eq!(s.charge_read(A, 0), Err(SocialError::TooManyReads));
        assert_eq!(
            SocialError::TooManyReads.code(),
            crate::StatusCode::ResourceExhausted
        );
        // Another account is served.
        s.charge_read(B, 0).unwrap();
        // One read a second comes back.
        s.charge_read(A, 1).unwrap();
        assert_eq!(s.charge_read(A, 1), Err(SocialError::TooManyReads));
        // Reads and invites are separate buckets.
        s.create_party(A, P, 1).unwrap();
        s.invite(A, C, true, 1).unwrap();
        // A full bucket is swept; one still refilling is kept.
        s.sweep(1);
        assert!(s.read_buckets.contains_key(&A));
        s.sweep(1 + u64::from(READ_BURST) * READ_REFILL_S);
        assert!(!s.read_buckets.contains_key(&A));
        assert!(!s.read_buckets.contains_key(&B));
        // A deleted account's bucket goes with it.
        s.charge_read(D, 100).unwrap();
        s.remove_account(D);
        assert!(!s.read_buckets.contains_key(&D));
    }

    /// ONLN-17: the write and export buckets run dry on their own, per account, refill at
    /// their own pace, are swept when full and go with a deleted account.
    #[test]
    fn writes_and_exports_have_their_own_buckets() {
        let mut s = Social::default();
        for _ in 0..WRITE_BURST {
            s.charge_budget(A, Budget::Write, 0).unwrap();
        }
        assert_eq!(
            s.charge_budget(A, Budget::Write, 0),
            Err(SocialError::TooManyWrites)
        );
        // Out of writes, it still reads and exports; another account still writes.
        s.charge_budget(A, Budget::Read, 0).unwrap();
        s.charge_budget(A, Budget::Export, 0).unwrap();
        s.charge_budget(B, Budget::Write, 0).unwrap();
        for _ in 1..EXPORT_BURST {
            s.charge_budget(A, Budget::Export, 0).unwrap();
        }
        assert_eq!(
            s.charge_budget(A, Budget::Export, 0),
            Err(SocialError::TooManyExports)
        );
        for err in [SocialError::TooManyWrites, SocialError::TooManyExports] {
            assert_eq!(err.code(), crate::StatusCode::ResourceExhausted);
        }
        // Open calls are never charged.
        for _ in 0..100 {
            s.charge_budget(A, Budget::Open, 0).unwrap();
        }
        // Each refills at its own pace.
        s.charge_budget(A, Budget::Write, WRITE_REFILL_S).unwrap();
        assert_eq!(
            s.charge_budget(A, Budget::Export, WRITE_REFILL_S),
            Err(SocialError::TooManyExports)
        );
        s.charge_budget(A, Budget::Export, EXPORT_REFILL_S).unwrap();
        // Full buckets are swept.
        s.sweep(EXPORT_REFILL_S * (u64::from(EXPORT_BURST) + 1));
        assert!(s.write_buckets.is_empty() && s.export_buckets.is_empty());
        // A deleted account's buckets go with it.
        s.charge_budget(D, Budget::Write, 100).unwrap();
        s.charge_budget(D, Budget::Export, 100).unwrap();
        s.remove_account(D);
        assert!(!s.write_buckets.contains_key(&D) && !s.export_buckets.contains_key(&D));
    }

    #[test]
    fn block_lists_are_capped_and_idempotent() {
        let mut s = Social::default();
        for i in 0..MAX_BLOCKED as u128 {
            s.block(A, AccountId(10 + i), i as u64).unwrap();
        }
        s.block(A, AccountId(10), 5000).unwrap();
        assert_eq!(s.blocked(A, 0)[0].since_s, 0);
        assert_eq!(
            s.block(A, AccountId(99_999), 0),
            Err(SocialError::BlockListFull)
        );
        assert_eq!(s.blocked(A, 0).len(), MAX_BLOCKED);
        assert_eq!(s.block(A, A, 0), Err(SocialError::SelfTarget));
        s.unblock(A, AccountId(10), 0);
        s.unblock(A, AccountId(10), 0);
        assert_eq!(s.blocked(A, 0).len(), MAX_BLOCKED - 1);
    }

    #[test]
    fn presence_is_only_inside_the_party_and_a_block_there_hides_nothing() {
        let mut s = Social::default();
        for who in [A, B, C] {
            s.set_presence(who, online(), 0);
        }
        let seen = |s: &mut Social, viewer, who| s.presence(viewer, &[who], 1).unwrap()[0];
        assert_eq!(seen(&mut s, A, B), Presence::OFFLINE);
        assert_eq!(seen(&mut s, A, A), online());
        s.create_party(A, P, 0).unwrap();
        s.invite(A, B, true, 0).unwrap();
        // An invite grants nothing, either way.
        assert_eq!(seen(&mut s, A, B), Presence::OFFLINE);
        assert_eq!(seen(&mut s, B, A), Presence::OFFLINE);
        s.accept(B, P, 1).unwrap();
        assert_eq!(seen(&mut s, B, A), online());
        assert_eq!(seen(&mut s, C, A), Presence::OFFLINE);
        s.block(B, A, 1).unwrap();
        assert_eq!(seen(&mut s, A, B), online());
        assert_eq!(seen(&mut s, B, A), online());
        s.leave(B, 1);
        assert_eq!(seen(&mut s, A, B), Presence::OFFLINE);
        assert_eq!(
            s.presence(A, &[B; MAX_PRESENCE_QUERY + 1], 1),
            Err(SocialError::QueryTooLarge)
        );
        assert_eq!(
            s.presence(A, &[A], PRESENCE_TTL_S).unwrap()[0],
            Presence::OFFLINE
        );
    }

    #[test]
    fn handover_ties_go_by_join_order() {
        let mut s = Social::new(4);
        s.create_party(A, P, 0).unwrap();
        for who in [C, B, D] {
            s.invite(A, who, true, 0).unwrap();
            s.accept(who, P, 0).unwrap();
        }
        s.leave(A, 0);
        assert_eq!(s.party(B, 0).unwrap().leader, C);
        s.leave(C, 0);
        assert_eq!(s.party(B, 0).unwrap().leader, B);
    }

    #[test]
    fn expired_records_are_absent_before_the_sweep_and_gone_after() {
        let mut s = Social::new(4);
        s.create_party(A, P, 0).unwrap();
        s.invite(A, B, true, 0).unwrap();
        s.invite(A, C, false, 0).unwrap();
        s.set_presence(B, online(), 0);
        s.invite(A, D, true, 0).unwrap();
        s.accept(D, P, 0).unwrap();
        assert_eq!(s.held(), [2, 2, 1, 1, 1]);
        // A stays active; D makes no call after joining, so it goes idle.
        for t in [100, 200, INVITE_LIFE_S - 1] {
            s.enter(A, t);
        }
        // At the invite's expiry, still held but absent.
        assert!(s.invites(B, INVITE_LIFE_S).is_empty());
        assert_eq!(
            s.presence(B, &[B], INVITE_LIFE_S).unwrap()[0],
            Presence::OFFLINE
        );
        assert_eq!(
            s.accept(B, P, INVITE_LIFE_S),
            Err(SocialError::InviteInvalid)
        );
        assert_eq!(s.party(A, INVITE_LIFE_S).unwrap().members.len(), 1);
        s.sweep(INVITE_LIFE_S);
        assert_eq!(s.held(), [1, 0, 0, 0, 0]);
        s.sweep(INVITE_LIFE_S + PARTY_IDLE_S);
        assert_eq!(s.held(), [0, 0, 0, 0, 0]);
    }

    #[test]
    fn lowering_the_cap_removes_no_one() {
        let mut s = Social::new(3);
        s.create_party(A, P, 0).unwrap();
        for who in [B, C] {
            s.invite(A, who, true, 0).unwrap();
            s.accept(who, P, 0).unwrap();
        }
        s.invite(A, D, true, 0).unwrap();
        s.set_cap(2);
        assert_eq!(s.party(A, 0).unwrap().members.len(), 3);
        assert_eq!(s.accept(D, P, 0), Err(SocialError::InviteInvalid));
        s.leave(C, 0);
        s.leave(B, 0);
        s.accept(D, P, 0).unwrap();
    }
}
