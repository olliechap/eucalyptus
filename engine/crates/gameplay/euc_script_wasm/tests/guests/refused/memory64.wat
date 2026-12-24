;; A 64-bit memory.
(module
  (memory (export "memory") i64 1)
  (func (export "run-system") (param i32 i64 f64)))
