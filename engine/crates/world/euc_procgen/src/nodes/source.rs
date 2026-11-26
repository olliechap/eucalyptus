//! `source.height@1` and `source.mask@1`: an authored raster (a painted mask, a height stamp)
//! read onto the graph's lattice (PROC-23).

use crate::nodes::{field_output, field_pin, type_name};
use crate::sources::{SOURCE_ASSET_PARAM, SOURCE_HASH_PARAM};
use crate::{
    Field, GenContext, NodeDesc, NodeInputs, NodeOutputs, ParamDesc, ParamValue, Params, PinDesc,
    ProcError, ProcNode,
};

/// Reads the raster named by `asset` from [`GenContext::sources`], checks it is the file whose
/// hash the graph was bound to, and samples it bilinearly at each sample's world place, moved
/// by `offset_x_m` and `offset_z_m` and grown by `scale`, times `amplitude`; `outside` where
/// the raster does not reach. A mask is held to 0 to 1. A sample that lands on a raster sample
/// takes it exactly. Per sample, with no halo, so the value does not depend on the tiling.
pub struct Source {
    pub mask: bool,
}

impl ProcNode for Source {
    fn desc(&self) -> NodeDesc {
        let (pin, ty) = field_pin(self.mask);
        let float = |name: &str, value: f64, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help)
        };
        NodeDesc {
            name: type_name(
                if self.mask {
                    "source.mask"
                } else {
                    "source.height"
                },
                1,
            ),
            category: "source".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new(pin, ty)],
            params: vec![
                ParamDesc::new(
                    SOURCE_ASSET_PARAM,
                    ParamValue::Text(String::new()),
                    "The content path of the raster (a .procfield).",
                ),
                ParamDesc::new(
                    SOURCE_HASH_PARAM,
                    ParamValue::Text(String::new()),
                    "The raster's content hash; written when the graph is bound to its files.",
                ),
                float("offset_x_m", 0.0, "Moves the raster along x.")
                    .range(-1.0e7, 1.0e7)
                    .unit("m"),
                float("offset_z_m", 0.0, "Moves the raster along z.")
                    .range(-1.0e7, 1.0e7)
                    .unit("m"),
                float(
                    "scale",
                    1.0,
                    "Grows the raster on the ground about the origin.",
                )
                .range(1.0e-3, 1.0e3),
                float("amplitude", 1.0, "Multiplies every value.").range(-1.0e6, 1.0e6),
                float("outside", 0.0, "The value where the raster does not reach.")
                    .range(-1.0e6, 1.0e6),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let asset = params.text(SOURCE_ASSET_PARAM)?;
        let want = params.text(SOURCE_HASH_PARAM)?;
        let refuse = |reason: String| ProcError::NodeParam {
            node: ctx.node,
            name: SOURCE_ASSET_PARAM.into(),
            reason,
        };
        if want.is_empty() {
            return Err(refuse(format!(
                "`{asset}` is not bound: bind the graph to its source files before compiling it"
            )));
        }
        let (hash, raster) = ctx
            .sources
            .as_deref()
            .and_then(|sources| sources.get(asset))
            .ok_or_else(|| refuse(format!("no raster was supplied for `{asset}`")))?;
        if hash != want {
            return Err(refuse(format!(
                "`{asset}` is not the file the graph was bound to (hash {hash}, bound to {want})"
            )));
        }
        let offset = [params.f64("offset_x_m")?, params.f64("offset_z_m")?];
        let scale = params.f64("scale")?;
        let amplitude = params.f64("amplitude")?;
        let outside = params.f32("outside")?;

        let res = f64::from(ctx.resolution_m);
        let rres = f64::from(raster.resolution_m);
        let rect = raster.field.rect();
        let (w, h) = (i64::from(rect.w), i64::from(rect.h));
        // The same lattice, unscaled: offsets in whole samples keep reads exact.
        let aligned = scale == 1.0 && raster.resolution_m.to_bits() == ctx.resolution_m.to_bits();
        let to_raster = |lattice: i64, origin: i64, offset: f64| -> f64 {
            if aligned {
                (lattice - origin) as f64 - offset / res
            } else {
                ((lattice as f64 * res - offset) / scale) / rres - origin as f64
            }
        };
        let data = raster.field.data();
        let at = |i: i64, j: i64| f64::from(data[(j * w + i) as usize]);
        let lerp = |a: f64, b: f64, t: f64| if t == 0.0 { a } else { a + (b - a) * t };
        let field = Field::from_fn(ctx.region, |x, z| {
            let u = to_raster(x, rect.x, offset[0]);
            let v = to_raster(z, rect.z, offset[1]);
            // A NaN fails both tests and reads as outside.
            if !(u >= 0.0 && v >= 0.0 && u <= (w - 1) as f64 && v <= (h - 1) as f64) {
                return outside;
            }
            let (i, j) = (u.floor() as i64, v.floor() as i64);
            let (tu, tv) = (u - i as f64, v - j as f64);
            let (i1, j1) = ((i + 1).min(w - 1), (j + 1).min(h - 1));
            let top = lerp(at(i, j), at(i1, j), tu);
            let value = if tv == 0.0 {
                top
            } else {
                lerp(top, lerp(at(i, j1), at(i1, j1), tu), tv)
            };
            let value = (value * amplitude) as f32;
            if self.mask {
                value.clamp(0.0, 1.0)
            } else {
                value
            }
        });
        Ok(field_output(self.mask, field))
    }
}
