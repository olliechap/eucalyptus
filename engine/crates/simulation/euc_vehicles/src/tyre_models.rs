//! The tyre models: brush, Magic Formula and a table baked from either.
//!
//! All three are written in one dimensionless form, which is what lets a table stand in for a
//! formula. A tyre whose stiffnesses grow in proportion to its load behaves the same at every
//! load, surface and stiffness once slip is measured by the force it would make without sliding,
//! as a share of the most the patch can hold:
//!
//! ```text
//! ex = Cx κ / (μ N)        ey = Cy tan α / (μ N)        ρ = |(ex, ey)|
//! ```
//!
//! The force then has the size `μ N f(ρ)` and points against the slip along `(ex, ey)`, so
//! braking and cornering share one friction circle and no combination leaves it.

use euc_math::det;

use crate::desc::{MagicFormulaParams, TyreParams};
use crate::tyre::{TyreContext, TyreForces, TyreModel};

/// The brush model slides along the whole patch from this normalised slip on.
pub(crate) const FULL_SLIDE: f32 = 3.0;

/// Slip past this is sliding whatever the tyre; keeping it finite keeps a wheel spinning at a
/// standstill, or one moving sideways, a number.
const MOST_SLIP: f32 = 100.0;

/// The patch's slip in the dimensionless form, and the force its share is of.
struct Slip {
    ex: f32,
    ey: f32,
    rho: f32,
    /// The most force the patch can hold, `μ N`.
    limit_n: f32,
}

/// The peak friction coefficient at `load_n`, as a share of the nominal peak: the description's
/// loss per doubling. Held past four doublings up and two down, and never under a tenth, so that
/// no load gives a tyre no grip or endless grip.
fn load_factor(params: &TyreParams, load_n: f32) -> f32 {
    if params.load_sensitivity == 0.0 {
        return 1.0;
    }
    let ratio = (load_n / params.nominal_load_n).clamp(0.25, 16.0);
    let doublings = det::ln(ratio) * std::f32::consts::LOG2_E;
    (1.0 - params.load_sensitivity * doublings).max(0.1)
}

/// The most force a patch can hold, `μ N`; 0 for one that can hold none.
pub(crate) fn friction_limit(params: &TyreParams, load_n: f32, grip: f32) -> f32 {
    if load_n > 0.0 && grip > 0.0 {
        let limit = params.peak_mu * grip * load_factor(params, load_n) * load_n;
        if limit.is_finite() {
            return limit;
        }
    }
    0.0
}

/// The size `ρ` of a slip `[slip ratio, tan of the slip angle]` against that limit.
pub(crate) fn normalised_slip(
    params: &TyreParams,
    limit_n: f32,
    load_n: f32,
    slip: [f32; 2],
) -> f32 {
    let scale = load_n / (params.nominal_load_n * limit_n);
    let ex = params.longitudinal_stiffness * slip[0] * scale;
    let ey = params.cornering_stiffness * slip[1] * scale;
    (ex * ex + ey * ey).sqrt()
}

/// `None` when the patch can hold no force: in the air, on a surface with no grip, or asked
/// about something that is not a number.
fn slip(params: &TyreParams, ctx: &TyreContext) -> Option<Slip> {
    if !(ctx.load_n > 0.0 && ctx.load_n.is_finite())
        || !(ctx.surface_grip > 0.0 && ctx.surface_grip.is_finite())
        || !ctx.slip_ratio.is_finite()
        || !ctx.slip_angle.is_finite()
    {
        return None;
    }
    let mu = params.peak_mu * ctx.surface_grip * load_factor(params, ctx.load_n);
    let limit_n = mu * ctx.load_n;
    let quarter = std::f32::consts::FRAC_PI_2;
    let slope = if ctx.slip_angle.abs() < quarter {
        det::tan(ctx.slip_angle).clamp(-MOST_SLIP, MOST_SLIP)
    } else {
        MOST_SLIP.copysign(ctx.slip_angle)
    };
    // Stiffness per newton of load over μ: the load itself cancels.
    let per_limit = 1.0 / (params.nominal_load_n * mu);
    let ex =
        params.longitudinal_stiffness * ctx.slip_ratio.clamp(-MOST_SLIP, MOST_SLIP) * per_limit;
    let ey = params.cornering_stiffness * slope * per_limit;
    let rho = (ex * ex + ey * ey).sqrt();
    (limit_n > 0.0 && limit_n.is_finite() && rho.is_finite()).then_some(Slip {
        ex,
        ey,
        rho,
        limit_n,
    })
}

