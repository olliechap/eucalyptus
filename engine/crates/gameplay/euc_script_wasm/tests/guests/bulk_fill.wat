;; Fills 1 MiB a thousand times: few instructions, much work.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 16)
  (func (export "run-system") (param i32 i64 f64)
    (local $left i32)
    (local.set $left (i32.const 1000))
    (loop $again
      (memory.fill (i32.const 0) (i32.const 1) (i32.const 1048576))
      (br_if $again (local.tee $left (i32.sub (local.get $left) (i32.const 1)))))
    (drop (call $set (i64.const 4294967296) (f32.const 9)))))
