//! Calling a reflected function through `Value`s (REFL-17), over generic fixtures.

use euc_reflect::{
    fn_info, script_api, CallError, CallFrame, ContextSlot, FnInfo, Pass, Reflect, ReflectError,
    ScriptMethods, TypeRegistry, Value,
};

#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::Meter")]
pub struct Meter {
    pub value: f32,
    pub limit: f32,
}

#[derive(Reflect, Clone, Debug, PartialEq)]
#[reflect(path = "fixture::Other")]
pub struct Other {
    pub n: i32,
}

/// A host value no script can name: not reflected.
#[derive(Debug, Default)]
pub struct Host {
    pub log: Vec<String>,
}

/// A second host value, lent for reading.
#[derive(Debug)]
pub struct Clock {
    pub tick: i64,
}

#[derive(Debug)]
pub struct Refused(pub &'static str);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refused: {}", self.0)
    }
}

pub mod ops {
    use super::{Clock, Host, Meter, Refused};

    #[euc_reflect::script_api(call)]
    pub fn add(a: i64, b: i64) -> i64 {
        a.wrapping_add(b)
    }

    /// Not marked `call`: listed, never callable.
    #[euc_reflect::script_api]
    pub fn listed(a: i64) -> i64 {
        a
    }

    #[euc_reflect::script_api(call)]
    pub fn describe(meter: &Meter, label: &str) -> String {
        format!("{label}={}/{}", meter.value, meter.limit)
    }

    #[euc_reflect::script_api(call)]
    pub fn fill(meter: &mut Meter, by: f32) {
        meter.value = (meter.value + by).min(meter.limit);
    }

    #[euc_reflect::script_api(call)]
    pub fn checked_div(a: i64, b: i64) -> Result<i64, Refused> {
        if b == 0 {
            Err(Refused("division by zero"))
        } else {
            Ok(a / b)
        }
    }

    #[euc_reflect::script_api(call)]
    pub fn must_be_positive(a: i64) -> Result<(), Refused> {
        if a > 0 {
            Ok(())
        } else {
            Err(Refused("not positive"))
        }
    }

    #[euc_reflect::script_api(call)]
    pub fn note(
        #[script_api(context)] host: &mut Host,
        text: &str,
        #[script_api(context)] clock: &Clock,
    ) -> i64 {
        host.log.push(format!("{}: {text}", clock.tick));
        host.log.len() as i64
    }

    #[euc_reflect::script_api(call)]
    pub fn twice(#[script_api(context)] first: &Host, #[script_api(context)] second: &Host) -> i64 {
        (first.log.len() + second.log.len()) as i64
    }

    /// Context recorded without `call`.
    #[euc_reflect::script_api]
    pub fn tick(#[script_api(context)] clock: &mut Clock) {
        clock.tick += 1;
    }
}

#[script_api(call)]
impl Meter {
    pub fn level(&self) -> f32 {
        self.value / self.limit
    }

    pub fn set(&mut self, value: f32) -> Result<(), Refused> {
        if value > self.limit {
            return Err(Refused("over the limit"));
        }
        self.value = value;
        Ok(())
    }

    pub fn into_limit(self) -> f32 {
        self.limit
    }

    pub fn new(limit: f32) -> Self {
        Meter { value: 0.0, limit }
    }

    pub fn empty(#[script_api(context)] host: &mut Host) -> Self {
        host.log.push("empty".into());
        Meter::new(1.0)
    }
}

fn method(name: &str) -> &'static FnInfo {
    <Meter as ScriptMethods>::SCRIPT_METHODS
        .iter()
        .find(|info| info.name == name)
        .unwrap()
}

fn call_err(result: Result<Value, ReflectError>) -> CallError {
    match result {
        Err(ReflectError::Call(err)) => err,
        other => panic!("expected a call error, got {other:?}"),
    }
}

fn meter(value: f32, limit: f32) -> Meter {
    Meter { value, limit }
}

#[test]
fn a_function_that_does_not_ask_is_not_callable() {
    let info = fn_info!(ops::listed);
    assert!(info.call.is_none());
    assert!(!info.is_callable());
    let mut args = [7i64.as_value()];
    let err = call_err(info.call(&mut CallFrame::new(&mut args)));
    assert_eq!(
        err,
        CallError::NotCallable {
            path: "script_call::ops::listed".into()
        }
    );
    assert!(err.to_string().contains("#[script_api(call)]"), "{err}");
    assert!(fn_info!(ops::tick).call.is_none());
}

