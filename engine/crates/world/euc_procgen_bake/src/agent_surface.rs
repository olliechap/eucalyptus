//! The `procgen_*` tools (PROC-12): list node types, read and check a graph, run a graph over a
//! region or one tile and read the result, and explain where any generated element came from.
//!
//! Graph paths are relative to the project root and cannot leave it. A run is synchronous and
//! bounded ([`MAX_PREVIEW_SAMPLES`]); its result is kept in memory under an `eval_id`, the last
//! [`MAX_EVALS`] of them, for `procgen_result` and `procgen_explain`. Nothing is written: baking
//! stays the cook's (`.procbake.ron` through the bake generator). Graphs that read authored
//! rasters (`source.*` nodes) are refused here; bake them.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Image, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_pipeline::encode_png;
use euc_kernel::JobSystem;
use euc_procgen::geom2d::ring_centroid;
use euc_procgen::{
    compile, diagnose, is_source_node, CompileOptions, CompiledGraph, EvalConfig, EvalMode,
    EvalRequest, Evaluator, Field, GenOutput, GridRect, Located, NodeRegistry, NodeStableId,
    OutputElementId, ParamValue, Params, PinData, PinRef, ProcCache, ProcGraph,
};
use serde_json::{json, Map, Value};

/// The most samples one run covers: a 1024 × 1024 region.
pub const MAX_PREVIEW_SAMPLES: u64 = 1 << 20;
/// Runs kept for `procgen_result` and `procgen_explain`; the oldest goes first.
pub const MAX_EVALS: usize = 8;
/// The largest graph file read: 4 MiB of RON.
const MAX_GRAPH_BYTES: u64 = 4 << 20;
/// Elements listed per output by `procgen_result`.
const MAX_LISTED_ELEMENTS: usize = 64;
/// Workers a run uses besides the calling thread.
const EXTRA_WORKERS: usize = 3;

struct Eval {
    id: u64,
    graph_path: String,
    compiled: CompiledGraph,
    seed: u64,
    resolution_m: f32,
    region: GridRect,
    tile_samples: u32,
    output: GenOutput,
}

/// Procgen tools over the project at `root`, with the node types of `registry`.
pub struct ProcgenSurface {
    root: PathBuf,
    registry: Arc<NodeRegistry>,
    config: EvalConfig,
    evals: Vec<Eval>,
    next_eval: u64,
}

impl ProcgenSurface {
    /// `registry` holds every node type the tools may run: the engine server registers the
    /// built-in and the offline nodes.
    pub fn new(root: &Path, registry: Arc<NodeRegistry>) -> Self {
        Self {
            root: root.to_path_buf(),
            registry,
            config: EvalConfig::default(),
            evals: Vec::new(),
            next_eval: 1,
        }
    }

    /// Runs with `config`'s tile size (`procgen.tile_size_m`).
    pub fn with_config(mut self, config: EvalConfig) -> Self {
        self.config = config;
        self
    }

