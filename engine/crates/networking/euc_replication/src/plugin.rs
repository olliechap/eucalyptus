//! The kernel plugin. It registers nothing yet: the registry, schedules and systems arrive
//! with REPL-02 and REPL-03.

use euc_kernel::{App, EnginePlugin};

use crate::ReplicationConfig;

/// The plugin's name in the kernel.
pub const REPLICATION_PLUGIN: &str = "euc.replication";

/// What this process is in a networked session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NetRole {
    DedicatedServer,
    ListenServer,
    Client,
    Gateway,
    Shard,
    ReplayPlayback,
}

/// Replication's kernel plugin. Add [`euc_transport::TransportPlugin`] first.
pub struct ReplicationPlugin {
    pub role: NetRole,
    pub config: ReplicationConfig,
}

impl ReplicationPlugin {
    /// A plugin for `role` with the settings file's defaults.
    pub fn new(role: NetRole) -> Self {
        Self {
            role,
            config: ReplicationConfig::default(),
        }
    }
}

impl EnginePlugin for ReplicationPlugin {
    fn name(&self) -> &'static str {
        REPLICATION_PLUGIN
    }

    fn dependencies(&self) -> &'static [&'static str] {
        &[euc_transport::TRANSPORT_PLUGIN]
    }

    fn build(&self, _app: &mut App) {
        tracing::info!(role = ?self.role, "replication plugin added; it registers nothing yet");
    }
}
