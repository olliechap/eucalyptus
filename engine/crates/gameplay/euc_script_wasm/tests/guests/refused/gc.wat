;; Garbage-collected structs.
(module
  (memory (export "memory") 1)
  (type (struct (field i32)))
  (func (export "run-system") (param i32 i64 f64)))
