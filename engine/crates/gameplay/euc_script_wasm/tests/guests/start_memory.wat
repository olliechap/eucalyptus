;; Starts with PAGES pages of memory.
(module
  (memory (export "memory") PAGES)
  (func (export "run-system") (param i32 i64 f64)))