    fn resolve(&self, relative: &str, pointer: &str) -> Result<PathBuf, ToolError> {
        let lexical_ok = Path::new(relative)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
        if relative.is_empty() || !lexical_ok {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(relative);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Graphs are `.procgraph.ron` files under the project root.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        Ok(real)
    }

    fn graph(&self, path: &str, pointer: &str) -> Result<ProcGraph, ToolError> {
        if !path.ends_with(".procgraph.ron") {
            return Err(ToolError::invalid(
                pointer,
                "a graph ends in `.procgraph.ron`",
            ));
        }
        let real = self.resolve(path, pointer)?;
        let failed = |e: std::io::Error| ToolError::failed(format!("{path}: {e}"));
        // As the voxel tools do (VOX-15): on unix the open neither follows a link swapped in
        // after `resolve` nor waits for a FIFO's writer, and the type is checked on the handle.
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = match options.open(&real) {
            Ok(file) => file,
            #[cfg(unix)]
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                return Err(ToolError::invalid(
                    pointer,
                    "the path is not a regular file",
                ))
            }
            Err(e) => return Err(failed(e)),
        };
        let meta = file.metadata().map_err(failed)?;
        if !meta.is_file() {
            return Err(ToolError::invalid(
                pointer,
                "the path is not a regular file",
            ));
        }
        let mut text = String::new();
        file.take(MAX_GRAPH_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(failed)?;
        if text.len() as u64 > MAX_GRAPH_BYTES {
            return Err(ToolError::failed(format!(
                "{path} is larger than {MAX_GRAPH_BYTES} bytes"
            )));
        }
        ProcGraph::from_ron(&text).map_err(|e| ToolError::failed(format!("{path}: {e}")))
    }

    fn nodes(&self, args: Args<'_>) -> Value {
        let category = args.str("category");
        let mut nodes: Vec<Value> = self
            .registry
            .schemas()
            .filter(|d| category.is_none_or(|c| d.category == c))
            .map(|d| serde_json::to_value(&d).unwrap_or(Value::Null))
            .collect();
        nodes.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        json!({ "count": nodes.len(), "nodes": nodes })
    }

    fn graph_get(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("graph")?;
        let graph = self.graph(path, "/graph")?;
        let hash = graph.content_hash();
        Ok(json!({
            "graph": path,
            "content_hash": format!("{hash:?}"),
            "json": serde_json::to_value(&graph).unwrap_or(Value::Null),
        }))
    }

    fn validate(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let graph = match (args.str("graph"), args.get("json")) {
            (Some(path), None) => self.graph(path, "/graph")?,
            (None, Some(value)) => serde_json::from_value::<ProcGraph>(value.clone())
                .map_err(|e| ToolError::invalid("/json", format!("not a graph: {e}")))?,
            _ => {
                return Err(ToolError::invalid(
                    "/graph",
                    "give `graph`, a path, or `json`, a graph",
                ))
            }
        };
        let options = CompileOptions {
            runtime: args.bool("runtime").unwrap_or(false),
            resolution_m: resolution(args)?,
            exposed: exposed(args)?,
        };
        let mut errors: Vec<String> = Vec::new();
        if let Err(e) = graph.check() {
            errors.push(e.to_string());
        } else {
            errors.extend(
                diagnose(&graph, &self.registry, &options)
                    .iter()
                    .map(|e| e.to_string()),
            );
        }
        Ok(json!({ "ok": errors.is_empty(), "errors": errors }))
    }

    fn preview(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("graph")?;
        let graph = self.graph(path, "/graph")?;
        if graph.nodes.iter().any(|n| is_source_node(&n.node_type)) {
            return Err(ToolError::invalid(
                "/graph",
                "this graph reads authored rasters (source nodes); bake it instead",
            ));
        }
        let resolution_m = resolution(args)?;
        let seed = args.u64("seed").unwrap_or(0);
        let tile_samples = self.config.tile_samples(resolution_m);
        let region = match (args.get("bounds"), args.get("tile")) {
            (Some(bounds), None) => {
                let min = pair_f64(bounds.get("min"), "/bounds/min")?;
                let max = pair_f64(bounds.get("max"), "/bounds/max")?;
                GridRect::covering(min, max, resolution_m)
            }
            (None, Some(tile)) => {
                let [tx, tz] = pair_i64(Some(tile), "/tile")?;
                let t = i64::from(tile_samples);
                // The tile's first and one-past-last samples must both fit an i64, or the
                // rectangle's end would overflow.
                let origin = |i: i64| i.checked_mul(t).filter(|o| o.checked_add(t).is_some());
                let (Some(x), Some(z)) = (origin(tx), origin(tz)) else {
                    return Err(ToolError::invalid("/tile", "the tile is out of range"));
                };
                GridRect::new(x, z, tile_samples, tile_samples)
            }
            _ => {
                return Err(ToolError::invalid(
                    "/bounds",
                    "give `bounds` {min, max} in metres, or `tile` [x, z]",
                ))
            }
        };
        if region.is_empty() {
            return Err(ToolError::invalid(
                "/bounds",
                "the region covers no samples",
            ));
        }
        if region.sample_count() > MAX_PREVIEW_SAMPLES {
            return Err(ToolError::invalid(
                "/bounds",
                format!(
                    "{} samples; a preview covers at most {MAX_PREVIEW_SAMPLES} (use a smaller region or a coarser resolution_m)",
                    region.sample_count()
                ),
            ));
        }
        let options = CompileOptions {
            runtime: false,
            resolution_m,
            exposed: exposed(args)?,
        };
        let compiled = compile(&graph, &self.registry, &options)
            .map_err(|e| ToolError::invalid("/graph", e.to_string()))?;
        let outputs: Vec<PinRef> = match args.get("outputs") {
            Some(Value::Array(list)) if !list.is_empty() => list
                .iter()
                .enumerate()
                .map(|(i, v)| pin_ref(v, &format!("/outputs/{i}")))
                .collect::<Result<_, _>>()?,
            Some(_) => {
                return Err(ToolError::invalid(
                    "/outputs",
                    "expected a list of `node.pin`",
                ))
            }
            None => {
                return Err(ToolError::invalid(
                    "/outputs",
                    "name the output pins to run, as `node.pin`",
                ))
            }
        };
        for (i, pin) in outputs.iter().enumerate() {
            compiled
                .output(pin)
                .map_err(|e| ToolError::invalid(format!("/outputs/{i}"), e.to_string()))?;
        }
        let jobs = JobSystem::new(EXTRA_WORKERS);
        let evaluator = Evaluator::new(&self.registry, ProcCache::new(), self.config);
        let request = EvalRequest {
            outputs,
            region,
            seed,
            mode: EvalMode::Offline,
        };
        let output = evaluator
            .evaluate(&jobs, &compiled, &request)
            .map_err(|e| ToolError::failed(format!("{path}: {e}")))?;
        let id = self.next_eval;
        self.next_eval += 1;
        let summary = json!({
            "eval_id": id,
            "region": rect_json(region, resolution_m),
            "computed_pieces": output.stats.computed(),
        });
        self.evals.push(Eval {
            id,
            graph_path: path.to_string(),
            compiled,
            seed,
            resolution_m,
            region,
            tile_samples,
            output,
        });
        if self.evals.len() > MAX_EVALS {
            self.evals.remove(0);
        }
        Ok(summary)
    }

    fn eval(&self, args: Args<'_>) -> Result<&Eval, ToolError> {
        let id = args.u64("eval_id").ok_or_else(|| {
            ToolError::invalid("/eval_id", "expected the eval_id procgen_preview gave")
        })?;
        self.evals.iter().find(|e| e.id == id).ok_or_else(|| {
            ToolError::not_found(
                format!("eval {id}"),
                format!("Only the last {MAX_EVALS} runs are kept; call procgen_preview again."),
            )
        })
    }

    fn result(&self, args: Args<'_>) -> Result<ToolOutput, ToolError> {
        let eval = self.eval(args)?;
        let outputs: Vec<Value> = eval
            .output
            .outputs
            .iter()
            .map(|(pin, data)| output_json(pin, data))
            .collect();
        let value = json!({
            "eval_id": eval.id,
            "status": "done",
            "graph": eval.graph_path,
            "seed": eval.seed,
            "resolution_m": eval.resolution_m,
            "region": rect_json(eval.region, eval.resolution_m),
            "stats": {
                "computed_pieces": eval.output.stats.computed(),
                "cache_hits": eval.output.stats.cache_hits(),
            },
            "outputs": outputs,
        });
        let Some(image) = args.str("image") else {
            return Ok(ToolOutput::new(value));
        };
        let pin = pin_ref(&Value::String(image.to_string()), "/image")?;
        let field = match eval.output.get(&pin) {
            Some(PinData::Heightfield(f) | PinData::Mask(f)) => f,
            Some(_) => {
                return Err(ToolError::invalid(
                    "/image",
                    "an image is of a height field or mask output",
                ))
            }
            None => {
                return Err(ToolError::invalid(
                    "/image",
                    "not one of this run's outputs",
                ))
            }
        };
        let (w, h, rgba) = field_rgba(field);
        let png = encode_png(w, h, &rgba).map_err(|e| ToolError::failed(e.to_string()))?;
        Ok(ToolOutput::new(value).with_image(Image::png(png)))
    }

    fn explain(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let text = args.required_str("element_id")?;
        let id = u64::from_str_radix(text.trim_start_matches("0x"), 16)
            .map(OutputElementId)
            .map_err(|_| ToolError::invalid("/element_id", "expected the element's id in hex"))?;
        for eval in self.evals.iter().rev() {
            for (pin, data) in &eval.output.outputs {
                let Some(ground) = find(data, id) else {
                    continue;
                };
                let Some(node) = eval.compiled.node(pin.node) else {
                    continue;
                };
                let nodes = eval.compiled.nodes();
                let upstream: Vec<Value> = node
                    .desc
                    .inputs
                    .iter()
                    .zip(&node.inputs)
                    .filter_map(|(input, source)| {
                        let source = source.as_ref()?;
                        let from = &nodes[source.node];
                        Some(json!({
                            "input": input.name,
                            "from": format!("{}.{}", from.id, from.desc.outputs[source.output].name),
                            "node_type": from.node_type.to_string(),
                        }))
                    })
                    .collect();
                let t = f64::from(eval.tile_samples) * f64::from(eval.resolution_m);
                let tile = [
                    (ground[0] / t).floor() as i64,
                    (ground[1] / t).floor() as i64,
                ];
                return Ok(json!({
                    "element_id": format!("{:016x}", id.0),
                    "eval_id": eval.id,
                    "graph": eval.graph_path,
                    "output": pin.to_string(),
                    "node": node.id.0,
                    "node_type": node.node_type.to_string(),
                    "tile": tile,
                    "ground": ground,
                    "seed": eval.seed,
                    "params": params_json(&node.params),
                    "upstream": upstream,
                }));
            }
        }
        Err(ToolError::not_found(
            format!("element {text}"),
            format!("Explain reads the last {MAX_EVALS} runs: call procgen_preview over the element's region first."),
        ))
    }
}

/// The ground position of element `id` in `data`, if it is there.
fn find(data: &PinData, id: OutputElementId) -> Option<[f64; 2]> {
    match data {
        PinData::PointSet(set) => set
            .items()
            .iter()
            .find(|p| p.id() == id)
            .map(Located::ground),
        PinData::Placements(set) => set
            .items()
            .iter()
            .find(|p| p.id() == id)
            .map(Located::ground),
        PinData::SplineSet(set) => set
            .splines()
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.points.first())
            .map(|v| [v.pos[0], v.pos[2]]),
        // A block or lot by its centroid, or a junction by its point.
        PinData::CityLayout(city) => city
            .lots
            .iter()
            .find(|l| l.id == id)
            .map(|l| ring_centroid(&l.polygon).to_m())
            .or_else(|| {
                city.blocks
                    .iter()
                    .find(|b| b.id == id)
                    .map(|b| ring_centroid(&b.polygon).to_m())
            })
            .or_else(|| {
                city.junctions
                    .iter()
                    .find(|j| j.id == id)
                    .map(|j| city.road_graph.vertices[j.vertex as usize].to_m())
            }),
        _ => None,
    }
}

