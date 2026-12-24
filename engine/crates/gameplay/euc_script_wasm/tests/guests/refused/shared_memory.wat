;; Threads: a shared memory.
(module
  (memory (export "memory") 1 1 shared)
  (func (export "run-system") (param i32 i64 f64)))
