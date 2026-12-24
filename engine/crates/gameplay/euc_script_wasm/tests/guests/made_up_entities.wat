;; Asks for a lamp on ENTITY, which must be an error, then sets that lamp, then sets its own to 5.
(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-level" (func $level (param i64 i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "run-system") (param i32 i64 f64)
    (call $level (i64.const ENTITY) (i32.const 16))
    (if (i32.ne (i32.load8_u (i32.const 16)) (i32.const 1)) (then unreachable))
    (if (call $set (i64.const ENTITY) (f32.const 9)) (then unreachable))
    (drop (call $set (i64.const 4294967296) (f32.const 5)))))
