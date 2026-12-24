;; Imports one function, NAME of MODULE, and never calls it.
(module
  (import "MODULE" "NAME" (func))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64)))
