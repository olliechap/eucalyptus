// Most of these tests run graphs on the interpreter, a development feature (SCRIPT-25).
#![cfg_attr(not(feature = "interpreter"), allow(dead_code, unused_imports))]

//! SCRIPT-18: graph host calls through reflected `#[script_api(call)]` functions, over generic
//! fixtures.

use euc_ecs::Entity;
use euc_reflect::{fn_info, ContextSlot, Reflect, TypeRegistry};
use euc_script::nodes::node_signature;
use euc_script::{
    reflected_pin_type, ApiItem, ApiVersion, GraphCompiler, HostBindings, Literal, PinType,
    ScriptError, ScriptEvent, ScriptGraph, ScriptHost, Stability, TickEnv, TickReport,
};

const API: ApiVersion = ApiVersion::new(1, 0);

/// The host context the default lender lends.
#[derive(Debug, Default)]
pub struct Game {
    pub log: Vec<i64>,
    pub calls: u32,
    pub seen: Vec<Option<Entity>>,
}

/// A host context lent in parts by its own lender.
#[derive(Debug, Default)]
pub struct Parts {
    pub log: Log,
    pub scale: Scale,
}

#[derive(Debug, Default)]
pub struct Log(pub Vec<f64>);

#[derive(Debug, Default)]
pub struct Scale(pub f32);

/// Never lent by any host here.
#[derive(Debug, Default)]
pub struct Unlent;

#[derive(Debug)]
pub struct Refused(pub &'static str);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refused: {}", self.0)
    }
}

#[derive(Reflect, Debug, Default)]
#[reflect(path = "fixture::Counter")]
pub struct Counter {
    pub n: i64,
}

#[euc_reflect::script_api(call)]
impl Counter {
    pub fn bump(&mut self) {
        self.n += 1;
    }
}

pub mod ops {
    use super::{Entity, Game, Log, Refused, Scale, Unlent};

    /// Adds two numbers.
    #[euc_reflect::script_api(call, path = "fixture::add", stability = "stable", since = "1.0")]
    pub fn add(a: i64, b: i32) -> i64 {
        a.wrapping_add(i64::from(b))
    }

    #[euc_reflect::script_api(call, path = "fixture::record")]
    pub fn record(value: i64, #[script_api(context)] game: &mut Game) {
        game.log.push(value);
    }

    #[euc_reflect::script_api(call, path = "fixture::twice", attr(pure))]
    pub fn twice(x: i32) -> i64 {
        i64::from(x) * 2
    }

    #[euc_reflect::script_api(call, path = "fixture::checked_div")]
    pub fn checked_div(a: i64, b: i64) -> Result<i64, Refused> {
        if b == 0 {
            Err(Refused("division by zero"))
        } else {
            Ok(a / b)
        }
    }

    #[euc_reflect::script_api(call, path = "fixture::narrow")]
    pub fn narrow(v: u8, #[script_api(context)] game: &mut Game) -> u8 {
        game.calls += 1;
        v
    }

    #[euc_reflect::script_api(call, path = "fixture::remember")]
    pub fn remember(e: Option<Entity>, #[script_api(context)] game: &mut Game) {
        game.seen.push(e);
    }

    #[euc_reflect::script_api(call, path = "fixture::need")]
    pub fn need(e: Entity) -> Option<Entity> {
        Some(e)
    }

    #[euc_reflect::script_api(call, path = "fixture::scaled")]
    pub fn scaled(
        x: f32,
        #[script_api(context)] scale: &Scale,
        #[script_api(context)] log: &mut Log,
    ) -> f64 {
        let v = f64::from(x * scale.0);
        log.0.push(v);
        v
    }

