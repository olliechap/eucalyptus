//! Calling a reflected function through [`Value`]s (REFL-17): the frame a tool fills, the host
//! context slots it lends, the errors, and the helpers the thunk `#[script_api(call)]` generates
//! calls.
//!
//! A tool that holds only an [`FnInfo`] (the graph interpreter, an agent tool, a console) builds
//! a [`CallFrame`] from a script's arguments, the receiver for a method and any host context
//! the function asks for, and calls [`FnInfo::call`]. The thunk checks everything before it runs
//! the function, so a failure leaves the function unrun. Nothing here allocates on the way in;
//! the arguments and the result are [`Value`]s, and an error's text is built only on failure.

use std::any::{Any, TypeId};
use std::fmt;

use crate::function::{FnInfo, Pass, Receiver};
use crate::{FromReflect, Reflect, ReflectError, Value};

/// The thunk `#[script_api(call)]` generates: builds the parameters from `frame`, calls the
/// function and returns its result as a [`Value`]. Called through [`FnInfo::call`], which passes
/// the function's own `FnInfo` for error messages.
pub type CallFn = fn(&FnInfo, &mut CallFrame<'_, '_>) -> Result<Value, ReflectError>;

/// A host context parameter: `#[script_api(context)]` on a `&T` or `&mut T` parameter. The
/// host supplies it in a [`ContextSlot`]; a script does not pass it, so it is not in
/// [`FnInfo::params`] nor in [`FnInfo::signature`]. `T` need not be reflected.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct ContextInfo {
    /// The parameter's name.
    pub name: &'static str,
    /// The type as written, without the reference.
    pub type_name: &'static str,
    /// [`Pass::Ref`] or [`Pass::Mut`].
    pub pass: Pass,
    /// `TypeId::of::<T>`, as a function so a constant can hold it.
    pub type_id: fn() -> TypeId,
    /// Where the parameter sits among the function's parameters as written, not counting a
    /// receiver, so generated code can call the function itself (SCRIPT-06). `None` for a
    /// hand-built `ContextInfo` that does not say.
    pub position: Option<usize>,
}

impl ContextInfo {
    pub const fn new(
        name: &'static str,
        type_name: &'static str,
        pass: Pass,
        type_id: fn() -> TypeId,
    ) -> Self {
        Self {
            name,
            type_name,
            pass,
            type_id,
            position: None,
        }
    }

    /// The parameter's place among the function's parameters as written (receiver aside).
    pub const fn at(mut self, position: usize) -> Self {
        self.position = Some(position);
        self
    }
}

impl fmt::Debug for ContextInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContextInfo")
            .field("name", &self.name)
            .field("type_name", &self.type_name)
            .field("pass", &self.pass)
            .field("position", &self.position)
            .finish()
    }
}

/// Equal when the names, the type text, the passing and the types are equal.
impl PartialEq for ContextInfo {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.type_name == other.type_name
            && self.pass == other.pass
            && self.position == other.position
            && (self.type_id)() == (other.type_id)()
    }
}

enum Lent<'c> {
    Shared(&'c (dyn Any + 'static)),
    Mut(&'c mut (dyn Any + 'static)),
}

/// One value the host lends a call, found by its type: a `World`, a resource, anything
/// `'static`. Reflection never names the type; the function that asks for it does.
pub struct ContextSlot<'c> {
    type_id: TypeId,
    type_name: &'static str,
    value: Lent<'c>,
}

impl<'c> ContextSlot<'c> {
    /// Lends `value` for reading and writing.
    pub fn new<T: Any>(value: &'c mut T) -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            value: Lent::Mut(value),
        }
    }

    /// Lends `value` for reading only: a `&mut T` context parameter refuses it.
    pub fn shared<T: Any>(value: &'c T) -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: std::any::type_name::<T>(),
            value: Lent::Shared(value),
        }
    }

    /// The lent value's Rust type name, for messages.
    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// Whether a `&mut T` parameter can take it.
    pub fn is_mut(&self) -> bool {
        matches!(self.value, Lent::Mut(_))
    }
}

