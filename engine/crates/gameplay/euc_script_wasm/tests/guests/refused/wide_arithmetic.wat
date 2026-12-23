;; 128-bit arithmetic.
(module
  (memory (export "memory") 1)
  (func (drop (drop (i64.add128 (i64.const 0) (i64.const 0) (i64.const 0) (i64.const 0)))))
  (func (export "run-system") (param i32 i64 f64)))
