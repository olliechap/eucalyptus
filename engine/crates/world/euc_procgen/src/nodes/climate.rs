//! Climate and biomes: temperature and moisture as weights, and a Whittaker-style
//! classification of the two into biomes.
//!
//! Climate values travel as masks: 0 to 1 across a range the node's parameters name (for
//! temperature, `min_c` to `max_c`). A biome map is a mask whose value at a sample is the
//! index of the biome there; `biome.weight@1` turns one index into an ordinary 0-or-1 mask
//! for terrain layers and scatter.

use super::{field_output, type_name};
use crate::{
    Field, GenContext, GridRect, NodeDesc, NodeInputs, NodeOutputs, ParamDesc, ParamValue, Params,
    PinDesc, PinType, ProcError, ProcNode,
};

/// `climate.temperature@1`: air temperature from altitude and latitude.
///
/// `base_c` at `sea_level_m` on the world's z = 0 line, falling `lapse_c_per_km` for each
/// kilometre of height above sea level and changing `north_c_per_km` for each kilometre
/// toward +z. The mask is 0 at `min_c` and 1 at `max_c`.
pub struct Temperature;

impl ProcNode for Temperature {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, unit: &str, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help)
                .range(min, max)
                .unit(unit)
        };
        NodeDesc {
            name: type_name("climate.temperature", 1),
            category: "climate".into(),
            inputs: vec![PinDesc::new("height", PinType::Heightfield)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                p(
                    "base_c",
                    20.0,
                    -100.0,
                    100.0,
                    "°C",
                    "Temperature at sea level on the z = 0 line.",
                ),
                p(
                    "lapse_c_per_km",
                    6.5,
                    0.0,
                    50.0,
                    "°C/km",
                    "Cooling for each kilometre of height above sea level.",
                ),
                p(
                    "sea_level_m",
                    0.0,
                    -1.0e6,
                    1.0e6,
                    "m",
                    "The height temperatures are measured from; ground below it is not warmer.",
                ),
                p(
                    "north_c_per_km",
                    0.0,
                    -50.0,
                    50.0,
                    "°C/km",
                    "Change for each kilometre toward +z; negative cools toward +z.",
                ),
                p(
                    "min_c",
                    -10.0,
                    -200.0,
                    200.0,
                    "°C",
                    "The temperature that gives a weight of 0.",
                ),
                p(
                    "max_c",
                    30.0,
                    -200.0,
                    200.0,
                    "°C",
                    "The temperature that gives a weight of 1.",
                ),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let height = inputs.heightfield("height")?;
        let base = params.f64("base_c")?;
        let lapse = params.f64("lapse_c_per_km")? / 1000.0;
        let sea_level = params.f64("sea_level_m")?;
        let north = params.f64("north_c_per_km")? / 1000.0;
        let (min, max) = (params.f64("min_c")?, params.f64("max_c")?);
        if max <= min {
            return Err(ProcError::Param {
                name: "max_c".into(),
                reason: format!("{max} is not above min_c, {min}"),
            });
        }
        let field = Field::from_fn(ctx.region, |x, z| {
            let [_, wz] = GridRect::world(x, z, ctx.resolution_m);
            let above = (f64::from(height.at(x, z)) - sea_level).max(0.0);
            let celsius = base - lapse * above + north * wz;
            ((celsius - min) / (max - min)).clamp(0.0, 1.0) as f32
        });
        Ok(field_output(true, field))
    }
}

/// `climate.moisture@1`: how wet the ground is, 0 to 1.
///
/// `base`, plus `water_weight` times the optional `water` mask (how close water is: a
/// distance falloff from rivers and lakes), plus `rain_weight` times how far the optional
/// `rain` mask is above 0.5, minus `altitude_drying_per_km` for each kilometre of the optional
/// `height` above `sea_level_m`. An input left open adds nothing.
pub struct Moisture;