impl fmt::Debug for ContextSlot<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContextSlot")
            .field("type_name", &self.type_name)
            .field("mut", &self.is_mut())
            .finish()
    }
}

enum Recv<'a> {
    None,
    Shared(&'a dyn Reflect),
    Mut(&'a mut dyn Reflect),
}

/// What one call is given: a script's arguments in order, the receiver for a method, the
/// host's context slots and, if the caller wants one, a slot for the result. It borrows all of
/// them, so building one allocates nothing; after the call, each `&mut T` argument's [`Value`]
/// holds what the function left in it.
pub struct CallFrame<'a, 'c> {
    receiver: Recv<'a>,
    args: &'a mut [Value],
    context: &'a mut [ContextSlot<'c>],
    result: Option<&'a mut Value>,
}

impl<'a, 'c> CallFrame<'a, 'c> {
    /// A frame for a function that takes `args`, in [`FnInfo::params`] order.
    pub fn new(args: &'a mut [Value]) -> Self {
        Self {
            receiver: Recv::None,
            args,
            context: &mut [],
            result: None,
        }
    }

    /// The receiver of a method with `&self`, `&mut self` or `self`.
    pub fn with_receiver(mut self, receiver: &'a mut dyn Reflect) -> Self {
        self.receiver = Recv::Mut(receiver);
        self
    }

    /// A receiver lent for reading: enough for `&self` and `self`, refused by `&mut self`.
    pub fn with_receiver_ref(mut self, receiver: &'a dyn Reflect) -> Self {
        self.receiver = Recv::Shared(receiver);
        self
    }

    /// The host's context slots. A context parameter takes the first slot of its type.
    pub fn with_context(mut self, slots: &'a mut [ContextSlot<'c>]) -> Self {
        self.context = slots;
        self
    }

    /// A slot for the result (REFL-19): the call writes its result into `out` through
    /// [`Reflect::to_value_in`], reusing `out`'s storage where its shape already matches, and
    /// returns `Value::Unit`. A caller that keeps `out` between calls of one function pays no
    /// allocation for a math result. A `()` return writes `Value::Unit`. Without a slot, the
    /// call returns its result.
    pub fn with_result(mut self, out: &'a mut Value) -> Self {
        self.result = Some(out);
        self
    }

    /// The arguments; after a call, `&mut T` arguments hold what the function left in them.
    pub fn args(&self) -> &[Value] {
        self.args
    }

    /// Splits the frame for the generated thunk, after checking the receiver, the argument
    /// count and every context slot against `info`. `N` is `info.context.len()`.
    #[doc(hidden)]
    pub fn __parts<const N: usize>(
        &mut self,
        info: &FnInfo,
    ) -> Result<CallParts<'_, N>, ReflectError> {
        check_receiver(info, &self.receiver)?;
        if self.args.len() != info.params.len() {
            return Err(fail(CallError::Arity {
                path: info.path(),
                expected: info.params.len(),
                found: self.args.len(),
            }));
        }
        if info.context.len() != N {
            return Err(internal(info, "context parameter count"));
        }
        let mut indices = [0usize; N];
        for (k, need) in info.context.iter().enumerate() {
            let id = (need.type_id)();
            let Some(index) = self.context.iter().position(|slot| slot.type_id == id) else {
                return Err(fail(CallError::MissingContext {
                    path: info.path(),
                    param: need.name,
                    type_name: need.type_name,
                }));
            };
            if need.pass == Pass::Mut && !self.context[index].is_mut() {
                return Err(fail(CallError::ContextNotMutable {
                    path: info.path(),
                    param: need.name,
                    type_name: need.type_name,
                }));
            }
            if let Some(earlier) = indices[..k].iter().position(|&i| i == index) {
                return Err(fail(CallError::ContextOverlap {
                    path: info.path(),
                    first: info.context[earlier].name,
                    second: need.name,
                }));
            }
            indices[k] = index;
        }
        let slots = self
            .context
            .get_disjoint_mut(indices)
            .map_err(|_| internal(info, "context slots overlap"))?;
        let receiver = match &mut self.receiver {
            Recv::None => Recv::None,
            Recv::Shared(r) => Recv::Shared(&**r),
            Recv::Mut(r) => Recv::Mut(&mut **r),
        };
        Ok(CallParts {
            receiver: ReceiverPart(receiver),
            args: &mut *self.args,
            result: ResultPart(self.result.as_deref_mut()),
            context: slots.map(|slot| {
                ContextPart(match &mut slot.value {
                    Lent::Shared(v) => Lent::Shared(&**v),
                    Lent::Mut(v) => Lent::Mut(&mut **v),
                })
            }),
        })
    }
}