    #[euc_reflect::script_api(call, path = "fixture::unlent")]
    pub fn unlent(#[script_api(context)] _u: &Unlent) {}

    #[euc_reflect::script_api(path = "fixture::listed")]
    pub fn listed(a: i64) -> i64 {
        a
    }

    #[euc_reflect::script_api(call, path = "fixture::label")]
    pub fn label(n: i64) -> String {
        n.to_string()
    }

    #[euc_reflect::script_api(call, path = "fixture::named")]
    pub fn named(name: String) -> i64 {
        name.len() as i64
    }

    #[euc_reflect::script_api(call, path = "fixture::bump_in_place")]
    pub fn bump_in_place(v: &mut i64) {
        *v += 1;
    }

    #[euc_reflect::script_api(call, path = "fixture::nothing", attr(pure))]
    pub fn nothing() {}
}

fn text(s: &str) -> Literal {
    Literal::Text(s.to_string())
}

fn compile_and_load(graph: &ScriptGraph, b: &HostBindings<Game>) -> ScriptHost {
    let program = GraphCompiler::compile(graph, b.api()).expect("graph compiles");
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    host
}

fn tick<C>(host: &mut ScriptHost, ctx: &mut C, b: &mut HostBindings<C>, n: u64) -> TickReport {
    host.tick(ctx, b, &TickEnv::fixed(n, 1.0 / 60.0))
}

/// A tick that adds 40 and 2 and records the sum.
fn add_and_record() -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let add = g.add_with("host.call", &[("item", text("fixture::add"))]);
    let record = g.add_with("host.call", &[("item", text("fixture::record"))]);
    g.set_default(add, "a", Literal::Int(40));
    g.set_default(add, "b", Literal::Int(2));
    g.connect(t, "then", add, "in");
    g.connect(add, "then", record, "in");
    g.connect(add, "result", record, "value");
    g
}

#[cfg(feature = "interpreter")]
#[test]
fn a_reflected_function_runs_in_a_graph() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::add)).unwrap();
    b.add_reflected(fn_info!(ops::record)).unwrap();
    let mut host = compile_and_load(&add_and_record(), &b);
    let mut game = Game::default();
    for n in 0..3 {
        let report = tick(&mut host, &mut game, &mut b, n);
        assert!(report.faults.is_empty(), "{:?}", report.faults);
    }
    assert_eq!(game.log, vec![42, 42, 42]);
}

#[test]
fn pins_come_from_the_fn_info() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::add)).unwrap();
    let mut g = ScriptGraph::new(API);
    let add = g.add_with("host.call", &[("item", text("fixture::add"))]);
    let sig = node_signature(g.node(add).unwrap(), b.api(), &[]).unwrap();
    assert_eq!(
        sig.inputs,
        vec![
            ("in".to_string(), PinType::Exec),
            ("a".to_string(), PinType::Int),
            ("b".to_string(), PinType::Int),
        ]
    );
    assert_eq!(
        sig.outputs,
        vec![
            ("then".to_string(), PinType::Exec),
            ("result".to_string(), PinType::Int),
        ]
    );
    assert!(!sig.pure);
    let item = b.api().item("fixture::add").unwrap();
    assert_eq!(item.stability, Stability::Stable);
    assert_eq!(item.docs, "Adds two numbers.");
    assert_eq!(&ApiItem::from_reflected(fn_info!(ops::add)).unwrap(), item);
    // A function returning `()` has no result pin; a context parameter has no pin.
    b.add_reflected(fn_info!(ops::record)).unwrap();
    let record = g.add_with("host.call", &[("item", text("fixture::record"))]);
    let sig = node_signature(g.node(record).unwrap(), b.api(), &[]).unwrap();
    assert_eq!(
        sig.inputs,
        vec![
            ("in".to_string(), PinType::Exec),
            ("value".to_string(), PinType::Int),
        ]
    );
    assert_eq!(sig.outputs, vec![("then".to_string(), PinType::Exec)]);
}

