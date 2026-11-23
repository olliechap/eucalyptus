//! The volume domain (MAT-16): a Volume material says what a participating medium (fog,
//! smoke, cloud) is at one point in space: its density (extinction per metre), its
//! single-scattering albedo and the light it gives off. A compute stage its caller registers
//! (environment's froxel inject and cloud march) owns everything else: which points, the
//! lighting, the march. It calls [`crate::VOLUME_TEMPLATE_WGSL`]'s `mat_volume_medium` at each
//! point and integrates with `mat_volume_add`, whose CPU twin is [`twin`].
//!
//! Environment's volumetric fog (ENV-05) is not built yet; `tests/volume.rs` drives the domain
//! through a stage of its own.

use euc_rhi::{BindGroup, BindGroupLayoutDesc, ContentHash, PipelineHandle};

use crate::compile::{CompiledGraph, LineOrigin, ShaderVariant};
use crate::MaterialError;

/// What a caller registers to evaluate volume materials: a compute shader that owns groups 1
/// and 2.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeStage {
    /// `[a-z0-9_]{1,32}`. Part of pipeline labels.
    pub name: String,
    /// Declares only group 1 and group 2 bindings, and defines the `@compute` entry `entry`,
    /// which calls `mat_volume_medium(world, time)` at the points it needs and may integrate
    /// with `mat_volume_begin` and `mat_volume_add`. It may read `u_view` (group 0) and
    /// `u_mat.header`. It must not declare group 0 or 3 bindings.
    pub wgsl: String,
    pub entry: String,
    /// Group 1: the stage's own data, such as the volume it writes.
    pub layout: BindGroupLayoutDesc,
    /// Group 2: what the stage reads, such as the points or the lights.
    pub inputs_layout: BindGroupLayoutDesc,
}

