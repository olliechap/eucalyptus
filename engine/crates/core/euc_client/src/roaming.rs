//! Profile roaming through online services (SET-05): the client moves player-settings' roaming
//! document to and from the account's profile bytes, so neither `euc_settings` nor `euc_online`
//! depends on the other.
//!
//! One sync reads the stored document, merges it into the local profile
//! ([`SettingsStore::import_roaming`]: the newer category stamp wins, machine rows never come
//! in), exports the merged profile ([`SettingsStore::export_roaming`]: machine rows never go out)
//! and writes it back with the revision it read. If someone else wrote first the write fails as
//! `Aborted`, and the sync reads, merges and writes again, three tries in all, as
//! [`OnlineClient::put_profile_bytes`] says. Nothing is written when the merged document equals
//! the stored one. With `settings.roaming` off nothing is read or written.
//!
//! The sync never blocks: [`ProfileRoaming::step`] polls the call in flight, as a game does each
//! frame. Saving the merged settings to disk stays with the game: when a finished sync reports
//! [`RoamingSync::changed`], call [`SettingsStore::save`] (and apply the settings again).
//!
//! Every online failure a sync meets goes to telemetry as `online.error` (TELE-17) when the game
//! steps it with [`ProfileRoaming::step_reported`], or passes a `start` error to
//! [`ProfileRoaming::report_error`]: the call that failed and its status code, never the
//! message.

use std::task::Poll;

use euc_online::{
    Call, Method, OnlineClient, OnlineError, OnlineTransport, ProfileBytes, StatusCode,
};
use euc_settings::{RoamingReport, SettingsError, SettingsStore};
use euc_telemetry::{TelemetryClient, TelemetryError};

use crate::report_online_error;

/// Reads, merges and writes in all before a sync gives up on writers that keep going first.
pub const ROAMING_TRIES: u32 = 3;

/// Why a sync stopped without writing.
#[derive(Debug, thiserror::Error)]
pub enum RoamingError {
    /// The player turned roaming off (`settings.roaming`): nothing was read or written.
    #[error("profile roaming is off (settings.roaming)")]
    Off,
    /// The stored document could not be merged (it is not a profile, or it is from a newer
    /// schema). The stored bytes are left as they are.
    #[error("the account's profile could not be merged: {0}")]
    Settings(SettingsError),
    #[error("online services: {0}")]
    Online(OnlineError),
    /// Every try lost to another writer.
    #[error("the account's profile changed during each of {ROAMING_TRIES} tries")]
    Conflict,
}

/// What a finished sync did.
#[derive(Debug, Default, PartialEq)]
pub struct RoamingSync {
    /// The merge, by category; `None` when the account had no profile stored.
    pub merged: Option<RoamingReport>,
    /// Whether the merge changed this machine's profile: the game saves and applies the
    /// settings again when it did.
    pub changed: bool,
    /// Whether the merged profile was written to the account.
    pub wrote: bool,
    /// The account's profile revision after the sync.
    pub revision: u64,
    /// Reads made: 1, or more after another writer went first.
    pub tries: u32,
}

enum State {
    Idle,
    Reading(Call<ProfileBytes>),
    Writing(Call<ProfileBytes>),
}

/// One profile sync in flight, driven by [`Self::step`].
pub struct ProfileRoaming {
    state: State,
    tries: u32,
    merged: Option<RoamingReport>,
    changed: bool,
    /// The last call the sync made, which an online failure is reported against.
    last_call: Method,
}

impl Default for ProfileRoaming {
    fn default() -> Self {
        Self::new()
    }
}

impl ProfileRoaming {
    pub fn new() -> Self {
        Self {
            state: State::Idle,
            tries: 0,
            merged: None,
            changed: false,
            last_call: Method::GetProfileBytes,
        }
    }

    /// Starts a sync: reads the account's profile bytes. Call after a login, and after the
    /// player changes a profile setting. A sync already in flight is started again from its
    /// read.
    pub fn start<T: OnlineTransport>(
        &mut self,
        online: &mut OnlineClient<T>,
        settings: &SettingsStore,
    ) -> Result<(), RoamingError> {
        self.cancel(online);
        // Export first: with roaming off nothing leaves the machine, not even a read.
        match settings.export_roaming() {
            Err(SettingsError::RoamingOff) => return Err(RoamingError::Off),
            Err(e) => return Err(RoamingError::Settings(e)),
            Ok(_) => {}
        }
        self.tries = 0;
        self.merged = None;
        self.changed = false;
        self.read(online)
    }