#[cfg(feature = "interpreter")]
#[test]
fn a_pure_reflected_function_has_no_exec_pins() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::twice)).unwrap();
    b.add_reflected(fn_info!(ops::record)).unwrap();
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let twice = g.add_with("host.call", &[("item", text("fixture::twice"))]);
    let record = g.add_with("host.call", &[("item", text("fixture::record"))]);
    let sig = node_signature(g.node(twice).unwrap(), b.api(), &[]).unwrap();
    assert!(sig.pure);
    assert_eq!(sig.inputs, vec![("x".to_string(), PinType::Int)]);
    g.set_default(twice, "x", Literal::Int(21));
    g.connect(t, "then", record, "in");
    g.connect(twice, "result", record, "value");
    let mut host = compile_and_load(&g, &b);
    let mut game = Game::default();
    tick(&mut host, &mut game, &mut b, 0);
    assert_eq!(game.log, vec![42]);
}

#[test]
fn the_type_check_refuses_a_wrong_pin() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::add)).unwrap();
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let time = g.add("world.time");
    let add = g.add_with("host.call", &[("item", text("fixture::add"))]);
    g.connect(t, "then", add, "in");
    // A Float into an Int pin.
    g.connect(time, "seconds", add, "a");
    let diags = GraphCompiler::compile(&g, b.api()).unwrap_err();
    assert!(
        diags.iter().any(|d| d.node == Some(add)),
        "no diagnostic on the call node: {diags:?}"
    );
    // A literal of the wrong type on an unlinked pin.
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let add = g.add_with("host.call", &[("item", text("fixture::add"))]);
    g.connect(t, "then", add, "in");
    g.set_default(add, "b", Literal::Bool(true));
    assert!(GraphCompiler::compile(&g, b.api()).is_err());
}

#[test]
fn unsupported_functions_are_refused_when_added() {
    let mut b = HostBindings::<Game>::new(API);
    let cases: [(&'static euc_reflect::FnInfo, &str); 6] = [
        (fn_info!(ops::listed), "not marked `#[script_api(call)]`"),
        (fn_info!(ops::label), "returns a String"),
        (fn_info!(ops::named), "parameter `name` is a String"),
        (fn_info!(ops::bump_in_place), "parameter `v` is `&mut`"),
        (fn_info!(ops::nothing), "marked `pure` and returns nothing"),
        (
            &<Counter as euc_reflect::ScriptMethods>::SCRIPT_METHODS[0],
            "method with `self`",
        ),
    ];
    for (info, why) in cases {
        let err = b.add_reflected(info).unwrap_err();
        let ScriptError::Binding(message) = &err else {
            panic!("{err:?}");
        };
        assert!(message.contains(&info.path()), "{message}");
        assert!(message.contains(why), "{message} does not say {why}");
        assert!(ApiItem::from_reflected(info).is_err());
    }
    assert_eq!(b.api().items().count(), 0, "a refused function was added");

    assert_eq!(
        reflected_pin_type(<bool as Reflect>::type_info()),
        Some(PinType::Bool)
    );
    for int in [
        <i32 as Reflect>::type_info(),
        <i64 as Reflect>::type_info(),
        <u8 as Reflect>::type_info(),
        <u16 as Reflect>::type_info(),
        <u32 as Reflect>::type_info(),
    ] {
        assert_eq!(reflected_pin_type(int), Some(PinType::Int));
    }
    assert_eq!(
        reflected_pin_type(<f32 as Reflect>::type_info()),
        Some(PinType::Float)
    );
    assert_eq!(
        reflected_pin_type(<f64 as Reflect>::type_info()),
        Some(PinType::Float)
    );
    assert_eq!(
        reflected_pin_type(<Entity as Reflect>::type_info()),
        Some(PinType::Entity)
    );
    assert_eq!(
        reflected_pin_type(<Option<Entity> as Reflect>::type_info()),
        Some(PinType::Entity)
    );
    assert_eq!(reflected_pin_type(<String as Reflect>::type_info()), None);
    assert_eq!(reflected_pin_type(<Vec<i64> as Reflect>::type_info()), None);
    assert_eq!(
        reflected_pin_type(<Option<i64> as Reflect>::type_info()),
        None
    );
    assert_eq!(reflected_pin_type(<Counter as Reflect>::type_info()), None);
}

#[cfg(feature = "interpreter")]
#[test]
fn a_failed_call_faults_with_the_node() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::checked_div)).unwrap();
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let div = g.add_with("host.call", &[("item", text("fixture::checked_div"))]);
    g.connect(t, "then", div, "in");
    g.set_default(div, "a", Literal::Int(7));
    g.set_default(div, "b", Literal::Int(0));
    let mut host = compile_and_load(&g, &b);
    let mut game = Game::default();
    let report = tick(&mut host, &mut game, &mut b, 0);
    assert_eq!(report.faults.len(), 1);
    let message = &report.faults[0].1;
    assert!(
        message.starts_with(&format!("node {}: ", div.0)),
        "{message}"
    );
    assert!(
        message.contains("fixture::checked_div failed: refused: division by zero"),
        "{message}"
    );
}

