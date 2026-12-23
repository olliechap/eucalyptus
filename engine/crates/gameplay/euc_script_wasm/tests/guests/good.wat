;; A well-behaved guest: adds 1 to the second lamp each tick.
(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-level" (func $level (param i64 i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "run-system") (param i32 i64 f64)
    (call $level (i64.const 4294967297) (i32.const 16))
    (if (i32.load8_u (i32.const 16)) (then unreachable))
    (drop (call $set (i64.const 4294967297)
      (f32.add (f32.load (i32.const 20)) (f32.const 1))))))
