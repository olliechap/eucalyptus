;; Tail calls.
(module
  (memory (export "memory") 1)
  (func $f (return_call $f))
  (func (export "run-system") (param i32 i64 f64)))
