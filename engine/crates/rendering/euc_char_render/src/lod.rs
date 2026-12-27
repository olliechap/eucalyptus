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

/// The share of its distance a character must be inside an edge of the table to take the finer
/// LOD there, so one standing on an edge does not swap its mesh every frame. It takes the coarser
/// LOD at the edge itself.
pub const LOD_HYSTERESIS: f32 = 0.1;

/// A character's render LOD. What each draws is its mesh's
/// ([`crate::Characters::set_mesh_lods`]): a mesh with no lighter meshes draws itself at every
/// LOD. Impostors are not built yet, so [`Self::Impostor`] draws as [`Self::Crowd`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CharacterLod {
    /// The full hero mesh, at most [`CharacterLodChain::hero_cap`] of them.
    #[default]
    Hero,
    /// The near mesh.
    Near,
    /// The crowd mesh.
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

/// LOD distances and caps: `r.char.lod_distances_m`, `r.char.hero_cap` and `r.char.near_cap`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterLodChain {
    /// Screen-size distances in metres where the near, crowd and impostor columns of the table
    /// begin.
    pub distances_m: [f32; 3],
    /// Most characters at [`CharacterLod::Hero`]; the rest of those the table puts there drop to
    /// [`CharacterLod::Near`], farthest first.
    pub hero_cap: u32,
    /// Most characters at [`CharacterLod::Near`], the heroes over their cap included; the rest
    /// drop to [`CharacterLod::Crowd`], farthest first. It bounds what a horde around the camera
    /// costs, which the distances alone do not.
    pub near_cap: u32,
}

