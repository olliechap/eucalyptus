;; A table with 64-bit indices.
(module
  (memory (export "memory") 1)
  (table i64 1 funcref)
  (func (export "run-system") (param i32 i64 f64)))
