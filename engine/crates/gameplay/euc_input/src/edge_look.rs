//! Mouse look without capturing the mouse (PLAT-43). A browser can refuse to capture it, most
//! often for a game inside another site's page. The cursor then stays free, and near an edge of
//! the screen it turns the view that way, faster the closer it is.

use euc_reflect::settings::SettingValue;

/// `input.mouse.edge_look_speed`.
pub const EDGE_LOOK_SPEED_KEY: &str = "input.mouse.edge_look_speed";

/// How a free mouse turns the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeLook {
    /// How far in from each edge the view turns, as a share of the way from the edge to the
    /// middle, 0 to 1.
    pub edge: f32,
    /// How fast it turns with the cursor at the edge, degrees a second. 0 turns it off.
    pub deg_per_s: f32,
}

impl Default for EdgeLook {
    fn default() -> Self {
        Self {
            edge: 0.5,
            deg_per_s: 180.0,
        }
    }
}

impl EdgeLook {
    /// Reads `input.mouse.edge_look_speed`; missing, the default.
    pub fn from_settings(get: impl Fn(&str) -> Option<SettingValue>) -> Self {
        let speed = get(EDGE_LOOK_SPEED_KEY)
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite());
        let default = Self::default();
        Self {
            deg_per_s: speed.map_or(default.deg_per_s, |v| v.clamp(0.0, 720.0) as f32),
            ..default
        }
    }

    /// How fast the view turns with the cursor at `cursor` on a screen of `size`, both in the
    /// same pixels from the top left: degrees a second, right and down. Nothing in the middle,
    /// rising evenly to the full speed at the edge.
    pub fn turn(&self, cursor: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let edge = self.edge.clamp(0.01, 1.0);
        std::array::from_fn(|i| {
            if !cursor[i].is_finite() || size[i] <= 0.0 {
                return 0.0;
            }
            let from_middle = (cursor[i] / size[i] * 2.0 - 1.0).clamp(-1.0, 1.0);
            let share = ((from_middle.abs() - (1.0 - edge)) / edge).max(0.0);
            self.deg_per_s * share.copysign(from_middle)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_turns_only_near_an_edge_and_fastest_at_it() {
        let look = EdgeLook::default();
        let size = [800.0, 600.0];
        assert_eq!(look.turn([400.0, 300.0], size), [0.0, 0.0]);
        assert_eq!(look.turn([590.0, 160.0], size), [0.0, 0.0]);
        assert_eq!(look.turn([800.0, 0.0], size), [180.0, -180.0]);
        assert_eq!(look.turn([0.0, 300.0], size), [-180.0, 0.0]);
        let half = look.turn([700.0, 300.0], size)[0];
        assert!((half - 90.0).abs() < 1e-3, "{half}");
        // Past the edge is no faster, and a cursor nobody knows turns nothing.
        assert_eq!(look.turn([9000.0, 300.0], size)[0], 180.0);
        assert_eq!(look.turn([f32::NAN, 300.0], [0.0, 0.0]), [0.0, 0.0]);
    }

    #[test]
    fn its_speed_is_the_players_and_zero_is_off() {
        let at = |v: f64| {
            let get = |key: &str| (key == EDGE_LOOK_SPEED_KEY).then_some(SettingValue::Float(v));
            EdgeLook::from_settings(get).turn([1.0, 0.5], [1.0, 1.0])[0]
        };
        assert_eq!(at(90.0), 90.0);
        assert_eq!(at(0.0), 0.0);
        assert_eq!(at(f64::NAN), 180.0);
        assert_eq!(EdgeLook::from_settings(|_| None), EdgeLook::default());
    }
}