impl fmt::Debug for CallFrame<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let receiver = match &self.receiver {
            Recv::None => None,
            Recv::Shared(r) => Some(r.type_name()),
            Recv::Mut(r) => Some(r.type_name()),
        };
        f.debug_struct("CallFrame")
            .field("receiver", &receiver)
            .field("args", &self.args)
            .field("context", &self.context)
            .field("result", &self.result)
            .finish()
    }
}

fn check_receiver(info: &FnInfo, receiver: &Recv<'_>) -> Result<(), ReflectError> {
    let path = || info.path();
    match (info.receiver, receiver) {
        (Receiver::None, Recv::None) => Ok(()),
        (Receiver::None, _) => Err(fail(CallError::UnexpectedReceiver { path: path() })),
        (_, Recv::None) => Err(fail(CallError::MissingReceiver { path: path() })),
        (Receiver::Mut, Recv::Shared(_)) => {
            Err(fail(CallError::ReceiverNotMutable { path: path() }))
        }
        _ => Ok(()),
    }
}

fn fail(err: CallError) -> ReflectError {
    ReflectError::Call(err)
}

/// A hand-built `FnInfo` whose `call` does not match it; never from the attribute.
fn internal(info: &FnInfo, why: &str) -> ReflectError {
    fail(CallError::Failed {
        path: info.path(),
        message: format!("the call thunk does not match its FnInfo: {why}"),
    })
}

/// Why a call through [`FnInfo::call`] did not return a value. Every variant names the
/// function's path; those about one parameter name it too. Only [`CallError::Failed`] comes
/// from running the function; every other failure leaves it unrun.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CallError {
    /// The function was not marked `#[script_api(call)]`.
    NotCallable { path: String },
    /// The frame holds `found` arguments; the function takes `expected`.
    Arity {
        path: String,
        expected: usize,
        found: usize,
    },
    /// Argument `index`, for parameter `param`, cannot be built from its value.
    Argument {
        path: String,
        param: &'static str,
        index: usize,
        message: String,
    },
    /// A method with `self` was called without a receiver.
    MissingReceiver { path: String },
    /// A function without `self` was given a receiver.
    UnexpectedReceiver { path: String },
    /// A `&mut self` method was given a receiver lent for reading.
    ReceiverNotMutable { path: String },
    /// The receiver is a `found`; the method is `expected`'s.
    ReceiverType {
        path: String,
        expected: &'static str,
        found: &'static str,
    },
    /// No context slot holds the type context parameter `param` asks for.
    MissingContext {
        path: String,
        param: &'static str,
        type_name: &'static str,
    },
    /// Context parameter `param` is `&mut`, and its slot is lent for reading.
    ContextNotMutable {
        path: String,
        param: &'static str,
        type_name: &'static str,
    },
    /// Context parameters `first` and `second` ask for the same slot.
    ContextOverlap {
        path: String,
        first: &'static str,
        second: &'static str,
    },
    /// The function ran and returned an `Err`; `message` is its text.
    Failed { path: String, message: String },
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotCallable { path } => write!(
                f,
                "`{path}` cannot be called through values; mark it `#[script_api(call)]`"
            ),
            Self::Arity {
                path,
                expected,
                found,
            } => write!(f, "`{path}` takes {expected} arguments, given {found}"),
            Self::Argument {
                path,
                param,
                index,
                message,
            } => write!(f, "`{path}`: argument {index} (`{param}`): {message}"),
            Self::MissingReceiver { path } => {
                write!(f, "`{path}` is a method and was given no receiver")
            }
            Self::UnexpectedReceiver { path } => {
                write!(f, "`{path}` takes no `self` and was given a receiver")
            }
            Self::ReceiverNotMutable { path } => write!(
                f,
                "`{path}` takes `&mut self` and was given a receiver lent for reading"
            ),
            Self::ReceiverType {
                path,
                expected,
                found,
            } => write!(f, "`{path}` is a method of {expected}, given a {found}"),
            Self::MissingContext {
                path,
                param,
                type_name,
            } => write!(
                f,
                "`{path}`: context parameter `{param}` needs a {type_name} the host did not supply"
            ),
            Self::ContextNotMutable {
                path,
                param,
                type_name,
            } => write!(
                f,
                "`{path}`: context parameter `{param}` writes its {type_name}, which was lent for reading"
            ),
            Self::ContextOverlap {
                path,
                first,
                second,
            } => write!(
                f,
                "`{path}`: context parameters `{first}` and `{second}` ask for the same value"
            ),
            Self::Failed { path, message } => write!(f, "`{path}` failed: {message}"),
        }
    }
}

