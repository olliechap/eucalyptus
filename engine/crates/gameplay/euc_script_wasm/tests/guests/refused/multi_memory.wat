;; Two memories.
(module
  (memory (export "memory") 1)
  (memory 1)
  (func (export "run-system") (param i32 i64 f64)))
