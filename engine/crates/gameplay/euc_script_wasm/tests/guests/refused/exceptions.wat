;; Exceptions.
(module
  (memory (export "memory") 1)
  (tag $t)
  (func (throw $t))
  (func (export "run-system") (param i32 i64 f64)))
