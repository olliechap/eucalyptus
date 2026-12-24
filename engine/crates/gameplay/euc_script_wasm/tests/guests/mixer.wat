;; A bit of everything for the determinism tests: float maths, memory, host calls, errors and
;; grown memory. System 0 walks a 256-float buffer; system 1 folds it into its lamp and asks for a
;; lamp that is not there, whose error text it mixes in.
(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-count" (func $count (result i32)))
  (import "euc:game/ecs-read@0.1.0" "fixture-room-first" (func $first (param i32)))
  (import "euc:game/ecs-read@0.1.0" "fixture-room-level" (func $level (param i64 i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-swap-level" (func $swap (param i64 f32 i32)))
  (memory (export "memory") 1)
  (global $next (mut i32) (i32.const 8192))
  (global $mix (mut i32) (i32.const 1))
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (local $at i32)
    (local.set $at (global.get $next))
    (global.set $next (i32.add (i32.const 8192)
      (i32.and (i32.add (i32.sub (local.get $at) (i32.const 8192)) (local.get 3)) (i32.const 4095))))
    (local.get $at))
  (func (export "_initialize")
    (local $i i32)
    (drop (memory.grow (i32.const 1)))
    (loop $again
      (f32.store (i32.add (i32.const 1024) (i32.shl (local.get $i) (i32.const 2)))
        (f32.div (f32.const 1) (f32.convert_i32_u (i32.add (local.get $i) (i32.const 1)))))
      (br_if $again (i32.lt_u
        (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 256)))))
  (func $walk (param $tick i64) (param $dt f64)
    (local $i i32) (local $at i32) (local $x f32)
    (loop $again
      (local.set $at (i32.add (i32.const 1024)
        (i32.shl (i32.and (i32.add (local.get $i) (i32.wrap_i64 (local.get $tick))) (i32.const 255))
          (i32.const 2))))
      (local.set $x (f32.load (local.get $at)))
      ;; x' = |sqrt(x * 1.7 + dt) - nearest(x)| * 0.9
      (local.set $x (f32.mul (f32.const 0.9) (f32.abs (f32.sub
        (f32.sqrt (f32.add (f32.mul (local.get $x) (f32.const 1.7))
          (f32.demote_f64 (local.get $dt))))
        (f32.nearest (local.get $x))))))
      (f32.store (local.get $at) (local.get $x))
      (global.set $mix (i32.add (i32.rotl (global.get $mix) (i32.const 5))
        (i32.reinterpret_f32 (local.get $x))))
      (br_if $again (i32.lt_u
        (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.const 16)))))
  (func (export "run-system") (param $system i32) (param $tick i64) (param $dt f64)
    (local $lamp i64) (local $i i32)
    (if (i32.eqz (local.get $system))
      (then (call $walk (local.get $tick) (local.get $dt)) return))
    ;; The error's text: "no lamp on <n>v1".
    (call $level
      (i64.or (i64.const 4294967296)
        (i64.add (i64.const 100) (i64.rem_u (local.get $tick) (i64.const 1000))))
      (i32.const 64))
    (loop $again
      (global.set $mix (i32.add (i32.mul (global.get $mix) (i32.const 31))
        (i32.load8_u (i32.add (i32.load (i32.const 68)) (local.get $i)))))
      (br_if $again (i32.lt_u
        (local.tee $i (i32.add (local.get $i) (i32.const 1))) (i32.load (i32.const 72)))))
    (call $first (i32.const 80))
    (if (i32.eqz (i32.load8_u (i32.const 80))) (then unreachable))
    (local.set $lamp (i64.load (i32.const 88)))
    ;; A finite float from the mix, in [1, 2), times the number of lamps.
    (call $swap (local.get $lamp)
      (f32.mul (f32.convert_i32_u (call $count))
        (f32.reinterpret_i32 (i32.or (i32.const 0x3f800000)
          (i32.and (global.get $mix) (i32.const 0x7fffff)))))
      (i32.const 96))
    (global.set $mix (i32.xor (global.get $mix) (i32.load (i32.const 100))))))
