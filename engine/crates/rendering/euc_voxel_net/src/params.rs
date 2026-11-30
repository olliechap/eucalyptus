//! The server's tunable caps: `voxel.net_*` in `voxel.settings.ron`.

use euc_reflect::settings::SettingValue;

use crate::MAX_EDITS_PER_REQUEST;

/// `voxel.net_max_edits_per_request` (live): the edits one request may carry, 1 to 43.
pub const NET_MAX_EDITS_PER_REQUEST: &str = "voxel.net_max_edits_per_request";
/// `voxel.net_max_edit_area` (live): the pixels in one edit's clipped box; a request may hold
/// four times this.
pub const NET_MAX_EDIT_AREA: &str = "voxel.net_max_edit_area";
/// `voxel.net_pixels_per_s` (live): a client's edit budget a second, each edit's area plus 256
/// for each region it touches, with a burst of 2 s on the server.
pub const NET_PIXELS_PER_S: &str = "voxel.net_pixels_per_s";
/// `voxel.net_edits_kbps` (live): the KB a second (1,024 bytes) all voxel edit batches may take
/// on each link.
pub const NET_EDITS_KBPS: &str = "voxel.net_edits_kbps";
/// `voxel.net_catchup_kbps` (live): the KB a second each client's catch-up pages may take
/// (VOX-08e, V9).
pub const NET_CATCHUP_KBPS: &str = "voxel.net_catchup_kbps";

/// The server's caps, sent to clients in each field's descriptor so an honest client keeps
/// within them. The defaults are the settings' defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoxelNetParams {
    pub max_edits_per_request: u32,
    pub max_edit_area: u32,
    pub pixels_per_s: u32,
    pub edits_kbps: u32,
    pub catchup_kbps: u32,
}

impl Default for VoxelNetParams {
    fn default() -> Self {
        Self {
            max_edits_per_request: 16,
            max_edit_area: 1024,
            pixels_per_s: 8192,
            edits_kbps: 16,
            catchup_kbps: 16,
        }
    }
}

impl VoxelNetParams {
    /// Applies one of the `voxel.net_*` settings. True when the key is one of them and the value
    /// fits its range.
    pub fn apply_setting(&mut self, key: &str, value: &SettingValue) -> bool {
        let int = |min: i64, max: i64| match value {
            SettingValue::Int(v) if (min..=max).contains(v) => Some(*v as u32),
            _ => None,
        };
        let slot = match key {
            NET_MAX_EDITS_PER_REQUEST => int(1, i64::from(MAX_EDITS_PER_REQUEST))
                .map(|v| (&mut self.max_edits_per_request, v)),
            NET_MAX_EDIT_AREA => int(1, 65_536).map(|v| (&mut self.max_edit_area, v)),
            NET_PIXELS_PER_S => int(512, 1 << 20).map(|v| (&mut self.pixels_per_s, v)),
            NET_EDITS_KBPS => int(1, 256).map(|v| (&mut self.edits_kbps, v)),
            NET_CATCHUP_KBPS => int(1, 256).map(|v| (&mut self.catchup_kbps, v)),
            _ => None,
        };
        match slot {
            Some((field, v)) => {
                *field = v;
                true
            }
            None => false,
        }
    }
}