impl ProcNode for Moisture {
    fn desc(&self) -> NodeDesc {
        let p = |name: &str, value: f64, min: f64, max: f64, help: &str| {
            ParamDesc::new(name, ParamValue::Float(value), help).range(min, max)
        };
        NodeDesc {
            name: type_name("climate.moisture", 1),
            category: "climate".into(),
            inputs: vec![
                PinDesc::optional("water", PinType::Mask),
                PinDesc::optional("rain", PinType::Mask),
                PinDesc::optional("height", PinType::Heightfield),
            ],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                p(
                    "base",
                    0.3,
                    0.0,
                    1.0,
                    "Moisture with no water near, average rain and no altitude.",
                ),
                p("water_weight", 0.5, 0.0, 1.0, "How much nearby water adds."),
                p(
                    "rain_weight",
                    0.5,
                    0.0,
                    2.0,
                    "How much rain above or below average adds or takes.",
                ),
                p(
                    "altitude_drying_per_km",
                    0.1,
                    0.0,
                    10.0,
                    "Moisture lost for each kilometre above sea level.",
                ),
                p(
                    "sea_level_m",
                    0.0,
                    -1.0e6,
                    1.0e6,
                    "The height altitude is measured from.",
                )
                .unit("m"),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let water = inputs
            .get("water")
            .map(|_| inputs.mask("water"))
            .transpose()?;
        let rain = inputs
            .get("rain")
            .map(|_| inputs.mask("rain"))
            .transpose()?;
        let height = inputs
            .get("height")
            .map(|_| inputs.heightfield("height"))
            .transpose()?;
        let base = params.f32("base")?;
        let (water_weight, rain_weight) = (params.f32("water_weight")?, params.f32("rain_weight")?);
        let drying = params.f32("altitude_drying_per_km")? / 1000.0;
        let sea_level = params.f32("sea_level_m")?;
        let field = Field::from_fn(ctx.region, |x, z| {
            let mut moisture = base;
            if let Some(water) = water {
                moisture += water_weight * water.at(x, z);
            }
            if let Some(rain) = rain {
                moisture += rain_weight * (rain.at(x, z) - 0.5);
            }
            if let Some(height) = height {
                moisture -= drying * (height.at(x, z) - sea_level).max(0.0);
            }
            moisture.clamp(0.0, 1.0)
        });
        Ok(field_output(true, field))
    }
}

/// One row of a biome table: a name and the temperature and moisture it covers, both as
/// weights 0 to 1 and inclusive at both ends. The first row that covers a sample wins.
#[derive(Clone, Debug, PartialEq)]
pub struct BiomeRow {
    pub name: String,
    pub temperature: (f32, f32),
    pub moisture: (f32, f32),
}

/// A biome's name, its temperature range and its moisture range.
pub type BiomeBounds = (&'static str, (f32, f32), (f32, f32));

/// The table `biome.classify@1` uses when its `biomes` parameter is empty: Whittaker's
/// diagram cut into ten biomes. With `climate.temperature@1`'s default range (−10 to 30 °C)
/// the temperature bands are below −2 °C, −2 to 6 °C, 6 to 18 °C and above 18 °C.
pub const DEFAULT_BIOMES: [BiomeBounds; 10] = [
    ("tundra", (0.0, 0.2), (0.0, 1.0)),
    ("cold_steppe", (0.2, 0.4), (0.0, 0.25)),
    ("boreal_forest", (0.2, 0.4), (0.25, 1.0)),
    ("desert", (0.4, 1.0), (0.0, 0.15)),
    ("grassland", (0.4, 0.7), (0.15, 0.4)),
    ("temperate_forest", (0.4, 0.7), (0.4, 0.7)),
    ("temperate_rainforest", (0.4, 0.7), (0.7, 1.0)),
    ("savanna", (0.7, 1.0), (0.15, 0.4)),
    ("tropical_seasonal_forest", (0.7, 1.0), (0.4, 0.7)),
    ("tropical_rainforest", (0.7, 1.0), (0.7, 1.0)),
];

/// Reads a `biomes` parameter: a list of rows `[name, t_min, t_max, m_min, m_max]`. An empty
/// list is [`DEFAULT_BIOMES`].
pub fn biome_table(value: &[ParamValue]) -> Result<Vec<BiomeRow>, ProcError> {
    if value.is_empty() {
        return Ok(DEFAULT_BIOMES
            .iter()
            .map(|(name, temperature, moisture)| BiomeRow {
                name: (*name).to_string(),
                temperature: *temperature,
                moisture: *moisture,
            })
            .collect());
    }
    let bad = |row: usize, reason: &str| ProcError::Param {
        name: "biomes".into(),
        reason: format!("row {row}: {reason} (want [name, t_min, t_max, m_min, m_max])"),
    };
    let mut rows = Vec::with_capacity(value.len());
    for (index, row) in value.iter().enumerate() {
        let ParamValue::List(cells) = row else {
            return Err(bad(index, "not a list"));
        };
        let [ParamValue::Text(name), bounds @ ..] = cells.as_slice() else {
            return Err(bad(index, "does not start with a name"));
        };
        let numbers: Vec<f32> = bounds
            .iter()
            .filter_map(|v| v.as_f64())
            .map(|v| v as f32)
            .collect();
        if bounds.len() != 4 || numbers.len() != 4 {
            return Err(bad(index, "needs four numbers after the name"));
        }
        if numbers[0] > numbers[1] || numbers[2] > numbers[3] {
            return Err(bad(index, "a minimum is above its maximum"));
        }
        if rows.iter().any(|other: &BiomeRow| other.name == *name) {
            return Err(bad(index, "repeats a name"));
        }
        rows.push(BiomeRow {
            name: name.clone(),
            temperature: (numbers[0], numbers[1]),
            moisture: (numbers[2], numbers[3]),
        });
    }
    Ok(rows)
}

/// `biome.classify@1`: a biome index per sample from temperature and moisture.
///
/// Each sample takes the index of the first row of the table that covers its temperature and
/// moisture; one no row covers takes `fallback`. Two more indices follow the table: where the
/// optional `slope` mask is at least `rock_slope` the sample is rock (index = number of rows),
/// and where the optional `water` mask is at least `water_level` it is water (number of rows
/// + 1). Water wins over rock, and rock over the table.
pub struct Classify;

impl ProcNode for Classify {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("biome.classify", 1),
            category: "biome".into(),
            inputs: vec![
                PinDesc::new("temperature", PinType::Mask),
                PinDesc::new("moisture", PinType::Mask),
                PinDesc::optional("slope", PinType::Mask),
                PinDesc::optional("water", PinType::Mask),
            ],
            outputs: vec![PinDesc::new("biome", PinType::Mask)],
            params: vec![
                ParamDesc::new("biomes", ParamValue::List(vec![]), "Rows of [name, t_min, t_max, m_min, m_max]; empty uses the built-in Whittaker table."),
                ParamDesc::new("rock_slope", ParamValue::Float(0.7), "Slope weight at or above which a sample is rock.").range(0.0, 1.0),
                ParamDesc::new("water_level", ParamValue::Float(0.5), "Water weight at or above which a sample is water.").range(0.0, 1.0),
                ParamDesc::new("fallback", ParamValue::Int(0), "The index for a sample no row covers.").range(0.0, 1.0e6),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let temperature = inputs.mask("temperature")?;
        let moisture = inputs.mask("moisture")?;
        let slope = inputs
            .get("slope")
            .map(|_| inputs.mask("slope"))
            .transpose()?;
        let water = inputs
            .get("water")
            .map(|_| inputs.mask("water"))
            .transpose()?;
        let rows = biome_table(params.list("biomes")?)?;
        let rock_slope = params.f32("rock_slope")?;
        let water_level = params.f32("water_level")?;
        let fallback = params.i64("fallback")? as f32;
        let (rock, wet) = (rows.len() as f32, rows.len() as f32 + 1.0);
        let field = Field::from_fn(ctx.region, |x, z| {
            if water.is_some_and(|water| water.at(x, z) >= water_level) {
                return wet;
            }
            if slope.is_some_and(|slope| slope.at(x, z) >= rock_slope) {
                return rock;
            }
            let t = temperature.at(x, z).clamp(0.0, 1.0);
            let m = moisture.at(x, z).clamp(0.0, 1.0);
            rows.iter()
                .position(|row| {
                    t >= row.temperature.0
                        && t <= row.temperature.1
                        && m >= row.moisture.0
                        && m <= row.moisture.1
                })
                .map_or(fallback, |index| index as f32)
        });
        let mut out = NodeOutputs::new();
        out.set("biome", crate::PinData::Mask(std::sync::Arc::new(field)));
        Ok(out)
    }
}

/// `biome.weight@1`: 1 where a biome map holds `index`, 0 elsewhere.
pub struct Weight;

impl ProcNode for Weight {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: type_name("biome.weight", 1),
            category: "biome".into(),
            inputs: vec![PinDesc::new("biome", PinType::Mask)],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![ParamDesc::new(
                "index",
                ParamValue::Int(0),
                "The biome index to select, as biome.classify numbers them.",
            )
            .range(0.0, 1.0e6)],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let biome = inputs.mask("biome")?;
        let index = params.i64("index")? as f32;
        let field = Field::from_fn(
            ctx.region,
            |x, z| if biome.at(x, z) == index { 1.0 } else { 0.0 },
        );
        Ok(field_output(true, field))
    }
}
