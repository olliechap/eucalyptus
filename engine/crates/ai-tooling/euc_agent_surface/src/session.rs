//! Headless sessions as module surfaces reach them (MCP-15).
//!
//! A host that runs headless sessions (`euc_engine_mcp`, later a dedicated server) implements
//! [`SessionAccess`] over them and hands it to each surface that works on a session when it
//! registers the surface. The surface finds a session by id and works on it inside a closure,
//! under the host's lock, through [`SessionMut`]: the session's clock, and a typed part map that
//! holds its `World`, its kernel and whatever state a module's tools keep per session. The traits
//! name no engine type, so a module at any layer can use them (EMCP-D1).
//!
//! State a session's systems read, such as a physics world, stays a resource in its `World`.
//! State only a module's tools use, such as a paused flag, is a part made with
//! [`get_or_insert_with`](SessionMut::get_or_insert_with); it is dropped with its session.
//!
//! Never call [`SessionAccess::with_session`] again inside its own closure: the session is
//! already locked. A host returns an error for such a call rather than hang.

use std::any::{Any, TypeId};

use serde_json::{json, Value};

use crate::ToolError;

/// The most ticks or frames one call steps a session.
pub const MAX_STEP: u64 = 10_000;

/// A host's open headless sessions.
pub trait SessionAccess: Send + Sync {
    /// The open session ids, in order. Never call it inside
    /// [`with_session`](Self::with_session)'s closure: the host holds its lock there, and
    /// `euc_engine_mcp`'s store panics with a named message rather than hang (MCP-26).
    fn ids(&self) -> Vec<String>;

    /// Runs `f` on session `id` under the host's lock. An unknown id is
    /// [`ToolError::not_found`] with a hint that names the open sessions. Surfaces call
    /// [`with_session`](Self::with_session), which wraps this one.
    fn with_session_dyn(
        &self,
        id: &str,
        f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
    ) -> Result<(), ToolError>;
}

impl dyn SessionAccess + '_ {
    /// Runs `f` on session `id` and returns what it returns.
    pub fn with_session<R>(
        &self,
        id: &str,
        f: impl FnOnce(&mut dyn SessionMut) -> Result<R, ToolError>,
    ) -> Result<R, ToolError> {
        let mut f = Some(f);
        let mut out = None;
        self.with_session_dyn(id, &mut |session| {
            let f = f.take().expect("a host runs the closure once");
            out = Some(f(session)?);
            Ok(())
        })?;
        out.ok_or_else(|| ToolError::failed(format!("session `{id}` was not run")))
    }
}

/// One open session, as a surface works on it.
pub trait SessionMut {
    fn id(&self) -> &str;
    /// Fixed ticks the session has run.
    fn tick(&self) -> u64;
    /// The fixed tick rate in hertz.
    fn tick_rate(&self) -> u32;
    /// Runs `ticks` fixed ticks: each runs the kernel's tick phase, then the world's schedule.
    fn step_ticks(&mut self, ticks: u64);
    /// Runs one kernel frame of `frame_dt` seconds of game time, and the world's schedule once
    /// for each tick it covers. Returns the ticks run.
    fn step_frame(&mut self, frame_dt: f64) -> u64;
    /// Changes the tick rate the clock and the world's systems use.
    fn set_tick_rate(&mut self, hz: u32) -> Result<(), ToolError>;
    /// A hash of the world's component state: equal hashes mean equal state.
    fn state_hash(&self) -> Result<String, ToolError>;
    fn part(&self, ty: TypeId) -> Option<&dyn Any>;
    fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any>;
    /// Adds a part, replacing one of the same type.
    fn insert_part(&mut self, part: Box<dyn Any + Send>);
}

impl dyn SessionMut + '_ {
    /// The session's part of type `T`.
    pub fn get<T: Any>(&self) -> Option<&T> {
        self.part(TypeId::of::<T>())?.downcast_ref()
    }

    pub fn get_mut<T: Any>(&mut self) -> Option<&mut T> {
        self.part_mut(TypeId::of::<T>())?.downcast_mut()
    }

    /// The session's part of type `T`, made by `make` the first time. Only for parts a surface
    /// may change: a read-only part a host owns (such as the session's settings values) is read
    /// with [`get`](Self::get), and asking for one here panics naming it (MCP-26).
    pub fn get_or_insert_with<T: Any + Send>(&mut self, make: impl FnOnce() -> T) -> &mut T {
        if self.part(TypeId::of::<T>()).is_none() {
            self.insert_part(Box::new(make()));
        }
        match self.get_mut() {
            Some(part) => part,
            None => panic!(
                "session part {} is read-only here; read it with get",
                std::any::type_name::<T>()
            ),
        }
    }

    /// The session's part of type `T`, or a not-found error naming `what` and `hint`.
    pub fn require_mut<T: Any>(&mut self, what: &str, hint: &str) -> Result<&mut T, ToolError> {
        let id = self.id().to_string();
        self.get_mut()
            .ok_or_else(|| ToolError::not_found(format!("{what} of session `{id}`"), hint))
    }
}

