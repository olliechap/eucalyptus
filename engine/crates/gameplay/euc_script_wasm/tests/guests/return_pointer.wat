;; Has a write's result put at POINTER.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-swap-level" (func $swap (param i64 f32 i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  (func (export "run-system") (param i32 i64 f64)
    (call $swap (i64.const 4294967296) (f32.const 9) (i32.const POINTER))))
