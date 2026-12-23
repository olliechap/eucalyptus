;; Gets a 2,001-byte error, and sets its lamp to the length it was given.
(module
  (import "euc:game/log@0.1.0" "fixture-room-long-error" (func $long (param i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "run-system") (param i32 i64 f64)
    (call $long (i32.const 16))
    (if (i32.ne (i32.load8_u (i32.const 16)) (i32.const 1)) (then unreachable))
    (drop (call $set (i64.const 4294967296) (f32.convert_i32_u (i32.load (i32.const 24)))))))
