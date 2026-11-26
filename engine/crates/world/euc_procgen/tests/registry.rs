//! PROC-01: node registration and typed access to parameters and pins.

use euc_procgen::{
    GenContext, NodeDesc, NodeInputs, NodeOutputs, NodeRegistry, NodeScope, NodeTypeName,
    ParamDesc, ParamValue, Params, PinData, PinDesc, PinType, ProcError, ProcNode,
};

/// A node whose description the test writes: `out = in + bias`.
struct Toy(NodeDesc);

impl ProcNode for Toy {
    fn desc(&self) -> NodeDesc {
        self.0.clone()
    }

    fn evaluate(
        &self,
        _ctx: &GenContext,
        params: &Params,
        inputs: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let value = inputs.scalar("in")? + params.f64("bias")?;
        Ok(NodeOutputs::new().with("out", PinData::Scalar(value)))
    }
}

fn desc(name: &str) -> NodeDesc {
    NodeDesc {
        name: NodeTypeName::parse(name).expect("name"),
        category: "test".into(),
        inputs: vec![PinDesc::new("in", PinType::Scalar)],
        outputs: vec![PinDesc::new("out", PinType::Scalar)],
        params: vec![
            ParamDesc::new("bias", ParamValue::Float(1.0), "Added to the input.")
                .range(-10.0, 10.0)
                .unit("m"),
        ],
    }
}

#[test]
fn registers_finds_and_lists_in_name_order() {
    let mut registry = NodeRegistry::new();
    assert!(registry.is_empty());
    for name in ["test.b@1", "test.a@2", "test.a@1"] {
        registry
            .register(Box::new(Toy(desc(name))))
            .expect("registers");
    }
    assert_eq!(registry.len(), 3);
    let names: Vec<String> = registry.schemas().map(|d| d.name.to_string()).collect();
    assert_eq!(names, ["test.a@1", "test.a@2", "test.b@1"]);

    let a2 = NodeTypeName::parse("test.a@2").expect("name");
    let node = registry.get(&a2).expect("found");
    assert_eq!(node.desc().name, a2);
    // The trait's defaults: no halo, tiled, allowed at runtime.
    let params = Params::new();
    assert_eq!(
        (
            node.halo_m(&params),
            node.halo_samples(&params),
            node.scope(),
            node.runtime_allowed()
        ),
        (0.0, 0, NodeScope::Tiled, true)
    );
    assert!(registry
        .get(&NodeTypeName::parse("test.a@3").expect("name"))
        .is_none());
}

#[test]
fn a_taken_name_is_refused() {
    let mut registry = NodeRegistry::new();
    registry
        .register(Box::new(Toy(desc("test.a@1"))))
        .expect("registers");
    assert_eq!(
        registry.register(Box::new(Toy(desc("test.a@1")))),
        Err(ProcError::DuplicateType(
            NodeTypeName::parse("test.a@1").expect("name")
        ))
    );
    assert_eq!(registry.len(), 1);
}

#[test]
fn a_description_that_repeats_a_name_is_refused() {
    let mut registry = NodeRegistry::new();
    let mut twice_in = desc("test.in@1");
    twice_in.inputs.push(PinDesc::optional("in", PinType::Mask));
    let mut twice_out = desc("test.out@1");
    twice_out.outputs.push(PinDesc::new("out", PinType::Scalar));
    let mut twice_param = desc("test.param@1");
    twice_param
        .params
        .push(ParamDesc::new("bias", ParamValue::Int(0), ""));
    for (bad, what) in [
        (twice_in, "input"),
        (twice_out, "output"),
        (twice_param, "parameter"),
    ] {
        let result = registry.register(Box::new(Toy(bad)));
        assert!(
            matches!(&result, Err(ProcError::BadNodeDesc { what: found, .. }) if *found == what),
            "{what}: {result:?}"
        );
    }
    let mut exposed_default = desc("test.exposed@1");
    exposed_default.params[0].default = ParamValue::Exposed("x".into());
    assert!(matches!(
        registry.register(Box::new(Toy(exposed_default))),
        Err(ProcError::Param { .. })
    ));
    assert!(registry.is_empty());
}

#[test]
fn a_node_reads_typed_inputs_and_parameters() {
    let node = Toy(desc("test.a@1"));
    let ctx = GenContext {
        seed: 1,
        node: euc_procgen::NodeStableId(1),
        region: euc_procgen::GridRect::new(0, 0, 1, 1),
        tile: None,
        resolution_m: 1.0,
        mode: euc_procgen::EvalMode::Offline,
        sources: None,
    };
    let input = PinData::Scalar(2.5);
    let pins = [("in", Some(&input))];
    let params = Params::new().with("bias", ParamValue::Int(2));
    let out = node
        .evaluate(&ctx, &params, &NodeInputs::new(&pins))
        .expect("runs");
    assert_eq!(out.get("out"), Some(&PinData::Scalar(4.5)));
    assert_eq!(out.iter().count(), 1);

    // An open pin, a pin of the wrong type and a parameter of the wrong kind are errors.
    let open = [("in", None)];
    assert!(matches!(
        node.evaluate(&ctx, &params, &NodeInputs::new(&open)),
        Err(ProcError::Pin { .. })
    ));
    let seed = PinData::Seed(3);
    let wrong = [("in", Some(&seed))];
    assert!(matches!(
        node.evaluate(&ctx, &params, &NodeInputs::new(&wrong)),
        Err(ProcError::Pin { .. })
    ));
    assert_eq!(NodeInputs::new(&wrong).seed("in"), Ok(3));
    let text = Params::new().with("bias", ParamValue::Text("x".into()));
    assert!(matches!(
        node.evaluate(&ctx, &text, &NodeInputs::new(&pins)),
        Err(ProcError::Param { .. })
    ));
    assert!(matches!(
        node.evaluate(&ctx, &Params::new(), &NodeInputs::new(&pins)),
        Err(ProcError::Param { .. })
    ));
}

#[test]
fn params_read_each_kind() {
    let params = Params::new()
        .with("b", ParamValue::Bool(true))
        .with("i", ParamValue::Int(-4))
        .with("f", ParamValue::Float(0.5))
        .with("t", ParamValue::Text("x".into()))
        .with("l", ParamValue::List(vec![ParamValue::Int(1)]));
    assert_eq!(params.bool("b"), Ok(true));
    assert_eq!(params.i64("i"), Ok(-4));
    assert_eq!(params.f64("i"), Ok(-4.0));
    assert_eq!(params.f32("f"), Ok(0.5));
    assert_eq!(params.text("t"), Ok("x"));
    assert_eq!(params.list("l"), Ok(&[ParamValue::Int(1)][..]));
    // A float is not a whole number: nothing rounds silently.
    assert!(params.i64("f").is_err());
    assert!(params.bool("i").is_err() && params.text("b").is_err() && params.list("t").is_err());
    assert_eq!(
        params.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        ["b", "f", "i", "l", "t"]
    );
}