#[cfg(feature = "interpreter")]
#[test]
fn an_int_out_of_range_faults_before_the_call() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::narrow)).unwrap();
    b.add_reflected(fn_info!(ops::record)).unwrap();
    let graph = |v: i64| {
        let mut g = ScriptGraph::new(API);
        let t = g.add("event.tick");
        let narrow = g.add_with("host.call", &[("item", text("fixture::narrow"))]);
        let record = g.add_with("host.call", &[("item", text("fixture::record"))]);
        g.connect(t, "then", narrow, "in");
        g.connect(narrow, "then", record, "in");
        g.connect(narrow, "result", record, "value");
        g.set_default(narrow, "v", Literal::Int(v));
        (g, narrow)
    };
    let (g, narrow) = graph(300);
    let mut host = compile_and_load(&g, &b);
    let mut game = Game::default();
    let report = tick(&mut host, &mut game, &mut b, 0);
    let message = &report.faults[0].1;
    assert!(
        message.starts_with(&format!("node {}: ", narrow.0)),
        "{message}"
    );
    assert!(
        message.contains("argument `v` 300 does not fit a u8"),
        "{message}"
    );
    assert_eq!(game.calls, 0, "the function ran");
    assert!(game.log.is_empty());

    let (g, _) = graph(255);
    let mut host = compile_and_load(&g, &b);
    let report = tick(&mut host, &mut game, &mut b, 0);
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    assert_eq!((game.calls, game.log.as_slice()), (1, &[255][..]));
}

