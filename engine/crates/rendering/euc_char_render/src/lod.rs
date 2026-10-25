//! [`CharacterLodChain`]: which LOD each character draws at, from the module spec's table of
//! population tier against camera distance, with the hero cap.
//!
//! The distance is a screen-size distance: the camera distance scaled by how much of the
//! screen the view's projection spreads a metre over, against [`REFERENCE_FOV_Y_DEG`]. At that
//! field of view it is the camera distance, so the table's metres hold; a zoomed view (a scope
//! at 15°) shows a far character as large as a near one and picks the near one's LOD.

use euc_renderer::{Projection, View};

/// The vertical field of view at which a screen-size distance equals the camera distance.
pub const REFERENCE_FOV_Y_DEG: f32 = 60.0;

/// A character's render LOD. Only the hero path is built: every LOD draws the character's own
/// mesh on geometry's skinning path until the near meshes, animation-texture crowds and
/// impostors exist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CharacterLod {
    /// The full hero mesh, at most [`CharacterLodChain::hero_cap`] of them.
    #[default]
    Hero,
    /// The near mesh.
    Near,
    /// Skinned from animation textures (crowds).
    Crowd,
    /// An impostor quad.
    Impostor,
}

impl CharacterLod {
    pub const ALL: [Self; 4] = [Self::Hero, Self::Near, Self::Crowd, Self::Impostor];

    /// 0 for the hero LOD to 3 for the impostor.
    pub fn index(self) -> u8 {
        self as u8
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hero => "lod0",
            Self::Near => "lod1",
            Self::Crowd => "lod2",
            Self::Impostor => "lod3",
        }
    }
}

/// Which row of the LOD table a character uses: its population tier, or a player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CharacterTier {
    /// A population member with its full brain, and any character that is not in a population.
    #[default]
    Active,
    Reduced,
    /// Never higher than the impostor.
    Minimal,
    /// A player, in any mode.
    Player,
}

/// LOD distances and the hero cap: `r.char.lod_distances_m` and `r.char.hero_cap`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterLodChain {
    /// Screen-size distances in metres where the near, crowd and impostor columns of the table
    /// begin.
    pub distances_m: [f32; 3],
    /// Most characters at [`CharacterLod::Hero`]; the rest of those the table puts there drop to
    /// [`CharacterLod::Near`], farthest first.
    pub hero_cap: u32,
}

impl Default for CharacterLodChain {
    fn default() -> Self {
        Self {
            distances_m: [8.0, 25.0, 80.0],
            hero_cap: 8,
        }
    }
}

impl CharacterLodChain {
    /// Parses `r.char.lod_distances_m`: three increasing, non-negative numbers in metres,
    /// separated by commas.
    pub fn parse_distances(text: &str) -> Option<[f32; 3]> {
        let parts: Vec<f32> = text
            .split(',')
            .map(|part| part.trim().parse::<f32>().ok())
            .collect::<Option<_>>()?;
        let distances: [f32; 3] = parts.try_into().ok()?;
        let valid = distances.iter().all(|d| d.is_finite() && *d >= 0.0)
            && distances[0] <= distances[1]
            && distances[1] <= distances[2];
        valid.then_some(distances)
    }

    /// The table's LOD for `tier` at screen-size `distance` metres, before the hero cap.
    pub fn classify(&self, tier: CharacterTier, distance: f32) -> CharacterLod {
        use CharacterLod::*;
        let column = self
            .distances_m
            .iter()
            .take_while(|edge| distance >= **edge)
            .count();
        let row = match tier {
            CharacterTier::Active => [Hero, Near, Crowd, Impostor],
            CharacterTier::Reduced => [Near, Crowd, Crowd, Impostor],
            CharacterTier::Minimal => [Impostor; 4],
            CharacterTier::Player => [Hero, Hero, Near, Crowd],
        };
        // A distance that is not a number is treated as far.
        if distance.is_nan() {
            return row[3];
        }
        row[column]
    }

