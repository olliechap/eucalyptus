;; Threads: an atomic operation.
(module
  (memory (export "memory") 1)
  (func (drop (i32.atomic.rmw.add (i32.const 0) (i32.const 1))))
  (func (export "run-system") (param i32 i64 f64)))
