//! `#[script_api(call)]` on a `#[deprecated]` function compiles without a deprecated-use
//! warning from its generated call thunk (found by SCRIPT-05, fixed in SCRIPT-22). The file
//! denies the lint, so a thunk that names the function without allowing it fails to build.

#![deny(deprecated)]

use euc_reflect::{CallFrame, Reflect, TypeRegistry};

pub mod api {
    /// Doubles a number; kept for old scripts.
    #[deprecated(since = "0.1.0", note = "use `triple`")]
    #[euc_reflect::script_api(call)]
    pub fn double(n: i64) -> i64 {
        n * 2
    }
}

#[test]
fn a_deprecated_function_is_callable_without_warning() {
    // Naming the deprecated function at the call site is the caller's own choice to allow.
    #[allow(deprecated)]
    let info = euc_reflect::fn_info!(api::double);
    let mut registry = TypeRegistry::new();
    registry.register_fn(info).unwrap();
    let info = registry.resolve_function("double").unwrap();
    assert_eq!(info.deprecated.map(|d| d.note), Some(Some("use `triple`")));
    let mut args = [21i64.as_value()];
    let out = info.call(&mut CallFrame::new(&mut args)).unwrap();
    assert_eq!(out, 42i64.as_value());
}
