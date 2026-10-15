//! Headless session for ecs, frame capture, input replay, and metrics.
//! This crate does not open a socket.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use mer_ecs::{Entity, World, WorldDesc};
use mer_platform::InputEvent;

pub struct HeadlessSession {
    world: World,
    frame: Vec<u8>,
    width: u32,
    height: u32,
    events: Vec<InputEvent>,
    metrics: BTreeMap<String, u64>,
}

impl HeadlessSession {
    pub fn new() -> Self {
        Self {
            world: World::new(WorldDesc::default()),
            frame: Vec::new(),
            width: 0,
            height: 0,
            events: Vec::new(),
            metrics: BTreeMap::new(),
        }
    }

    pub fn ecs_spawn(&mut self) -> Entity {
        self.world.spawn()
    }

    pub fn ecs_alive(&self) -> usize {
        self.world.alive_count()
    }

    pub fn ecs_add_system(&mut self, name: &'static str) {
        self.world.add_system(name, |_| {});
    }

    /// System graph and conflict report. No Tracy or ECS storage type leaves this crate.
    pub fn ecs_agent_surface(&self) -> String {
        self.world.agent_surface()
    }

    pub fn capture_frame(&mut self, width: u32, height: u32, rgba: &[u8]) {
        self.width = width;
        self.height = height;
        self.frame = rgba.to_vec();
    }

    pub fn frame(&self) -> &[u8] {
        &self.frame
    }

    pub fn frame_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn replay(&mut self, events: &[InputEvent]) {
        self.events.extend(events.iter().cloned());
    }

    pub fn replayed(&self) -> &[InputEvent] {
        &self.events
    }

    pub fn set_metric(&mut self, name: &str, value: u64) {
        self.metrics.insert(name.to_string(), value);
    }

    pub fn metric(&self, name: &str) -> u64 {
        self.metrics.get(name).copied().unwrap_or(0)
    }

    /// Always false. No listener is bound.
    pub fn listening(&self) -> bool {
        false
    }

    pub fn place(&mut self, name: &str, position: [f32; 3]) {
        self.metrics.insert(format!("place:{name}"), 1);
        let _ = position;
        self.ecs_spawn();
    }

    pub fn edit_asset(&mut self, path: &str, note: &str) {
        self.metrics
            .insert(format!("asset:{path}"), note.len() as u64);
    }

    pub fn run_pie(&mut self, ticks: u64) {
        let frame = self.metric("pie.ticks").saturating_add(ticks);
        self.set_metric("pie.ticks", frame);
    }
}

impl Default for HeadlessSession {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_platform::{KeyCode, Modifiers};

    #[test]
    fn session_spawn_capture_replay_and_metric_without_a_port() {
        let mut session = HeadlessSession::new();
        session.ecs_spawn();
        assert_eq!(session.ecs_alive(), 1);
        session.capture_frame(1, 1, &[1, 2, 3, 4]);
        assert_eq!(session.frame(), &[1, 2, 3, 4]);
        session.replay(&[InputEvent::KeyDown {
            key: KeyCode::Space,
            mods: Modifiers {
                ctrl: false,
                shift: false,
                alt: false,
            },
        }]);
        assert_eq!(session.replayed().len(), 1);
        session.set_metric("frames", 3);
        assert_eq!(session.metric("frames"), 3);
        assert!(!session.listening());
        session.place("prop", [1.0, 0.0, 0.0]);
        session.edit_asset("prop.ron", "scale");
        session.run_pie(4);
        assert_eq!(session.metric("pie.ticks"), 4);
        assert_eq!(session.ecs_alive(), 2);
        session.ecs_add_system("draw");
        let surface = session.ecs_agent_surface();
        assert!(surface.contains("draw"));
        assert!(surface.contains("\"alive\":2"));
    }
}