    /// Whether a sync is in flight.
    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    /// Cancels the sync in flight, if any.
    pub fn cancel<T: OnlineTransport>(&mut self, online: &mut OnlineClient<T>) {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => {}
            State::Reading(call) | State::Writing(call) => online.cancel(call),
        }
    }

    fn read<T: OnlineTransport>(
        &mut self,
        online: &mut OnlineClient<T>,
    ) -> Result<(), RoamingError> {
        self.tries += 1;
        self.last_call = Method::GetProfileBytes;
        self.state = State::Reading(online.profile_bytes().map_err(RoamingError::Online)?);
        Ok(())
    }

    /// Polls the call in flight and moves the sync on. `Ready` once the sync has finished or
    /// stopped; `Pending` while a call is out, and when no sync was started.
    pub fn step<T: OnlineTransport>(
        &mut self,
        online: &mut OnlineClient<T>,
        settings: &mut SettingsStore,
    ) -> Poll<Result<RoamingSync, RoamingError>> {
        match std::mem::replace(&mut self.state, State::Idle) {
            State::Idle => Poll::Pending,
            State::Reading(mut call) => match online.poll(&mut call) {
                Poll::Pending => {
                    self.state = State::Reading(call);
                    Poll::Pending
                }
                Poll::Ready(Err(e)) => Poll::Ready(Err(RoamingError::Online(e))),
                Poll::Ready(Ok(stored)) => self.merge_and_write(online, settings, stored),
            },
            State::Writing(mut call) => match online.poll(&mut call) {
                Poll::Pending => {
                    self.state = State::Writing(call);
                    Poll::Pending
                }
                Poll::Ready(Err(OnlineError::Status {
                    code: StatusCode::Aborted,
                    ..
                })) => {
                    if self.tries >= ROAMING_TRIES {
                        return Poll::Ready(Err(RoamingError::Conflict));
                    }
                    match self.read(online) {
                        Ok(()) => Poll::Pending,
                        Err(e) => Poll::Ready(Err(e)),
                    }
                }
                Poll::Ready(Err(e)) => Poll::Ready(Err(RoamingError::Online(e))),
                Poll::Ready(Ok(written)) => Poll::Ready(Ok(self.finish(true, written.revision))),
            },
        }
    }

    fn merge_and_write<T: OnlineTransport>(
        &mut self,
        online: &mut OnlineClient<T>,
        settings: &mut SettingsStore,
        stored: ProfileBytes,
    ) -> Poll<Result<RoamingSync, RoamingError>> {
        if !stored.data.is_empty() {
            let text = match std::str::from_utf8(&stored.data) {
                Ok(text) => text,
                Err(e) => {
                    return Poll::Ready(Err(RoamingError::Settings(SettingsError::Parse {
                        path: "roaming import".into(),
                        message: e.to_string(),
                    })));
                }
            };
            let before = settings.export_roaming().ok();
            match settings.import_roaming(text) {
                Ok(report) => {
                    // An earlier try's merge counts too: changed stays set.
                    self.changed |= settings.export_roaming().ok() != before;
                    self.merged = Some(report);
                }
                Err(SettingsError::RoamingOff) => return Poll::Ready(Err(RoamingError::Off)),
                Err(e) => return Poll::Ready(Err(RoamingError::Settings(e))),
            }
        }
        let doc = match settings.export_roaming() {
            Ok(doc) => doc,
            Err(SettingsError::RoamingOff) => return Poll::Ready(Err(RoamingError::Off)),
            Err(e) => return Poll::Ready(Err(RoamingError::Settings(e))),
        };
        if doc.as_bytes() == stored.data.as_slice() {
            return Poll::Ready(Ok(self.finish(false, stored.revision)));
        }
        self.last_call = Method::PutProfileBytes;
        match online.put_profile_bytes(doc.into_bytes(), stored.revision) {
            Ok(call) => {
                self.state = State::Writing(call);
                Poll::Pending
            }
            Err(e) => Poll::Ready(Err(RoamingError::Online(e))),
        }
    }

    /// [`Self::step`], reporting an online failure that ends the sync to `telemetry` as
    /// `online.error` at `now_s` (TELE-17). A sync that lost every try to another writer is
    /// reported as the write's `aborted` status.
    pub fn step_reported<T: OnlineTransport>(
        &mut self,
        online: &mut OnlineClient<T>,
        settings: &mut SettingsStore,
        telemetry: &TelemetryClient,
        now_s: f64,
    ) -> Poll<Result<RoamingSync, RoamingError>> {
        let out = self.step(online, settings);
        if let Poll::Ready(Err(e)) = &out {
            // A report the sink refuses changes nothing for the sync.
            let _ = self.report_error(telemetry, now_s, e);
        }
        out
    }

    /// Emits `online.error` for `error` when it is an online failure, against the call the
    /// sync made last; any other error emits nothing (`Ok(false)`). For a `start` that failed.
    pub fn report_error(
        &self,
        telemetry: &TelemetryClient,
        now_s: f64,
        error: &RoamingError,
    ) -> Result<bool, TelemetryError> {
        match error {
            RoamingError::Online(e) => report_online_error(telemetry, now_s, self.last_call, e),
            RoamingError::Conflict => report_online_error(
                telemetry,
                now_s,
                Method::PutProfileBytes,
                &OnlineError::Status {
                    code: StatusCode::Aborted,
                    message: String::new(),
                },
            ),
            RoamingError::Off | RoamingError::Settings(_) => Ok(false),
        }
    }

    fn finish(&mut self, wrote: bool, revision: u64) -> RoamingSync {
        RoamingSync {
            merged: self.merged.take(),
            changed: std::mem::take(&mut self.changed),
            wrote,
            revision,
            tries: self.tries,
        }
    }
}