    /// LODs for `characters`, given as `(tier, screen-size distance)`, in the same order. The
    /// table's hero picks over [`Self::hero_cap`] drop to the near LOD: players keep the hero
    /// LOD first, then the nearest; ties keep the earlier character.
    pub fn assign(&self, characters: &[(CharacterTier, f32)]) -> Vec<CharacterLod> {
        let mut lods: Vec<CharacterLod> = characters
            .iter()
            .map(|(tier, distance)| self.classify(*tier, *distance))
            .collect();
        let mut heroes: Vec<usize> = (0..lods.len())
            .filter(|k| lods[*k] == CharacterLod::Hero)
            .collect();
        heroes.sort_by(|a, b| {
            let key = |k: usize| (characters[k].0 != CharacterTier::Player, characters[k].1);
            let (ka, kb) = (key(*a), key(*b));
            ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(a.cmp(b))
        });
        for k in heroes.into_iter().skip(self.hero_cap as usize) {
            lods[k] = CharacterLod::Near;
        }
        lods
    }
}

/// The screen-size distance of a point `distance` metres from `view`'s camera: the distance
/// scaled by the view's field of view against [`REFERENCE_FOV_Y_DEG`]. An orthographic view
/// uses the distance at which the reference field of view shows its height.
pub fn screen_distance(view: &View, distance: f32) -> f32 {
    let reference = (REFERENCE_FOV_Y_DEG.to_radians() * 0.5).tan();
    match view.projection {
        Projection::Perspective { fov_y, .. } => distance * (fov_y * 0.5).tan() / reference,
        Projection::Orthographic { height, .. } => height * 0.5 / reference,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_math::WorldPos;
    use euc_renderer::ViewId;

    #[test]
    fn lod_table_classifies_by_screen_size() {
        use CharacterLod::*;
        let chain = CharacterLodChain::default();
        // Each row of the module spec's table, one distance per column.
        let columns = [4.0, 8.0, 30.0, 80.0];
        let rows = [
            (CharacterTier::Active, [Hero, Near, Crowd, Impostor]),
            (CharacterTier::Reduced, [Near, Crowd, Crowd, Impostor]),
            (CharacterTier::Minimal, [Impostor; 4]),
            (CharacterTier::Player, [Hero, Hero, Near, Crowd]),
        ];
        for (tier, want) in rows {
            let got: Vec<CharacterLod> = columns.iter().map(|d| chain.classify(tier, *d)).collect();
            assert_eq!(got, want, "{tier:?}");
        }
        assert_eq!(chain.classify(CharacterTier::Active, f32::NAN), Impostor);

        // The same character 40 m away: a crowd body at 60°, the near mesh through a 15° scope.
        let view = |fov_deg: f32| {
            View::perspective(ViewId(0), WorldPos::ORIGIN, fov_deg.to_radians(), 256, 256)
        };
        let wide = screen_distance(&view(REFERENCE_FOV_Y_DEG), 40.0);
        assert!((wide - 40.0).abs() < 1e-3);
        assert_eq!(chain.classify(CharacterTier::Active, wide), Crowd);
        let scoped = screen_distance(&view(15.0), 40.0);
        assert!((8.0..25.0).contains(&scoped), "{scoped}");
        assert_eq!(chain.classify(CharacterTier::Active, scoped), Near);

        // Hero cap: ten active characters inside 8 m keep the nearest eight; a player keeps the
        // hero LOD before any of them.
        let mut close: Vec<(CharacterTier, f32)> = (0..10)
            .map(|k| (CharacterTier::Active, 7.0 - k as f32 * 0.5))
            .collect();
        let lods = chain.assign(&close);
        assert_eq!(lods.iter().filter(|l| **l == Hero).count(), 8);
        assert_eq!(&lods[..2], &[Near, Near], "the two farthest drop");
        close.push((CharacterTier::Player, 7.5));
        let lods = chain.assign(&close);
        assert_eq!(lods[10], Hero);
        assert_eq!(&lods[..3], &[Near, Near, Near]);
        let competitive = CharacterLodChain {
            hero_cap: 1,
            ..chain
        };
        let lods = competitive.assign(&close);
        assert_eq!(lods.iter().filter(|l| **l == Hero).count(), 1);
        assert_eq!(lods[10], Hero);
    }

    #[test]
    fn lod_distances_parse_and_refuse_bad_lists() {
        assert_eq!(
            CharacterLodChain::parse_distances("8, 25, 80"),
            Some([8.0, 25.0, 80.0])
        );
        assert_eq!(
            CharacterLodChain::parse_distances("4,12.5,40"),
            Some([4.0, 12.5, 40.0])
        );
        for bad in [
            "",
            "8, 25",
            "8, 25, 80, 120",
            "25, 8, 80",
            "-1, 2, 3",
            "a, b, c",
        ] {
            assert_eq!(CharacterLodChain::parse_distances(bad), None, "{bad:?}");
        }
    }
}