impl std::error::Error for CallError {}

impl FnInfo {
    /// Whether the function was marked `#[script_api(call)]`.
    pub fn is_callable(&self) -> bool {
        self.call.is_some()
    }

    /// Calls the function with what `frame` holds and returns its result as a [`Value`]
    /// (`Value::Unit` for `()`). A function not marked `call` is [`CallError::NotCallable`].
    pub fn call(&self, frame: &mut CallFrame<'_, '_>) -> Result<Value, ReflectError> {
        match self.call {
            Some(call) => call(self, frame),
            None => Err(fail(CallError::NotCallable { path: self.path() })),
        }
    }
}

/// The frame, split for the thunk. Hidden: only generated code names it.
#[doc(hidden)]
pub struct CallParts<'f, const N: usize> {
    pub receiver: ReceiverPart<'f>,
    pub args: &'f mut [Value],
    pub result: ResultPart<'f>,
    pub context: [ContextPart<'f>; N],
}

/// The frame's result slot, if it has one. Hidden: only generated code names it.
#[doc(hidden)]
pub struct ResultPart<'f>(Option<&'f mut Value>);

impl ResultPart<'_> {
    /// Hands `value` back: written into the slot, or returned when there is none.
    fn put<T: Reflect>(self, value: &T) -> Value {
        crate::field::count_encode();
        match self.0 {
            Some(slot) => {
                value.to_value_in(slot);
                Value::Unit
            }
            None => value.to_value(),
        }
    }

    fn put_unit(self) -> Value {
        if let Some(slot) = self.0 {
            *slot = Value::Unit;
        }
        Value::Unit
    }
}

#[doc(hidden)]
pub struct ReceiverPart<'f>(Recv<'f>);

#[doc(hidden)]
pub struct ContextPart<'f>(Lent<'f>);

fn receiver_type<T: Reflect>(info: &FnInfo, found: &dyn Reflect) -> ReflectError {
    fail(CallError::ReceiverType {
        path: info.path(),
        expected: T::type_info().path,
        found: found.reflect_type().path,
    })
}

impl<'f> ReceiverPart<'f> {
    /// `&self`.
    pub fn as_ref<T: Reflect>(self, info: &FnInfo) -> Result<&'f T, ReflectError> {
        let found: &'f dyn Reflect = match self.0 {
            Recv::Shared(r) => r,
            Recv::Mut(r) => r,
            Recv::None => return Err(fail(CallError::MissingReceiver { path: info.path() })),
        };
        found
            .as_any()
            .downcast_ref::<T>()
            .ok_or_else(|| receiver_type::<T>(info, found))
    }

    /// `&mut self`.
    pub fn as_mut<T: Reflect>(self, info: &FnInfo) -> Result<&'f mut T, ReflectError> {
        match self.0 {
            Recv::Mut(r) => {
                if r.as_any().is::<T>() {
                    r.as_any_mut()
                        .downcast_mut::<T>()
                        .ok_or_else(|| internal(info, "receiver downcast"))
                } else {
                    Err(receiver_type::<T>(info, r))
                }
            }
            Recv::Shared(_) => Err(fail(CallError::ReceiverNotMutable { path: info.path() })),
            Recv::None => Err(fail(CallError::MissingReceiver { path: info.path() })),
        }
    }

    /// `self`: rebuilt from the receiver's value, which is left as it was.
    pub fn rebuilt<T: FromReflect>(self, info: &FnInfo) -> Result<T, ReflectError> {
        let found = self.as_ref::<T>(info)?;
        T::from_value(&found.as_value()).map_err(|err| {
            fail(CallError::Failed {
                path: info.path(),
                message: format!("its receiver does not rebuild from its value: {err}"),
            })
        })
    }
}

