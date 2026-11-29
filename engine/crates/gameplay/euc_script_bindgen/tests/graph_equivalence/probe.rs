//! The host the equivalence corpus runs against: a context that records every host property
//! write and function call, closures and reflected functions over every pin type, and the
//! faults each can raise. Generic fixtures only.

use euc_ecs::Entity;
use euc_math::{Quat, Transform, Vec2, Vec3, Vec4};
use euc_reflect::{fn_info, ContextSlot, FnInfo};
use euc_script::{lend_self, ApiVersion, HostBindings, Lend, PinType, Value};

pub const API: ApiVersion = ApiVersion::new(1, 0);

/// Every host property, all writable: one per pin type.
pub const PROPS: &[(&str, PinType)] = &[
    ("p.bool", PinType::Bool),
    ("p.int", PinType::Int),
    ("p.float", PinType::Float),
    ("p.vec2", PinType::Vec2),
    ("p.vec3", PinType::Vec3),
    ("p.vec4", PinType::Vec4),
    ("p.quat", PinType::Quat),
    ("p.transform", PinType::Transform),
    ("p.entity", PinType::Entity),
];

/// One thing the host saw a graph do.
#[derive(Clone, Debug)]
pub struct Entry {
    pub what: String,
    pub values: Vec<Value>,
}

/// The host's record of property writes and calls, in order.
#[derive(Clone, Debug, Default)]
pub struct Log(pub Vec<Entry>);

impl Log {
    fn push(&mut self, what: &str, values: &[Value]) {
        self.0.push(Entry {
            what: what.to_string(),
            values: values.to_vec(),
        });
    }
}

/// A number functions read from the host.
#[derive(Clone, Debug, Default)]
pub struct Bias(pub f32);

/// The host context.
#[derive(Clone, Debug)]
pub struct Probe {
    pub props: Vec<Value>,
    pub log: Log,
    pub bias: Bias,
    pub counter: i64,
}

impl Default for Probe {
    fn default() -> Self {
        Self {
            props: PROPS
                .iter()
                .map(|(_, ty)| Value::default_for(*ty))
                .collect(),
            log: Log::default(),
            bias: Bias(0.25),
            counter: 0,
        }
    }
}

impl Lend<Log> for Probe {
    fn lend(&self) -> &Log {
        &self.log
    }

    fn lend_mut(&mut self) -> &mut Log {
        &mut self.log
    }
}

impl Lend<Bias> for Probe {
    fn lend(&self) -> &Bias {
        &self.bias
    }

    fn lend_mut(&mut self) -> &mut Bias {
        &mut self.bias
    }
}

/// Lends a probe's log and bias, as `api::weigh` takes them.
fn lend_parts(ctx: &mut Probe, call: &mut dyn FnMut(&mut [ContextSlot<'_>])) {
    let Probe { log, bias, .. } = ctx;
    call(&mut [ContextSlot::shared(log), ContextSlot::shared(bias)]);
}

/// An error a reflected function returns.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refused: {}", self.0)
    }
}

/// Reflected functions, called directly by compiled code and through `FnInfo::call` by the
/// interpreter. Paths are pinned, so both test binaries name them alike.
pub mod api {
    use super::{Bias, Entity, Log, Probe, Quat, Refused, Transform, Value, Vec2, Vec3, Vec4};

    #[euc_reflect::script_api(call, path = "probe::scaled", attr(pure))]
    pub fn scaled(#[script_api(context)] p: &Probe, n: i32, by: f32) -> f32 {
        n as f32 * by + p.bias.0
    }

    #[euc_reflect::script_api(call, path = "probe::bump")]
    pub fn bump(#[script_api(context)] p: &mut Probe, by: u8, tag: u16) -> u32 {
        p.counter += i64::from(by);
        p.log.push(
            "probe::bump",
            &[Value::Int(i64::from(by)), Value::Int(i64::from(tag))],
        );
        (p.counter as u32)
            .wrapping_mul(3)
            .wrapping_add(u32::from(tag))
    }

    #[euc_reflect::script_api(call, path = "probe::ratio", attr(pure))]
    pub fn ratio(n: i64, d: i64) -> Result<f64, Refused> {
        if d == 0 {
            Err(Refused(format!("{n} over zero")))
        } else {
            Ok(n as f64 / d as f64)
        }
    }

    #[euc_reflect::script_api(call, path = "probe::turn", attr(pure))]
    pub fn turn(q: Quat, v: Vec3) -> Vec3 {
        q.rotate(v)
    }

    #[euc_reflect::script_api(call, path = "probe::place", attr(pure))]
    pub fn place(t: Transform, p: Vec2, w: Vec4, s: f64) -> Transform {
        Transform {
            translation: t.translation + Vec3::new(p.x, p.y, w.z) * s as f32,
            rotation: t.rotation,
            scale: t.scale + Vec3::new(w.x, w.y, w.w),
        }
    }

    #[euc_reflect::script_api(call, path = "probe::tag")]
    pub fn tag(#[script_api(context)] p: &mut Probe, e: Entity, keep: bool) -> Option<Entity> {
        p.log
            .push("probe::tag", &[Value::Entity(Some(e)), Value::Bool(keep)]);
        keep.then_some(e)
    }