fn lend_parts(ctx: &mut Parts, call: &mut dyn FnMut(&mut [ContextSlot<'_>])) {
    let Parts { log, scale } = ctx;
    call(&mut [ContextSlot::new(log), ContextSlot::shared(scale)]);
}

#[cfg(feature = "interpreter")]
#[test]
fn context_is_lent_by_the_host() {
    let mut b = HostBindings::<Parts>::new(API);
    b.add_reflected_with(fn_info!(ops::scaled), lend_parts)
        .unwrap();
    b.add_reflected_with(fn_info!(ops::unlent), lend_parts)
        .unwrap();
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let scaled = g.add_with("host.call", &[("item", text("fixture::scaled"))]);
    g.connect(t, "then", scaled, "in");
    // An Int literal widens into the Float pin.
    g.set_default(scaled, "x", Literal::Int(3));
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut parts = Parts {
        log: Log::default(),
        scale: Scale(0.5),
    };
    let report = tick(&mut host, &mut parts, &mut b, 0);
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    assert_eq!(parts.log.0, vec![1.5]);

    // A context parameter the lender does not lend faults the call, naming what is missing.
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let unlent = g.add_with("host.call", &[("item", text("fixture::unlent"))]);
    g.connect(t, "then", unlent, "in");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let report = tick(&mut host, &mut parts, &mut b, 0);
    let message = &report.faults[0].1;
    assert!(
        message.starts_with(&format!("node {}: ", unlent.0)),
        "{message}"
    );
    assert!(message.contains("did not supply"), "{message}");
}

#[cfg(feature = "interpreter")]
#[test]
fn entities_cross_the_call() {
    let mut b = HostBindings::<Game>::new(API);
    b.add_reflected(fn_info!(ops::need)).unwrap();
    b.add_reflected(fn_info!(ops::remember)).unwrap();
    // trigger enter -> need(other) -> remember(result); trigger exit -> remember(other).
    let mut g = ScriptGraph::new(API);
    let enter = g.add("event.trigger_enter");
    let need = g.add_with("host.call", &[("item", text("fixture::need"))]);
    let keep = g.add_with("host.call", &[("item", text("fixture::remember"))]);
    g.connect(enter, "then", need, "in");
    g.connect(enter, "other", need, "e");
    g.connect(need, "then", keep, "in");
    g.connect(need, "result", keep, "e");
    let exit = g.add("event.trigger_exit");
    let keep_exit = g.add_with("host.call", &[("item", text("fixture::remember"))]);
    g.connect(exit, "then", keep_exit, "in");
    g.connect(exit, "other", keep_exit, "e");
    let mut host = compile_and_load(&g, &b);
    let mut game = Game::default();
    let e = Entity::from_bits((7 << 32) | 3).unwrap();
    host.raise(ScriptEvent::TriggerEnter {
        trigger: "t".into(),
        other: Some(e),
    });
    host.raise(ScriptEvent::TriggerExit {
        trigger: "t".into(),
        other: None,
    });
    let report = tick(&mut host, &mut game, &mut b, 0);
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    assert_eq!(game.seen, vec![Some(e), None]);

    // No entity for an `Entity` parameter faults before the call.
    host.raise(ScriptEvent::TriggerEnter {
        trigger: "t".into(),
        other: None,
    });
    let report = tick(&mut host, &mut game, &mut b, 1);
    let message = &report.faults[0].1;
    assert!(
        message.starts_with(&format!("node {}: ", need.0)),
        "{message}"
    );
    assert!(message.contains("argument `e` is no entity"), "{message}");
    assert_eq!(game.seen.len(), 2);
}

#[cfg(feature = "interpreter")]
#[test]
fn a_saved_graph_loads_across_registration_orders() {
    let mut first = HostBindings::<Game>::new(API);
    first.add_reflected(fn_info!(ops::add)).unwrap();
    first.add_reflected(fn_info!(ops::record)).unwrap();
    let saved = add_and_record().to_ron().unwrap();
    // The node names the function by its stable path, not by an index.
    assert!(saved.contains("\"fixture::add\""), "{saved}");
    assert!(saved.contains("\"fixture::record\""), "{saved}");

    // Another build: other functions around them, added in another order.
    let mut second = HostBindings::<Game>::new(API);
    second.add_reflected(fn_info!(ops::twice)).unwrap();
    second.add_reflected(fn_info!(ops::record)).unwrap();
    second.add_reflected(fn_info!(ops::checked_div)).unwrap();
    second.add_reflected(fn_info!(ops::add)).unwrap();
    let loaded = ScriptGraph::from_ron(&saved).unwrap();
    let mut results = Vec::new();
    for b in [&mut first, &mut second] {
        let program = GraphCompiler::compile(&loaded, b.api()).unwrap();
        let mut host = ScriptHost::new();
        host.load_graph(&program).unwrap();
        let mut game = Game::default();
        let report = tick(&mut host, &mut game, b, 0);
        assert!(report.faults.is_empty(), "{:?}", report.faults);
        results.push(game.log);
    }
    assert_eq!(results, vec![vec![42], vec![42]]);
}

#[test]
fn the_registry_adds_in_path_order() {
    let infos = [
        fn_info!(ops::record),
        fn_info!(ops::label),
        fn_info!(ops::listed),
        fn_info!(ops::twice),
        fn_info!(ops::add),
    ];
    let mut names = Vec::new();
    for order in [infos, {
        let mut r = infos;
        r.reverse();
        r
    }] {
        let mut registry = TypeRegistry::new();
        for info in order {
            registry.register_fn(info).unwrap();
        }
        let mut b = HostBindings::<Game>::new(API);
        let refused = b.add_registry(&registry, euc_script::lend_self::<Game>);
        let refused: Vec<&str> = refused.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(refused, vec!["fixture::label"]);
        names.push(
            b.api()
                .items()
                .map(|item| item.name.clone())
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        names[0],
        vec!["fixture::add", "fixture::record", "fixture::twice"]
    );
    assert_eq!(names[0], names[1]);
}

// REFL-19: `euc_math::Vec3` crosses on the `Vec3` pin. SCRIPT-20: `Vec2`, `Vec4`, `Quat` and
// `Transform` cross on their own pins; `WorldPos` stays host-side.

/// Where the vector fixtures put their result.
#[derive(Debug, Default)]
pub struct Spots(pub Vec<euc_math::Vec3>);

pub mod vectors {
    use euc_math::{Quat, Transform, Vec3, WorldPos};

    use super::Spots;

    /// `at` moved along `by`, `scale` times.
    #[euc_reflect::script_api(call, path = "fixture::offset", attr(pure))]
    pub fn offset(at: Vec3, by: &Vec3, scale: f32) -> Vec3 {
        at + *by * scale
    }

    #[euc_reflect::script_api(call, path = "fixture::put")]
    pub fn put(at: Vec3, #[script_api(context)] spots: &mut Spots) {
        spots.0.push(at);
    }

    /// `q` turned by `by`, as a quaternion product.
    #[euc_reflect::script_api(call, path = "fixture::spin", attr(pure))]
    pub fn spin(q: Quat, by: Quat) -> Quat {
        by * q
    }

    /// `t` moved by `by`.
    #[euc_reflect::script_api(call, path = "fixture::shift", attr(pure))]
    pub fn shift(t: Transform, by: Vec3) -> Transform {
        Transform {
            translation: t.translation + by,
            ..t
        }
    }

    #[euc_reflect::script_api(call, path = "fixture::put_transform")]
    pub fn put_transform(t: Transform, #[script_api(context)] spots: &mut Spots) {
        spots.0.push(t.translation);
        spots.0.push(t.scale);
    }

    #[euc_reflect::script_api(call, path = "fixture::put_quat")]
    pub fn put_quat(q: Quat, #[script_api(context)] spots: &mut Spots) {
        spots.0.push(Vec3::new(q.x, q.y, q.z));
        spots.0.push(Vec3::new(q.w, 0.0, 0.0));
    }

    #[euc_reflect::script_api(call, path = "fixture::origin_of")]
    pub fn origin_of(p: WorldPos) -> Vec3 {
        Vec3::new(p.0.x as f32, p.0.y as f32, p.0.z as f32)
    }

    #[euc_reflect::script_api(call, path = "fixture::place")]
    pub fn place(at: Vec3) -> WorldPos {
        WorldPos(euc_math::DVec3::new(at.x.into(), at.y.into(), at.z.into()))
    }
}

/// A tick that moves a point along a vector and puts the result, with every input a default.
fn offset_and_put(at: [f32; 3], by: [f32; 3], scale: f64) -> ScriptGraph {
    let mut g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let offset = g.add_with("host.call", &[("item", text("fixture::offset"))]);
    let put = g.add_with("host.call", &[("item", text("fixture::put"))]);
    g.set_default(offset, "at", Literal::Vec3(at));
    g.set_default(offset, "by", Literal::Vec3(by));
    g.set_default(offset, "scale", Literal::Float(scale));
    g.connect(t, "then", put, "in");
    g.connect(offset, "result", put, "at");
    g
}

fn vector_bindings() -> HostBindings<Spots> {
    let mut b = HostBindings::<Spots>::new(API);
    b.add_reflected(fn_info!(vectors::offset)).unwrap();
    b.add_reflected(fn_info!(vectors::put)).unwrap();
    b
}

#[test]
fn math_types_map_to_their_pins() {
    for (info, pin) in [
        (<euc_math::Vec2 as Reflect>::type_info(), PinType::Vec2),
        (<euc_math::Vec3 as Reflect>::type_info(), PinType::Vec3),
        (<euc_math::Vec4 as Reflect>::type_info(), PinType::Vec4),
        (<euc_math::Quat as Reflect>::type_info(), PinType::Quat),
        (
            <euc_math::Transform as Reflect>::type_info(),
            PinType::Transform,
        ),
    ] {
        assert_eq!(reflected_pin_type(info), Some(pin), "{}", info.path);
    }
    for info in [
        <euc_math::WorldPos as Reflect>::type_info(),
        <euc_math::DVec3 as Reflect>::type_info(),
    ] {
        assert_eq!(reflected_pin_type(info), None, "{}", info.path);
    }
    let b = vector_bindings();
    let mut g = ScriptGraph::new(API);
    let offset = g.add_with("host.call", &[("item", text("fixture::offset"))]);
    let sig = node_signature(g.node(offset).unwrap(), b.api(), &[]).unwrap();
    assert_eq!(
        sig.inputs,
        vec![
            ("at".to_string(), PinType::Vec3),
            ("by".to_string(), PinType::Vec3),
            ("scale".to_string(), PinType::Float),
        ]
    );
    assert_eq!(sig.outputs, vec![("result".to_string(), PinType::Vec3)]);
}

#[cfg(feature = "interpreter")]
#[test]
fn a_vec3_function_runs_in_a_graph() {
    let mut b = vector_bindings();
    let program = GraphCompiler::compile(
        &offset_and_put([1.0, 2.0, 3.0], [0.5, 0.0, -1.0], 2.0),
        b.api(),
    )
    .unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut spots = Spots::default();
    for n in 0..2 {
        let report = tick(&mut host, &mut spots, &mut b, n);
        assert!(report.faults.is_empty(), "{:?}", report.faults);
    }
    assert_eq!(spots.0, vec![euc_math::Vec3::new(2.0, 2.0, 1.0); 2]);
}

#[test]
fn a_world_pos_is_refused_as_host_side() {
    let mut b = HostBindings::<Spots>::new(API);
    for (f, path) in [
        (fn_info!(vectors::origin_of), "fixture::origin_of"),
        (fn_info!(vectors::place), "fixture::place"),
    ] {
        let text = b.add_reflected(f).unwrap_err().to_string();
        assert!(text.contains(path), "{text}");
        assert!(text.contains("WorldPos, which stays host-side"), "{text}");
        assert!(
            b.api().item(path).is_none(),
            "nothing is added on a refusal"
        );
    }
}

#[cfg(feature = "interpreter")]
#[test]
fn quat_and_transform_functions_run_in_a_graph() {
    let mut b = HostBindings::<Spots>::new(API);
    for f in [
        fn_info!(vectors::spin),
        fn_info!(vectors::shift),
        fn_info!(vectors::put_quat),
        fn_info!(vectors::put_transform),
    ] {
        b.add_reflected(f).unwrap();
    }
    let mut g = ScriptGraph::new(API);
    let node = g.add_with("host.call", &[("item", text("fixture::shift"))]);
    let sig = node_signature(g.node(node).unwrap(), b.api(), &[]).unwrap();
    assert_eq!(
        sig.inputs,
        vec![
            ("t".to_string(), PinType::Transform),
            ("by".to_string(), PinType::Vec3),
        ]
    );
    assert_eq!(
        sig.outputs,
        vec![("result".to_string(), PinType::Transform)]
    );
    g = ScriptGraph::new(API);
    let t = g.add("event.tick");
    let spin = g.add_with("host.call", &[("item", text("fixture::spin"))]);
    let shift = g.add_with("host.call", &[("item", text("fixture::shift"))]);
    let put_q = g.add_with("host.call", &[("item", text("fixture::put_quat"))]);
    let put_t = g.add_with("host.call", &[("item", text("fixture::put_transform"))]);
    // 90 degrees about Y, twice.
    let h = std::f32::consts::FRAC_1_SQRT_2;
    g.set_default(spin, "q", Literal::Vec4([0.0, h, 0.0, h]));
    g.set_default(spin, "by", Literal::Vec4([0.0, h, 0.0, h]));
    g.set_default(
        shift,
        "t",
        Literal::Transform([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 2.0]),
    );
    g.set_default(shift, "by", Literal::Vec3([0.5, 0.0, -1.0]));
    g.connect(t, "then", put_q, "in");
    g.connect(spin, "result", put_q, "q");
    g.connect(put_q, "then", put_t, "in");
    g.connect(shift, "result", put_t, "t");
    let program = GraphCompiler::compile(&g, b.api()).unwrap();
    let mut host = ScriptHost::new();
    host.load_graph(&program).unwrap();
    let mut spots = Spots::default();
    let report = tick(&mut host, &mut spots, &mut b, 0);
    assert!(report.faults.is_empty(), "{:?}", report.faults);
    let [q, w, at, scale] = spots.0[..] else {
        panic!("{:?}", spots.0)
    };
    // 180 degrees about Y: (0, 1, 0, 0) up to rounding.
    assert!(
        (q.y - 1.0).abs() < 1e-6 && q.x == 0.0 && q.z == 0.0,
        "{q:?}"
    );
    assert!(w.x.abs() < 1e-6, "{w:?}");
    assert_eq!(at, euc_math::Vec3::new(1.5, 2.0, 2.0));
    assert_eq!(scale, euc_math::Vec3::new(2.0, 2.0, 2.0));
}

#[cfg(feature = "interpreter")]
#[test]
fn a_saved_graph_with_vec3_defaults_round_trips() {
    // Values with no short decimal form, a negative zero, a subnormal and a large exponent.
    let at = [0.1, -2.7182817, -0.0];
    let by = [1.0e-7, f32::MIN_POSITIVE / 4.0, 3.4e38];
    let graph = offset_and_put(at, by, 1.0 / 3.0);
    let saved = graph.to_ron().unwrap();
    let loaded = ScriptGraph::from_ron(&saved).unwrap();
    // Saved again, the same bytes.
    assert_eq!(loaded.to_ron().unwrap(), saved);
    // Every float comes back with the same bits.
    let bits = |g: &ScriptGraph| -> Vec<u32> {
        g.nodes
            .iter()
            .flat_map(|n| n.pin_defaults.values())
            .filter_map(|l| match l {
                Literal::Vec3(v) => Some(v.map(f32::to_bits)),
                _ => None,
            })
            .flatten()
            .collect()
    };
    let want: Vec<u32> = at.iter().chain(&by).map(|v| v.to_bits()).collect();
    let mut found = bits(&loaded);
    found.sort_unstable();
    let mut sorted = want.clone();
    sorted.sort_unstable();
    assert_eq!(found, sorted);
    assert_eq!(bits(&graph), bits(&loaded));
    // A default stays a graph literal, not a reflected struct.
    assert!(!saved.contains("x:"), "{saved}");
    // And the loaded graph computes what the original does.
    let mut results = Vec::new();
    for g in [&graph, &loaded] {
        let mut b = vector_bindings();
        let program = GraphCompiler::compile(g, b.api()).unwrap();
        let mut host = ScriptHost::new();
        host.load_graph(&program).unwrap();
        let mut spots = Spots::default();
        let report = tick(&mut host, &mut spots, &mut b, 0);
        assert!(report.faults.is_empty(), "{:?}", report.faults);
        results.push(
            spots
                .0
                .iter()
                .map(|v| [v.x, v.y, v.z].map(f32::to_bits))
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(results[0], results[1]);
}