impl<'f> ContextPart<'f> {
    /// A `&T` context parameter.
    pub fn as_ref<T: Any>(self, info: &FnInfo, index: usize) -> Result<&'f T, ReflectError> {
        let any: &'f (dyn Any + 'static) = match self.0 {
            Lent::Shared(v) => v,
            Lent::Mut(v) => v,
        };
        any.downcast_ref::<T>()
            .ok_or_else(|| internal(info, context_name(info, index)))
    }

    /// A `&mut T` context parameter.
    pub fn as_mut<T: Any>(self, info: &FnInfo, index: usize) -> Result<&'f mut T, ReflectError> {
        match self.0 {
            Lent::Mut(v) => v
                .downcast_mut::<T>()
                .ok_or_else(|| internal(info, context_name(info, index))),
            Lent::Shared(_) => {
                let need = info.context.get(index);
                Err(fail(CallError::ContextNotMutable {
                    path: info.path(),
                    param: need.map_or("?", |n| n.name),
                    type_name: need.map_or("?", |n| n.type_name),
                }))
            }
        }
    }
}

fn context_name(info: &FnInfo, index: usize) -> &'static str {
    info.context.get(index).map_or("context", |n| n.name)
}

/// Argument `index`, built with `FromReflect`.
#[doc(hidden)]
pub fn __arg<T: FromReflect>(
    info: &FnInfo,
    args: &[Value],
    index: usize,
) -> Result<T, ReflectError> {
    let Some(value) = args.get(index) else {
        return Err(internal(info, "argument index"));
    };
    T::from_value(value).map_err(|err| {
        fail(CallError::Argument {
            path: info.path(),
            param: info.params.get(index).map_or("?", |p| p.name),
            index,
            message: err.to_string(),
        })
    })
}

/// Writes a `&mut T` argument back into its value after the call.
#[doc(hidden)]
pub fn __write_back<T: Reflect>(args: &mut [Value], index: usize, value: &T) {
    if let Some(slot) = args.get_mut(index) {
        crate::field::count_encode();
        value.to_value_in(slot);
    }
}

/// The value of a return, or `Value::Unit` with the value in the frame's result slot.
#[doc(hidden)]
pub fn __ret<T: Reflect>(result: ResultPart<'_>, value: T) -> Result<Value, ReflectError> {
    Ok(result.put(&value))
}

/// The value of a `()` return; a result slot is set to `Value::Unit`.
#[doc(hidden)]
pub fn __ret_unit(result: ResultPart<'_>) -> Result<Value, ReflectError> {
    Ok(result.put_unit())
}

/// The value of a `Result<T, E>` return; an `Err` is [`CallError::Failed`] and leaves a result
/// slot as it was.
#[doc(hidden)]
pub fn __ret_result<T: Reflect, E: fmt::Display>(
    info: &FnInfo,
    result: ResultPart<'_>,
    value: Result<T, E>,
) -> Result<Value, ReflectError> {
    match value {
        Ok(value) => Ok(result.put(&value)),
        Err(err) => Err(failed(info, &err)),
    }
}

/// The value of a `Result<(), E>` return.
#[doc(hidden)]
pub fn __ret_result_unit<E: fmt::Display>(
    info: &FnInfo,
    result: ResultPart<'_>,
    value: Result<(), E>,
) -> Result<Value, ReflectError> {
    match value {
        Ok(()) => Ok(result.put_unit()),
        Err(err) => Err(failed(info, &err)),
    }
}

fn failed(info: &FnInfo, err: &dyn fmt::Display) -> ReflectError {
    fail(CallError::Failed {
        path: info.path(),
        message: err.to_string(),
    })
}