impl Default for CharacterLodChain {
    fn default() -> Self {
        Self {
            distances_m: [8.0, 25.0, 80.0],
            hero_cap: 8,
            near_cap: 56,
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

    /// How much of a garment is the simulation's at screen-size `distance` (CHAR-48): 1 up to 0.8
    /// of the distance where `tier`'s row of the table leaves the near LOD, 0 from 0.9 of it, and
    /// smooth between, so it is the skinned mesh before the LOD drops it. It is gone before the
    /// distance at which [`LOD_HYSTERESIS`] lets a character come back to the near LOD, too.
    pub fn cloth_share(&self, tier: CharacterTier, distance: f32) -> f32 {
        let edge = match tier {
            CharacterTier::Active => self.distances_m[1],
            CharacterTier::Reduced => self.distances_m[0],
            CharacterTier::Player => self.distances_m[2],
            CharacterTier::Minimal => return 0.0,
        };
        let (whole, gone) = (0.8 * edge, 0.9 * edge);
        if distance.is_nan() || distance >= gone {
            0.0
        } else if distance <= whole {
            1.0
        } else {
            let t = (gone - distance) / (gone - whole);
            t * t * (3.0 - 2.0 * t)
        }
    }

    /// LODs for `characters`, given as `(tier, screen-size distance)`, in the same order. The
    /// table's hero picks over [`Self::hero_cap`] drop to the near LOD, and the near ones over
    /// [`Self::near_cap`] to the crowd LOD: players keep the finer LOD first, then the nearest;
    /// ties keep the earlier character.
    pub fn assign(&self, characters: &[(CharacterTier, f32)]) -> Vec<CharacterLod> {
        let fresh: Vec<_> = characters.iter().map(|(t, d)| (*t, *d, None)).collect();
        self.assign_from(&fresh)
    }

    /// [`Self::assign`] for characters with the LOD each had last frame. One comes to a finer LOD
    /// only [`LOD_HYSTERESIS`] inside its edge, and one inside a cap keeps its place against a
    /// character outside it by the same share, so neither flickers.
    pub fn assign_from(
        &self,
        characters: &[(CharacterTier, f32, Option<CharacterLod>)],
    ) -> Vec<CharacterLod> {
        let mut lods: Vec<CharacterLod> = characters
            .iter()
            .map(|&(tier, distance, last)| self.classify_from(tier, distance, last))
            .collect();
        for (lod, below, cap) in [
            (CharacterLod::Hero, CharacterLod::Near, self.hero_cap),
            (CharacterLod::Near, CharacterLod::Crowd, self.near_cap),
        ] {
            let mut at: Vec<usize> = (0..lods.len()).filter(|k| lods[*k] == lod).collect();
            if at.len() <= cap as usize {
                continue;
            }
            let key = |k: usize| {
                let (tier, distance, last) = characters[k];
                let outside = last.is_some_and(|last| last > lod);
                let handicap = if outside { 1.0 + LOD_HYSTERESIS } else { 1.0 };
                (tier != CharacterTier::Player, distance * handicap)
            };
            at.sort_by(|a, b| {
                let (ka, kb) = (key(*a), key(*b));
                ka.0.cmp(&kb.0).then(ka.1.total_cmp(&kb.1)).then(a.cmp(b))
            });
            for k in at.into_iter().skip(cap as usize) {
                lods[k] = below;
            }
        }
        lods
    }

    /// [`Self::classify`] for a character at `last` in the frame before: a finer LOD than that
    /// only once it is [`LOD_HYSTERESIS`] inside the edge.
    pub fn classify_from(
        &self,
        tier: CharacterTier,
        distance: f32,
        last: Option<CharacterLod>,
    ) -> CharacterLod {
        let lod = self.classify(tier, distance);
        match last {
            Some(last) if lod < last => self
                .classify(tier, distance * (1.0 + LOD_HYSTERESIS))
                .min(last),
            _ => lod,
        }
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

    /// The heroes a small cap turns away count against the near cap, and what is over that is
    /// a crowd body, whatever its distance.
    #[test]
    fn a_horde_at_the_camera_overflows_to_the_crowd() {
        use CharacterLod::*;
        let chain = CharacterLodChain {
            hero_cap: 2,
            near_cap: 3,
            ..CharacterLodChain::default()
        };
        let mut horde: Vec<(CharacterTier, f32)> = (0..10)
            .map(|k| (CharacterTier::Active, 1.0 + k as f32))
            .collect();
        horde.push((CharacterTier::Player, 24.0));
        let lods = chain.assign(&horde);
        let count = |l| lods.iter().filter(|x| **x == l).count();
        assert_eq!((count(Hero), count(Near), count(Crowd)), (2, 3, 6));
        assert_eq!(lods[10], Hero, "a player keeps the finest place");
        assert_eq!(&lods[..5], &[Hero, Near, Near, Near, Crowd]);
    }

    /// A character on an edge, or on the end of a cap, keeps last frame's LOD until it is
    /// clearly past it.
    #[test]
    fn a_character_on_an_edge_does_not_flicker() {
        use CharacterLod::*;
        let chain = CharacterLodChain::default();
        let active = CharacterTier::Active;
        let mut last = None;
        let mut seen = Vec::new();
        for d in [7.9, 8.1, 7.9, 7.6, 7.3, 7.2, 8.1] {
            let lod = chain.classify_from(active, d, last);
            last = Some(lod);
            seen.push(lod);
        }
        assert_eq!(seen, [Hero, Near, Near, Near, Near, Hero, Near]);
        // From far to close in one frame passes every edge at once.
        assert_eq!(chain.classify_from(active, 2.0, Some(Impostor)), Hero);
        assert_eq!(chain.classify_from(active, 24.0, Some(Impostor)), Crowd);

        let one = CharacterLodChain {
            hero_cap: 1,
            ..chain
        };
        let pair =
            |a: f32, b: f32| one.assign_from(&[(active, a, Some(Hero)), (active, b, Some(Near))]);
        assert_eq!(pair(5.0, 4.9), [Hero, Near]);
        assert_eq!(pair(5.0, 4.0), [Near, Hero]);
    }

    /// A garment is all skinned mesh wherever the LOD could draw it as one, either way across the
    /// edge.
    #[test]
    fn the_share_ends_before_the_lod_does() {
        let chain = CharacterLodChain::default();
        for (tier, edge) in [
            (CharacterTier::Active, 25.0f32),
            (CharacterTier::Reduced, 8.0),
            (CharacterTier::Player, 80.0),
        ] {
            let mut last = 1.0;
            for k in 0..=1200u16 {
                let distance = edge * f32::from(k) * 0.001;
                let share = chain.cloth_share(tier, distance);
                assert!((0.0..=1.0).contains(&share) && share <= last, "{distance}");
                last = share;
                if share > 0.0 {
                    for from in [None, Some(CharacterLod::Near), Some(CharacterLod::Crowd)] {
                        let lod = chain.classify_from(tier, distance, from);
                        assert!(lod <= CharacterLod::Near, "{tier:?} at {distance}: {lod:?}");
                    }
                }
            }
            assert_eq!(chain.cloth_share(tier, 0.8 * edge), 1.0);
            assert_eq!(chain.cloth_share(tier, 0.9 * edge), 0.0);
            let middle = chain.cloth_share(tier, 0.85 * edge);
            assert!((middle - 0.5).abs() < 1e-3, "{middle}");
            assert_eq!(chain.cloth_share(tier, f32::NAN), 0.0);
        }
        assert_eq!(chain.cloth_share(CharacterTier::Minimal, 0.0), 0.0);
        let none = CharacterLodChain {
            distances_m: [0.0; 3],
            ..chain
        };
        assert_eq!(none.cloth_share(CharacterTier::Active, 0.0), 0.0);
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