impl VolumeStage {
    /// The checks `add_volume_stage` makes before compiling anything.
    pub(crate) fn check(&self) -> Result<(), MaterialError> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 32
            && self
                .name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !name_ok {
            return Err(MaterialError::Format(format!(
                "volume stage name {:?} must match [a-z0-9_]{{1,32}}",
                self.name
            )));
        }
        if self.entry.is_empty() {
            return Err(MaterialError::Format(format!(
                "volume stage {} needs a compute entry",
                self.name
            )));
        }
        for group in [0, 3] {
            if self.wgsl.contains(&format!("@group({group})")) {
                return Err(MaterialError::Format(format!(
                    "volume stage {} declares @group({group}); a stage owns groups 1 and 2 only",
                    self.name
                )));
            }
        }
        if !self.wgsl.contains("@compute") || !self.wgsl.contains(&format!("fn {}(", self.entry)) {
            return Err(MaterialError::Format(format!(
                "volume stage {} does not define the @compute entry {}",
                self.name, self.entry
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VolumeStageId(pub u32);

/// What a caller binds to dispatch one material instance with one stage this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeDispatch {
    pub pipeline: PipelineHandle,
    /// Group 3.
    pub bind_group: BindGroup,
    /// The `standard.volume` fallback while the instance's own pipeline compiles.
    pub fallback: bool,
}

/// The text the RHI compiles for one volume stage: `compiled.wgsl`, a line
/// `// volume stage <name>`, then the stage's WGSL. Its hash names the pipeline's shader.
pub fn volume_module(compiled: &CompiledGraph, stage: &VolumeStage) -> (String, ContentHash) {
    debug_assert_eq!(compiled.variant, ShaderVariant::Raster);
    let mut text = compiled.wgsl.clone();
    text.push_str(&format!("// volume stage {}\n", stage.name));
    text.push_str(&stage.wgsl);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let hash = ContentHash::of(text.as_bytes());
    (text, hash)
}

/// `compiled` completed for `stage`: the module [`volume_module`] gives, with the stage's
/// lines in the source map as `volume_stage.<name>`, so an error in the stage names it and its
/// line.
pub(crate) fn stage_compiled(compiled: &CompiledGraph, stage: &VolumeStage) -> CompiledGraph {
    let (wgsl, hash) = volume_module(compiled, stage);
    let mut out = compiled.clone();
    out.source_map.lines.push(LineOrigin::Generated);
    let name = format!("volume_stage.{}", stage.name);
    for line in 1..=stage.wgsl.lines().count() as u32 {
        out.source_map.lines.push(LineOrigin::Include {
            name: name.clone(),
            line,
        });
    }
    out.wgsl = wgsl;
    out.hash = hash;
    out
}

/// The CPU twin of [`crate::VOLUME_TEMPLATE_WGSL`], term for term.
pub mod twin {
    /// Below this density a step is treated as empty of extinction: its light is the source
    /// times the length (`VOLUME_MIN_DENSITY`).
    pub const MIN_DENSITY: f32 = 1e-6;

    /// What the medium is at one point.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Medium {
        /// Extinction per metre.
        pub density: f32,
        /// Single-scattering albedo, per channel.
        pub albedo: [f32; 3],
        /// Radiance given off per metre.
        pub emission: [f32; 3],
    }

    /// `mat_volume_medium`'s clamps on a material's answer: density and emission at least 0,
    /// albedo between 0 and 1.
    pub fn sample(density: f32, albedo: [f32; 3], emission: [f32; 3]) -> Medium {
        Medium {
            density: density.max(0.0),
            albedo: albedo.map(|c| c.clamp(0.0, 1.0)),
            emission: emission.map(|c| c.max(0.0)),
        }
    }

    /// `mat_volume_transmittance`: how much light gets through `step_m` metres of a medium of
    /// `density`.
    pub fn transmittance(density: f32, step_m: f32) -> f32 {
        (-density * step_m.max(0.0)).exp()
    }

    /// `MatVolumeIntegration`: a march front to back from the eye.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Integration {
        /// Light from the media so far that reaches the start of the march.
        pub radiance: [f32; 3],
        /// How much of what lies beyond still reaches the start.
        pub transmittance: f32,
    }

    impl Default for Integration {
        /// `mat_volume_begin`: nothing yet, everything gets through.
        fn default() -> Self {
            Self {
                radiance: [0.0; 3],
                transmittance: 1.0,
            }
        }
    }

    impl Integration {
        /// `mat_volume_add`: one step of `step_m` metres through `medium`, lit by `light`
        /// (the light arriving at the step, times the phase function, per unit of
        /// scattering). The step's source (in-scatter plus emission) is integrated exactly
        /// for a medium that is constant over the step.
        pub fn add(&mut self, medium: Medium, light: [f32; 3], step_m: f32) {
            let step = step_m.max(0.0);
            let t = transmittance(medium.density, step);
            for (i, radiance) in self.radiance.iter_mut().enumerate() {
                let source = medium.albedo[i] * medium.density * light[i] + medium.emission[i];
                let through = if medium.density > MIN_DENSITY {
                    source * (1.0 - t) / medium.density
                } else {
                    source * step
                };
                *radiance += self.transmittance * through;
            }
            self.transmittance *= t;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::twin::*;
    use super::*;

    fn stage() -> VolumeStage {
        VolumeStage {
            name: "unit".into(),
            wgsl: "@compute @workgroup_size(1) fn cs_unit() {}".into(),
            entry: "cs_unit".into(),
            layout: BindGroupLayoutDesc::new("unit.data", Vec::new()),
            inputs_layout: BindGroupLayoutDesc::new("unit.inputs", Vec::new()),
        }
    }

    #[test]
    fn a_stage_is_checked_before_anything_compiles() {
        assert!(stage().check().is_ok());
        type Change = fn(&mut VolumeStage);
        let cases: [(Change, &str); 6] = [
            (|s| s.name = "Bad Name".into(), "must match"),
            (|s| s.name = String::new(), "must match"),
            (|s| s.entry = String::new(), "needs a compute entry"),
            (|s| s.entry = "cs_other".into(), "@compute entry cs_other"),
            (
                |s| s.wgsl.push_str("\n@group(0) @binding(0) var x: sampler;"),
                "@group(0)",
            ),
            (|s| s.wgsl = "fn cs_unit() {}".into(), "@compute entry"),
        ];
        for (change, want) in cases {
            let mut bad = stage();
            change(&mut bad);
            match bad.check() {
                Err(MaterialError::Format(message)) => {
                    assert!(message.contains(want), "{message}")
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn the_twin_constants_match_the_template() {
        assert!(crate::VOLUME_TEMPLATE_WGSL.contains("const VOLUME_MIN_DENSITY: f32 = 1e-6;"));
        assert_eq!(MIN_DENSITY, 1e-6);
        for name in [
            "fn mat_volume_medium(",
            "fn mat_volume_transmittance(",
            "fn mat_volume_begin(",
            "fn mat_volume_add(",
        ] {
            assert!(crate::VOLUME_TEMPLATE_WGSL.contains(name), "{name}");
        }
    }

    #[test]
    fn a_medium_is_clamped_into_range() {
        let m = sample(-1.0, [2.0, -0.5, 0.25], [-3.0, 0.0, 4.0]);
        assert_eq!(m.density, 0.0);
        assert_eq!(m.albedo, [1.0, 0.0, 0.25]);
        assert_eq!(m.emission, [0.0, 0.0, 4.0]);
    }

    #[test]
    fn transmittance_falls_off_with_density_and_distance() {
        assert_eq!(transmittance(0.0, 100.0), 1.0);
        assert_eq!(transmittance(3.0, 0.0), 1.0);
        assert_eq!(transmittance(3.0, -1.0), 1.0);
        assert!((transmittance(0.5, 2.0) - (-1.0f32).exp()).abs() < 1e-7);
        // Two halves are the whole.
        let whole = transmittance(0.3, 4.0);
        let halves = transmittance(0.3, 2.0) * transmittance(0.3, 2.0);
        assert!((whole - halves).abs() < 1e-6);
    }

    #[test]
    fn a_march_matches_the_closed_form_of_a_uniform_medium() {
        // A uniform medium of density 0.2 over 10 m, lit by 3.0: the radiance is
        // albedo × light × (1 − e^(−σD)) and the transmittance e^(−σD), however many steps.
        let medium = sample(0.2, [0.5, 1.0, 0.0], [0.0; 3]);
        let want_t = (-2.0f32).exp();
        for steps in [1, 4, 37] {
            let mut march = Integration::default();
            let step = 10.0 / steps as f32;
            for _ in 0..steps {
                march.add(medium, [3.0; 3], step);
            }
            assert!((march.transmittance - want_t).abs() < 1e-5, "{steps}");
            for i in 0..3 {
                let want = medium.albedo[i] * 3.0 * (1.0 - want_t);
                assert!((march.radiance[i] - want).abs() < 1e-4, "{steps} {i}");
            }
        }
        // Emission alone in a thin medium is emission times length.
        let glow = sample(0.0, [0.0; 3], [0.5, 0.0, 0.0]);
        let mut march = Integration::default();
        march.add(glow, [0.0; 3], 4.0);
        assert_eq!(march.radiance, [2.0, 0.0, 0.0]);
        assert_eq!(march.transmittance, 1.0);
        // Something behind a dense medium barely shows.
        let wall = sample(50.0, [1.0; 3], [0.0; 3]);
        let mut march = Integration::default();
        march.add(wall, [1.0; 3], 1.0);
        march.add(glow, [0.0; 3], 4.0);
        assert!(march.transmittance < 1e-20);
        assert!((march.radiance[0] - 1.0).abs() < 1e-5);
    }
}
