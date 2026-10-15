//! Hot reload of a gameplay dynamic library, with the ECS snapshot kept across the swap.
//!
//! Visual-script gates stay here. WASM is not in this tree.

#![forbid(unsafe_code)]

use std::path::Path;

use mer_ecs::World;
use mer_platform::DynLib;

pub struct ScriptHost {
    generation: u64,
    preserved: Option<String>,
    loaded_version: Option<u32>,
    loaded: Option<DynLib>,
}

impl Default for ScriptHost {
    fn default() -> Self {
        Self {
            generation: 0,
            preserved: None,
            loaded_version: None,
            loaded: None,
        }
    }
}

impl ScriptHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn capture(&mut self, entities_ron: &str) {
        self.preserved = Some(entities_ron.to_string());
    }

    pub fn reload(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn preserved(&self) -> Option<&str> {
        self.preserved.as_deref()
    }

    pub fn loaded_version(&self) -> Option<u32> {
        self.loaded_version
    }

    /// Load a gameplay cdylib that exports `mer_game_version() -> u32`.
    pub fn load_game(&mut self, path: &Path) -> Result<u32, String> {
        let lib = DynLib::open(path).map_err(|err| err.to_string())?;
        let version = lib
            .symbol_u32(b"mer_game_version")
            .map_err(|err| err.to_string())?;
        self.loaded = Some(lib);
        self.loaded_version = Some(version);
        self.generation = self.generation.saturating_add(1);
        Ok(version)
    }

    /// Snapshot the world, swap the library, then restore the snapshot.
    pub fn reload_preserving(&mut self, path: &Path, world: &mut World) -> Result<u32, String> {
        let snap = world.snapshot_ron().map_err(|err| err.to_string())?;
        self.capture(&snap);
        self.loaded = None;
        let version = self.load_game(path)?;
        world.restore_ron(&snap).map_err(|err| err.to_string())?;
        Ok(version)
    }
}

pub trait GamePlugin {
    fn name(&self) -> &'static str;
    fn version(&self) -> u32;
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptNode {
    Gate {
        name: String,
        open: bool,
    },
    SetNumber {
        name: String,
        value: f32,
    },
    /// Writes `height * per_metre` while the gate is open. This is not a place.
    Wind {
        name: String,
        height: f32,
        per_metre: f32,
    },
}

#[derive(Clone, Debug, Default)]
pub struct VisualScript {
    pub nodes: Vec<ScriptNode>,
}

impl VisualScript {
    pub fn eval(&self) -> Vec<(String, f32)> {
        let mut open = true;
        let mut out = Vec::new();
        for node in &self.nodes {
            match node {
                ScriptNode::Gate { open: gate, .. } => open = *gate,
                ScriptNode::SetNumber { name, value } if open => out.push((name.clone(), *value)),
                ScriptNode::SetNumber { .. } => {}
                ScriptNode::Wind {
                    name,
                    height,
                    per_metre,
                } if open => out.push((name.clone(), height * per_metre)),
                ScriptNode::Wind { .. } => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_ecs::{Component, WorldDesc};
    use std::process::Command;

    #[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Hit(i32);
    impl Component for Hit {}

    #[test]
    fn reload_keeps_the_snapshot_and_gates_block_numbers() {
        let world = World::new(WorldDesc::default());
        let snap = world.snapshot_entities().unwrap();
        let mut host = ScriptHost::new();
        host.capture(&snap);
        assert_eq!(host.reload(), 1);
        assert_eq!(host.preserved(), Some(snap.as_str()));
        let script = VisualScript {
            nodes: vec![
                ScriptNode::Gate {
                    name: "gate".into(),
                    open: false,
                },
                ScriptNode::SetNumber {
                    name: "speed".into(),
                    value: 2.0,
                },
                ScriptNode::Gate {
                    name: "later".into(),
                    open: true,
                },
                ScriptNode::SetNumber {
                    name: "speed".into(),
                    value: 4.0,
                },
            ],
        };
        assert_eq!(script.eval(), vec![("speed".into(), 4.0)]);
        let wind = VisualScript {
            nodes: vec![
                ScriptNode::Gate {
                    name: "open".into(),
                    open: true,
                },
                ScriptNode::Wind {
                    name: "gust".into(),
                    height: 10.0,
                    per_metre: 0.2,
                },
            ],
        };
        assert_eq!(wind.eval(), vec![("gust".into(), 2.0)]);
    }

    #[test]
    fn hot_reload_swaps_the_dylib_and_keeps_ecs_state() {
        let dir = std::env::temp_dir().join(format!("eucalyptus-script-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v1 = dir.join("game_v1.rs");
        let v2 = dir.join("game_v2.rs");
        std::fs::write(
            &v1,
            "#[no_mangle]\npub extern \"C\" fn mer_game_version() -> u32 { 1 }\n",
        )
        .unwrap();
        std::fs::write(
            &v2,
            "#[no_mangle]\npub extern \"C\" fn mer_game_version() -> u32 { 2 }\n",
        )
        .unwrap();
        let lib1 = dir.join("libgame_v1.so");
        let lib2 = dir.join("libgame_v2.so");
        compile_cdylib(&v1, &lib1);
        compile_cdylib(&v2, &lib2);

        let mut world = World::new(WorldDesc::default());
        world.register_reflected::<Hit>("Hit");
        let entity = world.spawn();
        world.insert(entity, Hit(7)).unwrap();
        let mut host = ScriptHost::new();
        assert_eq!(host.load_game(&lib1).unwrap(), 1);
        assert_eq!(host.loaded_version(), Some(1));
        assert_eq!(host.reload_preserving(&lib2, &mut world).unwrap(), 2);
        assert_eq!(host.loaded_version(), Some(2));
        assert_eq!(host.generation(), 2);
        assert!(host.preserved().unwrap().contains("Hit"));
        assert_eq!(world.get::<Hit>(entity).copied(), Some(Hit(7)));
        struct Plug;
        impl GamePlugin for Plug {
            fn name(&self) -> &'static str {
                "game"
            }
            fn version(&self) -> u32 {
                2
            }
        }
        let plug = Plug;
        assert_eq!(plug.name(), "game");
        assert_eq!(plug.version(), host.loaded_version().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn compile_cdylib(src: &Path, out: &Path) {
        let status = Command::new("rustc")
            .arg("--crate-type")
            .arg("cdylib")
            .arg("-o")
            .arg(out)
            .arg(src)
            .status()
            .expect("rustc");
        assert!(status.success(), "rustc cdylib failed");
    }
}
