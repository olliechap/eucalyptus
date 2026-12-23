;; ACCESS past the end of its memory, then a write that must not happen.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64)
    ACCESS
    (drop (call $set (i64.const 4294967296) (f32.const 9)))))