/// The brush's force as a share of the limit: the patch sticks at its front and slides at its
/// back, under a parabolic pressure.
pub(crate) fn brush_share(rho: f32) -> f32 {
    if rho >= FULL_SLIDE {
        1.0
    } else {
        rho - rho * rho * (1.0 / 3.0) + rho * rho * rho * (1.0 / 27.0)
    }
}

/// The pneumatic trail as a share of its length at no slip, from the same pressure: the sliding
/// back of the patch pulls the force forward to the middle.
fn trail_share(rho: f32) -> f32 {
    if rho >= FULL_SLIDE {
        return 0.0;
    }
    let stuck = 1.0 - rho * (1.0 / 3.0);
    stuck * stuck * stuck / (stuck + rho * rho * (1.0 / 27.0))
}

fn answer(params: &TyreParams, slip: &Slip, share: f32) -> TyreForces {
    if slip.rho <= f32::MIN_POSITIVE {
        return TyreForces::default();
    }
    let force = slip.limit_n * share / slip.rho;
    let fy = -force * slip.ey;
    TyreForces {
        fx: force * slip.ex,
        fy,
        mz: fy * params.pneumatic_trail_m * trail_share(slip.rho),
    }
}

/// The default (module decision VEH-D2): Pacejka's brush model with a parabolic pressure
/// distribution. It rises to the peak at a normalised slip of 3 and holds it: a sliding tyre
/// keeps its peak grip, which is forgiving to drive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrushTyre;

impl TyreModel for BrushTyre {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces {
        let Some(slip) = slip(params, ctx) else {
            return TyreForces::default();
        };
        answer(params, &slip, brush_share(slip.rho))
    }

    fn name(&self) -> &'static str {
        "brush"
    }
}

/// Pacejka's Magic Formula, for tuning against measured curves: the same slopes and peak as the
/// brush, with a shape of its own along and across ([`crate::MagicFormulaParams`]) that falls
/// after the peak. Under combined slip each axis' curve counts by its share of the slip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MagicFormulaTyre;

/// `sin(C atan(Bx - E (Bx - atan Bx)))` with B set so that the slope at 0 is 1.
fn magic_share(rho: f32, shape: f32, curvature: f32) -> f32 {
    let bx = rho / shape;
    let bent = bx - curvature * (bx - det::atan2(bx, 1.0));
    det::sin(shape * det::atan2(bent, 1.0)).max(0.0)
}

fn magic_combined(shape: &MagicFormulaParams, slip: &Slip) -> f32 {
    if slip.rho <= f32::MIN_POSITIVE {
        return 0.0;
    }
    let along = (slip.ex / slip.rho) * (slip.ex / slip.rho);
    let fx = magic_share(
        slip.rho,
        shape.longitudinal_shape,
        shape.longitudinal_curvature,
    );
    let fy = magic_share(slip.rho, shape.lateral_shape, shape.lateral_curvature);
    fy + (fx - fy) * along.min(1.0)
}

impl TyreModel for MagicFormulaTyre {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces {
        let Some(slip) = slip(params, ctx) else {
            return TyreForces::default();
        };
        answer(params, &slip, magic_combined(&params.magic_formula, &slip))
    }

    fn name(&self) -> &'static str {
        "magic_formula"
    }
}

/// Cells of a [`LookupTyre`] along the size of the slip.
const SIZES: usize = 64;
/// Cells along its direction, from all across to all along.
const TURNS: usize = 16;
const ROW: usize = TURNS + 1;
/// The normalised slip half way along the table: `t = ρ / (ρ + HALF)` puts every slip from none to
/// a locked wheel's in it, with most cells where the curve bends.
const HALF: f32 = 1.5;

