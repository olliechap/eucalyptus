;; Memory pages of one byte.
(module
  (memory (export "memory") 1 (pagesize 1))
  (func (export "run-system") (param i32 i64 f64)))
