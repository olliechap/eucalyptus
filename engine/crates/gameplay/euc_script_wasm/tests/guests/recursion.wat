;; Sets its lamp to how deep it is, and goes deeper.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (global $depth (mut i32) (i32.const 0))
  (func $down
    (global.set $depth (i32.add (global.get $depth) (i32.const 1)))
    (if (i32.eqz (i32.rem_u (global.get $depth) (i32.const 100)))
      (then (drop (call $set (i64.const 4294967296)
        (f32.convert_i32_u (global.get $depth))))))
    (call $down)
    (global.set $depth (i32.sub (global.get $depth) (i32.const 1))))
  (func (export "run-system") (param i32 i64 f64) (call $down)))
