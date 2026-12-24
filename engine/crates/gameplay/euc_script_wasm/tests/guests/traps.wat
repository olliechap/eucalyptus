;; System 0 counts its runs, sets its lamp to the count, and traps on a tick in the range
;; [FROM, TO). System 1 would set the lamp to 100.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (global $runs (mut i32) (i32.const 0))
  (func (export "run-system") (param $system i32) (param $tick i64) (param f64)
    (if (local.get $system)
      (then (drop (call $set (i64.const 4294967296) (f32.const 100))) return))
    (global.set $runs (i32.add (global.get $runs) (i32.const 1)))
    ;; Memory must start again too.
    (i32.store (i32.const 0) (i32.add (i32.load (i32.const 0)) (i32.const 1)))
    (drop (call $set (i64.const 4294967296)
      (f32.convert_i32_u (i32.mul (global.get $runs) (i32.load (i32.const 0))))))
    (if (i64.lt_u (i64.sub (local.get $tick) (i64.const FROM)) (i64.sub (i64.const TO) (i64.const FROM)))
      (then unreachable))))
