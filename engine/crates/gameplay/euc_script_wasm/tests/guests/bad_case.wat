;; Passes SIDE, WHETHER and an entity to a function that takes a two-case enum and an option.
(module
  (import "euc:game/ui@0.1.0" "fixture-room-across"
    (func $across (param i32 i32 i64) (result i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64)
    (drop (call $set (i64.const 4294967296) (f32.convert_i32_u
      (call $across (i32.const SIDE) (i32.const WHETHER) (i64.const 0)))))))