fn resolution(args: Args<'_>) -> Result<f32, ToolError> {
    let r = args.f64("resolution_m").unwrap_or(1.0);
    if !(r.is_finite() && (0.05..=1024.0).contains(&r)) {
        return Err(ToolError::invalid(
            "/resolution_m",
            "expected 0.05 to 1024 metres",
        ));
    }
    Ok(r as f32)
}

fn param_value(value: &Value, pointer: &str) -> Result<ParamValue, ToolError> {
    Ok(match value {
        Value::Bool(b) => ParamValue::Bool(*b),
        Value::Number(n) if n.is_i64() => ParamValue::Int(n.as_i64().unwrap_or(0)),
        Value::Number(n) => ParamValue::Float(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => ParamValue::Text(s.clone()),
        Value::Array(list) => ParamValue::List(
            list.iter()
                .enumerate()
                .map(|(i, v)| param_value(v, &format!("{pointer}/{i}")))
                .collect::<Result<_, _>>()?,
        ),
        _ => {
            return Err(ToolError::invalid(
                pointer,
                "expected a boolean, number, text or list",
            ))
        }
    })
}

fn exposed(args: Args<'_>) -> Result<Params, ToolError> {
    let mut params = Params::new();
    match args.get("exposed") {
        None => {}
        Some(Value::Object(map)) => {
            for (name, value) in map {
                params.0.insert(
                    name.clone(),
                    param_value(value, &format!("/exposed/{name}"))?,
                );
            }
        }
        Some(_) => {
            return Err(ToolError::invalid(
                "/exposed",
                "expected an object of name to value",
            ))
        }
    }
    Ok(params)
}

fn params_json(params: &Params) -> Value {
    Value::Object(
        params
            .iter()
            .map(|(k, v)| {
                (
                    k.to_string(),
                    serde_json::to_value(v).unwrap_or(Value::Null),
                )
            })
            .collect::<Map<String, Value>>(),
    )
}

fn pin_ref(value: &Value, pointer: &str) -> Result<PinRef, ToolError> {
    let text = value
        .as_str()
        .ok_or_else(|| ToolError::invalid(pointer, "expected `node.pin`, such as `6.height`"))?;
    let (node, pin) = text
        .split_once('.')
        .ok_or_else(|| ToolError::invalid(pointer, "expected `node.pin`, such as `6.height`"))?;
    let node = node
        .parse::<u64>()
        .map_err(|_| ToolError::invalid(pointer, "the node is its stable id, a whole number"))?;
    Ok(PinRef::new(NodeStableId(node), pin))
}

fn pair_f64(value: Option<&Value>, pointer: &str) -> Result<[f64; 2], ToolError> {
    value
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
        .and_then(|a| Some([a[0].as_f64()?, a[1].as_f64()?]))
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .ok_or_else(|| ToolError::invalid(pointer, "expected [x, z] in metres"))
}

fn pair_i64(value: Option<&Value>, pointer: &str) -> Result<[i64; 2], ToolError> {
    value
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
        .and_then(|a| Some([a[0].as_i64()?, a[1].as_i64()?]))
        .ok_or_else(|| ToolError::invalid(pointer, "expected [x, z], whole numbers"))
}

fn rect_json(rect: GridRect, resolution_m: f32) -> Value {
    let (x1, z1) = rect.end();
    json!({
        "samples": [rect.x, rect.z, rect.w, rect.h],
        "min_m": GridRect::world(rect.x, rect.z, resolution_m),
        "max_m": GridRect::world(x1, z1, resolution_m),
    })
}

fn field_stats(field: &Field) -> Value {
    let data = field.data();
    let (mut min, mut max, mut sum) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
    for &v in data {
        let v = f64::from(v);
        min = min.min(v);
        max = max.max(v);
        sum += v;
    }
    let mean = if data.is_empty() {
        0.0
    } else {
        sum / data.len() as f64
    };
    json!({ "samples": data.len(), "min": min, "max": max, "mean": mean })
}

fn element_json(id: OutputElementId, ground: [f64; 2]) -> Value {
    json!({ "id": format!("{:016x}", id.0), "ground": ground })
}

fn listed<T: Located>(items: &[T]) -> Value {
    json!({
        "count": items.len(),
        "elements": items.iter().take(MAX_LISTED_ELEMENTS).map(|e| element_json(e.id(), e.ground())).collect::<Vec<_>>(),
        "truncated": items.len() > MAX_LISTED_ELEMENTS,
    })
}

fn output_json(pin: &PinRef, data: &PinData) -> Value {
    let (kind, detail) = match data {
        PinData::Scalar(v) => ("scalar", json!({ "value": v })),
        PinData::Seed(v) => ("seed", json!({ "value": v })),
        PinData::Heightfield(f) => ("heightfield", field_stats(f)),
        PinData::Mask(f) => ("mask", field_stats(f)),
        PinData::PointSet(set) => ("points", listed(set.items())),
        PinData::Placements(set) => ("placements", listed(set.items())),
        PinData::SplineSet(set) => {
            let splines = set.splines();
            (
                "splines",
                json!({
                    "count": splines.len(),
                    "elements": splines.iter().take(MAX_LISTED_ELEMENTS).map(|s| json!({
                        "id": format!("{:016x}", s.id.0),
                        "tag": s.tag,
                        "points": s.points.len(),
                    })).collect::<Vec<_>>(),
                    "truncated": splines.len() > MAX_LISTED_ELEMENTS,
                }),
            )
        }
        PinData::CityLayout(city) => {
            let mut blocks: BTreeMap<&str, usize> = BTreeMap::new();
            for b in &city.blocks {
                *blocks.entry(b.kind.name()).or_default() += 1;
            }
            let mut junctions: BTreeMap<&str, usize> = BTreeMap::new();
            for j in &city.junctions {
                *junctions.entry(j.kind.name()).or_default() += 1;
            }
            (
                "city",
                json!({
                    "districts": city.districts.len(),
                    "blocks": blocks,
                    "lots": city.lots.len(),
                    "junctions": junctions,
                    "elements": city.lots.iter().take(MAX_LISTED_ELEMENTS).map(|l| element_json(l.id, ring_centroid(&l.polygon).to_m())).collect::<Vec<_>>(),
                    "truncated": city.lots.len() > MAX_LISTED_ELEMENTS,
                }),
            )
        }
        #[allow(unreachable_patterns)]
        _ => ("other", Value::Null),
    };
    json!({ "pin": pin.to_string(), "kind": kind, "detail": detail })
}

/// A field as grey from its smallest (black) to its largest value (white), row 0 at the top.
fn field_rgba(field: &Field) -> (u32, u32, Vec<u8>) {
    let rect = field.rect();
    let data = field.data();
    let (min, max) = data
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    let span = if max > min { max - min } else { 1.0 };
    let rgba = data
        .iter()
        .flat_map(|&v| {
            let g = (((v - min) / span) * 255.0).round().clamp(0.0, 255.0) as u8;
            [g, g, g, 255]
        })
        .collect();
    (rect.w, rect.h, rgba)
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

impl AgentSurface for ProcgenSurface {
    fn namespace(&self) -> &'static str {
        "procgen"
    }

    fn summary(&self) -> &'static str {
        "Procedural generation graphs: node types, reading and checking graphs, running a graph over a region or tile, and explaining generated elements."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let graph = json!({ "type": "string", "description": "A `.procgraph.ron` file, relative to the project root." });
        let resolution = json!({ "type": "number", "minimum": 0.05, "maximum": 1024, "description": "Metres between samples. Default 1." });
        let exposed = json!({ "type": "object", "description": "Values for the graph's exposed parameters, by name." });
        vec![
            ToolDesc::new(
                "procgen_nodes",
                "List procgen node types",
                "Every node type the server can run (built-in and offline), each with its name@version, category, input and output pins with their types, and parameters with defaults, ranges, units and help. `category` keeps one palette group (`noise`, `mask`, `erosion`, ...).",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"count": {"type": "integer"}, "nodes": {"type": "array", "items": {"type": "object", "properties": {"name": {"type": "string"}, "category": {"type": "string"}}}}}, "required": ["count", "nodes"]}))
            .example("Every node type", json!({}))
            .input(object(json!({ "category": { "type": "string" } }), &[])),
            ToolDesc::new(
                "procgen_graph_get",
                "Read a procgen graph",
                "A `.procgraph.ron` graph as JSON (nodes with stable ids, types and parameters, edges, exposed parameters, mode, layout) and its content hash.",
                Permission::AssetRead,
            )
            .example("The reference graph", json!({ "graph": "engine/content/world/reference/pg_valley.procgraph.ron" }))
            .input(object(json!({ "graph": graph }), &["graph"])),
            ToolDesc::new(
                "procgen_graph_validate",
                "Check a procgen graph",
                "Compiles a graph, from a file (`graph`) or as JSON in procgen_graph_get's shape (`json`), against the server's node types and returns every error: unknown node types, edges of mismatched types, open required inputs, cycles, parameters undeclared, of the wrong kind or out of range, and offline nodes in a runtime graph (`runtime`).",
                Permission::WorldRead,
            )
            .example("The reference graph", json!({ "graph": "engine/content/world/reference/pg_valley.procgraph.ron" }))
            .input(object(json!({
                "graph": graph,
                "json": { "type": "object" },
                "runtime": { "type": "boolean" },
                "resolution_m": resolution,
                "exposed": exposed,
            }), &[])),
            ToolDesc::new(
                "procgen_preview",
                "Run a procgen graph over a region",
                "Evaluates `outputs` (`node.pin`, such as `6.height`) of a graph over `bounds` ({min, max} in metres on the ground plane) or one `tile` ([x, z] of procgen.tile_size_m), at `resolution_m` with `seed`, in memory, and returns an `eval_id` for procgen_result and procgen_explain. At most 1,048,576 samples; nothing is written; graphs with source nodes are refused (bake them).",
                Permission::WorldRead,
            )
            .example("A corner of the reference valley", json!({
                "graph": "engine/content/world/reference/pg_valley.procgraph.ron",
                "outputs": ["1.height"],
                "bounds": { "min": [0, 0], "max": [128, 128] },
                "seed": 7,
            }))
            .input(object(json!({
                "graph": graph,
                "outputs": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                "bounds": object(json!({
                    "min": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                    "max": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                }), &["min", "max"]),
                "tile": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 },
                "seed": { "type": "integer", "minimum": 0 },
                "resolution_m": resolution,
                "exposed": exposed,
            }), &["graph", "outputs"])),
            ToolDesc::new(
                "procgen_result",
                "Read a procgen run's results",
                "A run's region, seed, piece counts and each output: a field's sample count, min, max and mean; an element set's count and first 64 elements (hex id, ground position); a spline set's ids and tags. `image`, one of the run's field outputs (`node.pin`), adds a PNG of it as grey from its lowest to its highest value.",
                Permission::WorldRead,
            )
            .example("A run's numbers", json!({ "eval_id": 1 }))
            .input(object(json!({
                "eval_id": { "type": "integer", "minimum": 1 },
                "image": { "type": "string" },
            }), &["eval_id"])),
            ToolDesc::new(
                "procgen_explain",
                "Explain a generated element",
                "Where an element (point, placement or spline, by its hex id from procgen_result) came from: the run, the output pin and node that made it, the node's type, resolved parameters and inputs (which node and pin each reads), the tile it stands in and the seed. Reads the last 8 runs.",
                Permission::WorldRead,
            )
            .example("An element", json!({ "element_id": "00000000000000ff" }))
            .input(object(json!({ "element_id": { "type": "string" } }), &["element_id"])),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "procgen_nodes" => Ok(ToolOutput::new(self.nodes(args))),
            "procgen_graph_get" => self.graph_get(args).map(ToolOutput::new),
            "procgen_graph_validate" => self.validate(args).map(ToolOutput::new),
            "procgen_preview" => self.preview(args).map(ToolOutput::new),
            "procgen_result" => self.result(args),
            "procgen_explain" => self.explain(args).map(ToolOutput::new),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

