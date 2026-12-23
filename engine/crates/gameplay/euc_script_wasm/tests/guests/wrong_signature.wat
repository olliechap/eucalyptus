;; Passes a lamp's level as a double.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f64) (result i32)))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64)))
