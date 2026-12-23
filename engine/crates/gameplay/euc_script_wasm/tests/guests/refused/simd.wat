;; Fixed-width SIMD.
(module
  (memory (export "memory") 1)
  (func (drop (v128.const i64x2 0 0)))
  (func (export "run-system") (param i32 i64 f64)))