#[test]
fn a_free_function_is_called_through_values() {
    let info = fn_info!(ops::add);
    assert!(info.is_callable());
    let mut args = [2i64.as_value(), 40i64.as_value()];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(out, 42i64.as_value());
    // The frame can be called again.
    let mut frame = CallFrame::new(&mut args);
    assert_eq!(info.call(&mut frame).unwrap(), 42i64.as_value());
    assert_eq!(info.call(&mut frame).unwrap(), 42i64.as_value());
}

#[test]
fn ref_and_str_arguments_are_built_and_lent() {
    let info = fn_info!(ops::describe);
    let mut args = [meter(1.0, 4.0).as_value(), String::from("fuel").as_value()];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(out, String::from("fuel=1/4").as_value());
    // A `&T` argument is not written back.
    assert_eq!(args[0], meter(1.0, 4.0).as_value());
}

#[test]
fn a_mut_argument_is_written_back() {
    let info = fn_info!(ops::fill);
    let mut args = [meter(1.0, 4.0).as_value(), 2.5f32.as_value()];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(out, Value::Unit);
    assert_eq!(args[0], meter(3.5, 4.0).as_value());
    assert_eq!(args[1], 2.5f32.as_value());
}

#[test]
fn the_argument_count_is_checked_before_the_call() {
    let info = fn_info!(ops::add);
    let mut args = [1i64.as_value()];
    let err = call_err(info.call(&mut CallFrame::new(&mut args)));
    assert_eq!(
        err,
        CallError::Arity {
            path: "script_call::ops::add".into(),
            expected: 2,
            found: 1
        }
    );
    // A context parameter is not an argument: `note` takes one.
    let (mut host, clock) = (Host::default(), Clock { tick: 0 });
    let mut slots = [ContextSlot::new(&mut host), ContextSlot::shared(&clock)];
    let mut args = [String::from("a").as_value(), String::from("b").as_value()];
    let err =
        call_err(fn_info!(ops::note).call(&mut CallFrame::new(&mut args).with_context(&mut slots)));
    assert!(
        matches!(
            err,
            CallError::Arity {
                expected: 1,
                found: 2,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(host.log.is_empty(), "nothing ran");
}

#[test]
fn a_mismatched_argument_names_the_parameter() {
    let info = fn_info!(ops::fill);
    let mut args = [meter(1.0, 4.0).as_value(), String::from("lots").as_value()];
    let err = call_err(info.call(&mut CallFrame::new(&mut args)));
    let CallError::Argument {
        path, param, index, ..
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!(
        (path.as_str(), *param, *index),
        ("script_call::ops::fill", "by", 1)
    );
    assert!(
        err.to_string()
            .starts_with("`script_call::ops::fill`: argument 1 (`by`): "),
        "{err}"
    );
    // The first argument was not written back: the function never ran.
    assert_eq!(args[0], meter(1.0, 4.0).as_value());
}

#[test]
fn an_err_is_a_call_error_and_ok_is_reflected() {
    let info = fn_info!(ops::checked_div);
    let mut args = [9i64.as_value(), 3i64.as_value()];
    assert_eq!(
        info.call(&mut CallFrame::new(&mut args)).unwrap(),
        3i64.as_value()
    );
    let mut args = [9i64.as_value(), 0i64.as_value()];
    let err = call_err(info.call(&mut CallFrame::new(&mut args)));
    assert_eq!(
        err,
        CallError::Failed {
            path: "script_call::ops::checked_div".into(),
            message: "refused: division by zero".into()
        }
    );
    let unit = fn_info!(ops::must_be_positive);
    let mut args = [1i64.as_value()];
    assert_eq!(
        unit.call(&mut CallFrame::new(&mut args)).unwrap(),
        Value::Unit
    );
    let mut args = [0i64.as_value()];
    assert!(matches!(
        call_err(unit.call(&mut CallFrame::new(&mut args))),
        CallError::Failed { .. }
    ));
    // Through `ReflectError`'s own text.
    let err = unit.call(&mut CallFrame::new(&mut args)).unwrap_err();
    assert_eq!(
        err.to_string(),
        "call: `script_call::ops::must_be_positive` failed: refused: not positive"
    );
}

#[test]
fn a_fallible_function_records_its_ok_type() {
    let info = fn_info!(ops::checked_div);
    assert!(info.fallible);
    assert_eq!(info.ret.unwrap().type_name, "i64");
    assert_eq!(
        info.signature(),
        "script_call::ops::checked_div(a: i64, b: i64) -> Result<i64>"
    );
    let unit = fn_info!(ops::must_be_positive);
    assert!(unit.fallible);
    assert!(unit.ret.is_none());
    assert_eq!(
        unit.signature(),
        "script_call::ops::must_be_positive(a: i64) -> Result<()>"
    );
    assert!(!fn_info!(ops::add).fallible);
    assert_eq!(
        method("set").signature(),
        "fixture::Meter::set(&mut self, value: f32) -> Result<()>"
    );
}

#[test]
fn context_comes_from_the_frame_not_the_arguments() {
    let info = fn_info!(ops::note);
    let names: Vec<(&str, &str, Pass)> = info
        .context
        .iter()
        .map(|c| (c.name, c.type_name, c.pass))
        .collect();
    assert_eq!(
        names,
        [("host", "Host", Pass::Mut), ("clock", "Clock", Pass::Ref)]
    );
    assert_eq!(info.params.len(), 1);
    assert_eq!(info.params[0].name, "text");
    assert_eq!(
        info.signature(),
        "script_call::ops::note(text: &String) -> i64"
    );

    let mut host = Host::default();
    let clock = Clock { tick: 7 };
    // Slots in any order; an unused slot is ignored.
    let mut spare = 0u8;
    let mut slots = [
        ContextSlot::new(&mut spare),
        ContextSlot::shared(&clock),
        ContextSlot::new(&mut host),
    ];
    let mut args = [String::from("hello").as_value()];
    let out = info
        .call(&mut CallFrame::new(&mut args).with_context(&mut slots))
        .unwrap();
    assert_eq!(out, 1i64.as_value());
    assert_eq!(host.log, ["7: hello"]);

    // An associated function with only a context parameter.
    let mut slots = [ContextSlot::new(&mut host)];
    let out = method("empty")
        .call(&mut CallFrame::new(&mut []).with_context(&mut slots))
        .unwrap();
    assert_eq!(out, meter(0.0, 1.0).as_value());
    assert_eq!(host.log, ["7: hello", "empty"]);

    // Recorded without `call` too.
    let tick = fn_info!(ops::tick);
    assert_eq!(tick.context.len(), 1);
    assert!(tick.params.is_empty());
}

#[test]
fn a_missing_or_shared_context_is_refused_naming_the_parameter() {
    let info = fn_info!(ops::note);
    let clock = Clock { tick: 0 };
    let mut slots = [ContextSlot::shared(&clock)];
    let mut args = [String::from("x").as_value()];
    let err = call_err(info.call(&mut CallFrame::new(&mut args).with_context(&mut slots)));
    assert_eq!(
        err,
        CallError::MissingContext {
            path: "script_call::ops::note".into(),
            param: "host",
            type_name: "Host"
        }
    );
    assert!(err.to_string().contains("`host` needs a Host"), "{err}");

    let host = Host::default();
    let mut slots = [ContextSlot::shared(&host), ContextSlot::shared(&clock)];
    let err = call_err(info.call(&mut CallFrame::new(&mut args).with_context(&mut slots)));
    assert_eq!(
        err,
        CallError::ContextNotMutable {
            path: "script_call::ops::note".into(),
            param: "host",
            type_name: "Host"
        }
    );
    assert!(host.log.is_empty());
}

#[test]
fn two_context_parameters_of_one_type_are_refused() {
    let host = Host::default();
    let mut slots = [ContextSlot::shared(&host)];
    let err =
        call_err(fn_info!(ops::twice).call(&mut CallFrame::new(&mut []).with_context(&mut slots)));
    assert_eq!(
        err,
        CallError::ContextOverlap {
            path: "script_call::ops::twice".into(),
            first: "first",
            second: "second"
        }
    );
}

#[test]
fn receivers_are_downcast_from_dyn_reflect() {
    let mut gauge = meter(1.0, 4.0);
    let out = method("level")
        .call(&mut CallFrame::new(&mut []).with_receiver_ref(&gauge))
        .unwrap();
    assert_eq!(out, 0.25f32.as_value());

    let receiver: &mut dyn Reflect = &mut gauge;
    let mut args = [3.0f32.as_value()];
    let out = method("set")
        .call(&mut CallFrame::new(&mut args).with_receiver(receiver))
        .unwrap();
    assert_eq!(out, Value::Unit);
    assert_eq!(gauge, meter(3.0, 4.0));

    let mut args = [9.0f32.as_value()];
    let err =
        call_err(method("set").call(&mut CallFrame::new(&mut args).with_receiver(&mut gauge)));
    assert!(matches!(err, CallError::Failed { .. }), "{err:?}");
    assert_eq!(gauge, meter(3.0, 4.0));

    // An associated function without `self` takes no receiver.
    let mut args = [2.0f32.as_value()];
    let out = method("new").call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(out, meter(0.0, 2.0).as_value());
}

#[test]
fn a_receiver_of_another_type_is_refused() {
    let mut other = Other { n: 1 };
    let err =
        call_err(method("level").call(&mut CallFrame::new(&mut []).with_receiver(&mut other)));
    assert_eq!(
        err,
        CallError::ReceiverType {
            path: "fixture::Meter::level".into(),
            expected: "fixture::Meter",
            found: "fixture::Other"
        }
    );
    let mut args = [1.0f32.as_value()];
    let err =
        call_err(method("set").call(&mut CallFrame::new(&mut args).with_receiver(&mut other)));
    assert!(matches!(err, CallError::ReceiverType { .. }), "{err:?}");
    assert_eq!(other, Other { n: 1 });
}

#[test]
fn a_missing_or_extra_receiver_is_refused() {
    let err = call_err(method("level").call(&mut CallFrame::new(&mut [])));
    assert_eq!(
        err,
        CallError::MissingReceiver {
            path: "fixture::Meter::level".into()
        }
    );
    let gauge = meter(1.0, 2.0);
    let mut args = [1.0f32.as_value()];
    let err =
        call_err(method("set").call(&mut CallFrame::new(&mut args).with_receiver_ref(&gauge)));
    assert_eq!(
        err,
        CallError::ReceiverNotMutable {
            path: "fixture::Meter::set".into()
        }
    );
    let mut args = [1i64.as_value(), 2i64.as_value()];
    let mut gauge = gauge;
    let err =
        call_err(fn_info!(ops::add).call(&mut CallFrame::new(&mut args).with_receiver(&mut gauge)));
    assert_eq!(
        err,
        CallError::UnexpectedReceiver {
            path: "script_call::ops::add".into()
        }
    );
}

#[test]
fn a_by_value_receiver_is_rebuilt_and_left_unchanged() {
    let gauge = meter(1.0, 4.0);
    let info = method("into_limit");
    assert_eq!(info.signature(), "fixture::Meter::into_limit(self) -> f32");
    let out = info
        .call(&mut CallFrame::new(&mut []).with_receiver_ref(&gauge))
        .unwrap();
    assert_eq!(out, 4.0f32.as_value());
    assert_eq!(gauge, meter(1.0, 4.0));
}

#[test]
fn a_block_marked_call_makes_every_public_method_callable() {
    let methods = <Meter as ScriptMethods>::SCRIPT_METHODS;
    assert_eq!(methods.len(), 5);
    assert!(methods.iter().all(FnInfo::is_callable));
    let mut registry = TypeRegistry::new();
    registry.register_methods::<Meter>().unwrap();
    registry.register_fn(fn_info!(ops::note)).unwrap();
    // Context types are not reflected and are not registered.
    assert!(registry.get("fixture::Meter").is_some());
    let level = registry.function("fixture::Meter::level").unwrap();
    let gauge = meter(2.0, 4.0);
    let out = level
        .call(&mut CallFrame::new(&mut []).with_receiver_ref(&gauge))
        .unwrap();
    assert_eq!(out, 0.5f32.as_value());
}
