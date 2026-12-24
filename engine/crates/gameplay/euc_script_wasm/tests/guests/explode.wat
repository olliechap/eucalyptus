;; Calls the host function that panics.
(module
  (import "euc:game/events@0.1.0" "fixture-room-explode" (func $explode))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64) (call $explode)))