/// The `session` argument every session tool takes.
pub fn session_arg() -> Value {
    json!({ "type": "string", "description": "A session id from session_open, such as `s1`." })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        id: String,
        tick: u64,
        parts: BTreeMap<TypeId, Box<dyn Any + Send>>,
    }

    impl SessionMut for Fake {
        fn id(&self) -> &str {
            &self.id
        }
        fn tick(&self) -> u64 {
            self.tick
        }
        fn tick_rate(&self) -> u32 {
            60
        }
        fn step_ticks(&mut self, ticks: u64) {
            self.tick += ticks;
        }
        fn step_frame(&mut self, frame_dt: f64) -> u64 {
            let ticks = (frame_dt * 60.0).round() as u64;
            self.tick += ticks;
            ticks
        }
        fn set_tick_rate(&mut self, _: u32) -> Result<(), ToolError> {
            Ok(())
        }
        fn state_hash(&self) -> Result<String, ToolError> {
            Ok(format!("{:016x}", self.tick))
        }
        fn part(&self, ty: TypeId) -> Option<&dyn Any> {
            self.parts.get(&ty).map(|part| &**part as &dyn Any)
        }
        fn part_mut(&mut self, ty: TypeId) -> Option<&mut dyn Any> {
            self.parts
                .get_mut(&ty)
                .map(|part| &mut **part as &mut dyn Any)
        }
        fn insert_part(&mut self, part: Box<dyn Any + Send>) {
            self.parts.insert((*part).type_id(), part);
        }
    }

    struct Host(Mutex<BTreeMap<String, Fake>>);

    impl SessionAccess for Host {
        fn ids(&self) -> Vec<String> {
            self.0.lock().unwrap().keys().cloned().collect()
        }
        fn with_session_dyn(
            &self,
            id: &str,
            f: &mut dyn FnMut(&mut dyn SessionMut) -> Result<(), ToolError>,
        ) -> Result<(), ToolError> {
            let mut open = self.0.lock().unwrap();
            let names: Vec<String> = open.keys().cloned().collect();
            let session = open.get_mut(id).ok_or_else(|| {
                ToolError::not_found(
                    format!("session `{id}`"),
                    format!("Open sessions: {}.", names.join(", ")),
                )
            })?;
            f(session)
        }
    }

    fn host() -> Host {
        let open = ["s1", "s2"]
            .into_iter()
            .map(|id| {
                (
                    id.to_string(),
                    Fake {
                        id: id.to_string(),
                        ..Fake::default()
                    },
                )
            })
            .collect();
        Host(Mutex::new(open))
    }

    #[test]
    fn a_surface_steps_a_session_and_keeps_parts_on_it() {
        let host = host();
        let access: &dyn SessionAccess = &host;
        assert_eq!(access.ids(), ["s1", "s2"]);
        let tick = access
            .with_session("s2", |session| {
                session.step_ticks(3);
                Ok(session.tick())
            })
            .unwrap();
        assert_eq!(tick, 3);
        access
            .with_session("s1", |session| {
                *session.get_or_insert_with(|| 0u32) += 5;
                *session.get_or_insert_with(|| 0u32) += 1;
                assert_eq!(session.get::<u32>(), Some(&6));
                assert!(session.get::<i64>().is_none(), "another type is not found");
                assert!(session.require_mut::<i64>("count", "set one").is_err());
                Ok(())
            })
            .unwrap();
        let other = access.with_session("s2", |session| Ok(session.get::<u32>().copied()));
        assert_eq!(other.unwrap(), None, "parts stay with their session");
    }

    #[test]
    fn an_unknown_session_names_the_open_ones() {
        let host = host();
        let access: &dyn SessionAccess = &host;
        let err = access.with_session("s9", |_| Ok(())).unwrap_err();
        let text = err.to_string();
        assert!(text.contains("s9") && text.contains("s1, s2"), "{text}");
        let failed = access.with_session("s1", |_| -> Result<(), _> {
            Err(ToolError::invalid("/x", "bad"))
        });
        assert!(failed.is_err(), "the closure's error comes back");
    }
}
