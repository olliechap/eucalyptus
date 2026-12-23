;; Gets an error whose text the host must put where `cabi_realloc` says, POINTER.
(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-level" (func $level (param i64 i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const POINTER))
  (func (export "run-system") (param i32 i64 f64)
    (call $level (i64.const 4294967396) (i32.const 16))))