    #[euc_reflect::script_api(call, path = "probe::pick", attr(pure))]
    pub fn pick(a: Option<Entity>, b: Entity) -> Entity {
        a.unwrap_or(b)
    }

    /// A context parameter between script parameters, and two of different types.
    #[euc_reflect::script_api(call, path = "probe::weigh", attr(pure))]
    pub fn weigh(
        x: f64,
        #[script_api(context)] bias: &Bias,
        y: u32,
        #[script_api(context)] log: &Log,
    ) -> f64 {
        x * f64::from(bias.0) + f64::from(y) + log.0.len() as f64
    }

    /// Two context parameters of one type: `FnInfo::call` refuses it on every call, and so does
    /// compiled code, which calls it through the bindings.
    #[euc_reflect::script_api(call, path = "probe::twice")]
    pub fn twice(#[script_api(context)] a: &Probe, #[script_api(context)] b: &Probe) -> i64 {
        a.counter + b.counter
    }

    #[euc_reflect::script_api(call, path = "probe::poke")]
    pub fn poke(#[script_api(context)] p: &mut Probe) {
        p.counter -= 1;
        p.log.push("probe::poke", &[]);
    }

    #[euc_reflect::script_api(call, path = "probe::id", attr(pure))]
    pub fn id(x: i64, flag: bool) -> i64 {
        if flag {
            x
        } else {
            x.wrapping_neg()
        }
    }
}

/// Every reflected function, as compiled code may call them directly.
pub fn functions() -> Vec<&'static FnInfo> {
    vec![
        fn_info!(api::scaled),
        fn_info!(api::bump),
        fn_info!(api::ratio),
        fn_info!(api::turn),
        fn_info!(api::place),
        fn_info!(api::tag),
        fn_info!(api::pick),
        fn_info!(api::weigh),
        fn_info!(api::twice),
        fn_info!(api::poke),
        fn_info!(api::id),
    ]
}

/// The probe's bindings: properties, closures and reflected functions.
pub fn bindings() -> HostBindings<Probe> {
    use PinType::*;
    let mut b = HostBindings::<Probe>::new(API);
    for (index, (name, ty)) in PROPS.iter().enumerate() {
        b.property_mut(
            name,
            *ty,
            move |p: &Probe| p.props[index],
            move |p: &mut Probe, v| {
                p.log.push(name, &[v]);
                p.props[index] = v;
            },
        )
        .unwrap();
    }
    b.function(
        "fx.mix",
        &[("a", Int), ("b", Float)],
        Some(Float),
        |p, args| {
            p.log.push("fx.mix", args);
            let a = args[0].as_int().unwrap_or(0);
            let b = args[1].as_float().unwrap_or(0.0);
            Ok(Some(Value::Float(a as f64 * 0.5 + b)))
        },
    )
    .unwrap();
    b.function("fx.fail", &[("n", Int)], Some(Int), |p, args| {
        p.log.push("fx.fail", args);
        let n = args[0].as_int().unwrap_or(0);
        if n.rem_euclid(5) == 0 {
            Err(format!("{n} is a multiple of five"))
        } else {
            Ok(Some(Value::Int(n.wrapping_mul(3))))
        }
    })
    .unwrap();
    b.function("fx.note", &[("e", Entity), ("v", Vec3)], None, |p, args| {
        p.log.push("fx.note", args);
        Ok(None)
    })
    .unwrap();
    b.function("fx.count", &[], Some(Int), |p, _| {
        p.counter += 1;
        p.log.push("fx.count", &[]);
        Ok(Some(Value::Int(p.counter)))
    })
    .unwrap();
    b.function("fx.wrong", &[("x", Float)], Some(Float), |p, args| {
        p.log.push("fx.wrong", args);
        // A host function that returns the wrong type for a negative input.
        let x = args[0].as_float().unwrap_or(0.0);
        Ok(Some(if x < 0.0 {
            Value::Bool(true)
        } else {
            Value::Int(x as i64)
        }))
    })
    .unwrap();
    b.pure_function(
        "fx.pick",
        &[("c", Bool), ("a", Vec3), ("b", Vec3)],
        Vec3,
        |_, args| {
            Ok(Some(if args[0].as_bool() == Some(true) {
                args[1]
            } else {
                args[2]
            }))
        },
    )
    .unwrap();
    b.pure_function("fx.spin", &[("q", Quat), ("t", Float)], Quat, |_, args| {
        let q = args[0].as_quat().unwrap_or(euc_math::Quat::IDENTITY);
        let t = args[1].as_float().unwrap_or(0.0) as f32;
        Ok(Some(Value::Quat(q.slerp(euc_math::Quat::IDENTITY, t))))
    })
    .unwrap();
    for info in functions() {
        if info.path() == "probe::weigh" {
            b.add_reflected_with(info, lend_parts).unwrap();
        } else {
            b.add_reflected_with(info, lend_self::<Probe>).unwrap();
        }
    }
    b
}

/// Entities the driver hands to graphs.
pub fn entity(n: u32) -> Entity {
    Entity::from_bits((u64::from(n % 3 + 1) << 32) | u64::from(n)).unwrap()
}
