;; Relaxed SIMD.
(module
  (memory (export "memory") 1)
  (func (param v128 v128) (result v128) (i8x16.relaxed_swizzle (local.get 0) (local.get 1)))
  (func (export "run-system") (param i32 i64 f64)))
