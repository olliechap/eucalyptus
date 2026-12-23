;; Typed function references.
(module
  (memory (export "memory") 1)
  (type $t (func))
  (func (param (ref $t)) (call_ref $t (local.get 0)))
  (func (export "run-system") (param i32 i64 f64)))