#[cfg(test)]
mod city_tests {
    use super::*;
    use euc_procgen::{
        EvalMode, GenContext, GenSpline, GridRect, NodeStableId, NodeTypeName, ParamValue, Params,
        SplineClass, SplineSet, SplineVertex,
    };

    /// A layout of a 3 × 3 grid of 120 m blocks.
    fn grid_city() -> euc_procgen::city::CityLayout {
        let mut splines = Vec::new();
        for k in 0..4 {
            let at = k as f64 * 120.0;
            for (i, pts) in [[[at, -10.0], [at, 370.0]], [[-10.0, at], [370.0, at]]]
                .into_iter()
                .enumerate()
            {
                splines.push(GenSpline {
                    id: OutputElementId(10 + 2 * k + i as u64),
                    class: SplineClass::Road,
                    tag: "local".into(),
                    lanes_each_way: 1,
                    speed_limit_mps: 10.0,
                    points: pts
                        .iter()
                        .map(|p| SplineVertex {
                            pos: [p[0], 0.0, p[1]],
                            width_m: 8.0,
                            bank_rad: 0.0,
                        })
                        .collect(),
                });
            }
        }
        let region = GridRect::new(-50, -50, 450, 450);
        let set = SplineSet::new(region, 1.0, splines).unwrap();
        let ring = [[0.0, 0.0], [360.0, 0.0], [360.0, 360.0], [0.0, 360.0]]
            .iter()
            .map(|[x, z]| ParamValue::List(vec![ParamValue::Float(*x), ParamValue::Float(*z)]))
            .collect();
        let params = Params::new()
            .with(
                "districts",
                ParamValue::List(vec![ParamValue::List(vec![
                    ParamValue::Text("all".into()),
                    ParamValue::List(ring),
                    ParamValue::List(vec![]),
                ])]),
            )
            .with("sidewalk_m", ParamValue::Float(3.0))
            .with("min_lot_m2", ParamValue::Float(300.0))
            .with("max_lot_m2", ParamValue::Float(2000.0))
            .with("min_frontage_m", ParamValue::Float(8.0))
            .with("split_jitter", ParamValue::Float(0.1))
            .with("curve_step_m", ParamValue::Float(4.0))
            .with("max_height_gap_m", ParamValue::Float(1.5));
        let p = euc_procgen_nodes_offline::city::CityParams::read(&params).unwrap();
        let ctx = GenContext {
            seed: 1,
            node: NodeStableId(2),
            region,
            tile: None,
            resolution_m: 1.0,
            mode: EvalMode::Offline,
            sources: None,
        };
        let ty = NodeTypeName::new("city.layout", 1).unwrap();
        euc_procgen_nodes_offline::city::layout(ctx.node, &ty, ctx.hash_rng(), &set, &p).unwrap()
    }

    #[test]
    fn a_layout_is_reported_and_its_lots_are_found() {
        let city = Arc::new(grid_city());
        let data = PinData::CityLayout(Arc::clone(&city));
        let report = output_json(&PinRef::new(NodeStableId(2), "city"), &data);
        assert_eq!(report["kind"], "city");
        assert_eq!(report["detail"]["blocks"]["subdivided"], 9);
        assert_eq!(report["detail"]["lots"], city.lots.len());
        let listed = report["detail"]["elements"].as_array().unwrap();
        assert_eq!(listed.len(), city.lots.len().min(MAX_LISTED_ELEMENTS));
        let lot = &city.lots[3];
        let at = find(&data, lot.id).expect("the lot is found");
        assert_eq!(at, ring_centroid(&lot.polygon).to_m());
        assert!(find(&data, city.blocks[0].id).is_some());
        assert!(find(&data, OutputElementId(1)).is_none());
    }
}