/// A tyre model baked to a table over the two slips, for Reduced fidelity: two axes, bilinear, and
/// no curve to evaluate, so it costs the same whatever model it was baked from: under half the
/// Magic Formula, though more than the brush. The axes are the
/// size and the direction of the slip, because a tyre's force is smooth in those everywhere. One
/// quadrant is enough: a tyre is the same left and right, driving and braking.
///
/// The table holds shares of the friction limit against normalised slip, so load, surface grip
/// and stiffness are still the parameters it is asked with; only the curve's shape is baked.
#[derive(Clone, PartialEq)]
pub struct LookupTyre {
    /// `[along, across, aligning]` at each node, a row for each size: shares of `μ N`, and of
    /// `μ N` times the trail.
    nodes: Box<[[f32; 3]]>,
}

impl std::fmt::Debug for LookupTyre {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LookupTyre").finish_non_exhaustive()
    }
}

/// The normalised slip `(ex, ey)` a node stands for. The last row stands for sliding without end.
fn node_slip(size: usize, turn: usize) -> (f32, f32) {
    let t = size as f32 / SIZES as f32;
    let rho = if size == SIZES {
        MOST_SLIP
    } else {
        HALF * t / (1.0 - t)
    };
    let along = turn as f32 / TURNS as f32;
    let across = 1.0 - along;
    let per_length = rho / (along * along + across * across).sqrt();
    (along * per_length, across * per_length)
}

/// The cell a coordinate from 0 to 1 falls in, and how far across it.
fn cell(t: f32, cells: usize) -> (usize, f32) {
    let at = t * cells as f32;
    let index = (at as usize).min(cells - 1);
    (index, at - index as f32)
}

impl LookupTyre {
    /// Bakes `model` with the shape `params` gives it, at the nominal load on a surface of
    /// grip 1. Any [`TyreModel`] bakes; for one that is not of this module's form the table is
    /// exact at that load only.
    pub fn bake(model: &dyn TyreModel, params: &TyreParams) -> Self {
        // A unit tyre: with every scale at 1 the slips are the normalised slips and the forces
        // the shares. Its magic formula shape is kept.
        let unit = TyreParams {
            longitudinal_stiffness: 1.0,
            cornering_stiffness: 1.0,
            peak_mu: 1.0,
            load_sensitivity: 0.0,
            nominal_load_n: 1.0,
            pneumatic_trail_m: 1.0,
            ..params.clone()
        };
        let mut nodes = vec![[0.0f32; 3]; (SIZES + 1) * ROW].into_boxed_slice();
        for (index, node) in nodes.iter_mut().enumerate() {
            let (ex, ey) = node_slip(index / ROW, index % ROW);
            let forces = model.forces(
                &unit,
                &TyreContext {
                    load_n: 1.0,
                    slip_ratio: ex,
                    slip_angle: det::atan2(ey, 1.0),
                    surface_grip: 1.0,
                    camber: 0.0,
                    speed_mps: 0.0,
                },
            );
            *node = [forces.fx, -forces.fy, -forces.mz];
        }
        Self { nodes }
    }

    /// What the table takes up, in bytes.
    pub fn size_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.nodes)
    }
}

impl TyreModel for LookupTyre {
    fn forces(&self, params: &TyreParams, ctx: &TyreContext) -> TyreForces {
        let Some(slip) = slip(params, ctx) else {
            return TyreForces::default();
        };
        let (along, across) = (slip.ex.abs(), slip.ey.abs());
        if slip.rho <= f32::MIN_POSITIVE {
            return TyreForces::default();
        }
        let (row, down) = cell(slip.rho / (slip.rho + HALF), SIZES);
        let (column, right) = cell(along / (along + across), TURNS);
        let at = row * ROW + column;
        let [a, b, c, d] = [
            &self.nodes[at],
            &self.nodes[at + 1],
            &self.nodes[at + ROW],
            &self.nodes[at + ROW + 1],
        ];
        let read = |k: usize| {
            let near = a[k] + (b[k] - a[k]) * right;
            let far = c[k] + (d[k] - c[k]) * right;
            (near + (far - near) * down) * slip.limit_n
        };
        TyreForces {
            fx: read(0).copysign(slip.ex),
            fy: -read(1).copysign(slip.ey),
            mz: -(read(2) * params.pneumatic_trail_m).copysign(slip.ey),
        }
    }

    fn name(&self) -> &'static str {
        "lookup"
    }
}
